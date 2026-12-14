use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, AtomicI32, Ordering},
};

use pumpkin_data::Block;
use pumpkin_data::BlockState;
use pumpkin_data::entity::EntityType;
use pumpkin_data::sound::Sound;
use pumpkin_data::tracked_data;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::position::BlockPos;

use crate::entity::ai::goal::{Controls, Goal};
use crate::entity::ai::pathfinder::NavigatorGoal;
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        active_target::ActiveTargetGoal, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, melee_attack::MeleeAttackGoal, open_door::OpenDoorGoal,
        revenge::RevengeGoal, swim::SwimGoal, wander_around::WanderAroundGoal,
    },
    mob::{
        Mob, MobEntity,
        abstract_piglin::{self, AbstractPiglinData},
    },
};
use crate::world::World;

const HOME_TOO_FAR_SQ: f64 = 10.0 * 10.0;
const HOME_CLOSE_ENOUGH_SQ: f64 = 2.0 * 2.0;

struct HomePos {
    set: AtomicBool,
    x: AtomicI32,
    y: AtomicI32,
    z: AtomicI32,
}

impl HomePos {
    const fn new() -> Self {
        Self {
            set: AtomicBool::new(false),
            x: AtomicI32::new(0),
            y: AtomicI32::new(0),
            z: AtomicI32::new(0),
        }
    }

    fn get(&self) -> Option<BlockPos> {
        self.set.load(Ordering::Acquire).then(|| {
            BlockPos::new(
                self.x.load(Ordering::Relaxed),
                self.y.load(Ordering::Relaxed),
                self.z.load(Ordering::Relaxed),
            )
        })
    }

    fn set(&self, pos: BlockPos) {
        self.x.store(pos.0.x, Ordering::Relaxed);
        self.y.store(pos.0.y, Ordering::Relaxed);
        self.z.store(pos.0.z, Ordering::Relaxed);
        self.set.store(true, Ordering::Release);
    }

    fn set_if_unset(&self, pos: BlockPos) {
        if !self.set.load(Ordering::Acquire) {
            self.set(pos);
        }
    }
}

struct ReturnToHomeGoal {
    home: Arc<HomePos>,
    repath_cooldown: i32,
}

impl Goal for ReturnToHomeGoal {
    fn controls(&self) -> Controls {
        Controls::MOVE
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if mob.get_mob_entity().get_target().is_some() {
            return false;
        }
        let Some(home) = self.home.get() else {
            return false;
        };
        let pos = mob.get_entity().pos.load();
        let center = home.to_centered_f64();
        let dx = pos.x - center.x;
        let dy = pos.y - center.y;
        let dz = pos.z - center.z;
        dx * dx + dy * dy + dz * dz > HOME_TOO_FAR_SQ
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        if mob.get_mob_entity().get_target().is_some() {
            return false;
        }
        let Some(home) = self.home.get() else {
            return false;
        };
        let pos = mob.get_entity().pos.load();
        let center = home.to_centered_f64();
        let dx = pos.x - center.x;
        let dy = pos.y - center.y;
        let dz = pos.z - center.z;
        dx * dx + dy * dy + dz * dz > HOME_CLOSE_ENOUGH_SQ
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.repath_cooldown = 0;
        if let Some(home) = self.home.get() {
            let pos = mob.get_entity().pos.load();
            mob.get_mob_entity()
                .steered()
                .navigator()
                .set_progress(NavigatorGoal::new(pos, home.to_centered_f64(), 0.6));
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.repath_cooldown -= 1;
        if self.repath_cooldown <= 0
            && let Some(home) = self.home.get()
        {
            self.repath_cooldown = 20;
            let pos = mob.get_entity().pos.load();
            mob.get_mob_entity()
                .steered()
                .navigator()
                .set_progress(NavigatorGoal::new(pos, home.to_centered_f64(), 0.6));
        }
    }
}

pub struct PiglinBruteEntity {
    pub mob_entity: MobEntity,
    pub abstract_piglin: AbstractPiglinData,
    home: Arc<HomePos>,
}

impl PiglinBruteEntity {
    pub const CONVERSION_TIME: i32 = abstract_piglin::CONVERSION_TIME;
    pub const XP_REWARD: u32 = 20;

    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        abstract_piglin::init_abstract_piglin(&mob_entity);
        let home = Arc::new(HomePos::new());
        let piglin = Self {
            mob_entity,
            abstract_piglin: AbstractPiglinData::default(),
            home: home.clone(),
        };
        let mob_arc = Arc::new(piglin);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(1, Box::new(OpenDoorGoal::new(true)));
            goal_selector.add_goal(2, Box::new(MeleeAttackGoal::new(1.0, true)));
            goal_selector.add_goal(
                4,
                Box::new(ReturnToHomeGoal {
                    home,
                    repath_cooldown: 0,
                }),
            );
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(1, Box::new(RevengeGoal::new(true)));
            target_selector.add_goal(
                2,
                ActiveTargetGoal::with_default(&mob_arc.mob_entity, &EntityType::PLAYER, true),
            );
            target_selector.add_goal(
                3,
                ActiveTargetGoal::with_default(&mob_arc.mob_entity, TargetMatch::WITHER_LIKE, true),
            );
        };

        mob_arc
    }

    #[must_use]
    pub fn is_immune_to_zombification(&self) -> bool {
        self.abstract_piglin.is_immune_to_zombification()
    }

    pub fn set_immune_to_zombification(&self, immune: bool) {
        self.abstract_piglin.set_immune_to_zombification(
            &self.mob_entity,
            tracked_data::piglin_brute::DATA_IMMUNE_TO_ZOMBIFICATION,
            immune,
        );
    }

    #[must_use]
    pub fn is_converting(&self, world: &World) -> bool {
        self.abstract_piglin.is_converting(&self.mob_entity, world)
    }

    #[must_use]
    pub fn check_piglin_brute_spawn_rules(world: &World, pos: &BlockPos) -> bool {
        let below = BlockPos::new(pos.0.x, pos.0.y - 1, pos.0.z);
        let state = world.get_block_state(&below);
        state.id != Block::NETHER_WART_BLOCK.default_state.id
    }
}

impl Mob for PiglinBruteEntity {
    fn wants_to_pick_up(
        &self,
        stack: &pumpkin_data::item_stack::ItemStack,
        _brain: Option<&crate::entity::ai::brain::BrainState>,
    ) -> bool {
        stack.item.id == pumpkin_data::item::Item::GOLDEN_AXE.id && self.can_hold_item(stack)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityPiglinBruteStep, 0.15, 1.0);
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        if self.is_immune_to_zombification() {
            entity.set_synced_data(
                tracked_data::piglin_brute::DATA_IMMUNE_TO_ZOMBIFICATION,
                true,
            );
        }
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        self.abstract_piglin.write_nbt(nbt);
        if let Some(home) = self.home.get() {
            nbt.put_int("HomePosX", home.0.x);
            nbt.put_int("HomePosY", home.0.y);
            nbt.put_int("HomePosZ", home.0.z);
        }
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.abstract_piglin.read_nbt(
            &self.mob_entity,
            tracked_data::piglin_brute::DATA_IMMUNE_TO_ZOMBIFICATION,
            nbt,
        );
        if let (Some(x), Some(y), Some(z)) = (
            nbt.get_int("HomePosX"),
            nbt.get_int("HomePosY"),
            nbt.get_int("HomePosZ"),
        ) {
            self.home.set(BlockPos::new(x, y, z));
        }
    }

    fn custom_server_ai_step(&self, _caller: &dyn EntityBase) {
        self.home.set_if_unset(self.get_entity().block_pos.load());
        abstract_piglin::tick_overworld_conversion(
            self,
            &self.abstract_piglin,
            || Self::make_sound(self, Sound::EntityPiglinBruteConvertedToZombified),
            || abstract_piglin::finish_zombification(self),
        );
    }

    fn xp_reward(&self) -> u32 {
        Self::XP_REWARD
    }
}
