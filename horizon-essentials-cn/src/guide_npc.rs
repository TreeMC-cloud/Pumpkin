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
static ARM: Mutex<Option<(u128, u16, &'static str)>> = Mutex::new(None);

pub(crate) fn tick() {
    let mut arm = ARM.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, ticks, _)) = arm.as_mut() {
        *ticks -= 1;
        if *ticks == 0 {
            *arm = None;
        }
    }
}

pub(crate) fn forget(id: u128) {
    let mut arm = ARM.lock().unwrap_or_else(|e| e.into_inner());
    if arm.is_some_and(|(who, _, _)| who == id) {
        *arm = None;
    }
}

fn assigned<'a>(s: &'a persistence::SavedState, role: &str) -> Option<&'a Guide> {
    if role == "guide" {
        s.guide.as_ref()
    } else {
        s.city_staff.get(role)
    }
}
pub(crate) fn manage(
    host: &dyn ServerHost,
    p: PlayerRef,
    action: &str,
    role: &str,
) -> Result<&'static str, String> {
    if !p.permission_level(host).is_some_and(|v| v >= 2) {
        return Err("需要管理员权限。".into());
    }
    let &(role, _, _) = crate::city::ROLES
        .iter()
        .find(|r| r.0 == role)
        .ok_or("角色可选 guide、boat、herald、bank、warden。")?;
    let exists = persistence::read(host, |s| assigned(s, role).is_some())?;
    match action {
        "bind" if !exists => {
            let mut arm = ARM.lock().unwrap_or_else(|e| e.into_inner());
            if arm.is_some_and(|(id, _, _)| id != p.uuid()) {
                return Err("另一名管理员正在绑定，请稍候。".into());
            }
            *arm = Some((p.uuid(), 200, role));
            Ok("10 秒内主手右键附近村民进行绑定，绑定后将替代原交易交互。")
        }
        "bind" => Err("该角色已有绑定，请先解除。".into()),
        "clear" => {
            forget(p.uuid());
            persistence::change(host, |s| {
                if role == "guide" {
                    s.guide = None;
                } else {
                    s.city_staff.remove(role);
                }
                Ok("角色已解除绑定，村民仍保留。")
            })
        }
        _ if exists => Ok("已绑定，请在原位置两格内与村民互动。"),
        _ => Ok("该角色尚未绑定。"),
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
    let armed = *ARM.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, _, role)) = armed
        && id == p.uuid()
        && p.permission_level(host).is_some_and(|v| v >= 2)
    {
        forget(id);
        let msg = persistence::change(host, |s| {
            if assigned(s, role).is_some()
                || s.guide
                    .iter()
                    .chain(s.city_staff.values())
                    .any(|g| g.uuid == uuid)
            {
                return Err("角色或村民已被绑定，没有替换。".into());
            }
            let guide = Guide {
                uuid,
                dimension,
                anchor,
            };
            if role == "guide" {
                s.guide = Some(guide);
            } else {
                s.city_staff.insert(role.to_owned(), guide);
            }
            Ok("角色绑定成功，右键可交谈。".to_owned())
        })
        .unwrap_or_else(|e| e);
        let _ = p.tell(host, Text::literal(msg));
    } else {
        let dest = persistence::read(host, |s| {
            crate::city::ROLES.iter().find_map(|&(id, _, _)| {
                let g = assigned(s, id)?;
                if g.uuid == uuid && g.dimension == dimension && near(g.anchor, anchor, 2.) {
                    crate::city::route(id)
                } else {
                    None
                }
            })
        })
        .ok()??;
        menu::open(host, p, dest);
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
