use super::BlockEntity;
use crate::entity::EntityBase;
use crate::world::World;
use pumpkin_data::Block;
use pumpkin_data::block_properties::{VaultLikeProperties, VaultState};
use pumpkin_data::sound::{Sound, SoundCategory};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_nbt::tag::NbtTag;
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::world::BlockFlags;
use rustc_hash::FxHashSet;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const ACTIVATION_RANGE_SQ: f64 = 4.0 * 4.0;

pub struct VaultBlockEntity {
    pub position: BlockPos,
    pub config: Mutex<Option<NbtCompound>>,
    pub server_data: Mutex<Option<NbtCompound>>,
    pub shared_data: Mutex<Option<NbtCompound>>,
    pub rewarded_players: Mutex<FxHashSet<Uuid>>,
}

impl BlockEntity for VaultBlockEntity {
    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn tick(&self, world: &Arc<World>) {
        if world.get_world_age() % 20 != 0 {
            return;
        }
        let state_id = world.get_block_state_id(&self.position);
        let block = state_id.to_block();
        if block != &Block::VAULT {
            return;
        }
        let mut props = VaultLikeProperties::from_state_id(state_id);
        if !matches!(props.vault_state, VaultState::Inactive | VaultState::Active) {
            return;
        }

        let rewarded: Vec<Uuid> = {
            let guard = self
                .rewarded_players
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.iter().copied().collect()
        };

        let center = self.position.to_centered_f64();
        let has_eligible = world.players.load().iter().any(|p| {
            let base = p.get_entity();
            if !base.is_alive() || p.is_spectator() || rewarded.contains(&p.gameprofile.id) {
                return false;
            }
            let pos = base.pos.load();
            let dx = pos.x - center.x;
            let dy = pos.y - center.y;
            let dz = pos.z - center.z;
            dx * dx + dy * dy + dz * dz <= ACTIVATION_RANGE_SQ
        });

        let desired = if has_eligible {
            VaultState::Active
        } else {
            VaultState::Inactive
        };
        if props.vault_state != desired {
            props.vault_state = desired;
            world.set_block_state(
                &self.position,
                props.to_state_id(block),
                BlockFlags::NOTIFY_ALL,
            );
            let sound = if desired == VaultState::Active {
                Sound::BlockVaultActivate
            } else {
                Sound::BlockVaultDeactivate
            };
            world.play_sound(sound, SoundCategory::Blocks, &center);
        }
    }

    fn from_nbt(nbt: &pumpkin_nbt::compound::NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        let server_data = nbt.get_compound("server_data").cloned();
        let mut rewarded = FxHashSet::default();
        if let Some(ref sd) = server_data
            && let Some(list) = sd.get_list("rewarded_players")
        {
            for tag in list {
                if let NbtTag::IntArray(arr) = tag
                    && arr.len() == 4
                {
                    let hi = ((u64::from(arr[0] as u32)) << 32) | u64::from(arr[1] as u32);
                    let lo = ((u64::from(arr[2] as u32)) << 32) | u64::from(arr[3] as u32);
                    rewarded.insert(Uuid::from_u64_pair(hi, lo));
                }
            }
        }
        Self {
            position,
            config: Mutex::new(nbt.get_compound("config").cloned()),
            server_data: Mutex::new(server_data),
            shared_data: Mutex::new(nbt.get_compound("shared_data").cloned()),
            rewarded_players: Mutex::new(rewarded),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        if let Ok(cfg) = self.config.lock()
            && let Some(cfg) = cfg.as_ref()
        {
            nbt.put_compound("config", cfg.clone());
        }
        let mut sd = self
            .server_data
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        if let Ok(rewarded) = self.rewarded_players.lock()
            && !rewarded.is_empty()
        {
            let list: Vec<NbtTag> = rewarded
                .iter()
                .map(|uuid| {
                    let (hi, lo) = uuid.as_u64_pair();
                    NbtTag::IntArray(vec![
                        (hi >> 32) as i32,
                        hi as i32,
                        (lo >> 32) as i32,
                        lo as i32,
                    ])
                })
                .collect();
            sd.put_list("rewarded_players", list);
        }
        nbt.put_compound("server_data", sd);
        if let Ok(shared) = self.shared_data.lock()
            && let Some(shared) = shared.as_ref()
        {
            nbt.put_compound("shared_data", shared.clone());
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        if let Ok(shared) = self.shared_data.try_lock()
            && let Some(ref shared) = *shared
        {
            nbt.put_compound("shared_data", shared.clone());
        }
        Some(nbt)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl VaultBlockEntity {
    pub const ID: &'static str = "minecraft:vault";

    #[must_use]
    pub fn new(position: BlockPos) -> Self {
        Self {
            position,
            config: Mutex::new(None),
            server_data: Mutex::new(None),
            shared_data: Mutex::new(None),
            rewarded_players: Mutex::new(FxHashSet::default()),
        }
    }

    pub fn has_rewarded(&self, player_id: &Uuid) -> bool {
        self.rewarded_players
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(player_id)
    }

    pub fn mark_rewarded(&self, player_id: Uuid) {
        self.rewarded_players
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(player_id);
    }
}
