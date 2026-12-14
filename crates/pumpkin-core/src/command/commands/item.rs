use std::sync::Arc;

use pumpkin_data::command_registry::context_key_set;
use pumpkin_data::data_component_impl::EquipmentSlot;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::translation;
use pumpkin_inventory::Inventory;
use pumpkin_inventory::screen_handler::InventoryPlayer;
use pumpkin_protocol::codec::item_stack_seralizer::ItemStackSerializer;
use pumpkin_protocol::java::client::play::CSetContainerSlot;
use pumpkin_util::PermissionLvl;
use pumpkin_util::loot_table::parser::parse_item_modifier;
use pumpkin_util::math::position::BlockPos;
use pumpkin_util::permission::{Permission, PermissionDefault, PermissionRegistry};
use pumpkin_util::text::TextComponent;
use pumpkin_util::text::hover::HoverEvent;
use pumpkin_world::world_info::data_files::nbt_tag_to_json;

use crate::command::argument_builder::{
    ArgumentBuilder, LiteralArgumentBuilder, RequiredArgumentBuilder, argument, command, literal,
};
use crate::command::argument_types::argument_type::JavaClientArgumentType;
use crate::command::argument_types::client_parsed::ClientParsed;
use crate::command::argument_types::coordinates::block_pos::BlockPosArgumentType;
use crate::command::argument_types::core::integer::IntegerArgumentType;
use crate::command::argument_types::entity::EntityArgumentType;
use crate::command::argument_types::item::ItemStackArgumentType;
use crate::command::argument_types::item_modifier::{ItemModifier, ItemModifierArgumentType};
use crate::command::argument_types::slot::SlotArgumentType;
use crate::command::context::command_context::CommandContext;
use crate::command::errors::command_syntax_error::CommandSyntaxError;
use crate::command::errors::error_types::CommandErrorType;
use crate::command::node::dispatcher::CommandDispatcher;
use crate::command::node::{CommandExecutor, CommandExecutorResult};
use crate::entity::EntityBase;
use crate::world::World;
use crate::world::loot::{DynamicLootFunction, LootContextParameters, apply_item_modifier};

const DESCRIPTION: &str = "Modifies items in block or entity inventories.";
const PERMISSION: &str = "minecraft:command.item";

const ERROR_NOT_CONTAINER: CommandErrorType<3> = CommandErrorType::new(
    translation::java::COMMANDS_ITEM_TARGET_NOT_A_CONTAINER,
    translation::java::COMMANDS_ITEM_TARGET_NOT_A_CONTAINER,
);

const ERROR_UNKNOWN_MODIFIER: CommandErrorType<2> =
    CommandErrorType::new("argument.resource.not_found", "argument.resource.not_found");

const ERROR_INVALID_MODIFIER: CommandErrorType<1> = CommandErrorType::new(
    translation::java::ARGUMENT_RESOURCE_OR_ID_FAILED_TO_PARSE,
    translation::java::ARGUMENT_RESOURCE_OR_ID_FAILED_TO_PARSE,
);

const ERROR_NO_SUCH_SLOT: CommandErrorType<1> = CommandErrorType::new(
    translation::java::COMMANDS_ITEM_TARGET_NO_SUCH_SLOT,
    translation::java::COMMANDS_ITEM_TARGET_NO_SUCH_SLOT,
);

struct BlockReplaceExecutor {
    has_count: bool,
}

impl CommandExecutor for BlockReplaceExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let world = context.source.world();
        let pos = BlockPosArgumentType::get_loaded_block_pos(context, "pos")?;
        let slot = SlotArgumentType::get(context, "slot")?;
        let parsed_stack = ItemStackArgumentType::get(context, "item")?;
        let item = parsed_stack.item;
        let count = if self.has_count {
            IntegerArgumentType::get(context, "count")?
        } else {
            1
        };

        let block_entity = world.get_block_entity(&pos).ok_or_else(|| {
            ERROR_NOT_CONTAINER.create_without_context(
                TextComponent::text(pos.0.x.to_string()),
                TextComponent::text(pos.0.y.to_string()),
                TextComponent::text(pos.0.z.to_string()),
            )
        })?;

        let inventory = block_entity.get_inventory().ok_or_else(|| {
            ERROR_NOT_CONTAINER.create_without_context(
                TextComponent::text(pos.0.x.to_string()),
                TextComponent::text(pos.0.y.to_string()),
                TextComponent::text(pos.0.z.to_string()),
            )
        })?;

        if slot >= inventory.size() {
            return Err(
                ERROR_NO_SUCH_SLOT.create_without_context(TextComponent::text(slot.to_string()))
            );
        }

        let mut item_stack = parsed_stack.clone();
        item_stack.item_count = count as u8;
        inventory.set_stack(slot, item_stack);

        let item_name = item.registry_key;
        let msg = TextComponent::translate_cross(
            translation::java::COMMANDS_ITEM_BLOCK_SET_SUCCESS,
            translation::java::COMMANDS_ITEM_BLOCK_SET_SUCCESS,
            [
                TextComponent::text(pos.0.x.to_string()),
                TextComponent::text(pos.0.y.to_string()),
                TextComponent::text(pos.0.z.to_string()),
                TextComponent::text("[")
                    .add_child(item.translated_name())
                    .add_child(TextComponent::text("]"))
                    .hover_event(HoverEvent::ShowItem {
                        id: item_name.to_string().into(),
                        count: Some(count),
                        components: None,
                    }),
            ],
        );
        context.source.send_feedback(msg, true);

        Ok(1)
    }
}

struct EntityReplaceExecutor {
    has_count: bool,
}

impl CommandExecutor for EntityReplaceExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let targets = EntityArgumentType::get_entities(context, "targets")?;
        let mojang_slot = SlotArgumentType::get(context, "slot")?;
        let parsed_stack = ItemStackArgumentType::get(context, "item")?;
        let item = parsed_stack.item;
        let count = if self.has_count {
            IntegerArgumentType::get(context, "count")?
        } else {
            1
        };

        let mut modified_count = 0;
        let mut item_stack = parsed_stack.clone();
        item_stack.item_count = count as u8;

        for target in &targets {
            if write_entity_slot(target, mojang_slot, &item_stack) {
                modified_count += 1;
            }
        }

        if modified_count == 0 {
            return Err(ERROR_NO_SUCH_SLOT
                .create_without_context(TextComponent::text(mojang_slot.to_string())));
        }

        let item_name = item.registry_key;
        let msg = if targets.len() == 1 {
            TextComponent::translate_cross(
                translation::java::COMMANDS_ITEM_ENTITY_SET_SUCCESS_SINGLE,
                translation::java::COMMANDS_ITEM_ENTITY_SET_SUCCESS_SINGLE,
                [
                    targets[0].as_ref().get_display_name(),
                    TextComponent::text("[")
                        .add_child(item.translated_name())
                        .add_child(TextComponent::text("]"))
                        .hover_event(HoverEvent::ShowItem {
                            id: item_name.to_string().into(),
                            count: Some(count),
                            components: None,
                        }),
                ],
            )
        } else {
            TextComponent::translate_cross(
                translation::java::COMMANDS_ITEM_ENTITY_SET_SUCCESS_MULTIPLE,
                translation::java::COMMANDS_ITEM_ENTITY_SET_SUCCESS_MULTIPLE,
                [
                    TextComponent::text(modified_count.to_string()),
                    TextComponent::text("[")
                        .add_child(item.translated_name())
                        .add_child(TextComponent::text("]"))
                        .hover_event(HoverEvent::ShowItem {
                            id: item_name.to_string().into(),
                            count: Some(count),
                            components: None,
                        }),
                ],
            )
        };
        context.source.send_feedback(msg, true);

        Ok(modified_count)
    }
}

/// Maps a vanilla armor/hand slot index to the equipment slot it names.
const fn equipment_slot(mojang_slot: usize) -> Option<EquipmentSlot> {
    match mojang_slot {
        98 => Some(EquipmentSlot::MAIN_HAND),
        99 => Some(EquipmentSlot::OFF_HAND),
        100 => Some(EquipmentSlot::FEET),
        101 => Some(EquipmentSlot::LEGS),
        102 => Some(EquipmentSlot::CHEST),
        103 => Some(EquipmentSlot::HEAD),
        105 => Some(EquipmentSlot::BODY),
        106 => Some(EquipmentSlot::SADDLE),
        _ => None,
    }
}

/// Reads the stack in a vanilla slot index of an entity, or `None` if it has no such slot.
pub fn read_entity_slot(target: &Arc<dyn EntityBase>, mojang_slot: usize) -> Option<ItemStack> {
    if let Some(player) = target.get_player() {
        if (200..=226).contains(&mojang_slot) {
            let ender_slot = mojang_slot - 200;
            return (ender_slot < player.ender_chest_inventory.size())
                .then(|| player.ender_chest_inventory.get_stack(ender_slot));
        }
        let inventory = player.inventory();
        let slot = match mojang_slot {
            98 => inventory.get_selected_slot() as usize,
            99 => 40,
            100 => 36,
            101 => 37,
            102 => 38,
            103 => 39,
            0..=35 => mojang_slot,
            _ => return None,
        };
        return (slot < inventory.size()).then(|| inventory.get_stack(slot));
    }
    let living = target.get_living_entity()?;
    let Some(eq) = equipment_slot(mojang_slot) else {
        return target.get_mob()?.get_inventory_slot(mojang_slot);
    };
    Some(
        living
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&eq),
    )
}

/// Reads the stack in a slot of a container block, or `None` if it isn't a container slot.
pub fn read_block_slot(world: &World, pos: &BlockPos, slot: usize) -> Option<ItemStack> {
    let inventory = world.get_block_entity(pos)?.get_inventory()?;
    (slot < inventory.size()).then(|| inventory.get_stack(slot))
}

fn get_modifier(context: &CommandContext) -> Result<Vec<DynamicLootFunction>, CommandSyntaxError> {
    let server = context.source.server.as_ref();
    let (value, name) = match ItemModifierArgumentType::get(context, "modifier")? {
        ItemModifier::Inline(tag) => (nbt_tag_to_json(tag), "inline item modifier".to_string()),
        ItemModifier::Reference(id) => {
            let name = id.to_string();
            let value = server
                .and_then(|server| server.datapack_manager.get_item_modifier(&name))
                .ok_or_else(|| {
                    ERROR_UNKNOWN_MODIFIER.create_without_context(
                        TextComponent::text(name.clone()),
                        TextComponent::text("minecraft:item_modifier"),
                    )
                })?;
            (value, name)
        }
    };
    parse_item_modifier(&value, &|_| None).ok_or_else(|| {
        ERROR_INVALID_MODIFIER.create_without_context(TextComponent::text(format!(
            "Invalid or unsupported function in {name}"
        )))
    })
}

fn modify_stack(context: &CommandContext, stack: &mut ItemStack, modifier: &[DynamicLootFunction]) {
    let params = LootContextParameters {
        world: context.source.world.as_deref(),
        this_entity: context.source.entity.as_deref(),
        position: Some(context.source.position),
        world_time: context.source.world().level_info.load().day_time as u64,
        ..Default::default()
    };
    apply_item_modifier(stack, modifier, &params);
}

/// Where `item replace ... from` copies its stack from.
#[derive(Clone, Copy)]
enum ItemSource {
    FromBlock { modified: bool },
    FromEntity { modified: bool },
}

impl ItemSource {
    fn stack(self, context: &CommandContext) -> Result<ItemStack, CommandSyntaxError> {
        let (mut stack, modified) = match self {
            Self::FromBlock { modified } => {
                let pos = BlockPosArgumentType::get_loaded_block_pos(context, "source")?;
                let slot = SlotArgumentType::get(context, "sourceSlot")?;
                let stack =
                    read_block_slot(context.source.world(), &pos, slot).ok_or_else(|| {
                        ERROR_NO_SUCH_SLOT
                            .create_without_context(TextComponent::text(slot.to_string()))
                    })?;
                (stack, modified)
            }
            Self::FromEntity { modified } => {
                let entity = EntityArgumentType::get_entity(context, "source")?;
                let slot = SlotArgumentType::get(context, "sourceSlot")?;
                let stack = read_entity_slot(&entity, slot).ok_or_else(|| {
                    ERROR_NO_SUCH_SLOT.create_without_context(TextComponent::text(slot.to_string()))
                })?;
                (stack, modified)
            }
        };
        if modified {
            modify_stack(context, &mut stack, &get_modifier(context)?);
        }
        Ok(stack)
    }
}

/// `item replace entity <targets> <slot> from ...`.
struct EntityCopyExecutor(ItemSource);

impl CommandExecutor for EntityCopyExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let targets = EntityArgumentType::get_entities(context, "targets")?;
        let slot = SlotArgumentType::get(context, "slot")?;
        let stack = self.0.stack(context)?;
        let count = targets
            .iter()
            .filter(|target| write_entity_slot(target, slot, &stack))
            .count() as i32;
        if count == 0 {
            return Err(
                ERROR_NO_SUCH_SLOT.create_without_context(TextComponent::text(slot.to_string()))
            );
        }
        Ok(count)
    }
}

/// `item replace block <pos> <slot> from ...`.
struct BlockCopyExecutor(ItemSource);

impl CommandExecutor for BlockCopyExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let pos = BlockPosArgumentType::get_loaded_block_pos(context, "pos")?;
        let slot = SlotArgumentType::get(context, "slot")?;
        let stack = self.0.stack(context)?;
        set_block_slot(context, &pos, slot, |_| stack)
    }
}

/// Replaces a container block's slot with `update(current)`.
fn set_block_slot(
    context: &CommandContext,
    pos: &BlockPos,
    slot: usize,
    update: impl FnOnce(ItemStack) -> ItemStack,
) -> CommandExecutorResult {
    let inventory = context
        .source
        .world()
        .get_block_entity(pos)
        .and_then(crate::block::entities::BlockEntity::get_inventory)
        .ok_or_else(|| {
            ERROR_NOT_CONTAINER.create_without_context(
                TextComponent::text(pos.0.x.to_string()),
                TextComponent::text(pos.0.y.to_string()),
                TextComponent::text(pos.0.z.to_string()),
            )
        })?;
    if slot >= inventory.size() {
        return Err(
            ERROR_NO_SUCH_SLOT.create_without_context(TextComponent::text(slot.to_string()))
        );
    }
    inventory.set_stack(slot, update(inventory.get_stack(slot)));
    Ok(1)
}

/// `item modify entity <targets> <slot> <modifier>`.
struct EntityModifyExecutor;

impl CommandExecutor for EntityModifyExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let targets = EntityArgumentType::get_entities(context, "targets")?;
        let slot = SlotArgumentType::get(context, "slot")?;
        let modifier = get_modifier(context)?;
        let mut count = 0;
        for target in &targets {
            if let Some(mut stack) = read_entity_slot(target, slot) {
                modify_stack(context, &mut stack, &modifier);
                if write_entity_slot(target, slot, &stack) {
                    count += 1;
                }
            }
        }
        if count == 0 {
            return Err(
                ERROR_NO_SUCH_SLOT.create_without_context(TextComponent::text(slot.to_string()))
            );
        }
        Ok(count)
    }
}

/// `item modify block <pos> <slot> <modifier>`.
struct BlockModifyExecutor;

impl CommandExecutor for BlockModifyExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let pos = BlockPosArgumentType::get_loaded_block_pos(context, "pos")?;
        let slot = SlotArgumentType::get(context, "slot")?;
        let modifier = get_modifier(context)?;
        set_block_slot(context, &pos, slot, |mut stack| {
            modify_stack(context, &mut stack, &modifier);
            stack
        })
    }
}

/// `from block <source> <sourceSlot> [<modifier>]` / `from entity ...`.
fn from_node<E: CommandExecutor + 'static>(make: fn(ItemSource) -> E) -> LiteralArgumentBuilder {
    literal("from")
        .then(
            literal("block").then(
                argument("source", BlockPosArgumentType).then(
                    argument("sourceSlot", target_slot())
                        .executes(make(ItemSource::FromBlock { modified: false }))
                        .then(
                            argument("modifier", ItemModifierArgumentType)
                                .executes(make(ItemSource::FromBlock { modified: true })),
                        ),
                ),
            ),
        )
        .then(
            literal("entity").then(
                argument("source", EntityArgumentType::Entity).then(
                    argument("sourceSlot", target_slot())
                        .executes(make(ItemSource::FromEntity { modified: false }))
                        .then(
                            argument("modifier", ItemModifierArgumentType)
                                .executes(make(ItemSource::FromEntity { modified: true })),
                        ),
                ),
            ),
        )
}

/// Writes `item_stack` into the vanilla slot index of an entity, returning whether the
/// entity has that slot.
pub fn write_entity_slot(
    target: &Arc<dyn EntityBase>,
    mojang_slot: usize,
    item_stack: &ItemStack,
) -> bool {
    if let Some(player) = target.get_player() {
        if let Some(player_arc) = player.world().get_player_by_uuid(player.gameprofile.id) {
            if (200..=226).contains(&mojang_slot) {
                let ender_slot = mojang_slot - 200;
                if ender_slot < player.ender_chest_inventory.size() {
                    player_arc
                        .ender_chest_inventory
                        .set_stack(ender_slot, item_stack.clone());
                    return true;
                }
            } else {
                let inventory = player.inventory();
                let mapped_slot = if mojang_slot == 98 {
                    Some(inventory.get_selected_slot() as usize)
                } else if mojang_slot == 99 {
                    Some(40)
                } else if mojang_slot == 100 {
                    Some(36)
                } else if mojang_slot == 101 {
                    Some(37)
                } else if mojang_slot == 102 {
                    Some(38)
                } else if mojang_slot == 103 {
                    Some(39)
                } else if mojang_slot <= 35 {
                    Some(mojang_slot)
                } else {
                    None
                };

                if let Some(slot) = mapped_slot
                    && slot < inventory.size()
                {
                    player_arc.inventory().set_stack(slot, item_stack.clone());

                    let stack_serializer = ItemStackSerializer::from(item_stack.clone());
                    let packet = CSetContainerSlot::new(0, 0, slot as i16, &stack_serializer);
                    player_arc.enqueue_slot_packet(&packet, None, 0);

                    let eq_slot = if slot == 36 {
                        Some(EquipmentSlot::FEET)
                    } else if slot == 37 {
                        Some(EquipmentSlot::LEGS)
                    } else if slot == 38 {
                        Some(EquipmentSlot::CHEST)
                    } else if slot == 39 {
                        Some(EquipmentSlot::HEAD)
                    } else if slot == 40 {
                        Some(EquipmentSlot::OFF_HAND)
                    } else if slot == inventory.get_selected_slot() as usize {
                        Some(EquipmentSlot::MAIN_HAND)
                    } else {
                        None
                    };

                    if let Some(eq) = eq_slot {
                        player
                            .living_entity
                            .send_equipment_changes(&[(eq, item_stack.clone())]);
                    }

                    return true;
                }
            }
        }
    } else if let Some(living) = target.get_living_entity() {
        if let Some(eq) = equipment_slot(mojang_slot) {
            living
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .put(&eq, item_stack.clone());
            living.send_equipment_changes(&[(eq, item_stack.clone())]);
            return true;
        }
        return target
            .get_mob()
            .is_some_and(|mob| mob.set_inventory_slot(mojang_slot, item_stack.clone()));
    }
    false
}

const fn target_slot() -> ClientParsed<SlotArgumentType> {
    ClientParsed::new(
        SlotArgumentType,
        JavaClientArgumentType::SlotSource {
            context: context_key_set::COMMAND_SLOT_SOURCE,
        },
    )
}

fn block_item_node() -> RequiredArgumentBuilder {
    argument("item", ItemStackArgumentType)
        .executes(BlockReplaceExecutor { has_count: false })
        .then(
            argument("count", IntegerArgumentType::new(1, 99))
                .executes(BlockReplaceExecutor { has_count: true }),
        )
}

fn entity_item_node() -> RequiredArgumentBuilder {
    argument("item", ItemStackArgumentType)
        .executes(EntityReplaceExecutor { has_count: false })
        .then(
            argument("count", IntegerArgumentType::new(1, 99))
                .executes(EntityReplaceExecutor { has_count: true }),
        )
}

pub fn register(dispatcher: &mut CommandDispatcher, registry: &PermissionRegistry) {
    registry.register_permission_or_panic(Permission::new(
        PERMISSION,
        DESCRIPTION,
        PermissionDefault::Op(PermissionLvl::Two),
    ));

    let block_node = literal("block").then(
        argument("pos", BlockPosArgumentType).then(
            argument("slot", target_slot())
                .then(literal("with").then(block_item_node()))
                .then(from_node(BlockCopyExecutor)),
        ),
    );

    let entity_node = literal("entity").then(
        argument("targets", EntityArgumentType::Entities).then(
            argument("slot", target_slot())
                .then(literal("with").then(entity_item_node()))
                .then(from_node(EntityCopyExecutor)),
        ),
    );

    let modify_node = literal("modify")
        .then(literal("block").then(
            argument("pos", BlockPosArgumentType).then(argument("slot", target_slot()).then(
                argument("modifier", ItemModifierArgumentType).executes(BlockModifyExecutor),
            )),
        ))
        .then(
            literal("entity").then(argument("targets", EntityArgumentType::Entities).then(
                argument("slot", target_slot()).then(
                    argument("modifier", ItemModifierArgumentType).executes(EntityModifyExecutor),
                ),
            )),
        );

    dispatcher.register(
        command("item", DESCRIPTION)
            .requires(PERMISSION)
            .then(literal("replace").then(block_node).then(entity_node))
            .then(modify_node),
    );
}
