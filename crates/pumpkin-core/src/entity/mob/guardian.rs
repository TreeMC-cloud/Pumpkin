use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use pumpkin_data::entity::EntityType;
use pumpkin_data::tag::Taggable;
use pumpkin_data::{damage::DamageType, sound::Sound, tracked_data};
use pumpkin_util::Difficulty;

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::goal::{Controls, Goal};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::custom_sound::CustomSound;
use crate::entity::living::LivingEntity;
use crate::entity::mob::spawn::SpawnRuleLevel;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        random_swimming::RandomSwimmingGoal, swim::SwimGoal,
    },
    mob::{Mob, MobEntity},
};
use crate::world::World;

const GUARDIAN_PREY: TargetMatch = TargetMatch::AnyOf(&[
    &EntityType::PLAYER,
    &EntityType::SQUID,
    &EntityType::GLOW_SQUID,
    &EntityType::AXOLOTL,
]);

/// Vanilla `GuardianAttackSelector`: nothing within 3 blocks.
fn outside_melee_range(hunter: &dyn Mob, target: &LivingEntity, _world: &World) -> bool {
    let hunter_pos = hunter.get_mob_entity().living_entity.entity.pos.load();
    target
        .entity
        .pos
        .load()
        .squared_distance_to_vec(&hunter_pos)
        > 9.0
}

pub const GUARDIAN_HUNTS: &[Hunt] =
    &[Hunt::new(1, GUARDIAN_PREY, true).matching(outside_melee_range)];

pub(crate) struct GuardianAttackGoal {
    attack_time: i32,
    attack_duration: i32,
    attack_damage: f32,
    elder: bool,
}

impl GuardianAttackGoal {
    pub(crate) const fn new(elder: bool) -> Self {
        Self {
            attack_time: 0,
            attack_duration: if elder { 60 } else { 80 },
            attack_damage: if elder { 8.0 } else { 6.0 },
            elder,
        }
    }

    fn set_attack_target(&self, mob: &dyn Mob, target_id: i32) {
        let data = if self.elder {
            tracked_data::elder_guardian::DATA_ID_ATTACK_TARGET
        } else {
            tracked_data::guardian::DATA_ID_ATTACK_TARGET
        };
        mob.get_entity().set_synced_data(data, target_id);
    }

    fn set_moving(&self, mob: &dyn Mob, moving: bool) {
        let data = if self.elder {
            tracked_data::elder_guardian::DATA_ID_MOVING
        } else {
            tracked_data::guardian::DATA_ID_MOVING
        };
        mob.get_entity().set_synced_data(data, moving);
    }
}

impl Goal for GuardianAttackGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        mob.get_mob_entity()
            .get_target()
            .is_some_and(|t| t.get_entity().is_alive())
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        let target_entity = target.get_entity();
        if !target_entity.is_alive() {
            return false;
        }
        let self_pos = mob.get_entity().pos.load();
        let dist_sq = target_entity.pos.load().squared_distance_to_vec(&self_pos);
        self.elder || dist_sq > 9.0
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.attack_time = -10;
        mob.get_mob_entity().stop_in_place();
        self.set_moving(mob, false);
        if let Some(target) = mob.get_mob_entity().get_target() {
            let pos = target.get_entity().pos.load();
            mob.get_entity().look_at(pos);
        }
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.set_attack_target(mob, 0);
        mob.get_mob_entity().set_target(None);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return;
        };
        let self_entity = mob.get_entity();
        let target_entity = target.get_entity();
        self_entity.look_at(target_entity.pos.load());
        self.attack_time += 1;
        if self.attack_time == 0 {
            self.set_attack_target(mob, target_entity.entity_id);
        } else if self.attack_time >= self.attack_duration {
            let world = self_entity.world.load();
            let magic_dmg = match world.level_info.load().difficulty {
                Difficulty::Hard => 3.0,
                Difficulty::Normal => 2.0,
                _ => 1.0,
            };
            let _ = target.damage_with_context(
                target.as_ref(),
                magic_dmg,
                DamageType::INDIRECT_MAGIC,
                None,
                Some(self_entity),
                Some(self_entity),
            );
            let _ = target.damage_with_context(
                target.as_ref(),
                self.attack_damage,
                DamageType::MOB_ATTACK,
                None,
                Some(self_entity),
                Some(self_entity),
            );
            mob.get_mob_entity().set_target(None);
        }
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }
}

pub struct GuardianEntity {
    pub mob_entity: MobEntity,
}

impl GuardianEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let guardian = Self { mob_entity };
        let mob_arc = Arc::new(guardian);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(4, Box::new(GuardianAttackGoal::new(false)));
            goal_selector.add_goal(7, Box::new(RandomSwimmingGoal::new(1.0, 80)));
            goal_selector.add_goal(
                5,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(6, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            hunting::apply(target_selector, &mob_arc.mob_entity, GUARDIAN_HUNTS);
        };

        mob_arc
    }
}

impl CustomSound for GuardianEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        let entity = self.get_entity();
        let is_water = entity.touching_water.load(Ordering::Relaxed);
        Some(if is_water {
            Sound::EntityGuardianHurt
        } else {
            Sound::EntityGuardianHurtLand
        })
    }

    fn death_sound(&self) -> Option<Sound> {
        let entity = self.get_entity();
        let is_water = entity.touching_water.load(Ordering::Relaxed);
        Some(if is_water {
            Sound::EntityGuardianDeath
        } else {
            Sound::EntityGuardianDeathLand
        })
    }
}

pub fn guardian_walk_target_value(
    level: &dyn SpawnRuleLevel,
    pos: &pumpkin_util::math::position::BlockPos,
) -> f32 {
    if level
        .get_fluid(pos)
        .has_tag(&pumpkin_data::tag::Fluid::MINECRAFT_WATER)
    {
        10.0 + level.get_pathfinding_cost_from_light_levels(pos)
    } else {
        crate::entity::mob::monster_walk_target_value(level, pos)
    }
}

impl Mob for GuardianEntity {
    fn get_walk_target_value_in(
        &self,
        pos: &pumpkin_util::math::position::BlockPos,
        level: &dyn SpawnRuleLevel,
    ) -> f32 {
        guardian_walk_target_value(level, pos)
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn check_spawn_obstruction(&self, level: &dyn SpawnRuleLevel) -> bool {
        level.world().is_unobstructed(self.get_entity())
    }

    fn on_damage(&self, _damage_type: DamageType, source: Option<&dyn EntityBase>) {
        if let Some(src) = source
            && let Some(living) = src.get_living_entity()
        {
            let _ = living.damage(src, 2.0, DamageType::THORNS);
        }
    }
}
