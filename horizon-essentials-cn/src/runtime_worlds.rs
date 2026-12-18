//! Essentials-owned persistent runtime dimensions. No direct world file edits and no delete/reset.
#[path = "landing_pad.rs"]
pub(crate) mod landing_pad;
use crate::persistence::{self, SavedPos};
use mod_api::{LevelRef, PlayerRef, RuntimeGenerator, RuntimeLevel, ServerHost};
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
type Pending = Mutex<BTreeMap<&'static str, (u16, Option<LevelRef>)>>;
static OPENING: Pending = Mutex::new(BTreeMap::new());
static CLOSING: Pending = Mutex::new(BTreeMap::new());
// Only the two IDs above, for this mod instance. Never persist or dereference a cold handle.
static CONFIRMED: Mutex<BTreeMap<&'static str, OpenProof>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy)]
enum OpenProof {
    Verified(LevelRef, EntryWindow),
    LiveOnly(LevelRef, EntryWindow),
    // Observed resident, not opened by this mod instance: never sufficient for cold access.
    Preexisting(LevelRef, EntryWindow),
    // An inconsistent open cannot silently become an untracked resident on the next command.
    Blocked,
}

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

// Bounds for an Essentials-owned entry, not a test of terrain or a claim of arrival.
// Keep the full block below the feet and two full blocks of standing room within
// [min_y, min_y + height). Never round a fractional Y into range or clamp it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct EntryWindow {
    lowest_feet: f64,
    highest_feet: f64,
}

impl EntryWindow {
    fn from_height((min_y, height): (i32, i32)) -> Option<Self> {
        // Horizon 7ec3f5b DimensionSettings / LevelShape: reject malformed metadata.
        let top = min_y.checked_add(height)?;
        if min_y < -2032 || top > 2032 || min_y % 16 != 0 || height < 16 || height % 16 != 0 {
            return None;
        }
        Some(Self {
            lowest_feet: f64::from(min_y) + 1.0,
            highest_feet: f64::from(top) - 2.0,
        })
    }

    fn accepts(self, pos: [f64; 3]) -> bool {
        valid_position(pos) && pos[1] >= self.lowest_feet && pos[1] <= self.highest_feet
    }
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

    fn entry_window(
        &self,
        host: &dyn ServerHost,
        id: &'static str,
        open: bool,
        allow_idle: bool,
    ) -> Option<EntryWindow> {
        if pending(&OPENING, id) || is_closing(id) {
            return None;
        }
        let proof = open_proof(id);
        if !open || self.dimension_type != TYPE {
            if proof.is_some() {
                set_proof(id, OpenProof::Blocked);
            }
            return None;
        }
        if matches!(proof, Some(OpenProof::Blocked)) {
            return None;
        }
        if let Some(target) = host.level(id) {
            let current = target.height(host).and_then(EntryWindow::from_height);
            // An already resident world found at mod startup is live-only.
            // A transient read failure must not erase the expected identity.
            if let Some(
                OpenProof::Verified(known, bounds)
                | OpenProof::LiveOnly(known, bounds)
                | OpenProof::Preexisting(known, bounds),
            ) = proof
            {
                if target != known || current.is_some_and(|live| live != bounds) {
                    set_proof(id, OpenProof::Blocked);
                    return None;
                }
                if current.is_none() && matches!(proof, Some(OpenProof::Verified(..))) {
                    set_proof(id, OpenProof::LiveOnly(known, bounds));
                } else if current.is_some() && matches!(proof, Some(OpenProof::LiveOnly(..))) {
                    set_proof(id, OpenProof::Verified(known, bounds));
                }
            } else if let Some(bounds) = current {
                set_proof(id, OpenProof::Preexisting(target, bounds));
            }
            return current;
        }
        // Idle close drops residency, not the open. Only our namespace can
        // reopen these IDs; both transitions revoke the previous proof.
        let OpenProof::Verified(known, bounds) = proof? else {
            return None;
        };
        if !allow_idle {
            return None;
        }
        let loaded = host.levels().list_levels();
        if loaded.iter().any(|level| {
            level.epoch() != known.epoch()
                || (level.dimension() == known.dimension() && *level != known)
        }) {
            set_proof(id, OpenProof::Blocked);
            return None;
        }
        if loaded.is_empty() || loaded.contains(&known) {
            set_proof(id, OpenProof::LiveOnly(known, bounds));
            return None;
        }
        Some(bounds)
    }

    fn landing(&self, id: &str, window: Option<EntryWindow>) -> Option<&SavedPos> {
        let window = window?;
        self.landing
            .as_ref()
            .filter(|p| p.dimension == id && window.accepts(p.pos))
    }

    fn visible(&self, id: &str, window: Option<EntryWindow>) -> bool {
        self.auto_open && self.public && self.landing(id, window).is_some()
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

fn open_proof(id: &str) -> Option<OpenProof> {
    CONFIRMED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .copied()
}

fn set_proof(id: &'static str, proof: OpenProof) {
    CONFIRMED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, proof);
}

fn begin(table: &Pending, id: &'static str, expected: Option<LevelRef>) {
    set_proof(id, OpenProof::Blocked);
    table
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, (TRANSITION_TICKS, expected));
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
        let expected = {
            let mut flags = table.lock().unwrap_or_else(|e| e.into_inner());
            let Some((wait, expected)) = flags.get_mut(id) else {
                continue;
            };
            *wait = wait.saturating_sub(1);
            if !done && *wait != 0 {
                continue;
            }
            let expected = *expected;
            flags.remove(id);
            expected
        };
        // Queue acceptance alone proves nothing. Confirm this exact open once,
        // after application and before any idle close. No host calls under locks.
        if done
            && expected_open
            && let Some(level) = expected
            && host.level(id) == Some(level)
            && let Some(bounds) = level.height(host).and_then(EntryWindow::from_height)
        {
            set_proof(id, OpenProof::Verified(level, bounds));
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
                    && let Ok(expected) = host.runtime_levels().open(id, level)
                {
                    begin(&OPENING, id, Some(expected));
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

// No handle/decision is cached across commands, reconnects, world changes or server restarts.
fn verified_landing_now(host: &mut dyn ServerHost, id: &'static str, p: [f64; 3]) -> bool {
    let Some(level) = host.level(id) else {
        return false;
    };
    if !host.runtime_levels().is_open(id) || pending(&OPENING, id) || is_closing(id) {
        return false;
    }
    if !level
        .world_border(host)
        .is_some_and(|b| landing_pad::within_border(p, b))
    {
        return false;
    }
    let mut last_resident = None;
    let good = landing_pad::accepts(p, |cell| {
        let chunk = [cell[0].div_euclid(16), cell[2].div_euclid(16)];
        if last_resident != Some(chunk) {
            host.chunk(level, chunk)?;
            last_resident = Some(chunk);
        }
        let state = level.block_state(host, cell)?;
        let name = host.block_state_string(state)?;
        Some(landing_pad::classify(&name))
    });
    good && host.level(id) == Some(level) && host.runtime_levels().is_open(id)
}
fn current_public_approval(host: &dyn ServerHost, name: &str) -> bool {
    name != "harbor" || crate::harbor_writer::ready_for_publication(host)
}

pub(crate) fn private_flat_harbor(host: &mut dyn ServerHost) -> Result<bool, String> {
    let record = match persistence::read(host, |data| data.runtime_worlds.get("harbor").cloned())? {
        Some(record) => record,
        None => return Ok(false),
    };
    let id = NAMES[0].1;
    if !matches!(record.generator, Generator::Flat) || !record.auto_open || record.public {
        return Ok(false);
    }
    // A survey may precede setspawn; it needs a live, unblocked world, not a landing.
    let open = host.runtime_levels().is_open(id);
    Ok(record.entry_window(host, id, open, false).is_some())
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
            .and_then(|p| crate::player_dimension(host, p))
            .map(|id| format!("§a[世界] 你当前在 {id}。"))
            .unwrap_or_else(|| "§e[世界] 无法取得你的维度。".to_string()));
    }
    if action == "list" {
        let worlds = persistence::read(host, |data| data.runtime_worlds.clone())?;
        let mut public = Vec::new();
        for (name, id) in NAMES {
            let open = host.runtime_levels().is_open(id);
            if name == "harbor" {
                if open
                    && worlds.get(name).is_some_and(|r| r.public && r.auto_open)
                    && crate::harbor_writer::ready_for_publication(host)
                {
                    public.push(name);
                }
                continue;
            }
            let Some(record) = worlds.get(name).filter(|r| r.auto_open && r.public) else {
                continue;
            };
            if current_public_approval(host, name)
                && record
                    .landing(id, record.entry_window(host, id, open, false))
                    .is_some_and(|at| verified_landing_now(host, id, at.pos))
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
    if !matches!(action, "info" | "tp" | "visit") && !admin {
        return Err("§c[世界] 此操作需要在线管理员。".to_string());
    }
    let (name, id) = identity(name).ok_or_else(|| "§e[世界] 该名称未获登记。".to_string())?;
    if action == "visit" && name != "harbor" {
        return Err("§e[渡渡鸟] 仅支持前往渡渡鸟主城；你仍在原地。".into());
    }
    if name == "harbor" && matches!(action, "publish" | "setspawn") {
        return Err("渡渡鸟由控制台 citysite open 验收并启用。".into());
    }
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
        && matches!(
            action,
            "load" | "unload" | "setspawn" | "publish" | "tp" | "visit"
        )
    {
        return Err("§e[世界] 港城勘测或施工中；访客与状态切换暂缓。".to_string());
    }
    let record = get(host, name)?;
    let open = host.runtime_levels().is_open(id);
    let window = match action {
        "info" | "tp" | "visit" => record.entry_window(host, id, open, false),
        "setspawn" | "publish" => record.entry_window(host, id, open, false),
        _ => None,
    };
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
            let entry = if record.landing.is_none() {
                "未设置"
            } else if open
                && !is_closing(id)
                && !pending(&OPENING, id)
                && matches!(open_proof(id), Some(OpenProof::Blocked))
            {
                "入口已隔离；请确认无人后卸载、重开并复验"
            } else if window.is_none() {
                "已保存，层高未确认，请检查加载状态"
            } else if record.landing(id, window).is_none() {
                "维度或坐标越界"
            } else {
                "坐标在范围内，地面须另验"
            };
            Ok(format!(
                "§a[世界] {name} / {id}: {state}。生成器 {:?}，种子 {}，重启重开 {}，入口：{entry}，公开标记 {}。",
                record.generator, record.seed, record.auto_open, record.public
            ))
        }
        "info"
            if current_public_approval(host, name)
                && record.visible(id, window)
                && record
                    .landing(id, window)
                    .is_some_and(|at| verified_landing_now(host, id, at.pos)) =>
        {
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
                let expected = host
                    .runtime_levels()
                    .open(id, level)
                    .map_err(|error| format!("§c[世界] 未接受加载：{error:?}。"))?;
                begin(&OPENING, id, Some(expected));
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
                begin(&CLOSING, id, None);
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
            let actual = crate::player_dimension(host, p);
            let pos = p
                .entity()
                .position(host)
                .filter(|p| window.is_some_and(|bounds| bounds.accepts(*p)));
            if actual.as_deref() != Some(id) || pos.is_none() {
                return Err(
                    "§c[世界] 请站在目标世界范围内的安全地面上；世界或坐标未确认，没有改写。"
                        .to_string(),
                );
            }
            if !pos.is_some_and(|at| verified_landing_now(host, id, at)) {
                return Err("§e[世界] 入口需有已加载的 3×3 安全地面、两格净空并位于世界边界内；未改写入口。".into());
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
                return Err(
                    "§e[世界] 当前版本不能将河港设为公开；本次操作未更改既有入口。".to_string(),
                );
            }
            if !record.auto_open
                || !record
                    .landing(id, window)
                    .is_some_and(|at| verified_landing_now(host, id, at.pos))
            {
                return Err("§c[世界] 须先加载并设置、实测安全入口。".to_string());
            }
            edit(host, name, |r| r.public = true)?;
            Ok(format!("§a[世界] {name} 入口已公开。"))
        }
        "unpublish" => {
            edit(host, name, |r| r.public = false)?;
            Ok(format!(
                "§a[世界] {name} 入口已暂停。里面的玩家仍可用 /survival 返回生存大陆。"
            ))
        }
        "tp" | "visit" => {
            let p = player.ok_or_else(|| "§c[世界] 仅在线玩家可传送。".to_string())?;
            if name == "harbor" {
                if !record.public || !city_configured(host) {
                    return Err("主城还未开放。".into());
                }
                crate::protection::ready(host, false)?;
                if !open || !record.auto_open || is_closing(id) {
                    return Err("§e[渡渡鸟] 主城世界尚未加载；你仍在原地。".to_string());
                }
                if let Err(why) = crate::protection::ready(host, true) {
                    return Err(format!("§e[渡渡鸟] 主城暂未就绪：{why}；你仍在原地。"));
                }
                return if p
                    .entity()
                    .teleport_to_level(host, id, crate::protection::GATE, None)
                {
                    Ok(
                        "§a[渡渡鸟] 已请求前往渡渡鸟主城广场。输入 /survival 返回生存大陆。"
                            .to_string(),
                    )
                } else {
                    Err("§e[渡渡鸟] 主城暂不可达；你仍在原地。".to_string())
                };
            }
            if !open
                || !record.auto_open
                || is_closing(id)
                || ((!admin || action == "visit")
                    && (!record.public || !current_public_approval(host, name)))
            {
                return Err("§e[世界] 此入口尚未开放；你仍在原世界。".to_string());
            }
            let at = record
                .landing(id, window)
                .ok_or_else(|| "§e[世界] 入口未设置或无法确认坐标范围；没有传送。".to_string())?;
            if !verified_landing_now(host, id, at.pos) {
                return Err(
                    "§e[世界] 目标区域未加载、入口地形或边界不安全，不能确认落地；你仍在原地。"
                        .into(),
                );
            }
            if p.entity().teleport_to_level(host, id, at.pos, None) {
                Ok(
                    "§a[世界] 已受理传送。落地后可用 /worlds where 确认，/survival 返回生存大陆。"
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
        let window = EntryWindow::from_height((-64, 384));
        assert!(record.visible(id, window));
        assert!(!record.visible(id, None));
        record.auto_open = false;
        assert!(!record.visible(id, window));
        record.auto_open = true;
        record.public = false;
        assert!(!record.visible(id, window));
        record.public = true;
        record.landing.as_mut().unwrap().dimension = "minecraft:overworld".into();
        assert!(record.landing(id, window).is_none());
        record.landing.as_mut().unwrap().dimension = id.to_string();
        record.landing.as_mut().unwrap().pos[1] = f64::NAN;
        assert!(!record.visible(id, window));
        assert_eq!(record.seed, 71);
    }

    #[test]
    fn owned_entries_reserve_ground_and_clearance_without_rounding_or_clamping() {
        let window = EntryWindow::from_height((-64, 384)).unwrap();
        for y in [-63.0, -62.5, -0.01, 0.0, 63.5, 317.99, 318.0] {
            assert!(window.accepts([1.0, y, 1.0]));
        }
        for y in [
            -63.000_001,
            318.000_001,
            319.0,
            320.0,
            -1e8,
            1e8,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert!(!window.accepts([1.0, y, 1.0]));
        }
        for edge in [-30_000_000.0, 30_000_000.0, f64::NAN, f64::INFINITY] {
            assert!(!window.accepts([edge, 1.0, 1.0]));
            assert!(!window.accepts([1.0, 1.0, edge]));
        }
    }

    #[test]
    fn owned_windows_use_the_live_bottom_plus_height_not_a_fixed_overworld_limit() {
        for range in [
            (0, 0),
            (0, -1),
            (1, 2),
            (0, 15),
            (0, 17),
            (-63, 16),
            (-2048, 16),
            (2016, 32),
            (i32::MAX - 1, 3),
            (i32::MIN, 16),
            (0, 100_000_000),
        ] {
            assert!(EntryWindow::from_height(range).is_none());
        }
        let window = EntryWindow::from_height((-2032, 4064)).unwrap();
        assert!(window.accepts([0.0, -2031.0, 0.0]));
        assert!(window.accepts([0.0, 2030.0, 0.0]));
        assert!(!window.accepts([0.0, -2031.000_001, 0.0]));
        assert!(!window.accepts([0.0, 2030.000_001, 0.0]));
        let window = EntryWindow::from_height((400, 32)).unwrap();
        assert!(window.accepts([0.0, 430.0, 0.0]));
        assert!(!window.accepts([0.0, 63.0, 0.0]));
    }
}

// Explicit console-only commissioning. Never import, reset, publish or replace an occupied world.
pub(crate) fn site(host: &mut dyn ServerHost, prepare: bool) -> Result<String, String> {
    let (name, id) = NAMES[0];
    let existing = persistence::read(host, |s| s.runtime_worlds.get(name).cloned())?;
    let open = host.runtime_levels().is_open(id);
    if !prepare {
        return Ok(format!(
            "渡渡鸟 登记={} 开启={} 驻留={} 公开={} 入口={}",
            existing.is_some(),
            open,
            host.level(id).is_some(),
            existing.as_ref().is_some_and(|w| w.public),
            existing.as_ref().is_some_and(|w| w.landing.is_some())
        ));
    }
    if crate::harbor_writer::locked()
        || pending(&OPENING, id)
        || is_closing(id)
        || !host.players().server_players().is_empty()
    {
        return Err("有玩家在线或世界正在切换。".into());
    }
    if existing.is_none() {
        if open || host.level(id).is_some() {
            return Err("检测到未登记世界，未接管。".into());
        }
        persistence::change(host, |s| {
            if s.runtime_worlds.contains_key(name) {
                return Err("已有登记。".into());
            }
            s.runtime_worlds.insert(
                name.into(),
                WorldRecord {
                    dimension_type: TYPE.into(),
                    generator: Generator::Flat,
                    seed: 20261218,
                    auto_open: false,
                    public: false,
                    landing: None,
                },
            );
            Ok(())
        })?;
    }
    let record = get(host, name)?;
    if record.public
        || record.landing.is_some()
        || !matches!(record.generator, Generator::Flat)
        || record.seed != 20261218
    {
        return Err("非本次私有平地，未修改。".into());
    }
    if !open {
        let level = record.level().ok_or("维度类型不匹配。")?;
        let expected = host
            .runtime_levels()
            .open(id, level)
            .map_err(|e| format!("加载未受理 {e:?}"))?;
        begin(&OPENING, id, Some(expected));
    }
    edit(host, name, |w| w.auto_open = true)?;
    Ok("私有渡渡鸟已申请加载，需用 citysite status 复核。".into())
}

pub(crate) fn city_configured(host: &dyn ServerHost) -> bool {
    persistence::read(host, |s| {
        s.runtime_worlds.get("harbor").is_some_and(|r| {
            r.seed == 20261218
                && r.landing.as_ref().is_some_and(|a| {
                    a.dimension == crate::protection::CITY && a.pos == crate::protection::GATE
                })
        })
    })
    .unwrap_or(false)
}
pub(crate) fn commission(host: &mut dyn ServerHost, enable: bool) -> Result<String, String> {
    use crate::protection::{CITY, GATE, LAND, RETURN};
    if !enable {
        edit(host, "harbor", |r| r.public = false)?;
        return Ok("主城已暂停，/survival 仍可返回。".into());
    }
    if !host.runtime_levels().is_open(CITY)
        || is_closing(CITY)
        || pending(&OPENING, CITY)
        || crate::harbor_writer::locked()
    {
        return Err("主城状态不稳定。".into());
    }
    crate::protection::ready(host, true)?;
    crate::protection::ready(host, false)?;
    persistence::change(host, |s| {
        let r = s.runtime_worlds.get_mut("harbor").ok_or("未登记")?;
        if !matches!(r.generator, Generator::Flat)
            || r.seed != 20261218
            || !r.auto_open
            || r.dimension_type != TYPE
            || r.landing
                .as_ref()
                .is_some_and(|a| a.dimension != CITY || a.pos != GATE)
            || s.survival
                .as_ref()
                .is_some_and(|a| a.dimension != LAND || a.pos != RETURN)
        {
            return Err("原有配置或入口不匹配，未覆盖。".into());
        }
        r.public = true;
        r.landing = Some(SavedPos {
            dimension: CITY.into(),
            pos: GATE,
        });
        s.survival = Some(SavedPos {
            dimension: LAND.into(),
            pos: RETURN,
        });
        Ok("渡渡鸟主城入口已启用。".into())
    })
}
