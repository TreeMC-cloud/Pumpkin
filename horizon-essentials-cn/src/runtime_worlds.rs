//! Essentials-owned persistent runtime dimensions. No direct world file edits and no delete/reset.
use crate::persistence::{self, SavedPos};
use mod_api::{PlayerRef, RuntimeGenerator, RuntimeLevel, ServerHost};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

const NAMES: [(&str, &str); 2] = [
    ("harbor", "horizon_essentials_cn:harbor"),
    ("events", "horizon_essentials_cn:events"),
];
const TYPE: &str = "minecraft:overworld";
static BOOT_REOPENED: AtomicBool = AtomicBool::new(false);
const TRANSITION_TICKS: u16 = 200;
type Pending = Mutex<BTreeMap<&'static str, u16>>;
static OPENING: Pending = Mutex::new(BTreeMap::new());
static CLOSING: Pending = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Generator {
    Flat,
    Void,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct WorldRecord {
    dimension_type: String,
    generator: Generator,
    seed: i64,
    #[serde(default)]
    auto_open: bool,
    #[serde(default)]
    public: bool,
    #[serde(default)]
    landing: Option<SavedPos>,
}

impl WorldRecord {
    fn level(&self) -> Option<RuntimeLevel> {
        (self.dimension_type == TYPE).then(|| {
            RuntimeLevel::new(
                TYPE,
                match self.generator {
                    Generator::Flat => RuntimeGenerator::Flat,
                    Generator::Void => RuntimeGenerator::Void,
                },
                self.seed,
            )
        })
    }

    fn landing(&self, id: &str) -> Option<&SavedPos> {
        self.landing
            .as_ref()
            .filter(|p| p.dimension == id && valid_position(p.pos))
    }

    fn visible(&self, id: &str, open: bool, closing: bool) -> bool {
        open && !closing && self.auto_open && self.public && self.landing(id).is_some()
    }
}

pub(crate) fn is_vanilla(id: &str) -> bool {
    matches!(
        id,
        "minecraft:overworld" | "minecraft:the_nether" | "minecraft:the_end"
    )
}

pub(crate) fn valid_position(pos: [f64; 3]) -> bool {
    pos.iter().all(|v| v.is_finite()) && pos[0].abs() < 30_000_000.0 && pos[2].abs() < 30_000_000.0
}

fn identity(name: Option<&str>) -> Option<(&'static str, &'static str)> {
    let name = name?;
    NAMES.into_iter().find(|(n, _)| *n == name)
}

fn pending(table: &Pending, id: &str) -> bool {
    table
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains_key(id)
}

fn begin(table: &Pending, id: &'static str) {
    table
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, TRANSITION_TICKS);
}

fn settle(host: &mut dyn ServerHost, table: &Pending, expected_open: bool) {
    let ids: Vec<_> = table
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .copied()
        .collect();
    for id in ids {
        let done = host.runtime_levels().is_open(id) == expected_open;
        let mut flags = table.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(wait) = flags.get_mut(id) {
            *wait = wait.saturating_sub(1);
            if done || *wait == 0 {
                let _ = flags.remove(id);
            }
        }
    }
}

fn is_closing(id: &str) -> bool {
    pending(&CLOSING, id)
}

pub(crate) fn tick(host: &mut dyn ServerHost) {
    settle(host, &OPENING, true);
    settle(host, &CLOSING, false);
    if !BOOT_REOPENED.swap(true, Ordering::Relaxed) {
        // At most two registered IDs, one boot attempt each. An administrator can retry manually.
        if let Ok(worlds) = persistence::read(host, |data| data.runtime_worlds.clone()) {
            for (name, id) in NAMES {
                if let Some(record) = worlds.get(name).filter(|record| record.auto_open)
                    && let Some(level) = record.level()
                    && !host.runtime_levels().is_open(id)
                    && host.runtime_levels().open(id, level).is_ok()
                {
                    begin(&OPENING, id);
                }
            }
        }
    }
}

fn get(host: &dyn ServerHost, name: &str) -> Result<WorldRecord, String> {
    persistence::read(host, |data| data.runtime_worlds.get(name).cloned())?
        .ok_or_else(|| "§e[世界] 这个世界尚未创建。".to_string())
}

fn edit<T>(
    host: &dyn ServerHost,
    name: &str,
    apply: impl FnOnce(&mut WorldRecord) -> T,
) -> Result<T, String> {
    persistence::change(host, |data| {
        data.runtime_worlds
            .get_mut(name)
            .map(apply)
            .ok_or_else(|| "§e[世界] 这个世界尚未创建。".to_string())
    })
}

pub(crate) fn private_flat_harbor(host: &mut dyn ServerHost) -> Result<bool, String> {
    let record = match persistence::read(host, |data| data.runtime_worlds.get("harbor").cloned())? {
        Some(record) => record,
        None => return Ok(false),
    };
    let id = NAMES[0].1;
    Ok(record.dimension_type == TYPE
        && matches!(record.generator, Generator::Flat)
        && record.auto_open
        && !record.public
        && !is_closing(id)
        && !pending(&OPENING, id)
        && host.runtime_levels().is_open(id))
}

pub(crate) fn command(
    host: &mut dyn ServerHost,
    player: Option<PlayerRef>,
    action: &str,
    name: Option<&str>,
    generator: Option<&str>,
    seed: Option<&str>,
) -> String {
    run(host, player, action, name, generator, seed).unwrap_or_else(|error| error)
}

fn run(
    host: &mut dyn ServerHost,
    player: Option<PlayerRef>,
    action: &str,
    name: Option<&str>,
    generator: Option<&str>,
    seed: Option<&str>,
) -> Result<String, String> {
    let admin = player
        .and_then(|p| p.permission_level(host))
        .is_some_and(|level| level >= 2);
    if action == "where" {
        return Ok(player
            .and_then(|p| host.players().player_dimension(p))
            .map(|id| format!("§a[世界] 你当前在 {id}。"))
            .unwrap_or_else(|| "§e[世界] 无法取得你的维度。".to_string()));
    }
    if action == "list" {
        let worlds = persistence::read(host, |data| data.runtime_worlds.clone())?;
        let mut public = Vec::new();
        for (name, id) in NAMES {
            if let Some(record) = worlds.get(name)
                && record.visible(id, host.runtime_levels().is_open(id), is_closing(id))
            {
                public.push(name);
            }
        }
        return Ok(if public.is_empty() {
            "§e[世界] 暂无对玩家开放的插件世界。".to_string()
        } else {
            format!(
                "§a[世界] 可前往：{}。输入 /worlds tp <名称>。",
                public.join("、")
            )
        });
    }
    if !matches!(action, "info" | "tp") && !admin {
        return Err("§c[世界] 此操作需要在线管理员。".to_string());
    }
    let (name, id) = identity(name).ok_or_else(|| "§e[世界] 该名称未获登记。".to_string())?;
    if action == "create" {
        let generator = match generator {
            Some("flat") => Generator::Flat,
            // Harbor stays Flat for safe survey and floor; a Void world is an explicit event-world choice.
            Some("void") if name == "events" => Generator::Void,
            _ => return Err("§e[世界] 河港请选择 flat；events 支持 flat 或 void。".to_string()),
        };
        let seed = seed
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or_else(|| "§e[世界] 请输入有效整数种子。".to_string())?;
        persistence::change(host, |data| {
            if data.runtime_worlds.contains_key(name) {
                return Err("§e[世界] 世界已创建；请使用 load，不能覆盖生成参数。".to_string());
            }
            data.runtime_worlds.insert(
                name.to_string(),
                WorldRecord {
                    dimension_type: TYPE.to_string(),
                    generator,
                    seed,
                    auto_open: false,
                    public: false,
                    landing: None,
                },
            );
            Ok(())
        })?;
        return Ok(format!(
            "§a[世界] 已登记 {name}（未加载、未开放）。先用 /worlds load {name}。"
        ));
    }
    if name == "harbor"
        && crate::harbor_writer::locked()
        && matches!(action, "load" | "unload" | "setspawn" | "publish" | "tp")
    {
        return Err("§e[世界] 港城勘测或施工中；访客与状态切换暂缓。".to_string());
    }
    let record = get(host, name)?;
    let open = host.runtime_levels().is_open(id);
    match action {
        "info" if admin => {
            let state = if is_closing(id) {
                "关闭处理中"
            } else if pending(&OPENING, id) {
                "加载处理中"
            } else if open {
                "已开启"
            } else {
                "未就绪"
            };
            Ok(format!(
                "§a[世界] {name} / {id}: {state}。生成器 {:?}，种子 {}，重启重开 {}，入口已定 {}，公开 {}。",
                record.generator,
                record.seed,
                record.auto_open,
                record.landing(id).is_some(),
                record.public
            ))
        }
        "info" if record.visible(id, open, is_closing(id)) => {
            Ok(format!("§a[世界] {name} 可前往。"))
        }
        "info" => Err("§e[世界] 当前不可前往。".to_string()),
        "load" => {
            if pending(&OPENING, id) {
                return Err("§e[世界] 正在加载；请用 info 确认。".to_string());
            }
            if is_closing(id) {
                return Err("§e[世界] 正在关闭；请确认后再试。".to_string());
            }
            let level = record
                .level()
                .ok_or_else(|| "§c[世界] 保存的维度类型不受支持。".to_string())?;
            if !open {
                host.runtime_levels()
                    .open(id, level)
                    .map_err(|error| format!("§c[世界] 未接受加载：{error:?}。"))?;
                begin(&OPENING, id);
            }
            edit(host, name, |r| r.auto_open = true)?;
            Ok(format!(
                "§a[世界] {name} 已提交加载。使用 /worlds info {name} 等待开启。"
            ))
        }
        "unload" => {
            if pending(&OPENING, id) || is_closing(id) {
                return Err("§e[世界] 正在切换状态；请用 info 确认后再重试。".to_string());
            }
            // Native service refuses while there are residents or arrivals, both here and when applying.
            if open {
                host.runtime_levels()
                    .unload(id)
                    .map_err(|error| format!("§c[世界] 未接受卸载：{error:?}。"))?;
                begin(&CLOSING, id);
            }
            edit(host, name, |r| {
                r.auto_open = false;
                r.public = false;
            })?;
            Ok(format!(
                "§a[世界] {name} 已提交关闭；建筑存档保留。用 info 确认结果。"
            ))
        }
        "setspawn" => {
            let p = player.ok_or_else(|| "§c[世界] 仅在线管理员可设置入口。".to_string())?;
            let actual = host.players().player_dimension(p).map(|d| d.to_string());
            let pos = p.entity().position(host).filter(|p| valid_position(*p));
            if !open || is_closing(id) || actual.as_deref() != Some(id) || pos.is_none() {
                return Err("§c[世界] 请在该世界的安全地面上设置入口；没有改写。".to_string());
            }
            edit(host, name, |r| {
                r.landing = pos.map(|pos| SavedPos {
                    dimension: id.to_string(),
                    pos,
                });
                r.public = false;
            })?;
            Ok("§a[世界] 入口已保存并保持不公开。请实测往返后再发布。".to_string())
        }
        "publish" => {
            if name == "harbor" && !crate::harbor_writer::ready_for_publication(host) {
                return Err("§e[世界] 河港须先有完整施工保存记录和管理员实际验收。".to_string());
            }
            if !open || is_closing(id) || !record.auto_open || record.landing(id).is_none() {
                return Err("§c[世界] 须先加载并设置、实测安全入口。".to_string());
            }
            edit(host, name, |r| r.public = true)?;
            Ok(format!("§a[世界] {name} 入口已公开。"))
        }
        "unpublish" => {
            edit(host, name, |r| r.public = false)?;
            Ok(format!(
                "§a[世界] {name} 入口已暂停。里面的玩家仍可用 /spawn 返回。"
            ))
        }
        "tp" => {
            let p = player.ok_or_else(|| "§c[世界] 仅在线玩家可传送。".to_string())?;
            if !open || !record.auto_open || is_closing(id) || (!admin && !record.public) {
                return Err("§e[世界] 此入口尚未开放；你仍在原世界。".to_string());
            }
            let at = record
                .landing(id)
                .ok_or_else(|| "§e[世界] 入口坐标尚未设置；没有传送。".to_string())?;
            if p.entity().teleport_to_level(host, id, at.pos, None) {
                Ok(
                    "§a[世界] 已受理传送。落地后可用 /worlds where 确认，/spawn 返回原生存世界。"
                        .to_string(),
                )
            } else {
                Err("§e[世界] 目标暂不可达；没有改用其他世界。".to_string())
            }
        }
        _ => Err("§e[世界] 不支持此操作。".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_names_are_owned_and_no_legacy_destination_can_alias_a_hub() {
        assert_eq!(
            identity(Some("harbor")).unwrap().1,
            "horizon_essentials_cn:harbor"
        );
        assert!(!is_vanilla(NAMES[0].1));
        assert!(is_vanilla("minecraft:overworld"));
        for invalid in [
            "../harbor",
            "horizon_essentials_cn:harbor",
            "other",
            "Harbor",
            "harbor\nspawn",
        ] {
            assert!(identity(Some(invalid)).is_none());
        }
    }

    #[test]
    fn each_public_entry_gate_is_required_and_bad_landing_never_falls_back() {
        let (_, id) = NAMES[0];
        let mut record = WorldRecord {
            dimension_type: TYPE.to_string(),
            generator: Generator::Flat,
            seed: 71,
            auto_open: true,
            public: true,
            landing: Some(SavedPos {
                dimension: id.to_string(),
                pos: [1.5, 63.0, 2.0],
            }),
        };
        assert!(record.level().is_some());
        assert!(record.visible(id, true, false));
        assert!(!record.visible(id, false, false));
        assert!(!record.visible(id, true, true));
        record.auto_open = false;
        assert!(!record.visible(id, true, false));
        record.auto_open = true;
        record.public = false;
        assert!(!record.visible(id, true, false));
        record.public = true;
        record.landing.as_mut().unwrap().dimension = "minecraft:overworld".into();
        assert!(record.landing(id).is_none());
        record.landing.as_mut().unwrap().dimension = id.to_string();
        record.landing.as_mut().unwrap().pos[1] = f64::NAN;
        assert!(!record.visible(id, true, false));
        assert_eq!(record.seed, 71);
    }
}
