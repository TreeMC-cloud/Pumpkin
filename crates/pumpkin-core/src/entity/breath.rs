use crate::entity::EntityBase;
use crate::entity::player::Player;
use pumpkin_data::Block;
use pumpkin_data::attributes::Attributes;
use pumpkin_data::damage::DamageType;
use pumpkin_data::effect::StatusEffect;
use pumpkin_protocol::codec::var_int::VarInt;
use pumpkin_util::math::position::BlockPos;
use std::sync::atomic::{AtomicI32, Ordering};

pub const MAX_AIR: i32 = 300;
pub const AIR_RECOVERY_RATE: i32 = 4;
pub const AIR_DEPLETION_RATE: i32 = 1;
pub const DROWNING_INTERVAL: i32 = 20;
pub const DROWNING_DAMAGE: f32 = 2.0;

pub struct BreathManager {
    pub air_supply: AtomicI32,
}

impl Default for BreathManager {
    fn default() -> Self {
        Self {
            air_supply: AtomicI32::new(MAX_AIR),
        }
    }
}

impl BreathManager {
    pub fn tick(&self, player: &Player) {
        // Preserve the air restored on death while the player waits to respawn underwater.
        if player.living_entity.health.load() <= 0.0 {
            return;
        }

        let world = player.world();
        let entity = player.get_entity();
        let in_water = entity.is_submerged_in_water()
            && world
                .get_block(&BlockPos::floored_v(entity.get_eye_pos()))
                .id
                != Block::BUBBLE_COLUMN.id;
        let living = &player.living_entity;
        let can_refill_with_effect = living.has_effect(&StatusEffect::WATER_BREATHING)
            || living.has_effect(&StatusEffect::CONDUIT_POWER);
        let nautilus_breath = living.has_effect(&StatusEffect::BREATH_OF_THE_NAUTILUS);
        let invulnerable = in_water
            && player
                .abilities
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .invulnerable;
        let previous = self.air_supply.load(Ordering::Relaxed);
        let mut next = if in_water && !(invulnerable || can_refill_with_effect || nautilus_breath) {
            let oxygen_bonus = living.get_attribute_value(&Attributes::OXYGEN_BONUS);
            if oxygen_bonus > 0.0 && rand::random::<f64>() >= 1.0 / (oxygen_bonus + 1.0) {
                return;
            }
            previous.saturating_sub(AIR_DEPLETION_RATE)
        } else if !in_water || !nautilus_breath || can_refill_with_effect {
            player.increase_air_supply(previous)
        } else {
            return;
        };
        if next == previous {
            return;
        }
        if let Some(server) = world.server.upgrade() {
            let event =
                crate::plugin::api::events::entity::entity_air_change::EntityAirChangeEvent::new(
                    player.entity_id(),
                    next,
                );
            let event = server.plugin_manager.fire_blocking(&server, event);
            if event.cancelled || living.health.load() <= 0.0 {
                return;
            }
            next = event.amount.clamp(-DROWNING_INTERVAL, MAX_AIR);
        }
        let drowning = next <= -DROWNING_INTERVAL;
        self.air_supply
            .store(if drowning { 0 } else { next }, Ordering::Relaxed);
        self.send_air_supply(player);
        if drowning && world.level_info.load().game_rules.drowning_damage {
            living.damage(player, DROWNING_DAMAGE, DamageType::DROWN);
        }
    }

    pub fn send_air_supply(&self, player: &Player) {
        let air = self
            .air_supply
            .load(Ordering::Relaxed)
            .clamp(-DROWNING_INTERVAL, MAX_AIR);

        let mut bedrock_meta =
            pumpkin_protocol::bedrock::client::set_actor_data::SyncedActorDataList::new();
        bedrock_meta.set(
            pumpkin_protocol::bedrock::client::set_actor_data::entity_data_key::AIR_SUPPLY,
            pumpkin_protocol::bedrock::client::set_actor_data::MetadataValue::Short(
                air.max(0) as i16
            ),
        );

        player.get_entity().set_synced_data(
            pumpkin_data::tracked_data::entity::DATA_AIR_SUPPLY_ID,
            VarInt(air),
        );
        player.get_entity().send_bedrock_actor_data(&bedrock_meta);
    }

    pub fn reset(&self, player: &Player) {
        self.air_supply.store(MAX_AIR, Ordering::Relaxed);
        self.send_air_supply(player);
    }
}
