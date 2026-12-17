//! Compatibility mode: resident-chunk survey only; RuntimeLevels owns the dimension.
mod plan;

use mod_api::{
    BlockEdit, BlockRun, BlockState, ChunkRequestTicket, ChunkTicketState, ConfigFileError,
    ConfigPath, HostBlockStates, LevelRef, PlayerRef, ServerHost, StatePredicate,
    TicketController,
};
use plan::{Bounds, Chunk, Cursor, Entry, Loader, Plan, Pos, Stage, WORLD, World};
use serde::{Deserialize, Serialize};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

const MANIFEST: &str = "harbor-build/manifest.tsv";
const CHECKPOINT: &str = "harbor-build-checkpoint-v1.json";
const NO_BUILD_TICKETS: &str =
    "当前服务端不支持施工票，已禁用施工、旱版勘测与历史复核；仅支持湿版只读勘测。";
const SURVEY_BUDGET: usize = 96;
const EDIT_BUDGET: usize = 24;
const WET_BLOCKED: &str =
    "第 8 期水域暂未启用：本蓝图只允许只读勘测。未授权施工，未申请区块票、未写方块或存档。";
const STALL: u32 = 20 * 120;
const APPROVAL_TICKS: u32 = 20 * 600;
const MAX_JOB_TICKS: u32 = 20 * 3_600;

static TICKETS: OnceLock<TicketController> = OnceLock::new();
static LOCKED: AtomicBool = AtomicBool::new(false);
static ACTIVE: Mutex<Option<Job>> = Mutex::new(None);
// Diagnostic only: never serialized, does not carry phase/approval or block a visitor.
static WET_REPORT: Mutex<Option<WetReport>> = Mutex::new(None);

struct WetReport {
    digest: String,
    detail: String,
}

fn save_wet_report(job: Job, error: Option<&str>) {
    let detail = match error {
        None => job.note.detail,
        Some(error) => {
            let error: String = error.chars().take(180).collect();
            let status = format!("只读勘测停止：{error}；未申请区块票或写入");
            job.plan
                .as_ref()
                .map_or_else(|| status.clone(), |plan| wet_detail(plan, &status))
        }
    };
    let mut report = WET_REPORT.lock().unwrap_or_else(|e| e.into_inner());
    *report = Some(WetReport {
        digest: job.note.digest,
        detail,
    });
    LOCKED.store(false, Ordering::SeqCst);
}

fn wet_detail(plan: &Plan, status: &str) -> String {
    format!(
        "{status}；勘测边界 {:?} 至 {:?}，水源 {} 格",
        plan.bounds.lo,
        plan.bounds.hi,
        plan.water_sources(),
    )
}

#[derive(Clone, Deserialize, Serialize)]
struct Note {
    version: u8,
    world: String,
    digest: String,
    origin: Pos,
    stage: String,
    phase_on_disk: usize,
    touched: bool,
    complete: bool,
    reviewed: bool,
    detail: String,
    #[serde(default)]
    history: Vec<String>,
}

struct Job {
    loader: Option<Loader>,
    plan: Option<Plan>,
    cursor: Option<Cursor>,
    palette: Vec<BlockState>,
    level: LevelRef,
    leases: Vec<(Chunk, ChunkRequestTicket)>,
    wait_save: bool,
    resurvey_armed: bool,
    read_only_survey: bool,
    started: u32,
    quiet: u32,
    note: Note,
}

// Intentionally not registered on 7ec3f5b: its WASM handle encoding can trap in Load.
// Keep ticket availability fail-closed independently of command registration.
fn ticketed_writes_available() -> bool {
    TICKETS.get().is_some()
}

pub(crate) fn locked() -> bool {
    LOCKED.load(Ordering::SeqCst)
}

pub(crate) fn ready_for_publication(_: &dyn ServerHost) -> bool {
    // V1 records prove neither the identity of a fresh review nor which
    // entrance it reviewed. Preserve the record as history; never turn a
    // restored record or a memory-only survey into a new public approval.
    false
}

fn saved_note(host: &dyn ServerHost) -> Result<Option<Note>, String> {
    let path = ConfigPath::new(CHECKPOINT).map_err(|e| e.to_string())?;
    match host.data_files().stat(&path).map_err(|e| e.to_string())? {
        None => return Ok(None),
        Some(info)
            if info.len <= 8 * 1024 && matches!(info.kind, mod_api::ConfigEntryKind::File) => {}
        _ => return Err("build checkpoint has the wrong size or type; no writer access".into()),
    }
    match host.data_files().read(&path) {
        Ok(bytes) if bytes.len() <= 8 * 1024 => {
            let n: Note = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if n.version != 1 || n.world != WORLD {
                return Err("unrecognized build checkpoint".into());
            }
            Ok(Some(n))
        }
        Ok(_) => Err("build checkpoint changed size; no writer access".into()),
        Err(ConfigFileError::NotFound) => Err("build checkpoint disappeared during read".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn record(host: &dyn ServerHost, n: &mut Note) -> Result<(), String> {
    let row: String = format!("phase {} {}: {}", n.phase_on_disk, n.stage, n.detail)
        .chars()
        .take(140)
        .collect();
    if n.history.last() != Some(&row) {
        n.history.push(row);
    }
    if n.history.len() > 32 {
        n.history.drain(..n.history.len() - 32);
    }
    let path = ConfigPath::new(CHECKPOINT).map_err(|e| e.to_string())?;
    host.data_files()
        .write(&path, &serde_json::to_vec(n).map_err(|e| e.to_string())?)
        .map_err(|e| format!("checkpoint not written: {e}"))
}

fn read_file(host: &dyn ServerHost, name: &str, cap: usize) -> Result<Vec<u8>, String> {
    let path = ConfigPath::new(name).map_err(|e| e.to_string())?;
    let files = host.data_files();
    let size = files
        .stat(&path)
        .map_err(|e| e.to_string())?
        .filter(|entry| matches!(entry.kind, mod_api::ConfigEntryKind::File))
        .ok_or_else(|| format!("missing packaged input {name}"))?
        .len;
    if size == 0 || size > cap as u64 {
        return Err(format!("input size outside limit: {name}"));
    }
    let data = files.read(&path).map_err(|e| e.to_string())?;
    if data.len() != size as usize || data.len() > cap {
        return Err(format!("input changed during read: {name}"));
    }
    Ok(data)
}

fn empty_harbor(host: &dyn ServerHost) -> bool {
    // Refuse if the host can't identify a live player. Never infer vacancy from a missing level read.
    host.players()
        .server_players()
        .into_iter()
        .all(|p| crate::player_dimension(host, p).is_some_and(|id| id != WORLD))
}

pub(crate) fn command(
    host: &mut dyn ServerHost,
    player: Option<PlayerRef>,
    action: &str,
    hash: Option<&str>,
    origin: Option<Pos>,
) -> String {
    if !player
        .and_then(|p| p.permission_level(host))
        .is_some_and(|l| l >= 2)
    {
        return "§c[码头施工] 仅在线管理员可用。".into();
    }
    match run_command(host, action, hash, origin) {
        Ok(message) => format!("§a[码头施工] {message}"),
        Err(error) => format!("§c[码头施工] {error}"),
    }
}

fn run_command(
    host: &mut dyn ServerHost,
    action: &str,
    hash: Option<&str>,
    origin: Option<Pos>,
) -> Result<String, String> {
    if matches!(action, "apply" | "review") && !ticketed_writes_available() {
        return Err(NO_BUILD_TICKETS.into());
    }
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    match action {
        "status" => {
            let current = match active.as_ref() {
                Some(job) if job.read_only_survey => format!(
                    "当前只读勘测（内存，未写入）：{}；SHA-256 {}。",
                    job.note.detail, job.note.digest,
                ),
                Some(job) => format!(
                    "当前任务（内存）：{}；{}；SHA-256 {}。",
                    job.note.stage, job.note.detail, job.note.digest,
                ),
                None => {
                    let report = WET_REPORT.lock().unwrap_or_else(|e| e.into_inner());
                    report.as_ref().map_or_else(
                        || "无当前任务或只读勘测回执。".to_string(),
                        |report| {
                            format!(
                                "最近只读勘测回执（内存，不构成验收或发布）：{}；SHA-256 {}。",
                                report.detail, report.digest,
                            )
                        },
                    )
                }
            };
            // The two lines are distinct observations. Release the in-memory
            // lock before reading the current file; never hide a read error or
            // silently substitute a memory-only report for stored history.
            drop(active);
            let history = match saved_note(host) {
                Ok(Some(note)) => format!(
                    "历史施工记录（当前文件）：{}；已保存阶段 {}/10；历史完成标记：{}；历史复核标记：{}；{}；SHA-256 {}。",
                    note.stage,
                    note.phase_on_disk,
                    if note.complete { "是" } else { "否" },
                    if note.reviewed { "是" } else { "否" },
                    note.detail,
                    note.digest,
                ),
                Ok(None) => "历史施工记录（当前文件）：无已登记施工。".to_string(),
                Err(error) => format!("历史施工记录（当前文件）：读取失败，状态未知；{error}。"),
            };
            Ok(format!(
                "{current}\n{history}\n当前入口发布：禁用；历史施工记录不是当前入口的审批。"
            ))
        }
        "survey" => {
            if active.is_some() {
                return Err("已有施工/勘测任务。".into());
            }
            if saved_note(host)?.is_some_and(|n| n.touched) {
                return Err(
                    "已有产生写入的记录；禁止自动重做/覆盖，请先独立核对目标维度快照。".into(),
                );
            }
            let origin = origin.ok_or("需提供专用于蓝图的勘测基点，不使用公开出生点。")?;
            let hash = hash.ok_or("需提供已审查 manifest 的完整 SHA-256。")?;
            if !crate::runtime_worlds::private_flat_harbor(host)? || !empty_harbor(host) {
                return Err("河港须已打开且私有，无居民后才能勘测。".into());
            }
            let level = host
                .level(WORLD)
                .ok_or("河港当前没有驻留句柄。管理员需在非施工时预载并离开。")?;
            let raw = read_file(host, MANIFEST, plan::MAX_MANIFEST)?;
            let loader = Loader::manifest(&raw, hash, origin)?;
            // The digest-checked v1 profile always has a nonempty water phase. Classify
            // from the vetted manifest even before we read all ten phase files.
            let read_only_survey = loader.has_water_phase();
            if !read_only_survey && !ticketed_writes_available() {
                return Err(NO_BUILD_TICKETS.into());
            }
            let mut note = Note {
                version: 1,
                world: WORLD.into(),
                digest: hash.into(),
                origin,
                stage: "manifest".into(),
                phase_on_disk: 0,
                touched: false,
                complete: false,
                reviewed: false,
                detail: "批准摘要已收，待读只读的 10 期数据".into(),
                history: Vec::new(),
            };
            if !read_only_survey {
                record(host, &mut note)?;
            }
            *active = Some(Job {
                loader: Some(loader),
                plan: None,
                cursor: None,
                palette: Vec::new(),
                level,
                leases: Vec::new(),
                wait_save: false,
                resurvey_armed: false,
                read_only_survey,
                started: 0,
                quiet: 0,
                note,
            });
            LOCKED.store(true, Ordering::SeqCst);
            Ok(if read_only_survey {
                "已受理湿版只读勘测：仅查已驻留区块，不申请区块票、不生成区块、不写存档；结果见 status。".into()
            } else {
                "已受理只读勘测。勘测完成前不能施工。".into()
            })
        }
        "apply" => {
            let Some(job) = active.as_mut() else {
                let report = WET_REPORT.lock().unwrap_or_else(|e| e.into_inner());
                if report
                    .as_ref()
                    .is_some_and(|report| hash == Some(report.digest.as_str()))
                {
                    return Err(WET_BLOCKED.into());
                }
                return Err("没有在本次进程中完成的勘测。".into());
            };
            if hash != Some(job.note.digest.as_str()) {
                return Err("摘要与勘测批准不一致。".into());
            }
            // Deliberately before even querying private_flat_harbor: a blocked
            // apply must not cache any new world proof, arm, request, edit or save.
            if job.read_only_survey
                || job
                    .plan
                    .as_ref()
                    .is_some_and(|plan| plan.water_sources() != 0)
            {
                return Err(WET_BLOCKED.into());
            }
            if !empty_harbor(host)
                || host.level(WORLD) != Some(job.level)
                || !crate::runtime_worlds::private_flat_harbor(host)?
            {
                return Err("当前河港状态已变化；未施工。".into());
            }
            let cursor = job.cursor.as_mut().ok_or("尚未完成勘测。")?;
            if cursor.stage != Stage::AwaitingApproval {
                return Err("尚未完成勘测，或已经受理施工。".into());
            }
            let plan = job.plan.as_ref().ok_or("已核计划不存在。")?;
            if !floor_ok(job.level, host, plan.bounds) {
                return Err("目标 Flat 高度已变化；不施工。".into());
            }
            // Re-survey the entire target and support plane after the second operator action.
            // The persistent marker forbids blindly retrying if the process stops before confirmation.
            job.note.stage = "armed_resurvey".into();
            job.note.touched = true;
            job.note.detail = "施工已授权；从头复核整个原地块和只读草层再写入".into();
            record(host, &mut job.note)?;
            *cursor = Cursor::new(plan);
            job.resurvey_armed = true;
            job.quiet = 0;
            Ok("已受理；仅在目标世界的真实 tick 内按阶段写入。".into())
        }
        "stop" => {
            if !ticketed_writes_available()
                && active.as_ref().is_some_and(|job| !job.read_only_survey)
            {
                return Err(NO_BUILD_TICKETS.into());
            }
            let job = active.take().ok_or("没有活跃施工。")?;
            let read_only = job.read_only_survey;
            abort(host, job, "管理员叫停");
            Ok(if read_only {
                "只读勘测已停止；未写方块或存档。".into()
            } else {
                "已停止，绝不自动覆盖或回滚；请核对保存记录。".into()
            })
        }
        "review" => {
            if active.is_some() {
                return Err("尚有活跃的勘测/施工。".into());
            }
            let mut n = saved_note(host)?.ok_or("没有已完成的施工记录。")?;
            if !n.complete || n.phase_on_disk != 10 || hash != Some(n.digest.as_str()) {
                return Err("完成回读/保存记录或摘要不匹配。".into());
            }
            // A real OP attests separate physical playtest, inspected signage, and dimension-only backup.
            n.reviewed = true;
            n.detail = "管理员已外部复核；此命令没有写牌文、坐标或建筑".into();
            record(host, &mut n)?;
            Ok("已记录管理员对历史施工的验收；它不能授权当前入口发布。".into())
        }
        _ => Err("支持 status/survey/stop。".into()),
    }
}

fn release(host: &mut dyn ServerHost, leases: &mut Vec<(Chunk, ChunkRequestTicket)>) {
    for (_, ticket) in leases.drain(..) {
        let _ = ticket.release(host);
    }
}

fn abort(host: &mut dyn ServerHost, mut job: Job, error: &str) {
    release(host, &mut job.leases);
    if job.read_only_survey {
        save_wet_report(job, Some(error));
        return;
    }
    if job.note.touched {
        let _ = job.level.request_save(host);
    }
    job.note.stage = "stopped".into();
    job.note.complete = false;
    job.note.reviewed = false;
    job.note.detail = error.chars().take(260).collect();
    let _ = record(host, &mut job.note); // earlier armed checkpoint still blocks publishing if this disk write fails.
    LOCKED.store(false, Ordering::SeqCst);
}

fn floor_ok(level: LevelRef, host: &dyn ServerHost, b: Bounds) -> bool {
    level.height(host).is_some_and(|(bottom, height)| {
        b.lo[1] == bottom + 4 && b.hi[1] < bottom.saturating_add(height)
    })
}

pub(crate) fn server_tick(host: &mut dyn ServerHost) {
    if !locked() {
        return;
    }
    let Ok(mut slot) = ACTIVE.try_lock() else {
        return;
    };
    let Some(job) = slot.as_mut() else { return };
    let r = maintain(host, job);
    if let Err(error) = r
        && let Some(job) = slot.take()
    {
        abort(host, job, &error);
    }
}

fn maintain(host: &mut dyn ServerHost, job: &mut Job) -> Result<(), String> {
    job.started += 1;
    job.quiet += 1;
    if job.started > MAX_JOB_TICKS
        || (job.quiet > STALL
            && job
                .cursor
                .as_ref()
                .is_none_or(|c| c.stage != Stage::AwaitingApproval))
        || job.quiet > APPROVAL_TICKS
    {
        return Err("任务超时；已释放区块，持久记录禁止盲目续做".into());
    }
    if host.level(WORLD) != Some(job.level) || !empty_harbor(host) {
        return Err("目标句柄变化、区块层已关闭或出现居民；立即停止".into());
    }
    if !crate::runtime_worlds::private_flat_harbor(host)? {
        return Err("河港不再处于已开启、私有的 Flat 安全状态".into());
    }
    if !host.server_has_time() {
        return Ok(());
    }
    if let Some(loader) = job.loader.as_mut() {
        if let Some(file) = loader.next_name() {
            let phase = read_file(host, &format!("harbor-build/{file}"), plan::MAX_PHASE_BYTES)?;
            loader.accept(&phase)?;
            job.quiet = 0;
            return Ok(());
        }
        let plan = job.loader.take().expect("checked loader").finish()?;
        if !floor_ok(job.level, host, plan.bounds) {
            return Err("蓝图最低层必须恰好在该 Flat 草层之上；未施工".into());
        }
        job.palette = plan
            .states
            .iter()
            .map(|name| {
                host.block_state_id(name)
                    .ok_or_else(|| format!("当前 Java 注册表不支持完整状态 {name}"))
            })
            .collect::<Result<_, _>>()?;
        job.note.stage = "survey".into();
        if job.read_only_survey {
            job.note.detail = wet_detail(&plan, "蓝图和注册表已核；只查询已驻留区块，禁施工");
        } else {
            job.note.detail = "所有 phase 和状态注册表已验，正在逐格勘测".into();
            record(host, &mut job.note)?;
        }
        job.cursor = Some(Cursor::new(&plan));
        job.plan = Some(plan);
        job.quiet = 0;
    }
    if job.wait_save {
        return Ok(());
    }
    let Some((plan, cursor)) = job.plan.as_ref().zip(job.cursor.as_ref()) else {
        return Ok(());
    };
    // Wet survey is a memory-only observation of existing resident chunks.
    // No request_chunk, even generate=false, on this path.
    if job.read_only_survey {
        return Ok(());
    }
    let goal = cursor.next_chunk(plan);
    if goal.is_none() {
        release(host, &mut job.leases);
        return Ok(());
    }
    let one = [goal.expect("checked target chunk")];
    let targets: &[Chunk] = if matches!(cursor.stage, Stage::WaterApply | Stage::WaterSettle) {
        &plan.water_chunks
    } else {
        &one
    };
    let mut i = 0;
    while i < job.leases.len() {
        if targets.contains(&job.leases[i].0) {
            i += 1;
        } else {
            let (_, lease) = job.leases.swap_remove(i);
            let _ = lease.release(host);
        }
    }
    let controller = TICKETS
        .get()
        .copied()
        .ok_or("SDK ticket controller 未注册")?;
    // One new ticket per server tick. Dry phases hold only one; wet phase caps at twelve in the plan.
    if let Some(&pos) = targets
        .iter()
        .find(|pos| !job.leases.iter().any(|(held, _)| held == *pos))
    {
        let lease = job
            .level
            .request_chunk(host, pos, controller, true)
            .ok_or_else(|| format!("目标区块 {:?} 的 SDK 请求被拒绝", pos))?;
        job.leases.push((pos, lease));
    }
    for (_, lease) in &job.leases {
        if matches!(lease.state(host), None | Some(ChunkTicketState::Absent)) {
            return Err("请求区块不可读取；不能当作空气".into());
        }
    }
    Ok(())
}

struct Native<'a> {
    host: &'a mut dyn ServerHost,
    level: LevelRef,
    leases: &'a [(Chunk, ChunkRequestTicket)],
    read_only_chunk: Option<Chunk>,
    palette: &'a [BlockState],
    air: BlockState,
    floor: BlockState,
}
impl World for Native<'_> {
    type State = BlockState;
    fn context(&mut self) -> bool {
        self.host.dimension() == WORLD
            && self.level.in_place(self.host)
            && self.host.level(WORLD) == Some(self.level)
            && empty_harbor(self.host)
    }
    fn ready(&mut self, c: Chunk) -> bool {
        if let Some(only) = self.read_only_chunk {
            return only == c && self.host.chunk(self.level, c).is_some();
        }
        self.leases
            .iter()
            .any(|(p, t)| *p == c && t.state(self.host) == Some(ChunkTicketState::Ready))
    }
    fn read(&mut self, p: Pos) -> Option<BlockState> {
        let chunk = plan::chunk(p);
        // A read-only survey first checks exact residency in this same callback;
        // block_state still returns None if the target is unavailable.
        if self.read_only_chunk.map_or_else(
            || !self.leases.iter().any(|(c, _)| *c == chunk),
            |only| only != chunk,
        ) {
            return None;
        }
        self.level.block_state(self.host, p)
    }
    fn air(&self, s: &BlockState) -> bool {
        *s == self.air
    }
    fn flat_floor(&self, s: &BlockState) -> bool {
        *s == self.floor
    }
    fn matches(&self, s: &BlockState, id: u16) -> bool {
        self.palette.get(id as usize) == Some(s)
    }
    fn label(&self, s: &BlockState) -> String {
        self.host
            .block_state_string(*s)
            .unwrap_or_else(|| "unknown state".into())
    }
    fn write_air(&mut self, ops: &[Entry]) -> Result<usize, String> {
        if self.read_only_chunk.is_some() {
            return Err("只读勘测拒绝编辑。".into());
        }
        if !self.context() {
            return Err("level changed or occupied before native edit".into());
        }
        let guard = StatePredicate::block(&self.host.block_states(), self.air.block(), &[])
            .map_err(|e| format!("air filter unavailable: {e:?}"))?;
        let edit = BlockEdit {
            palette: self.palette.to_vec(),
            filters: vec![guard],
            runs: ops
                .iter()
                .map(|e| BlockRun {
                    x: e.pos[0],
                    y: e.pos[1],
                    z: e.pos[2],
                    height: 1,
                    surface: None,
                    block: u32::from(e.state),
                    only: Some(0),
                })
                .collect(),
        };
        usize::try_from(self.host.edit_blocks(WORLD, &edit)?)
            .map_err(|_| "invalid SDK result count".into())
    }
}

pub(crate) fn level_tick(host: &mut dyn ServerHost, level: LevelRef) {
    if !locked() || host.dimension() != WORLD || !host.server_has_time() {
        return;
    }
    let Ok(mut slot) = ACTIVE.try_lock() else {
        return;
    };
    let Some(job) = slot.as_mut() else { return };
    let r = target_step(host, job, level);
    let wet_done = job.read_only_survey
        && job
            .cursor
            .as_ref()
            .is_some_and(|cursor| cursor.stage == Stage::AwaitingApproval);
    match r {
        Err(error) => {
            if let Some(job) = slot.take() {
                abort(host, job, &error);
            }
        }
        Ok(()) if wet_done => {
            if let Some(job) = slot.take() {
                save_wet_report(job, None);
            }
        }
        Ok(()) => (),
    }
}

fn target_step(host: &mut dyn ServerHost, job: &mut Job, level: LevelRef) -> Result<(), String> {
    if job.wait_save {
        return Ok(());
    }
    if level != job.level
        || host.level(WORLD) != Some(level)
        || !level.in_place(host)
        || !empty_harbor(host)
    {
        return Err("施工 tick 不再为原 Harbor 句柄，或有玩家进入".into());
    }
    let Some((plan, cursor)) = job.plan.as_ref().zip(job.cursor.as_mut()) else {
        return Ok(());
    };
    let Some(c) = cursor.next_chunk(plan) else {
        return Ok(());
    };
    let air = host
        .block_state_id("minecraft:air")
        .ok_or("无法解析普通空气")?;
    let floor = host
        .block_state_id("minecraft:grass_block[snowy=false]")
        .ok_or("无法解析 Flat 草层")?;
    let stage = cursor.stage;
    if job.read_only_survey && stage != Stage::Survey {
        return Err("湿版只读任务状态不符；拒绝执行。".into());
    }
    let mut native = Native {
        host,
        level,
        leases: &job.leases,
        read_only_chunk: job.read_only_survey.then_some(c),
        palette: &job.palette,
        air,
        floor,
    };
    if !native.ready(c) {
        if job.read_only_survey {
            job.note.detail = wet_detail(plan, &format!("等待已驻留区块 {c:?}；不加载或生成"));
        }
        return Ok(());
    }
    if matches!(stage, Stage::WaterApply | Stage::WaterSettle)
        && !plan.water_chunks.iter().all(|&c| native.ready(c))
    {
        return Ok(());
    }
    let phase_complete = if stage == Stage::Survey {
        cursor.survey(&mut native, c, SURVEY_BUDGET)?;
        false
    } else {
        cursor.apply(plan, &mut native, c, EDIT_BUDGET)?
    };
    job.quiet = 0;
    if job.read_only_survey {
        job.note.detail = if cursor.stage == Stage::AwaitingApproval {
            job.note.stage = "survey_read_only_done".into();
            wet_detail(plan, "只读勘测完成；未施工、未保存，apply 禁用")
        } else {
            wet_detail(plan, "逐格核对已驻留区块；禁施工")
        };
        return Ok(());
    }
    if stage == Stage::Survey && cursor.stage == Stage::AwaitingApproval {
        if job.resurvey_armed {
            if !cursor.authorize() {
                return Err("二次勘测状态改变，拒绝施工".into());
            }
            job.resurvey_armed = false;
            job.note.stage = "place".into();
            job.note.detail = "开工复扫全部通过；允许第一期严格空气写入".into();
        } else {
            job.note.stage = "awaiting_approval".into();
            job.note.detail = "完整体积、只读草层和所有空气目标已查；另发 apply + 同 SHA".into();
        }
        record(host, &mut job.note)?;
    }
    if phase_complete {
        job.note.stage = "waiting_save".into();
        job.note.detail = format!("第 {} 期精确读回，待实际 LevelSave", cursor.phase);
        record(host, &mut job.note)?;
        job.wait_save = true;
        if !level.request_save(host) {
            return Err("已读回但游戏拒绝保存请求".into());
        }
    }
    Ok(())
}

pub(crate) fn level_saved(host: &mut dyn ServerHost, dimension: &str) {
    if dimension != WORLD || !locked() {
        return;
    }
    let Ok(mut slot) = ACTIVE.try_lock() else {
        return;
    };
    let Some(job) = slot.as_mut().filter(|j| j.wait_save && !j.read_only_survey) else {
        return;
    };
    let Some(cur) = job.cursor.as_ref() else {
        return;
    };
    job.note.phase_on_disk = cur.phase;
    job.note.complete = cur.stage == Stage::Done;
    job.note.stage = if job.note.complete {
        "blocks_complete"
    } else {
        "saved_phase"
    }
    .into();
    job.note.detail = if job.note.complete {
        "十期方块已回读并收到 LevelSave；牌文字未写，真实验收仍待完成".into()
    } else {
        format!("第 {} 期收到目标维度 LevelSave", cur.phase)
    };
    job.wait_save = false;
    job.quiet = 0;
    match record(host, &mut job.note) {
        Ok(()) if job.note.complete => {
            if let Some(mut done) = slot.take() {
                release(host, &mut done.leases);
            };
            LOCKED.store(false, Ordering::SeqCst);
        }
        Err(e) => {
            if let Some(job) = slot.take() {
                abort(host, job, &e);
            }
        }
        Ok(()) => (),
    }
}
