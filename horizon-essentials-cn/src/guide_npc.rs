use crate::{menu, persistence, player_dimension};
use mod_api::{
    EntityInteractEvent, Hand, HostSide, InteractionResult, PlayerRef, ServerHost, Text,
};
use std::sync::Mutex;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Guide {
    uuid: String,
    dimension: String,
    anchor: [f64; 3],
}

// Only one operator can arm a binding at a time. Never persist a pending click.
static ARM: Mutex<Option<(u128, u16)>> = Mutex::new(None);

pub(crate) fn tick() {
    let mut arm = ARM.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, ticks)) = arm.as_mut() {
        *ticks -= 1;
        if *ticks == 0 {
            *arm = None;
        }
    }
}

pub(crate) fn forget(id: u128) {
    let mut arm = ARM.lock().unwrap_or_else(|e| e.into_inner());
    if arm.is_some_and(|(who, _)| who == id) {
        *arm = None;
    }
}

pub(crate) fn manage(
    host: &dyn ServerHost,
    p: PlayerRef,
    action: &str,
) -> Result<&'static str, String> {
    if !p.permission_level(host).is_some_and(|v| v >= 2) {
        return Err("需要管理员权限。".into());
    }
    match action {
        "bind" => {
            if persistence::read(host, |s| s.guide.is_some())? {
                return Ok("已有向导，请先用 /guide_npc clear 解除绑定。");
            }
            *ARM.lock().unwrap_or_else(|e| e.into_inner()) = Some((p.uuid(), 200));
            Ok("请在 10 秒内用主手右键附近的村民。绑定后右键将打开路引。")
        }
        "clear" => {
            *ARM.lock().unwrap_or_else(|e| e.into_inner()) = None;
            persistence::change(host, |s| {
                s.guide = None;
                Ok("已解除向导绑定，保留原实体。")
            })
        }
        _ => persistence::read(host, |s| {
            if s.guide.is_some() {
                "已绑定向导，实体加载后在绑定点附近生效。"
            } else {
                "未绑定向导。用 /guide_npc bind 开始。"
            }
        }),
    }
}

fn near(a: [f64; 3], b: [f64; 3], radius: f64) -> bool {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        <= radius * radius
}

pub(crate) fn click(side: HostSide, e: &EntityInteractEvent<'_>) -> Option<InteractionResult> {
    let HostSide::Server(host) = side else {
        return None;
    };
    if !matches!(e.hand, Hand::Main) || e.kind != "minecraft:villager" {
        return None;
    }
    let p = host.players().acting_player()?;
    let dimension = player_dimension(host, p)?;
    if dimension != e.dimension {
        return None;
    }
    let target = host.entity(u32::try_from(e.entity).ok()?)?;
    if target.level(host)? != p.level(host)? {
        return None;
    }
    let anchor = target.position(host)?;
    if !near(p.entity().position(host)?, anchor, 3.0) {
        return None;
    }
    let uuid = format!("{:032x}", target.known_uuid(host)?);
    let armed = ARM
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|(id, _)| id == p.uuid());
    if armed && p.permission_level(host).is_some_and(|v| v >= 2) {
        forget(p.uuid());
        let msg = persistence::change(host, |s| {
            if s.guide.is_some() {
                return Err("已有向导，未替换。".into());
            }
            s.guide = Some(Guide {
                uuid,
                dimension,
                anchor,
            });
            Ok("向导已绑定。再次右键查看路引。".to_owned())
        })
        .unwrap_or_else(|err| err);
        let _ = p.tell(host, Text::literal(msg));
    } else {
        let bound = persistence::read(host, |s| s.guide.clone()).ok()??;
        if bound.uuid != uuid || bound.dimension != dimension || !near(bound.anchor, anchor, 2.0) {
            return None;
        }
        menu::open(host, p, "ferry");
    }
    Some(InteractionResult::Consume)
}

#[cfg(test)]
mod tests {
    use super::near;
    #[test]
    fn range_checks_all_axes_and_rejects_nan() {
        assert!(near([0.; 3], [0., 0., 3.], 3.));
        assert!(!near([0.; 3], [0., 2., 3.], 3.));
        assert!(!near([0.; 3], [f64::NAN, 0., 0.], 3.));
    }
}
