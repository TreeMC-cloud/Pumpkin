use std::collections::HashMap;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicI32, Ordering},
};

use pumpkin_data::BlockState;
use pumpkin_data::damage::DamageType;
use pumpkin_data::game_event::GameEvent;
use pumpkin_data::particle::Particle;
use pumpkin_data::tag;
use pumpkin_data::{
    effect::StatusEffect,
    entity::{EntityPose, EntityStatus, EntityType},
    potion::Effect,
    sound::{Sound, SoundCategory},
};
use pumpkin_protocol::bedrock::server::actor_event::ActorEventID;
use pumpkin_util::math::boundingbox::BoundingBox;
use pumpkin_util::math::position::BlockPos;
use pumpkin_util::math::vector3::Vector3;
use uuid::Uuid;

use crate::entity::effect::add_effect_to_players_around;
use crate::entity::mob::spawn::SpawnRuleLevel;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        Controls, Goal, active_target::ActiveTargetGoal, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, melee_attack::MeleeAttackGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    living::LivingEntity,
    mob::{Mob, MobEntity},
};
use crate::world::World;
use crate::world::game_event::{GameEventContext, GameEventListener, is_vibration_occluded};

const EMERGE_DURATION: i32 = 134;
const DARKNESS_DISPLAY_LIMIT: i32 = 200;
const DARKNESS_DURATION: i32 = 260;
const DARKNESS_RADIUS: f64 = 20.0;
const DARKNESS_INTERVAL: i32 = 120;
const SONIC_BOOM_CHARGE_TICKS: i32 = 30;
const SONIC_BOOM_COOLDOWN_TICKS: i32 = 40;
const SONIC_BOOM_DAMAGE: f32 = 10.0;
const SNIFF_DURATION_TICKS: i32 = 84;
const SNIFF_COOLDOWN_TICKS: i32 = 200;
const VIBRATION_COOLDOWN_TICKS: i32 = 40;
const ANGER_MAX: i32 = 150;
const ANGER_THRESHOLD: i32 = 80;

#[derive(Default)]
struct WardenAngerState {
    anger_by_uuid: HashMap<Uuid, i32>,
    disturbance: Option<Vector3<f64>>,
}

struct WardenVibrationListener {
    warden: Weak<WardenEntity>,
}

impl GameEventListener for WardenVibrationListener {
    fn listener_position(&self) -> Vector3<f64> {
        self.warden
            .upgrade()
            .map_or_else(Vector3::default, |w| w.get_entity().pos.load())
    }

    fn listener_radius(&self) -> i32 {
        16
    }

    fn handle_game_event(
        &self,
        world: &World,
        event: GameEvent,
        context: &GameEventContext<'_>,
        source_position: Vector3<f64>,
    ) -> bool {
        let Some(warden) = self.warden.upgrade() else {
            return false;
        };
        let self_entity = warden.get_entity();
        if !self_entity.is_alive()
            || warden.emerge_ticks.load(Ordering::Relaxed) > 0
            || !tag::GameEvent::MINECRAFT_WARDEN_CAN_LISTEN
                .0
                .contains(&event.name())
        {
            return false;
        }
        if let Some(source) = context.source_entity {
            if source.get_entity().entity_id == self_entity.entity_id
                || source.is_spectator()
                || source.dampens_vibrations()
            {
                return false;
            }
            let ignored_sneak = tag::GameEvent::MINECRAFT_IGNORE_VIBRATIONS_SNEAKING
                .0
                .contains(&event.name());
            if source.is_stepping_carefully() && ignored_sneak {
                return false;
            }
        }
        if warden
            .vibration_cooldown
            .compare_exchange(
                0,
                VIBRATION_COOLDOWN_TICKS,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return false;
        }
        if is_vibration_occluded(world, source_position, self_entity.pos.load()) {
            return false;
        }

        let source_uuid = context.source_entity.map(|s| s.get_entity().entity_uuid);
        let anger = warden.add_anger(source_uuid, 35, Some(source_position));
        let sound = if anger >= ANGER_THRESHOLD {
            Sound::EntityWardenListeningAngry
        } else {
            Sound::EntityWardenListening
        };
        world.play_sound_fine(
            Sound::EntityWardenTendrilClicks,
            SoundCategory::Hostile,
            &self_entity.pos.load(),
            3.0,
            1.0,
        );
        world.play_sound_fine(
            sound,
            SoundCategory::Hostile,
            &self_entity.pos.load(),
            3.0,
            1.0,
        );
        true
    }
}

pub struct WardenEntity {
    pub mob_entity: MobEntity,
    emerge_ticks: Arc<AtomicI32>,
    sonic_boom_cooldown: Arc<AtomicI32>,
    sniff_cooldown: Arc<AtomicI32>,
    vibration_cooldown: Arc<AtomicI32>,
    anger_state: Mutex<WardenAngerState>,
    listener: Mutex<Option<WardenVibrationListener>>,
}

struct SonicBoomGoal {
    warden: Weak<WardenEntity>,
    charge_ticks: i32,
}

impl Goal for SonicBoomGoal {
    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(warden) = self.warden.upgrade() else {
            return false;
        };
        if warden.emerge_ticks.load(Ordering::Relaxed) > 0
            || warden.sonic_boom_cooldown.load(Ordering::Relaxed) > 0
        {
            return false;
        }
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        let t_pos = target.get_entity().pos.load();
        let w_pos = mob.get_entity().pos.load();
        let horiz_sq = (t_pos.x - w_pos.x).powi(2) + (t_pos.z - w_pos.z).powi(2);
        let vert = (t_pos.y - w_pos.y).abs();
        target
            .get_living_entity()
            .is_some_and(LivingEntity::is_alive)
            && horiz_sq <= 15.0 * 15.0
            && vert <= 20.0
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.charge_ticks > 0
            && mob
                .get_mob_entity()
                .get_target()
                .is_some_and(|t| t.get_living_entity().is_some_and(LivingEntity::is_alive))
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.charge_ticks = SONIC_BOOM_CHARGE_TICKS;
        mob.get_mob_entity().stop_in_place();
        let entity = mob.get_entity();
        let world = entity.world.load();
        world.send_entity_status(entity, EntityStatus::SonicCharge, ActorEventID::None);
        world.play_sound_fine(
            Sound::EntityWardenSonicCharge,
            SoundCategory::Hostile,
            &entity.pos.load(),
            3.0,
            1.0,
        );
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(warden) = self.warden.upgrade() else {
            return;
        };
        let Some(target) = mob.get_mob_entity().get_target() else {
            self.charge_ticks = 0;
            return;
        };
        let entity = mob.get_entity();
        let target_entity = target.get_entity();
        let start_pos = entity.pos.load().add_raw(0.0, 1.6, 0.0);
        let end_pos = target_entity.pos.load().add_raw(0.0, 1.0, 0.0);
        entity.look_at(end_pos);

        self.charge_ticks -= 1;
        if self.charge_ticks <= 0 {
            let world = entity.world.load();
            let diff = end_pos.sub(&start_pos);
            let dist = diff.length().max(0.001);
            let dir = diff.multiply(1.0 / dist, 1.0 / dist, 1.0 / dist);
            let steps = dist.floor() as i32 + 7;
            for i in 1..steps {
                let p = start_pos + dir.multiply(f64::from(i), f64::from(i), f64::from(i));
                world.spawn_particle(p, Vector3::default(), 0.0, 1, Particle::SonicBoom);
            }
            world.play_sound_fine(
                Sound::EntityWardenSonicBoom,
                SoundCategory::Hostile,
                &start_pos,
                3.0,
                1.0,
            );
            let _ = target.damage_with_context(
                target.as_ref(),
                SONIC_BOOM_DAMAGE,
                DamageType::SONIC_BOOM,
                Some(start_pos),
                Some(entity),
                Some(entity),
            );
            let vel = target_entity.velocity.load();
            target_entity.velocity.store(Vector3::new(
                vel.x + dir.x * 2.5,
                vel.y + 0.5,
                vel.z + dir.z * 2.5,
            ));
            target_entity.mark_hurt();
            warden
                .sonic_boom_cooldown
                .store(SONIC_BOOM_COOLDOWN_TICKS, Ordering::Relaxed);
        }
    }
}

struct SniffGoal {
    warden: Weak<WardenEntity>,
    ticks_left: i32,
}

impl Goal for SniffGoal {
    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(warden) = self.warden.upgrade() else {
            return false;
        };
        warden.emerge_ticks.load(Ordering::Relaxed) <= 0
            && warden.sniff_cooldown.load(Ordering::Relaxed) <= 0
            && mob.get_mob_entity().get_target().is_none()
            && mob.get_entity().pose.load() == EntityPose::Standing
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.ticks_left > 0 && mob.get_mob_entity().get_target().is_none()
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.ticks_left = SNIFF_DURATION_TICKS;
        mob.get_mob_entity().stop_in_place();
        let entity = mob.get_entity();
        entity.set_pose(EntityPose::Sniffing);
        entity.world.load().play_sound_fine(
            Sound::EntityWardenSniff,
            SoundCategory::Hostile,
            &entity.pos.load(),
            5.0,
            1.0,
        );
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let entity = mob.get_entity();
        if entity.pose.load() == EntityPose::Sniffing {
            entity.set_pose(EntityPose::Standing);
        }
        if let Some(warden) = self.warden.upgrade() {
            warden
                .sniff_cooldown
                .store(SNIFF_COOLDOWN_TICKS, Ordering::Relaxed);
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.ticks_left -= 1;
        if self.ticks_left <= 0
            && let Some(warden) = self.warden.upgrade()
        {
            let entity = mob.get_entity();
            let world = entity.world.load();
            let pos = entity.pos.load();
            let nearest = world
                .players
                .load()
                .iter()
                .filter(|p| {
                    let pe = p.get_entity();
                    pe.is_alive() && !p.is_spectator() && !p.is_creative() && {
                        let pp = pe.pos.load();
                        (pp.x - pos.x).powi(2) + (pp.z - pos.z).powi(2) <= 36.0
                            && (pp.y - pos.y).abs() <= 20.0
                    }
                })
                .min_by(|a, b| {
                    a.get_entity()
                        .pos
                        .load()
                        .squared_distance_to_vec(&pos)
                        .total_cmp(&b.get_entity().pos.load().squared_distance_to_vec(&pos))
                })
                .cloned();
            if let Some(player) = nearest {
                let anger = warden.add_anger(
                    Some(player.get_entity().entity_uuid),
                    35,
                    Some(player.get_entity().pos.load()),
                );
                if anger >= ANGER_THRESHOLD {
                    mob.get_mob_entity().set_target(Some(player));
                }
            }
        }
    }
}

struct EmergeGoal {
    emerge_ticks: Arc<AtomicI32>,
}

impl Goal for EmergeGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        self.emerge_ticks.load(Ordering::Relaxed) > 0
    }

    fn start(&mut self, mob: &dyn Mob) {
        mob.get_mob_entity().steered().navigator().stop();
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        if entity.pose.load() == EntityPose::Emerging {
            entity.set_pose(EntityPose::Standing);
            entity.data.store(0, Ordering::Relaxed);
        }
    }

    fn tick(&mut self, _mob: &dyn Mob) {
        self.emerge_ticks.fetch_sub(1, Ordering::Relaxed);
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP | Controls::TARGET
    }
}

impl WardenEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let emerge_ticks = Arc::new(AtomicI32::new(0));
        let sonic_boom_cooldown = Arc::new(AtomicI32::new(0));
        let sniff_cooldown = Arc::new(AtomicI32::new(SNIFF_COOLDOWN_TICKS));
        let vibration_cooldown = Arc::new(AtomicI32::new(0));
        let warden = Self {
            mob_entity,
            emerge_ticks: emerge_ticks.clone(),
            sonic_boom_cooldown,
            sniff_cooldown,
            vibration_cooldown,
            anger_state: Mutex::new(WardenAngerState::default()),
            listener: Mutex::new(None),
        };
        let mob_arc = Arc::new(warden);
        *mob_arc
            .listener
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(WardenVibrationListener {
            warden: Arc::downgrade(&mob_arc),
        });
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(EmergeGoal { emerge_ticks }));
            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(
                2,
                Box::new(SonicBoomGoal {
                    warden: Arc::downgrade(&mob_arc),
                    charge_ticks: 0,
                }),
            );
            goal_selector.add_goal(
                3,
                Box::new(SniffGoal {
                    warden: Arc::downgrade(&mob_arc),
                    ticks_left: 0,
                }),
            );
            goal_selector.add_goal(4, Box::new(MeleeAttackGoal::new(1.0, true)));
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(0.5)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(
                1,
                ActiveTargetGoal::with_default(&mob_arc.mob_entity, &EntityType::PLAYER, true),
            );
        };

        mob_arc
    }

    pub fn add_anger(
        &self,
        source: Option<Uuid>,
        amount: i32,
        disturbance: Option<Vector3<f64>>,
    ) -> i32 {
        let mut guard = self
            .anger_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pos) = disturbance {
            guard.disturbance = Some(pos);
        }
        let Some(uuid) = source else {
            return 0;
        };
        let entry = guard.anger_by_uuid.entry(uuid).or_insert(0);
        *entry = (*entry + amount).min(ANGER_MAX);
        *entry
    }

    pub fn emerge(&self) {
        let entity = &self.mob_entity.living_entity.entity;
        entity.set_pose(EntityPose::Emerging);
        entity.data.store(1, Ordering::Relaxed);
        self.emerge_ticks.store(EMERGE_DURATION, Ordering::Relaxed);
        entity.world.load().play_sound_fine(
            Sound::EntityWardenAgitated,
            SoundCategory::Hostile,
            &entity.pos.load(),
            5.0,
            1.0,
        );
    }

    pub fn apply_darkness_around(
        world: &World,
        position: Vector3<f64>,
        source: Option<&dyn EntityBase>,
        radius: f64,
    ) {
        let darkness = Effect {
            effect_type: &StatusEffect::DARKNESS,
            duration: DARKNESS_DURATION,
            amplifier: 0,
            ambient: false,
            show_particles: false,
            show_icon: false,
            blend: false,
        };
        add_effect_to_players_around(
            world,
            source,
            position,
            radius,
            &darkness,
            DARKNESS_DISPLAY_LIMIT,
        );
    }
}

impl Mob for WardenEntity {
    fn get_walk_target_value_in(
        &self,
        _pos: &pumpkin_util::math::position::BlockPos,
        _level: &dyn SpawnRuleLevel,
    ) -> f32 {
        0.0
    }

    fn mob_is_pushable(&self) -> bool {
        let pose = self.mob_entity.living_entity.entity.pose.load();
        pose != EntityPose::Digging
            && pose != EntityPose::Emerging
            && self.mob_entity.living_entity.is_pushable()
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityWardenStep, 10.0, 1.0);
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn custom_server_ai_step(&self, _caller: &dyn EntityBase) {
        let _ = self
            .sonic_boom_cooldown
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                (v > 0).then_some(v - 1)
            });
        let _ = self
            .sniff_cooldown
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                (v > 0).then_some(v - 1)
            });
        let _ = self
            .vibration_cooldown
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                (v > 0).then_some(v - 1)
            });
        let entity = &self.mob_entity.living_entity.entity;
        if entity.tick_count.load(Ordering::Relaxed) % 20 == 0 {
            let mut guard = self
                .anger_state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.anger_by_uuid.retain(|_, v| {
                *v -= 1;
                *v > 0
            });
        }
        if (entity.tick_count.load(Ordering::Relaxed) + entity.entity_id) % DARKNESS_INTERVAL == 0 {
            Self::apply_darkness_around(
                &entity.world.load(),
                entity.pos.load(),
                Some(self),
                DARKNESS_RADIUS,
            );
        }
    }

    fn for_each_game_event_listener(
        &self,
        visit: &mut dyn FnMut(&dyn crate::world::game_event::GameEventListener),
    ) {
        let guard = self
            .listener
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ref listener) = *guard {
            visit(listener);
        }
    }

    fn check_spawn_obstruction(&self, level: &dyn SpawnRuleLevel) -> bool {
        let entity = &self.mob_entity.living_entity.entity;
        let position = entity.pos.load();
        let full_height_box = BoundingBox::new_from_pos(
            position.x,
            position.y,
            position.z,
            &Entity::type_dimensions(entity.entity_type),
        );
        !level.contains_any_liquid(full_height_box)
            && level.world().is_unobstructed(entity)
            && level.is_space_empty(full_height_box)
    }
}
