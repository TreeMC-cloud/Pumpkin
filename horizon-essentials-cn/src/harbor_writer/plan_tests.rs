use super::*;

const ORIGIN: Pos = [0, -57, 0];

fn parts() -> Vec<&'static str> {
    vec![
        "0\t-3\t0\tminecraft:stone\n1\t-2\t0\tminecraft:stone\n-1\t-2\t0\tminecraft:stone\n0\t-2\t1\tminecraft:stone\n0\t-2\t-1\tminecraft:stone\n",
        "2\t-3\t-2\tminecraft:stone\n",
        "2\t-3\t-1\tminecraft:stone\n",
        "2\t-3\t0\tminecraft:stone\n",
        "2\t-3\t1\tminecraft:stone\n",
        "2\t-3\t2\tminecraft:spruce_fence\n",
        "2\t-3\t3\tminecraft:lantern[hanging=false]\n",
        "0\t-2\t0\tminecraft:water[level=0]\n",
        "0\t-1\t0\tminecraft:lily_pad\n",
        "2\t-3\t4\tminecraft:oak_wall_sign[facing=north,waterlogged=false]\n",
    ]
}

fn fixture(rows: &[&str]) -> String {
    let mut result = "harbor-structure-v1\nbounds\t-2\t-3\t-2\t3\t2\t4\n".to_owned();
    for (i, data) in rows.iter().enumerate() {
        result.push_str(&format!(
            "phase\t{:02}\t{}\t{}\t{}\n",
            i + 1,
            PHASES[i],
            data.lines().count(),
            sha256(data.as_bytes())
        ));
    }
    result.push_str("allow\tminecraft:stone\nallow\tminecraft:spruce_fence\nallow\tminecraft:lantern[hanging=false]\nallow\tminecraft:water[level=0]\nallow\tminecraft:lily_pad\nallow\tminecraft:oak_wall_sign[facing=north,waterlogged=false]\n");
    result
}

fn plan_for(rows: &[&str]) -> Result<Plan, String> {
    let meta = fixture(rows);
    let mut l = Loader::manifest(meta.as_bytes(), &sha256(meta.as_bytes()), ORIGIN)?;
    for data in rows {
        l.accept(data.as_bytes())?;
    }
    l.finish()
}

#[derive(Default)]
struct Mock {
    cells: HashMap<Pos, u16>,
    absent: HashSet<Pos>,
    disabled: HashSet<Chunk>,
    occupied: bool,
    other_dimension: bool,
    partial_engine_write: bool,
    writes: Vec<Vec<Entry>>,
}

impl World for Mock {
    type State = u16;
    fn context(&mut self) -> bool {
        !self.occupied && !self.other_dimension
    }
    fn ready(&mut self, c: Chunk) -> bool {
        !self.disabled.contains(&c)
    }
    fn read(&mut self, p: Pos) -> Option<Self::State> {
        (!self.absent.contains(&p)).then(|| {
            *self
                .cells
                .get(&p)
                .unwrap_or(&if p[1] == ORIGIN[1] - 4 { 1001 } else { 1000 })
        })
    }
    fn air(&self, s: &Self::State) -> bool {
        *s == 1000
    }
    fn flat_floor(&self, s: &Self::State) -> bool {
        *s == 1001
    }
    fn matches(&self, s: &Self::State, id: u16) -> bool {
        *s == id
    }
    fn label(&self, s: &Self::State) -> String {
        s.to_string()
    }
    fn write_air(&mut self, ops: &[Entry]) -> Result<usize, String> {
        let total = ops.len() - usize::from(self.partial_engine_write);
        for e in &ops[..total] {
            assert_eq!(self.read(e.pos), Some(1000));
            self.cells.insert(e.pos, e.state);
        }
        self.writes.push(ops[..total].to_vec());
        Ok(total)
    }
}

fn surveyed(plan: &Plan, mock: &mut Mock) -> Cursor {
    let mut c = Cursor::new(plan);
    for _ in 0..50 {
        let Some(p) = c.next_chunk(plan) else { break };
        c.survey(mock, p, 32).unwrap();
    }
    assert_eq!(c.stage, Stage::AwaitingApproval);
    assert!(mock.writes.is_empty());
    c
}

#[test]
fn sha_known_vectors_and_manifests_refuse_tampering_incomplete_and_dangerous_states() {
    assert_eq!(
        sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert!(!safe_state("minecraft:command_block"));
    assert!(!safe_state("minecraft:barrel{Items:[]}"));
    assert!(!safe_state(
        "minecraft:oak_wall_sign[facing=north,facing=south]"
    ));
    assert!(!safe_state("minecraft:spruce_fence[waterlogged=true]"));
    let rows = parts();
    let meta = fixture(&rows);
    assert!(Loader::manifest(meta.as_bytes(), &"0".repeat(64), ORIGIN).is_err());
    let mut l = Loader::manifest(meta.as_bytes(), &sha256(meta.as_bytes()), ORIGIN).unwrap();
    assert!(l.accept(b"short\n").is_err());
    l.accept(rows[0].as_bytes()).unwrap();
    assert!(l.finish().is_err());
    let mut leaking = parts();
    leaking[0] = "0\t-3\t0\tminecraft:stone\n1\t-2\t0\tminecraft:stone\n-1\t-2\t0\tminecraft:stone\n0\t-2\t1\tminecraft:stone\n";
    assert!(plan_for(&leaking).is_err());
}

#[test]
fn unreadable_not_ready_occupied_wrong_dimension_or_existing_block_never_mutates() {
    let plan = plan_for(&parts()).unwrap();
    let mut world = Mock::default();
    let mut c = Cursor::new(&plan);
    let chunk = c.next_chunk(&plan).unwrap();
    world.disabled.insert(chunk);
    c.survey(&mut world, chunk, 64).unwrap();
    assert_eq!(c.stage, Stage::Survey);
    assert_eq!(c.cell, 0);
    world.disabled.clear();
    world.occupied = true;
    assert!(c.survey(&mut world, chunk, 64).is_err());
    world.occupied = false;
    world.other_dimension = true;
    assert!(c.survey(&mut world, chunk, 64).is_err());
    world.other_dimension = false;
    let first = c.scan().unwrap().0;
    world.absent.insert(first);
    assert!(
        c.survey(&mut world, chunk, 64)
            .unwrap_err()
            .contains("unreadable")
    );
    assert!(world.writes.is_empty());
    world.absent.clear();
    let mut c = surveyed(&plan, &mut world);
    assert!(c.authorize());
    let at = plan.phases[0][0].pos;
    world.cells.insert(at, 99);
    assert!(
        c.apply(&plan, &mut world, super::chunk(at), 24)
            .unwrap_err()
            .contains("non-air")
    );
    assert_eq!(world.cells.get(&at), Some(&99));
    assert!(world.writes.is_empty());
}

#[test]
fn short_engine_write_does_not_advance_phase_or_claim_success() {
    let plan = plan_for(&parts()).unwrap();
    let mut world = Mock::default();
    let mut c = surveyed(&plan, &mut world);
    assert!(c.authorize());
    world.partial_engine_write = true;
    let chunk = c.next_chunk(&plan).unwrap();
    assert!(
        c.apply(&plan, &mut world, chunk, 24)
            .unwrap_err()
            .contains("write/readback")
    );
    assert_eq!(c.phase, 0);
    assert_eq!(c.target, 0);
}

#[test]
fn all_ten_verified_phases_complete_and_fluid_applies_only_once_after_all_tickets() {
    let plan = plan_for(&parts()).unwrap();
    let mut world = Mock::default();
    let mut c = surveyed(&plan, &mut world);
    assert!(c.authorize());
    let mut stages = Vec::new();
    for _ in 0..150 {
        let Some(ch) = c.next_chunk(&plan) else { break };
        if c.stage == Stage::WaterApply {
            let block = plan.water_chunks.last().copied().unwrap();
            world.disabled.insert(block);
            let before = world.writes.len();
            assert!(!c.apply(&plan, &mut world, ch, 24).unwrap());
            assert_eq!(world.writes.len(), before);
            world.disabled.clear();
        }
        if c.apply(&plan, &mut world, ch, 24).unwrap() {
            stages.push(c.phase);
        }
    }
    assert_eq!(stages, (1..=10).collect::<Vec<_>>());
    assert_eq!(c.stage, Stage::Done);
    assert_eq!(
        world
            .writes
            .iter()
            .filter(|ops| ops.iter().any(|e| e.state == 3))
            .count(),
        1
    );
    assert_eq!(
        world.cells.len(),
        parts()
            .iter()
            .map(|rows| rows.lines().count())
            .sum::<usize>()
    );
}

#[test]
fn water_does_not_advance_if_settled_source_changes() {
    let plan = plan_for(&parts()).unwrap();
    let mut world = Mock::default();
    let mut c = surveyed(&plan, &mut world);
    assert!(c.authorize());
    for _ in 0..80 {
        if c.stage == Stage::WaterSettle {
            break;
        }
        let ch = c.next_chunk(&plan).unwrap();
        c.apply(&plan, &mut world, ch, 24).unwrap();
    }
    assert_eq!(c.stage, Stage::WaterSettle);
    world.cells.insert(plan.phases[7][0].pos, 1000);
    let ch = c.next_chunk(&plan).unwrap();
    for _ in 0..12 {
        assert!(!c.apply(&plan, &mut world, ch, 24).unwrap());
    }
    assert!(
        c.apply(&plan, &mut world, ch, 24)
            .unwrap_err()
            .contains("settled water")
    );
    assert_eq!(c.phase, 7);
}
