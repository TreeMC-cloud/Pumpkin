use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pumpkin_data::block_properties::{GlowLichenLikeProperties, SculkCatalystLikeProperties};
use pumpkin_data::sound::{Sound, SoundCategory};
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockDirection};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_nbt::tag::NbtTag;
use pumpkin_util::math::{position::BlockPos, vector2::Vector2};
use pumpkin_world::tick::TickPriority;
use pumpkin_world::world::BlockFlags;
use rand::RngExt;
use rand::seq::SliceRandom;

use crate::world::World;

use super::BlockEntity;

const CATALYST_LISTEN_RADIUS_SQ: f64 = 8.0 * 8.0;
const MAX_CURSORS: usize = 32;
const MAX_CHARGE: i32 = 1000;
const MAX_SPREAD_DIST_SQ: i32 = 32 * 32;
const BLOOM_DURATION_TICKS: u8 = 8;

#[derive(Clone, Debug)]
pub struct SculkCursor {
    pub pos: BlockPos,
    pub charge: i32,
    pub decay_delay: i32,
    pub update_delay: i32,
}

impl SculkCursor {
    fn new(pos: BlockPos, charge: i32) -> Self {
        Self {
            pos,
            charge: charge.min(MAX_CHARGE),
            decay_delay: 1,
            update_delay: 0,
        }
    }
}

#[derive(Default)]
struct SculkSpreader {
    cursors: Vec<SculkCursor>,
}

impl SculkSpreader {
    fn merge_cursor(&mut self, incoming: SculkCursor) {
        if incoming.charge <= 0 {
            return;
        }
        if let Some(existing) = self.cursors.iter_mut().find(|c| c.pos == incoming.pos) {
            existing.charge = (existing.charge + incoming.charge).min(MAX_CHARGE);
            existing.decay_delay = existing.decay_delay.max(incoming.decay_delay);
            return;
        }
        if self.cursors.len() < MAX_CURSORS {
            self.cursors.push(incoming);
        }
    }
}

pub struct SculkCatalystBlockEntity {
    pub position: BlockPos,
    spreader: Mutex<SculkSpreader>,
}

impl BlockEntity for SculkCatalystBlockEntity {
    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn tick(&self, world: &Arc<World>) {
        self.tick_spreader(world);
    }

    fn from_nbt(nbt: &NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        let mut spreader = SculkSpreader::default();
        if let Some(list) = nbt.get_list("cursors") {
            for tag in list {
                if let NbtTag::Compound(c) = tag
                    && let Some(pos_arr) = c.get_int_array("pos")
                    && pos_arr.len() == 3
                {
                    spreader.merge_cursor(SculkCursor {
                        pos: BlockPos::new(pos_arr[0], pos_arr[1], pos_arr[2]),
                        charge: c.get_int("charge").unwrap_or(0),
                        decay_delay: c.get_int("decay_delay").unwrap_or(1),
                        update_delay: c.get_int("update_delay").unwrap_or(0),
                    });
                }
            }
        }
        Self {
            position,
            spreader: Mutex::new(spreader),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        let Ok(guard) = self.spreader.lock() else {
            return;
        };
        if guard.cursors.is_empty() {
            return;
        }
        let list: Vec<NbtTag> = guard
            .cursors
            .iter()
            .map(|cursor| {
                let mut c = NbtCompound::new();
                c.put(
                    "pos",
                    NbtTag::IntArray(vec![cursor.pos.0.x, cursor.pos.0.y, cursor.pos.0.z]),
                );
                c.put_int("charge", cursor.charge);
                c.put_int("decay_delay", cursor.decay_delay);
                c.put_int("update_delay", cursor.update_delay);
                NbtTag::Compound(c)
            })
            .collect();
        nbt.put_list("cursors", list);
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        None
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl SculkCatalystBlockEntity {
    pub const ID: &'static str = "minecraft:sculk_catalyst";

    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            spreader: Mutex::new(SculkSpreader {
                cursors: Vec::new(),
            }),
        }
    }

    pub fn on_mob_death(&self, world: &Arc<World>, death_pos: BlockPos, xp_reward: i32) {
        if xp_reward <= 0 {
            return;
        }

        if let Ok(mut guard) = self.spreader.lock() {
            guard.merge_cursor(SculkCursor::new(death_pos, xp_reward));
        }

        let state_id = world.get_block_state_id(&self.position);
        if state_id.to_block() == &Block::SCULK_CATALYST {
            let mut props = SculkCatalystLikeProperties::from_state_id(state_id);
            if !props.bloom {
                props.bloom = true;
                world.set_block_state(
                    &self.position,
                    props.to_state_id(&Block::SCULK_CATALYST),
                    BlockFlags::NOTIFY_ALL,
                );
            }
            world.schedule_block_tick(
                &Block::SCULK_CATALYST,
                self.position,
                BLOOM_DURATION_TICKS,
                TickPriority::Normal,
            );
            world.play_sound(
                Sound::BlockSculkCatalystBloom,
                SoundCategory::Blocks,
                &self.position.to_f64(),
            );
        }
    }

    fn tick_spreader(&self, world: &Arc<World>) {
        let active = {
            let Ok(mut guard) = self.spreader.lock() else {
                return;
            };
            if guard.cursors.is_empty() {
                return;
            }
            std::mem::take(&mut guard.cursors)
        };

        let mut next_cursors: HashMap<BlockPos, SculkCursor> = HashMap::with_capacity(active.len());
        let mut rng = rand::rng();

        for mut cursor in active {
            if cursor.update_delay > 0 {
                cursor.update_delay -= 1;
                Self::insert_merged(&mut next_cursors, cursor);
                continue;
            }
            if !self.within_spread_radius(&cursor.pos) || cursor.charge <= 0 {
                continue;
            }

            if let Some(target) = self.find_spread_target(world, &cursor.pos, &mut rng) {
                let target_state = world.get_block_state_id(&target);
                let target_block = target_state.to_block();

                if target_block.has_tag(&tag::Block::MINECRAFT_SCULK_REPLACEABLE) {
                    world.set_block_state(
                        &target,
                        Block::SCULK.default_state.id,
                        BlockFlags::NOTIFY_ALL,
                    );
                    cursor.charge -= 1;
                    self.try_spawn_growth(world, &target, &mut cursor, &mut rng);
                    Self::place_adjacent_veins(world, &target);
                } else {
                    cursor.decay_delay = (cursor.decay_delay - 1).max(0);
                    if cursor.decay_delay == 0 {
                        cursor.charge -= 1;
                    }
                }

                cursor.pos = target;
                cursor.update_delay = 1;
                if cursor.charge > 0 {
                    Self::insert_merged(&mut next_cursors, cursor);
                }
            }
        }

        if let Ok(mut guard) = self.spreader.lock() {
            for cursor in next_cursors.into_values() {
                guard.merge_cursor(cursor);
            }
        }
    }

    const fn within_spread_radius(&self, pos: &BlockPos) -> bool {
        let dx = pos.0.x - self.position.0.x;
        let dy = pos.0.y - self.position.0.y;
        let dz = pos.0.z - self.position.0.z;
        dx * dx + dy * dy + dz * dz <= MAX_SPREAD_DIST_SQ
    }

    fn find_spread_target(
        &self,
        world: &Arc<World>,
        origin: &BlockPos,
        rng: &mut impl rand::Rng,
    ) -> Option<BlockPos> {
        let mut offsets: [(i32, i32, i32); 26] = [
            (-1, -1, -1),
            (0, -1, -1),
            (1, -1, -1),
            (-1, 0, -1),
            (0, 0, -1),
            (1, 0, -1),
            (-1, 1, -1),
            (0, 1, -1),
            (1, 1, -1),
            (-1, -1, 0),
            (0, -1, 0),
            (1, -1, 0),
            (-1, 0, 0),
            (1, 0, 0),
            (-1, 1, 0),
            (0, 1, 0),
            (1, 1, 0),
            (-1, -1, 1),
            (0, -1, 1),
            (1, -1, 1),
            (-1, 0, 1),
            (0, 0, 1),
            (1, 0, 1),
            (-1, 1, 1),
            (0, 1, 1),
            (1, 1, 1),
        ];
        offsets.shuffle(rng);

        let mut fallback = None;
        for (dx, dy, dz) in offsets {
            let candidate = BlockPos::new(origin.0.x + dx, origin.0.y + dy, origin.0.z + dz);
            if !self.within_spread_radius(&candidate) {
                continue;
            }
            let block = world.get_block_state_id(&candidate).to_block();
            if block.has_tag(&tag::Block::MINECRAFT_SCULK_REPLACEABLE) {
                return Some(candidate);
            }
            if fallback.is_none() && (block == &Block::SCULK || block == &Block::SCULK_VEIN) {
                fallback = Some(candidate);
            }
        }
        fallback
    }

    fn try_spawn_growth(
        &self,
        world: &Arc<World>,
        sculk_pos: &BlockPos,
        cursor: &mut SculkCursor,
        rng: &mut impl rand::Rng,
    ) {
        let dx = sculk_pos.0.x - self.position.0.x;
        let dz = sculk_pos.0.z - self.position.0.z;
        if cursor.charge < 10 || (dx * dx + dz * dz) < 16 {
            return;
        }
        let above = sculk_pos.up();
        if !world.get_block_state(&above).is_air() {
            return;
        }
        let roll: u8 = rng.random_range(0..100);
        let (growth_block, cost) = if roll == 0 {
            (&Block::SCULK_SHRIEKER, 10)
        } else if roll <= 9 {
            (&Block::SCULK_SENSOR, 5)
        } else {
            return;
        };
        world.set_block_state(
            &above,
            growth_block.default_state.id,
            BlockFlags::NOTIFY_ALL,
        );
        cursor.charge -= cost;
    }

    fn place_adjacent_veins(world: &Arc<World>, sculk_pos: &BlockPos) {
        for dir in BlockDirection::all() {
            let neighbor = sculk_pos.offset(dir.to_offset());
            let state_id = world.get_block_state_id(&neighbor);
            let block = state_id.to_block();
            let mut props = if block == &Block::SCULK_VEIN {
                GlowLichenLikeProperties::from_state_id(state_id)
            } else if state_id.to_state().is_air() {
                GlowLichenLikeProperties::default(&Block::SCULK_VEIN)
            } else {
                continue;
            };
            let slot = match dir.opposite() {
                BlockDirection::North => &mut props.north,
                BlockDirection::South => &mut props.south,
                BlockDirection::East => &mut props.east,
                BlockDirection::West => &mut props.west,
                BlockDirection::Up => &mut props.up,
                BlockDirection::Down => &mut props.down,
            };
            if !*slot {
                *slot = true;
                world.set_block_state(
                    &neighbor,
                    props.to_state_id(&Block::SCULK_VEIN),
                    BlockFlags::NOTIFY_ALL,
                );
            }
        }
    }

    fn insert_merged(map: &mut HashMap<BlockPos, SculkCursor>, cursor: SculkCursor) {
        map.entry(cursor.pos)
            .and_modify(|e| {
                e.charge = (e.charge + cursor.charge).min(MAX_CHARGE);
                e.decay_delay = e.decay_delay.max(cursor.decay_delay);
            })
            .or_insert(cursor);
    }
}

/// Returns `true` if a nearby Sculk Catalyst absorbed the mob's XP (suppressing XP orb drop).
pub fn notify_nearby_sculk_catalyst(
    world: &Arc<World>,
    death_pos: BlockPos,
    xp_reward: i32,
) -> bool {
    if xp_reward <= 0 {
        return false;
    }

    let min_cx = (death_pos.0.x - 8).div_euclid(16);
    let max_cx = (death_pos.0.x + 8).div_euclid(16);
    let min_cz = (death_pos.0.z - 8).div_euclid(16);
    let max_cz = (death_pos.0.z + 8).div_euclid(16);

    let mut candidates: Vec<(f64, Arc<dyn BlockEntity>)> = Vec::new();
    for cx in min_cx..=max_cx {
        for cz in min_cz..=max_cz {
            if let Some(chunk_bes) = world.block_entities.get(&Vector2::new(cx, cz)) {
                for (&pos, be) in chunk_bes.iter() {
                    if be.resource_location() != SculkCatalystBlockEntity::ID {
                        continue;
                    }
                    let dx = f64::from(pos.0.x - death_pos.0.x);
                    let dy = f64::from(pos.0.y - death_pos.0.y);
                    let dz = f64::from(pos.0.z - death_pos.0.z);
                    let dist_sq = dx * dx + dy * dy + dz * dz;
                    if dist_sq <= CATALYST_LISTEN_RADIUS_SQ {
                        candidates.push((dist_sq, be.clone()));
                    }
                }
            }
        }
    }

    if let Some((_, best_be)) = candidates.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))
        && let Some(catalyst) = best_be.as_any().downcast_ref::<SculkCatalystBlockEntity>()
    {
        catalyst.on_mob_death(world, death_pos, xp_reward);
        return true;
    }
    false
}
