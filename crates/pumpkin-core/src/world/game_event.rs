use pumpkin_data::game_event::GameEvent;
use pumpkin_data::{Block, BlockDirection, tag, tag::Taggable};
use pumpkin_util::math::{
    boundingbox::BoundingBox,
    position::{BlockPos, chunk_section_from_pos},
    vector2::Vector2,
    vector3::Vector3,
};
use pumpkin_world::generation::section_coords::section_to_block;

use super::{World, entity_islands};
use crate::block::blocks::redstone::sculk_sensor::SculkSensorBlock;
use crate::block::entities::calibrated_sculk_sensor::CalibratedSculkSensorBlockEntity;
use crate::block::entities::sculk_sensor::SculkSensorBlockEntity;
use crate::entity::EntityBase;

pub struct GameEventContext<'a> {
    pub source_entity: Option<&'a dyn EntityBase>,
}

pub trait GameEventListener {
    fn listener_position(&self) -> Vector3<f64>;

    fn listener_radius(&self) -> i32;

    fn handle_game_event(
        &self,
        world: &World,
        event: GameEvent,
        context: &GameEventContext<'_>,
        source_position: Vector3<f64>,
    ) -> bool;
}

fn notified_sections(center: BlockPos, radius: i32) -> (Vector3<i32>, Vector3<i32>) {
    (
        chunk_section_from_pos(&center.offset(Vector3::new(-radius, -radius, -radius))),
        chunk_section_from_pos(&center.offset(Vector3::new(radius, radius, radius))),
    )
}

/// The chunk sections whose listeners an event at `position` can notify.
#[must_use]
pub fn notified_area(position: Vector3<f64>, radius: i32) -> BoundingBox {
    let (section_min, section_max) = notified_sections(BlockPos::floored_v(position), radius);
    let block_min = |section: i32| f64::from(section_to_block(section));
    BoundingBox::new(
        Vector3::new(
            block_min(section_min.x),
            block_min(section_min.y),
            block_min(section_min.z),
        ),
        Vector3::new(
            block_min(section_max.x + 1),
            block_min(section_max.y + 1),
            block_min(section_max.z + 1),
        ),
    )
}

impl World {
    pub(super) fn post_game_event(
        &self,
        event: GameEvent,
        position: Vector3<f64>,
        context: &GameEventContext<'_>,
    ) {
        let radius = event.notification_radius();
        let center = BlockPos::floored_v(position);
        let (section_min, section_max) = notified_sections(center, radius);
        let area = notified_area(position, radius);
        for x in section_min.x..=section_max.x {
            for z in section_min.z..=section_max.z {
                let chunk = pumpkin_util::math::vector2::Vector2::new(x, z);
                if !self.level.is_chunk_loaded(&chunk) {
                    continue;
                }
                self.migrate_pending_block_entities(chunk);
                let listeners: Vec<_> =
                    self.block_entities
                        .get(&chunk)
                        .map_or_else(Vec::new, |entities| {
                            entities
                                .values()
                                .filter(|entity| entity.game_event_listener().is_some())
                                .cloned()
                                .collect()
                        });
                for entity in listeners {
                    let Some(listener) = entity.game_event_listener() else {
                        continue;
                    };
                    let block = BlockPos::floored_v(listener.listener_position());
                    let section = chunk_section_from_pos(&block);
                    if section.y >= section_min.y
                        && section.y <= section_max.y
                        && block.squared_distance(&center) <= listener.listener_radius().pow(2)
                    {
                        listener.handle_game_event(self, event, context, position);
                    }
                }
            }
        }
        for entity in self.entity_index.listeners(self.entities.load_full(), area) {
            let Some(mob) = entity.get_mob() else {
                continue;
            };
            if !self
                .level
                .is_chunk_loaded(&entity.get_entity().chunk_pos.load())
            {
                continue;
            }
            mob.for_each_game_event_listener(&mut |listener| {
                let listener_block = BlockPos::floored_v(listener.listener_position());
                let section = chunk_section_from_pos(&listener_block);
                let listener_radius = listener.listener_radius();
                if section.x < section_min.x
                    || section.y < section_min.y
                    || section.z < section_min.z
                    || section.x > section_max.x
                    || section.y > section_max.y
                    || section.z > section_max.z
                    || listener_block.squared_distance(&center) > listener_radius * listener_radius
                {
                    return;
                }
                entity_islands::check_reached(entity.get_entity().entity_id);
                listener.handle_game_event(self, event, context, position);
            });
        }

        self.notify_sculk_sensors(event, position, context);
    }

    fn notify_sculk_sensors(
        &self,
        event: GameEvent,
        position: Vector3<f64>,
        context: &GameEventContext<'_>,
    ) {
        if event == GameEvent::SculkSensorTendrilsClicking {
            return;
        }
        let frequency = event.vibration_frequency();
        if frequency == 0 {
            return;
        }
        if let Some(source) = context.source_entity {
            let ignored_while_sneaking = tag::GameEvent::MINECRAFT_IGNORE_VIBRATIONS_SNEAKING
                .0
                .contains(&event.name());
            if source.is_spectator()
                || source.dampens_vibrations()
                || (source.is_stepping_carefully() && ignored_while_sneaking)
            {
                return;
            }
        }
        let Some(arc_world) = self.weak_self().and_then(|w| w.upgrade()) else {
            return;
        };

        let center = BlockPos::floored_v(position);
        let min_cx = (center.0.x - 16).div_euclid(16);
        let max_cx = (center.0.x + 16).div_euclid(16);
        let min_cz = (center.0.z - 16).div_euclid(16);
        let max_cz = (center.0.z + 16).div_euclid(16);

        let mut candidates: Vec<(BlockPos, bool)> = Vec::new();
        for cx in min_cx..=max_cx {
            for cz in min_cz..=max_cz {
                if let Some(chunk_bes) = self.block_entities.get(&Vector2::new(cx, cz)) {
                    for (&pos, be) in chunk_bes.iter() {
                        let id = be.resource_location();
                        if id == SculkSensorBlockEntity::ID {
                            candidates.push((pos, false));
                        } else if id == CalibratedSculkSensorBlockEntity::ID {
                            candidates.push((pos, true));
                        }
                    }
                }
            }
        }

        for (sensor_pos, is_calibrated) in candidates {
            let max_radius = if is_calibrated { 16.0 } else { 8.0 };
            let target = sensor_pos.to_centered_f64();
            let dx = target.x - position.x;
            let dy = target.y - position.y;
            let dz = target.z - position.z;
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq > max_radius * max_radius {
                continue;
            }
            if is_vibration_occluded(self, position, target) {
                continue;
            }
            let block = if is_calibrated {
                &Block::CALIBRATED_SCULK_SENSOR
            } else {
                &Block::SCULK_SENSOR
            };
            let power =
                SculkSensorBlock::get_redstone_strength_for_distance(dist_sq.sqrt(), max_radius);
            SculkSensorBlock::trigger_vibration(&arc_world, &sensor_pos, block, frequency, power);
        }
    }
}

pub(crate) fn is_vibration_occluded(
    world: &World,
    origin: Vector3<f64>,
    destination: Vector3<f64>,
) -> bool {
    let from = BlockPos::floored_v(origin).to_centered_f64();
    let to = BlockPos::floored_v(destination).to_centered_f64();
    BlockDirection::all().iter().all(|direction| {
        let nudged_source = from + direction.to_offset().to_f64() * f64::from(1.0e-5f32);
        pumpkin_world::clip::traverse_blocks(nudged_source, to, |pos| {
            world
                .get_block(pos)
                .has_tag(&tag::Block::MINECRAFT_OCCLUDES_VIBRATION_SIGNALS)
                .then_some(())
        })
        .is_some()
    })
}
