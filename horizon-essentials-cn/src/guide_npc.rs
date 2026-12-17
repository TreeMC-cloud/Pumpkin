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
        let (dest, role, name, mask) = persistence::read(host, |s| {
            crate::city::ROLES.iter().find_map(|&(id, name, _)| {
                let g = assigned(s, id)?;
                if g.uuid == uuid && g.dimension == dimension && near(g.anchor, anchor, 2.) {
                    Some((
                        crate::city::route(id)?,
                        id,
                        name,
                        s.harbor_visits.get(&p.uuid()).copied().unwrap_or_default(),
                    ))
                } else {
                    None
                }
            })
        })
        .ok()??;
        if dimension == crate::protection::CITY && crate::city::visit(mask, role).is_some() {
            let result = persistence::change(host, |s| {
                let current = s.harbor_visits.entry(p.uuid()).or_default();
                *current = crate::city::visit(*current, role)
                    .ok_or_else(|| "已拜访这位街坊。".to_owned())?;
                Ok(format!(
                    "{name} 已在路引上盖章。{}",
                    crate::city::progress(*current)
                ))
            });
            let _ = p.tell(host, Text::literal(result.unwrap_or_else(|e| e)));
        }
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

// Called once, only on the target level, after an explicit console request.
pub(crate) static REGISTER: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) fn install(host: &mut dyn ServerHost, level: mod_api::LevelRef) {
    use std::sync::atomic::Ordering::Relaxed;
    const ID: &str = "horizon_essentials_cn:harbor";
    if !REGISTER.load(Relaxed) || host.level(ID) != Some(level) || !REGISTER.swap(false, Relaxed) {
        return;
    }
    let result = (|| -> Result<(), String> {
        if !crate::runtime_worlds::private_flat_harbor(host)? {
            return Err("需要私有渡口。".into());
        }
        let mut staff = Vec::new();
        for (role, x, z) in [
            ("guide", 0.5, -10.5),
            ("boat", -10.5, -5.5),
            ("herald", 11.5, -5.5),
            ("bank", -10.5, 6.5),
            ("warden", 11.5, 6.5),
        ] {
            let anchor = [x, -59., z];
            let tag = format!("dodo_{role}");
            let candidates = level
                .entities_in(host, [x - 0.6, -59., z - 0.6], [x + 0.6, -57., z + 0.6])
                .ok_or("实体不可读")?;
            let found: Vec<_> = candidates
                .into_iter()
                .filter(|e| {
                    e.level(host) == Some(level)
                        && e.tags(host).is_some_and(|t| t.contains(&tag))
                        && e.position(host).is_some_and(|v| near(v, anchor, 0.25))
                })
                .collect();
            let [e] = found.as_slice() else {
                return Err(format!("请核对岗位 {role} 的实体。"));
            };
            let uuid = format!("{:032x}", e.known_uuid(host).ok_or("无法确认实体编号")?);
            staff.push((
                role,
                Guide {
                    uuid,
                    dimension: ID.into(),
                    anchor,
                },
            ));
        }
        persistence::change(host, |s| {
            for (role, g) in staff {
                if assigned(s, role).is_some_and(|a| a.uuid != g.uuid) {
                    return Err("原有绑定不一致，已停止。".into());
                }
                if role == "guide" {
                    s.guide = Some(g)
                } else {
                    s.city_staff.insert(role.into(), g);
                }
            }
            Ok(())
        })
    })();
    let msg = match result {
        Ok(()) => "渡渡鸟 5 个岗位绑定成功。".to_owned(),
        Err(e) => e,
    };
    crate::reply_to(host, None, &msg);
}
pub(crate) fn roster(host: &dyn ServerHost) -> Vec<u128> {
    persistence::read(host, |s| {
        s.guide
            .iter()
            .chain(s.city_staff.values())
            .filter_map(|g| u128::from_str_radix(&g.uuid, 16).ok())
            .collect()
    })
    .unwrap_or_default()
}
