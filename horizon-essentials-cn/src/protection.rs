use mod_api::{Flow, LevelRef, ServerHost};
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering},
};

pub(crate) use crate::harbor_bounds::GATE;
pub(crate) use crate::player_areas::{CITY, LAND};
use crate::player_areas::{Players, area};
pub(crate) use crate::return_guard::RETURN;

pub(crate) fn deny(blocked: bool) -> Flow {
    if blocked {
        Flow::Cancel
    } else {
        Flow::Continue
    }
}

// Protect the return pad and the air immediately above it, not the surrounding survival world.
pub(crate) fn protected(id: &str, [x, y, z]: [i32; 3]) -> bool {
    id == CITY
        || (id == LAND
            && (10..=14).contains(&x)
            && (60..=66).contains(&y)
            && (74..=78).contains(&z))
}
pub(crate) fn explosion(id: &str, [x, y, z]: [f64; 3], radius: f32) -> bool {
    let limit = f64::from(radius.abs()) * 2.0 + 5.;
    id == CITY
        || (id == LAND
            && (x - RETURN[0]).abs() <= limit
            && (z - RETURN[2]).abs() <= limit
            && (y - RETURN[1]).abs() <= limit)
}

pub(crate) fn leave_bounds(id: &str, from: [f64; 3], to: [f64; 3]) -> bool {
    id == CITY && crate::harbor_bounds::leaving(from, to)
}

// Commands can run in a different level from their destination. Only inspect blocks and
// entities in that level's own tick. Discard samples on a level change or a stalled tick.
static CLOCK: AtomicU32 = AtomicU32::new(0);
static AREAS: Mutex<Players> = Mutex::new(Players::new());
pub(crate) fn player_area(id: i32) -> Option<&'static str> {
    AREAS.lock().unwrap_or_else(|e| e.into_inner()).lookup(id)
}

pub(crate) fn refresh_player(host: &dyn ServerHost, uuid: u128, destination: Option<&str>) {
    let player = host.player(uuid);
    let id = player.map(|p| p.entity().id());
    let zone = match destination {
        Some(to) => area(to),
        None => player
            .and_then(|p| crate::player_dimension(host, p))
            .as_deref()
            .and_then(area),
    };
    AREAS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .change(uuid, id, zone);
}

pub(crate) fn forget_player(uuid: u128) {
    AREAS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .change(uuid, None, None);
}

pub(crate) fn reconcile(snapshot: Players) {
    *AREAS.lock().unwrap_or_else(|e| e.into_inner()) = snapshot;
}

pub(crate) fn tick() {
    CLOCK.fetch_add(1, Ordering::Relaxed);
}
#[derive(Clone)]
struct Check {
    time: u32,
    level: LevelRef,
    verdict: Result<(), String>,
}
static CHECKS: Mutex<[Option<Check>; 2]> = Mutex::new([None, None]);

fn inspect(host: &dyn ServerHost, level: LevelRef, city: bool) -> Result<(), String> {
    let point = if city { GATE } else { RETURN };
    if !level.in_place(host)
        || !level
            .world_border(host)
            .is_some_and(|b| crate::runtime_worlds::landing_pad::within_border(point, b))
    {
        return Err("维度上下文或世界边界异常".into());
    }
    let [x, y, z] = point.map(|n| n.floor() as i32);
    for i in x - 1..=x + 1 {
        for j in z - 1..=z + 1 {
            let chunk = [i.div_euclid(16), j.div_euclid(16)];
            host.chunk(level, chunk)
                .ok_or_else(|| format!("区块 {chunk:?} 未驻留"))?;
            for h in y - 1..=y + 1 {
                let cell = [i, h, j];
                let state = level
                    .block_state(host, cell)
                    .and_then(|s| host.block_state_string(s))
                    .ok_or_else(|| format!("{cell:?} 不可读"))?;
                let id = state.strip_suffix("[]").unwrap_or(&state);
                let good = if h >= y {
                    id == "minecraft:air"
                } else if city {
                    id == "minecraft:smooth_stone"
                } else {
                    matches!(
                        id,
                        "minecraft:grass_block[snowy=false]" | "minecraft:grass_block"
                    )
                };
                if !good {
                    return Err(format!("{cell:?} 方块不符 {id}"));
                }
            }
        }
    }
    if city {
        let mut roster = crate::guide_npc::roster(host);
        if roster.len() != 5 {
            return Err("须先执行 citysite staff 绑定五岗".into());
        }
        for (role, x, z) in [
            ("guide", 0.5, -10.5),
            ("boat", -10.5, -5.5),
            ("herald", 11.5, -5.5),
            ("bank", -10.5, 6.5),
            ("warden", 11.5, 6.5),
        ] {
            let tag = format!("dodo_{role}");
            let here = level
                .entities_in(host, [x - 0.6, -59., z - 0.6], [x + 0.6, -57., z + 0.6])
                .ok_or("岗位实体不可读")?;
            let ids: Vec<_> = here
                .into_iter()
                .filter(|e| {
                    e.level(host) == Some(level)
                        && e.tags(host).is_some_and(|t| t.contains(&tag))
                        && e.position(host).is_some_and(|p| {
                            (p[0] - x).powi(2) + (p[1] + 59.).powi(2) + (p[2] - z).powi(2)
                                <= 0.25 * 0.25
                        })
                })
                .filter_map(|e| e.known_uuid(host))
                .collect();
            let [id] = ids.as_slice() else {
                return Err(format!("{role} 岗位缺失或重复"));
            };
            let index = roster
                .iter()
                .position(|n| n == id)
                .ok_or_else(|| format!("{role} 绑定不符"))?;
            roster.swap_remove(index);
        }
    }
    Ok(())
}

pub(crate) fn sample(host: &dyn ServerHost, level: LevelRef) {
    let city = match host.dimension() {
        CITY => true,
        LAND => false,
        _ => return,
    };
    let index = city as usize;
    let time = CLOCK.load(Ordering::Relaxed);
    if CHECKS.lock().unwrap_or_else(|e| e.into_inner())[index]
        .as_ref()
        .is_some_and(|c| c.level == level && time.wrapping_sub(c.time) < 5)
    {
        return;
    }
    let verdict = inspect(host, level, city);
    CHECKS.lock().unwrap_or_else(|e| e.into_inner())[index] = Some(Check {
        level,
        time,
        verdict,
    });
}

pub(crate) fn ready(host: &dyn ServerHost, city: bool) -> Result<(), String> {
    let (id, label) = if city {
        (CITY, "渡渡鸟")
    } else {
        (LAND, "生存大陆")
    };
    let level = host.level(id).ok_or_else(|| format!("{label} 未驻留"))?;
    let check = CHECKS.lock().unwrap_or_else(|e| e.into_inner())[city as usize]
        .clone()
        .filter(|c| c.level == level && CLOCK.load(Ordering::Relaxed).wrapping_sub(c.time) <= 7)
        .ok_or_else(|| format!("{label} 缺少近期落点检查，请确认区块常驻"))?;
    check.verdict.map_err(|why| format!("{label}：{why}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope() {
        assert!(protected(CITY, [128, 64, 128]));
        assert!(protected(LAND, [12, 62, 76]));
        assert!(!protected(LAND, [12, 10, 76]));
        assert!(!protected("minecraft:the_end", [12, 62, 76]));
        assert!(leave_bounds(CITY, GATE, [16., -59., 0.]));
        assert!(!leave_bounds(CITY, [16., -59., 0.], GATE));
        assert!(!leave_bounds(LAND, GATE, [16., -59., 0.]));
    }
}
