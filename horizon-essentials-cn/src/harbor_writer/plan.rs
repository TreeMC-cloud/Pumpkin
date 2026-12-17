//! Format and release rules for the Harbor writer. No game API or filesystem access.
use std::collections::{HashMap, HashSet};

pub(super) const WORLD: &str = "horizon_essentials_cn:harbor";
pub(super) const MAX_MANIFEST: usize = 32 * 1024;
pub(super) const MAX_PHASE_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 2 * 1024 * 1024;
const MAX_BLOCKS: usize = 24_000;
const MAX_PHASE: usize = 12_000;
const MAX_SCAN: i64 = 400_000;
const WATER_PHASE: usize = 7;
const MAX_WATER: usize = 640;
const MAX_WATER_WALLS: usize = 840;
const MAX_WATER_CHUNKS: usize = 12;
const PHASES: [&str; 10] = [
    "basin",
    "deck",
    "village",
    "square",
    "pier",
    "rails",
    "fixtures",
    "water",
    "pads",
    "wayfinding",
];
const BASE_IDS: &str = "allium andesite andesite_slab azalea_leaves azure_bluet barrel birch_planks blue_orchid brown_stained_glass brown_wool calcite cherry_leaves cherry_log chiseled_sandstone chiseled_stone_bricks clay cobblestone cut_sandstone cyan_terracotta cyan_wool dark_oak_log dark_oak_planks dark_oak_slab dark_prismarine dark_prismarine_slab dark_prismarine_stairs deepslate_tile_slab deepslate_tile_stairs deepslate_tiles end_stone_bricks flower_pot flowering_azalea_leaves glass gold_block grass_block lantern light_gray_wool lily_pad melon mossy_cobblestone mossy_stone_bricks oak_leaves oak_log oak_planks oak_wall_sign ochre_froglight orange_stained_glass orange_tulip orange_wool poppy prismarine red_terracotta red_wool sandstone smooth_sandstone spruce_fence spruce_log spruce_planks spruce_slab spruce_stairs spruce_trapdoor stone stone_brick_slab stone_bricks stripped_spruce_log water waxed_cut_copper white_tulip white_wool yellow_terracotta";

pub(super) type Pos = [i32; 3];
pub(super) type Chunk = [i32; 2];

pub(super) fn chunk(pos: Pos) -> Chunk {
    [pos[0].div_euclid(16), pos[2].div_euclid(16)]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bounds {
    pub lo: Pos,
    pub hi: Pos,
}

impl Bounds {
    fn contains(self, pos: Pos) -> bool {
        (0..3).all(|i| (self.lo[i]..=self.hi[i]).contains(&pos[i]))
    }

    fn checked(lo: Pos, hi: Pos, at: Pos) -> Result<Self, String> {
        if (0..3).any(|i| lo[i] > hi[i])
            || [lo[0], hi[0], lo[2], hi[2]]
                .iter()
                .any(|&v| !(-48..=48).contains(&v))
            || lo[1] < -16
            || hi[1] > 48
            || [at[0], at[2]].iter().any(|&v| !(-2048..=2048).contains(&v))
            || !(-63..=319).contains(&at[1])
        {
            return Err("blueprint bounds or surveyed origin out of range".into());
        }
        let size = (0..3)
            .map(|i| i64::from(hi[i] - lo[i] + if i == 1 { 2 } else { 1 }))
            .product::<i64>();
        if size > MAX_SCAN || at[1] + lo[1] <= -64 || at[1] + hi[1] > 319 {
            return Err("survey volume/height exceeds the writer budget".into());
        }
        Ok(Self { lo, hi })
    }

    fn at(self, origin: Pos) -> Self {
        Self {
            lo: translate(origin, self.lo),
            hi: translate(origin, self.hi),
        }
    }
}

fn translate(at: Pos, delta: Pos) -> Pos {
    [at[0] + delta[0], at[1] + delta[1], at[2] + delta[2]]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub pos: Pos,
    pub state: u16,
}

#[derive(Clone)]
struct Spec {
    sha: String,
    count: usize,
}

pub(super) struct Loader {
    pub digest: String,
    pub origin: Pos,
    pub states: Vec<String>,
    bounds: Bounds,
    specs: Vec<Spec>,
    phases: Vec<Vec<Entry>>,
    locations: HashMap<Pos, (usize, u16)>,
    bytes: usize,
}

pub(super) struct Plan {
    pub digest: String,
    pub origin: Pos,
    pub bounds: Bounds,
    pub states: Vec<String>,
    pub phases: Vec<Vec<Entry>>,
    pub water_guards: Vec<Entry>,
    pub water_chunks: Vec<Chunk>,
}

impl Plan {
    pub fn water_sources(&self) -> usize {
        self.phases[WATER_PHASE].len()
    }
}

fn digest_text(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn base_id(state: &str) -> &str {
    state.split('[').next().unwrap_or("")
}

fn safe_state(s: &str) -> bool {
    if !(11..=140).contains(&s.len()) || !s.is_ascii() {
        return false;
    }
    let base = base_id(s);
    if !base
        .strip_prefix("minecraft:")
        .is_some_and(|id| BASE_IDS.split_whitespace().any(|known| known == id))
    {
        return false;
    }
    let mut props = HashSet::new();
    if let Some(suffix) = s.strip_prefix(base).filter(|s| !s.is_empty()) {
        let Some(inner) = suffix.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
            return false;
        };
        for part in inner.split(',') {
            let Some((k, v)) = part.split_once('=') else {
                return false;
            };
            let word = |text: &str| {
                (1..=32).contains(&text.len())
                    && text
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            };
            if !word(k)
                || !word(v)
                || !props.insert(k)
                || props.len() > 8
                || (k == "waterlogged" && v != "false")
            {
                return false;
            }
        }
    }
    true
}

fn coord(s: &str) -> Result<i32, String> {
    let v: i32 = s
        .parse()
        .map_err(|_| "invalid integer coordinate".to_string())?;
    if v.to_string() != s {
        return Err("coordinates must be canonical signed decimal".into());
    }
    Ok(v)
}

impl Loader {
    pub fn manifest(raw: &[u8], hash: &str, origin: Pos) -> Result<Self, String> {
        if raw.len() > MAX_MANIFEST || !digest_text(hash) || sha256(raw) != hash {
            return Err("manifest length or approved SHA-256 mismatch".into());
        }
        let text = std::str::from_utf8(raw).map_err(|_| "manifest must be UTF-8")?;
        if text.contains('\r') || !text.ends_with('\n') {
            return Err("manifest must use LF and a final newline".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("harbor-structure-v1") {
            return Err("wrong manifest version".into());
        }
        let b: Vec<_> = lines.next().unwrap_or("").split('\t').collect();
        if b.len() != 7 || b[0] != "bounds" {
            return Err("expected one bounds line".into());
        }
        let bounds = Bounds::checked(
            [coord(b[1])?, coord(b[2])?, coord(b[3])?],
            [coord(b[4])?, coord(b[5])?, coord(b[6])?],
            origin,
        )?;
        let mut specs = Vec::new();
        for (i, name) in PHASES.iter().enumerate() {
            let e: Vec<_> = lines.next().unwrap_or("").split('\t').collect();
            if e.len() != 5
                || e[0] != "phase"
                || e[1] != format!("{:02}", i + 1)
                || e[2] != *name
                || !digest_text(e[4])
            {
                return Err(format!("missing or invalid phase {:02}", i + 1));
            }
            let count = usize::try_from(coord(e[3])?).map_err(|_| "negative count")?;
            if count == 0 || count > MAX_PHASE {
                return Err(format!("phase {} block limit", i + 1));
            }
            specs.push(Spec {
                sha: e[4].to_string(),
                count,
            });
        }
        if specs.iter().map(|p| p.count).sum::<usize>() > MAX_BLOCKS {
            return Err("total block limit".into());
        }
        let mut states = Vec::new();
        let mut seen = HashSet::new();
        for line in lines {
            let Some(s) = line.strip_prefix("allow\t") else {
                return Err("manifest has trailing non-palette data".into());
            };
            if states.len() >= 192 || !safe_state(s) || !seen.insert(s) {
                return Err(format!("invalid/non-vetted or repeated state: {s}"));
            }
            states.push(s.to_string());
        }
        if states.is_empty() {
            return Err("empty allowlist".into());
        }
        Ok(Self {
            digest: hash.to_owned(),
            origin,
            states,
            bounds,
            specs,
            phases: Vec::new(),
            locations: HashMap::new(),
            bytes: 0,
        })
    }

    pub fn has_water_phase(&self) -> bool {
        self.specs[WATER_PHASE].count != 0
    }

    pub fn next_name(&self) -> Option<String> {
        let i = self.phases.len();
        PHASES.get(i).map(|name| format!("{:02}_{name}.tsv", i + 1))
    }

    pub fn accept(&mut self, raw: &[u8]) -> Result<(), String> {
        let i = self.phases.len();
        let spec = self.specs.get(i).ok_or("all phases already supplied")?;
        if raw.len() > MAX_PHASE_BYTES
            || self.bytes.saturating_add(raw.len()) > MAX_TOTAL_BYTES
            || sha256(raw) != spec.sha
        {
            return Err(format!("phase {} byte or SHA-256 mismatch", i + 1));
        }
        self.bytes += raw.len();
        let text = std::str::from_utf8(raw).map_err(|_| "phase is not UTF-8")?;
        if text.contains('\r') || !text.ends_with('\n') {
            return Err("phase must use LF and a final newline".into());
        }
        let palette: HashMap<&str, u16> = self
            .states
            .iter()
            .enumerate()
            .map(|(i, s)| (s.as_str(), i as u16))
            .collect();
        let mut out = Vec::with_capacity(spec.count);
        for (line, row) in text.lines().enumerate() {
            if line >= spec.count || row.len() > 185 {
                return Err(format!("phase {} count/row limit", i + 1));
            }
            let mut parts = row.split('\t');
            let x = coord(parts.next().ok_or("missing x")?)?;
            let y = coord(parts.next().ok_or("missing y")?)?;
            let z = coord(parts.next().ok_or("missing z")?)?;
            let state = parts.next().ok_or("missing state")?;
            let index = *palette
                .get(state)
                .ok_or("state not in the exact vetted manifest allowlist")?;
            if parts.next().is_some()
                || !self.bounds.contains([x, y, z])
                || !matches_phase(i, state)
            {
                return Err(format!("invalid phase {} row {}", i + 1, line + 1));
            }
            let pos = translate(self.origin, [x, y, z]);
            if self.locations.insert(pos, (i, index)).is_some() {
                return Err(format!("duplicate target {:?}", pos));
            }
            out.push(Entry { pos, state: index });
        }
        if out.len() != spec.count {
            return Err(format!("incomplete phase {}/10", i + 1));
        }
        // Stable within a chunk to preserve the vetted phase order.
        out.sort_by_key(|p| chunk(p.pos));
        self.phases.push(out);
        Ok(())
    }

    pub fn finish(self) -> Result<Plan, String> {
        if self.phases.len() != PHASES.len() {
            return Err("missing phase; no world edit permitted".into());
        }
        if self.phases[7].len() > MAX_WATER {
            return Err("water phase exceeds the atomic write cap".into());
        }
        let mut walls = HashMap::new();
        for e in &self.phases[7] {
            // A dry basin needs a prior full-block floor and each exterior cardinal wall.
            for d in [[0, -1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
                let pos = translate(e.pos, d);
                match self.locations.get(&pos).copied() {
                    Some((7, _)) if d[1] == 0 => {}
                    Some((phase, state))
                        if phase < 7 && water_wall(&self.states[state as usize]) =>
                    {
                        walls.insert(pos, state);
                    }
                    _ => return Err(format!("water containment not proven at {:?}", pos)),
                }
            }
        }
        let mut water_guards: Vec<_> = walls
            .into_iter()
            .map(|(pos, state)| Entry { pos, state })
            .collect();
        water_guards.sort_by_key(|e| (chunk(e.pos), e.pos));
        let mut water_chunks: Vec<_> = self.phases[7]
            .iter()
            .chain(&water_guards)
            .map(|e| chunk(e.pos))
            .collect();
        water_chunks.sort_unstable();
        water_chunks.dedup();
        if water_chunks.len() > MAX_WATER_CHUNKS || water_guards.len() > MAX_WATER_WALLS {
            return Err("atomic water footprint exceeds the ticket/read budget".into());
        }
        let bounds = self.bounds.at(self.origin);
        Ok(Plan {
            digest: self.digest,
            origin: self.origin,
            bounds,
            states: self.states,
            phases: self.phases,
            water_guards,
            water_chunks,
        })
    }
}

fn matches_phase(i: usize, s: &str) -> bool {
    let base = base_id(s);
    match i {
        5 => base == "minecraft:spruce_fence",
        7 => s == "minecraft:water[level=0]",
        8 => s == "minecraft:lily_pad",
        9 => base == "minecraft:oak_wall_sign",
        _ => !matches!(
            base,
            "minecraft:water" | "minecraft:lily_pad" | "minecraft:oak_wall_sign"
        ),
    }
}

fn water_wall(s: &str) -> bool {
    // Ignore decorative half-height/translucent/falling specimens; these are the
    // reviewed full blocks that cannot leak through block geometry in this plan.
    matches!(
        base_id(s),
        "minecraft:andesite"
            | "minecraft:calcite"
            | "minecraft:chiseled_sandstone"
            | "minecraft:chiseled_stone_bricks"
            | "minecraft:clay"
            | "minecraft:cobblestone"
            | "minecraft:cut_sandstone"
            | "minecraft:dark_prismarine"
            | "minecraft:deepslate_tiles"
            | "minecraft:end_stone_bricks"
            | "minecraft:glass"
            | "minecraft:grass_block"
            | "minecraft:mossy_cobblestone"
            | "minecraft:mossy_stone_bricks"
            | "minecraft:prismarine"
            | "minecraft:sandstone"
            | "minecraft:smooth_sandstone"
            | "minecraft:stone"
            | "minecraft:stone_bricks"
            | "minecraft:birch_planks"
            | "minecraft:dark_oak_planks"
            | "minecraft:oak_planks"
            | "minecraft:spruce_planks"
            | "minecraft:dark_oak_log"
            | "minecraft:oak_log"
            | "minecraft:spruce_log"
            | "minecraft:stripped_spruce_log"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Survey,
    AwaitingApproval,
    WaterCheck,
    WaterApply,
    WaterSettle,
    Place,
    Done,
}

pub(super) struct Cursor {
    pub stage: Stage,
    pub phase: usize,
    pub target: usize,
    tile: usize,
    cell: usize,
    tiles: Vec<Bounds>,
    water_delay: u8,
}

impl Cursor {
    pub fn new(plan: &Plan) -> Self {
        let b = plan.bounds;
        let a = chunk(b.lo);
        let z = chunk(b.hi);
        let mut tiles = Vec::new();
        for cz in a[1]..=z[1] {
            for cx in a[0]..=z[0] {
                tiles.push(Bounds {
                    lo: [b.lo[0].max(cx * 16), b.lo[1] - 1, b.lo[2].max(cz * 16)],
                    hi: [
                        b.hi[0].min(cx * 16 + 15),
                        b.hi[1],
                        b.hi[2].min(cz * 16 + 15),
                    ],
                });
            }
        }
        Self {
            stage: Stage::Survey,
            phase: 0,
            target: 0,
            tile: 0,
            cell: 0,
            tiles,
            water_delay: 0,
        }
    }

    pub fn authorize(&mut self) -> bool {
        if self.stage != Stage::AwaitingApproval {
            return false;
        }
        self.stage = Stage::Place;
        true
    }

    fn scan(&self) -> Option<(Pos, bool)> {
        let b = self.tiles.get(self.tile)?;
        let dx = (b.hi[0] - b.lo[0] + 1) as usize;
        let dy = (b.hi[1] - b.lo[1] + 1) as usize;
        let p = self.cell;
        let x = b.lo[0] + ((p / dy) % dx) as i32;
        let y = b.lo[1] + (p % dy) as i32;
        let z = b.lo[2] + (p / (dx * dy)) as i32;
        (z <= b.hi[2]).then_some(([x, y, z], y == b.lo[1]))
    }

    fn next_after_scan(&mut self) {
        self.cell += 1;
        if self.scan().is_none() {
            self.tile += 1;
            self.cell = 0;
        }
        if self.scan().is_none() {
            self.stage = Stage::AwaitingApproval;
        }
    }

    pub fn next_chunk(&self, plan: &Plan) -> Option<Chunk> {
        match self.stage {
            Stage::Survey => self.scan().map(|(p, _)| chunk(p)),
            Stage::Place => plan.phases[self.phase]
                .get(self.target)
                .map(|e| chunk(e.pos)),
            Stage::WaterCheck => plan.water_guards.get(self.target).map(|e| chunk(e.pos)),
            Stage::WaterApply | Stage::WaterSettle => plan.water_chunks.first().copied(),
            _ => None,
        }
    }

    pub fn current_batch<'a>(&self, plan: &'a Plan, cap: usize) -> &'a [Entry] {
        let all = match self.stage {
            Stage::Place => &plan.phases[self.phase],
            Stage::WaterCheck => &plan.water_guards,
            _ => return &[],
        };
        let rest = &all[self.target..];
        let Some(first) = rest.first() else {
            return &[];
        };
        let n = rest
            .iter()
            .take(cap)
            .take_while(|e| chunk(e.pos) == chunk(first.pos))
            .count();
        &rest[..n]
    }

    pub fn survey<W: World>(&mut self, w: &mut W, c: Chunk, cap: usize) -> Result<(), String> {
        if self.stage != Stage::Survey || !ready(w, c)? {
            return Ok(());
        }
        for _ in 0..cap {
            if let Some((p, floor)) = self.scan() {
                if chunk(p) != c {
                    break;
                }
                let state = w
                    .read(p)
                    .ok_or_else(|| format!("survey cell {:?} is unreadable", p))?;
                if !(if floor {
                    w.flat_floor(&state)
                } else {
                    w.air(&state)
                }) {
                    return Err(format!(
                        "survey found unexpected {} at {:?}",
                        w.label(&state),
                        p
                    ));
                }
                self.next_after_scan();
            } else {
                break;
            }
        }
        Ok(())
    }

    pub fn apply<W: World>(
        &mut self,
        plan: &Plan,
        w: &mut W,
        c: Chunk,
        cap: usize,
    ) -> Result<bool, String> {
        if matches!(self.stage, Stage::WaterApply | Stage::WaterSettle) {
            if !w.context() {
                return Err("outside the authorized Harbor tick or players are present".into());
            }
            if !plan.water_chunks.iter().all(|&tile| w.ready(tile)) {
                return Ok(false);
            }
            if self.stage == Stage::WaterSettle && self.water_delay > 0 {
                self.water_delay -= 1;
                return Ok(false);
            }
            for e in &plan.water_guards {
                let state = w
                    .read(e.pos)
                    .ok_or_else(|| format!("unreadable basin wall {:?}", e.pos))?;
                if !w.matches(&state, e.state) {
                    return Err(format!("dry containment changed at {:?}", e.pos));
                }
            }
            if self.stage == Stage::WaterApply {
                Self::write_verified(&plan.phases[7], w)?;
                self.stage = Stage::WaterSettle;
                self.water_delay = 12;
                return Ok(false);
            }
            for e in &plan.phases[7] {
                let state = w
                    .read(e.pos)
                    .ok_or_else(|| format!("unreadable settled source {:?}", e.pos))?;
                if !w.matches(&state, e.state) {
                    return Err(format!("settled water source changed at {:?}", e.pos));
                }
            }
            self.phase = 8;
            self.stage = Stage::Place;
            self.target = 0;
            return Ok(true);
        }
        if !matches!(self.stage, Stage::Place | Stage::WaterCheck) || !ready(w, c)? {
            return Ok(false);
        }
        let ops = self.current_batch(plan, cap);
        if ops.is_empty() || chunk(ops[0].pos) != c {
            return Err("empty/incomplete phase or wrong live chunk".into());
        }
        if self.stage == Stage::WaterCheck {
            for op in ops {
                let value = w
                    .read(op.pos)
                    .ok_or_else(|| format!("unreadable basin wall {:?}", op.pos))?;
                if !w.matches(&value, op.state) {
                    return Err(format!("dry containment changed at {:?}", op.pos));
                }
            }
            self.target += ops.len();
            if self.target == plan.water_guards.len() {
                self.stage = Stage::WaterApply;
                self.target = 0;
            }
            return Ok(false);
        }
        Self::write_verified(ops, w)?;
        self.target += ops.len();
        if self.target != plan.phases[self.phase].len() {
            return Ok(false);
        }
        self.phase += 1;
        self.target = 0;
        match self.phase {
            7 => self.stage = Stage::WaterCheck,
            10 => self.stage = Stage::Done,
            _ => (),
        }
        Ok(true)
    }
    fn write_verified<W: World>(ops: &[Entry], w: &mut W) -> Result<(), String> {
        for op in ops {
            let value = w
                .read(op.pos)
                .ok_or_else(|| format!("unreadable target {:?}", op.pos))?;
            if !w.air(&value) {
                return Err(format!(
                    "non-air {} at {:?}; no overwrite",
                    w.label(&value),
                    op.pos
                ));
            }
        }
        let count = w.write_air(ops)?;
        for op in ops {
            let value = w.read(op.pos).ok_or_else(|| {
                format!(
                    "post-write state unreadable at {:?}; engine changed {count}/{}",
                    op.pos,
                    ops.len()
                )
            })?;
            if !w.matches(&value, op.state) {
                return Err(format!(
                    "write/readback differs at {:?}: {}; engine changed {count}/{}",
                    op.pos,
                    w.label(&value),
                    ops.len()
                ));
            }
        }
        if count != ops.len() {
            return Err(format!("short write: {count}/{}", ops.len()));
        }
        Ok(())
    }
}

// Adapter must hold a real Ready ticket and bind all operations to one live generation.
pub(super) trait World {
    type State;
    fn context(&mut self) -> bool;
    fn ready(&mut self, c: Chunk) -> bool;
    fn read(&mut self, p: Pos) -> Option<Self::State>;
    fn air(&self, s: &Self::State) -> bool;
    fn flat_floor(&self, s: &Self::State) -> bool;
    fn matches(&self, s: &Self::State, id: u16) -> bool;
    fn label(&self, s: &Self::State) -> String;
    fn write_air(&mut self, ops: &[Entry]) -> Result<usize, String>;
}

fn ready<W: World>(w: &mut W, c: Chunk) -> Result<bool, String> {
    if !w.context() {
        return Err("outside the authorized Harbor tick or players are present".into());
    }
    Ok(w.ready(c))
}

// FIPS 180-4 SHA-256. Input size is bounded by the manifest/phase readers above.
pub(super) fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h = [
        0x6a09e667_u32,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ];
    let chunks = data.chunks_exact(64);
    let tail = chunks.remainder();
    let mut pad = [0u8; 128];
    pad[..tail.len()].copy_from_slice(tail);
    pad[tail.len()] = 0x80;
    let used = if tail.len() < 56 { 64 } else { 128 };
    pad[used - 8..used].copy_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for b in chunks.chain(pad[..used].chunks_exact(64)) {
        let mut w = [0u32; 64];
        for (item, v) in w.iter_mut().zip(b.chunks_exact(4)) {
            *item = u32::from_be_bytes(v.try_into().expect("exact chunk"));
        }
        for i in 16..64 {
            let a = w[i - 15];
            let z = w[i - 2];
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = z.rotate_right(17) ^ z.rotate_right(19) ^ (z >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut j] = h;
        for i in 0..64 {
            let t1 = j
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                .wrapping_add((a & b) ^ (a & c) ^ (b & c));
            j = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (acc, v) in h.iter_mut().zip([a, b, c, d, e, f, g, j]) {
            *acc = acc.wrapping_add(v);
        }
    }
    h.into_iter().map(|n| format!("{n:08x}")).collect()
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
