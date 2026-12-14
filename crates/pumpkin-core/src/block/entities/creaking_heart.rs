use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crossbeam::atomic::AtomicCell;
use pumpkin_data::block_properties::{
    CreakingHeartLikeProperties, CreakingHeartState, GlowLichenLikeProperties,
};
use pumpkin_data::entity::EntityType;
use pumpkin_data::sound::{Sound, SoundCategory};
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockDirection};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::world::BlockFlags;
use rand::RngExt;
use rand::seq::SliceRandom;
use uuid::Uuid;

use crate::block::blocks::creaking_heart::CreakingHeartBlock;
use crate::entity::mob::creaking::CreakingEntity;
use crate::entity::{Entity, EntityBase};
use crate::world::World;

use super::BlockEntity;

const MAX_TETHER_DIST_SQ: f64 = 32.0 * 32.0;
const PLAYER_ACTIVATION_DIST_SQ: f64 = 32.0 * 32.0;
const RESIN_COOLDOWN_TICKS: u64 = 100;
const RESIN_BFS_MAX_DEPTH: u8 = 2;
const RESIN_BFS_MAX_VISITED: usize = 64;

struct AtomicFlagGuard<'a>(&'a AtomicBool);
impl Drop for AtomicFlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct CreakingHeartBlockEntity {
    pub position: BlockPos,
    pub creaking_uuid: AtomicCell<Option<Uuid>>,
    ticks_existed: AtomicU64,
    last_resin_tick: AtomicU64,
    spawning: AtomicBool,
}

impl BlockEntity for CreakingHeartBlockEntity {
    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn tick(&self, world: &Arc<World>) {
        self.tick_heart(world);
    }

    fn from_nbt(nbt: &pumpkin_nbt::compound::NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        let creaking_uuid = nbt
            .get_uuid("creaking")
            .or_else(|| {
                nbt.get_string("creaking")
                    .and_then(|uuid_str| Uuid::parse_str(uuid_str).ok())
            })
            .or_else(|| {
                nbt.get_string("creaking_uuid")
                    .and_then(|uuid_str| Uuid::parse_str(uuid_str).ok())
            });
        Self {
            position,
            creaking_uuid: AtomicCell::new(creaking_uuid),
            ticks_existed: AtomicU64::new(0),
            last_resin_tick: AtomicU64::new(0),
            spawning: AtomicBool::new(false),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        if let Some(uuid) = self.creaking_uuid.load() {
            nbt.put_uuid("creaking", uuid);
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        if let Some(uuid) = self.creaking_uuid.load() {
            nbt.put_uuid("creaking", uuid);
        }
        Some(nbt)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl CreakingHeartBlockEntity {
    pub const ID: &'static str = "minecraft:creaking_heart";

    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            creaking_uuid: AtomicCell::new(None),
            ticks_existed: AtomicU64::new(0),
            last_resin_tick: AtomicU64::new(0),
            spawning: AtomicBool::new(false),
        }
    }

    pub fn is_protector(&self, creaking_uuid: Uuid) -> bool {
        self.creaking_uuid
            .load()
            .is_none_or(|uuid| uuid == creaking_uuid)
    }

    pub fn set_creaking_uuid(&self, uuid: Option<Uuid>) {
        self.creaking_uuid.store(uuid);
    }

    fn tear_down_entity(entity: &dyn EntityBase) {
        if let Some(creaking) = entity.cast_any().downcast_ref::<CreakingEntity>() {
            creaking.set_tearing_down();
        }
    }

    pub fn remove_protector(&self, world: &Arc<World>) {
        if let Some(uuid) = self.creaking_uuid.swap(None)
            && let Some(entity) = world.get_entity_by_uuid(uuid)
        {
            Self::tear_down_entity(entity.as_ref());
        }
    }

    fn tick_heart(&self, world: &Arc<World>) {
        let tick = self.ticks_existed.fetch_add(1, Ordering::Relaxed) + 1;

        let state_id = world.get_block_state_id(&self.position);
        let block = state_id.to_block();
        if block != &Block::CREAKING_HEART {
            return;
        }

        let mut props = CreakingHeartLikeProperties::from_state_id(state_id);
        let desired = if CreakingHeartBlock::check_active_logs(
            world.as_ref(),
            &self.position,
            props.axis,
        ) {
            CreakingHeartBlock::active_state(world, &self.position)
        } else {
            CreakingHeartState::Uprooted
        };

        if props.creaking_heart_state != desired {
            props.creaking_heart_state = desired;
            world.set_block_state(
                &self.position,
                props.to_state_id(block),
                BlockFlags::NOTIFY_ALL,
            );
        }

        if desired != CreakingHeartState::Awake {
            self.remove_protector(world);
            return;
        }

        if let Some(uuid) = self.creaking_uuid.load() {
            match world.get_entity_by_uuid(uuid) {
                Some(entity) => {
                    let base = entity.get_entity();
                    let pos = base.pos.load();
                    let center = self.position.to_centered_f64();
                    let dx = pos.x - center.x;
                    let dy = pos.y - center.y;
                    let dz = pos.z - center.z;
                    if base.is_alive() && dx * dx + dy * dy + dz * dz <= MAX_TETHER_DIST_SQ {
                        return;
                    }
                    if self.creaking_uuid.compare_exchange(Some(uuid), None).is_ok() {
                        Self::tear_down_entity(entity.as_ref());
                    }
                }
                None => {
                    let _ = self.creaking_uuid.compare_exchange(Some(uuid), None);
                }
            }
        }

        if tick % 20 == 0 {
            let center = self.position.to_centered_f64();
            let has_player = world.players.load().iter().any(|p| {
                let base = p.get_entity();
                if !base.is_alive() || p.is_spectator() {
                    return false;
                }
                let pos = base.pos.load();
                let dx = pos.x - center.x;
                let dy = pos.y - center.y;
                let dz = pos.z - center.z;
                dx * dx + dy * dy + dz * dz <= PLAYER_ACTIVATION_DIST_SQ
            });
            if has_player {
                self.try_spawn_creaking(world);
            }
        }
    }

    fn try_spawn_creaking(&self, world: &Arc<World>) {
        if self
            .spawning
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let _guard = AtomicFlagGuard(&self.spawning);

        if self.creaking_uuid.load().is_some() {
            return;
        }

        let mut rng = rand::rng();
        let Some(spawn_pos) = (0..10).find_map(|_| {
            let candidate = BlockPos::new(
                self.position.0.x + rng.random_range(-16..=16),
                self.position.0.y + rng.random_range(-8..=8),
                self.position.0.z + rng.random_range(-16..=16),
            );
            Self::is_valid_creaking_spawn(world, &candidate).then_some(candidate)
        }) else {
            return;
        };

        let creaking = CreakingEntity::new(Entity::new(
            world.clone(),
            spawn_pos.to_centered_f64(),
            &EntityType::CREAKING,
        ));
        creaking.set_transient(self.position);
        let uuid = creaking.get_entity().entity_uuid;
        self.creaking_uuid.store(Some(uuid));
        world.spawn_entity(creaking);
        world.play_sound(
            Sound::EntityCreakingSpawn,
            SoundCategory::Hostile,
            &spawn_pos.to_f64(),
        );
    }

    fn is_valid_creaking_spawn(world: &World, pos: &BlockPos) -> bool {
        let floor = world.get_block_state(&pos.down());
        let body0 = world.get_block_state(pos);
        let body1 = world.get_block_state(&pos.up());
        let body2 = world.get_block_state(&pos.up().up());
        floor.is_solid_block()
            && !body0.is_solid_block()
            && !body1.is_solid_block()
            && !body2.is_solid_block()
    }

    pub fn creaking_hurt(&self, world: &Arc<World>) {
        world.play_sound(
            Sound::BlockCreakingHeartHurt,
            SoundCategory::Blocks,
            &self.position.to_f64(),
        );

        let now = self.ticks_existed.load(Ordering::Relaxed);
        let can_emit = self
            .last_resin_tick
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |last| {
                (last == 0 || now.saturating_sub(last) >= RESIN_COOLDOWN_TICKS).then_some(now)
            })
            .is_ok();

        if can_emit {
            let count = rand::rng().random_range(2..=3);
            for _ in 0..count {
                if !self.try_spread_resin(world) {
                    break;
                }
            }
        }
    }

    fn try_spread_resin(&self, world: &Arc<World>) -> bool {
        let mut queue = VecDeque::from([(self.position, 0u8)]);
        let mut visited = HashSet::with_capacity(RESIN_BFS_MAX_VISITED);
        visited.insert(self.position);

        let mut dirs = BlockDirection::all();
        let mut rng = rand::rng();

        while let Some((curr, depth)) = queue.pop_front() {
            if visited.len() > RESIN_BFS_MAX_VISITED {
                break;
            }
            dirs.shuffle(&mut rng);

            for dir in dirs {
                let neighbor = curr.offset(dir.to_offset());
                if !visited.insert(neighbor) {
                    continue;
                }
                let state_id = world.get_block_state_id(&neighbor);
                let block = state_id.to_block();

                if block.has_tag(&tag::Block::MINECRAFT_PALE_OAK_LOGS) {
                    if depth < RESIN_BFS_MAX_DEPTH {
                        queue.push_back((neighbor, depth + 1));
                    }
                    continue;
                }
                if curr == self.position {
                    continue;
                }
                let attach_face = dir.opposite();
                let mut clump_props = if block == &Block::RESIN_CLUMP {
                    GlowLichenLikeProperties::from_state_id(state_id)
                } else if state_id.to_state().is_air() {
                    GlowLichenLikeProperties::default(&Block::RESIN_CLUMP)
                } else {
                    continue;
                };
                if !set_resin_face(&mut clump_props, attach_face) {
                    continue;
                }
                world.set_block_state(
                    &neighbor,
                    clump_props.to_state_id(&Block::RESIN_CLUMP),
                    BlockFlags::NOTIFY_ALL,
                );
                return true;
            }
        }
        false
    }
}

fn set_resin_face(props: &mut GlowLichenLikeProperties, face: BlockDirection) -> bool {
    let slot = match face {
        BlockDirection::North => &mut props.north,
        BlockDirection::South => &mut props.south,
        BlockDirection::East => &mut props.east,
        BlockDirection::West => &mut props.west,
        BlockDirection::Up => &mut props.up,
        BlockDirection::Down => &mut props.down,
    };
    if *slot {
        return false;
    }
    *slot = true;
    true
}
