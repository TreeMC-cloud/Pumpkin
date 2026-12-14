use std::sync::atomic::Ordering;

use pumpkin_data::translation;
use pumpkin_protocol::java::client::play::WaypointIcon;
use pumpkin_util::PermissionLvl;
use pumpkin_util::permission::{Permission, PermissionDefault, PermissionRegistry};
use pumpkin_util::text::{TextComponent, click::ClickEvent, color::RGBColor, hover::HoverEvent};

use crate::command::argument_builder::{ArgumentBuilder, argument, command, literal};
use crate::command::argument_types::entity::EntityArgumentType;
use crate::command::argument_types::hex_color::HexColorArgumentType;
use crate::command::argument_types::identifier::IdentifierArgumentType;
use crate::command::argument_types::team_color::TeamColorArgumentType;
use crate::command::context::command_context::CommandContext;
use crate::command::errors::{
    command_syntax_error::CommandSyntaxError, error_types::CommandErrorType,
};
use crate::command::node::dispatcher::CommandDispatcher;
use crate::command::node::{CommandExecutor, CommandExecutorResult};
use crate::world::waypoint::{MAX_STYLE_LENGTH, WaypointAppearance};

const DESCRIPTION: &str = "List or modify waypoints.";
const PERMISSION: &str = "minecraft:command.waypoint";

struct ListExecutor;

impl CommandExecutor for ListExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let world = context.source.world();
        let dimension = world.dimension.minecraft_name.to_string();

        let waypoints = world.with_waypoints(|waypoints, _| waypoints.transmitters());
        let count = waypoints.len();
        if count == 0 {
            context.source.send_feedback(
                TextComponent::translate(
                    translation::java::COMMANDS_WAYPOINT_LIST_EMPTY,
                    [TextComponent::text(dimension)],
                ),
                false,
            );
            return Ok(0);
        }
        let names = waypoints.iter().map(|entity| {
            let pos = entity.get_entity().block_pos.load().0;
            let suggestion = format!(
                "/execute in {dimension} run tp @s {} {} {}",
                pos.x, pos.y, pos.z
            );
            let color = entity
                .get_living_entity()
                .and_then(|living| {
                    living
                        .waypoint_appearance
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .color
                })
                .unwrap_or(RGBColor::new(255, 255, 255));
            entity
                .get_display_name()
                .click_event(ClickEvent::SuggestCommand {
                    command: suggestion.into(),
                })
                .hover_event(HoverEvent::show_text(TextComponent::translate(
                    translation::java::CHAT_COORDINATES_TOOLTIP,
                    [],
                )))
                .color_rgb(color)
        });
        let names = names
            .enumerate()
            .fold(TextComponent::empty(), |list, (index, name)| {
                let list = if index == 0 {
                    list
                } else {
                    list.add_child(TextComponent::text(", "))
                };
                list.add_child(name)
            });
        context.source.send_feedback(
            TextComponent::translate(
                translation::java::COMMANDS_WAYPOINT_LIST_SUCCESS,
                [
                    TextComponent::text(count.to_string()),
                    TextComponent::text(dimension),
                    names,
                ],
            ),
            false,
        );
        Ok(count as i32)
    }
}

enum ColorAction {
    Named,
    Hex,
    Reset,
}

struct ColorExecutor(ColorAction);

impl CommandExecutor for ColorExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let (color, feedback) = match self.0 {
            ColorAction::Named => {
                let color = TeamColorArgumentType::get(context, "color")?;
                (
                    Some(color.to_rgb()),
                    pumpkin_macros::translate_cross!(
                        translation::java::COMMANDS_WAYPOINT_MODIFY_COLOR,
                        translation::java::COMMANDS_WAYPOINT_MODIFY_COLOR,
                        TextComponent::text(color.name()).color_named(color)
                    ),
                )
            }
            ColorAction::Hex => {
                let rgb = HexColorArgumentType::get(context, "color")?;
                let hex_str = format!("{:02X}{:02X}{:02X}", rgb.red, rgb.green, rgb.blue);
                (
                    Some(rgb),
                    pumpkin_macros::translate_cross!(
                        translation::java::COMMANDS_WAYPOINT_MODIFY_COLOR,
                        translation::java::COMMANDS_WAYPOINT_MODIFY_COLOR,
                        TextComponent::text(hex_str).color_rgb(rgb)
                    ),
                )
            }
            ColorAction::Reset => (
                None,
                pumpkin_macros::translate_cross!(
                    translation::java::COMMANDS_WAYPOINT_MODIFY_COLOR_RESET,
                    translation::java::COMMANDS_WAYPOINT_MODIFY_COLOR_RESET
                ),
            ),
        };

        modify_icon(context, |icon| icon.color = color)?;
        context.source.send_feedback(feedback, false);
        Ok(0)
    }
}

enum StyleAction {
    Set,
    Reset,
}

struct StyleExecutor(StyleAction);

impl CommandExecutor for StyleExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let style_owned = match self.0 {
            StyleAction::Set => {
                let style = IdentifierArgumentType::get(context, "style")?;
                let style = style.to_string();
                if style.len() > MAX_STYLE_LENGTH {
                    return Err(INVALID_STYLE.create_without_context());
                }
                (style != WaypointIcon::DEFAULT_STYLE).then_some(style)
            }
            StyleAction::Reset => None,
        };

        modify_icon(context, |icon| icon.style = style_owned)?;

        context.source.send_feedback(
            pumpkin_macros::translate_cross!(
                translation::java::COMMANDS_WAYPOINT_MODIFY_STYLE,
                translation::java::COMMANDS_WAYPOINT_MODIFY_STYLE
            ),
            false,
        );

        Ok(0)
    }
}

const INVALID_STYLE: CommandErrorType<0> = CommandErrorType::new(
    translation::java::ARGUMENT_ID_INVALID,
    translation::java::ARGUMENT_ID_INVALID,
);

const INVALID_WAYPOINT: CommandErrorType<0> = CommandErrorType::new(
    translation::java::ARGUMENT_WAYPOINT_INVALID,
    translation::java::ARGUMENT_WAYPOINT_INVALID,
);

fn modify_icon(
    context: &CommandContext,
    modify: impl FnOnce(&mut WaypointAppearance),
) -> Result<(), CommandSyntaxError> {
    let entity = EntityArgumentType::get_entity(context, "waypoint")?;
    let living = entity
        .get_living_entity()
        .ok_or_else(|| INVALID_WAYPOINT.create_without_context())?;
    let world = context.source.world();
    let color = entity.get_team().and_then(|team| team.color);
    world.with_waypoints(|manager, enabled| {
        // Team changes keep the color of a tracked entity current, `color` may be older.
        if !entity.get_entity().waypoint_tracked.load(Ordering::Relaxed) {
            entity.get_entity().waypoint_team_color.store(color);
        }
        manager.untrack_waypoint(entity.as_ref());
        modify(
            &mut living
                .waypoint_appearance
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        manager.track_waypoint(entity.clone(), enabled);
    });
    Ok(())
}

pub fn register(dispatcher: &mut CommandDispatcher, registry: &PermissionRegistry) {
    registry.register_permission_or_panic(Permission::new(
        PERMISSION,
        DESCRIPTION,
        PermissionDefault::Op(PermissionLvl::Two),
    ));

    let color_node = literal("color")
        .then(argument("color", TeamColorArgumentType).executes(ColorExecutor(ColorAction::Named)))
        .then(literal("hex").then(
            argument("color", HexColorArgumentType).executes(ColorExecutor(ColorAction::Hex)),
        ))
        .then(literal("reset").executes(ColorExecutor(ColorAction::Reset)));

    let style_node = literal("style")
        .then(literal("reset").executes(StyleExecutor(StyleAction::Reset)))
        .then(literal("set").then(
            argument("style", IdentifierArgumentType).executes(StyleExecutor(StyleAction::Set)),
        ));

    let modify_node = literal("modify").then(
        argument("waypoint", EntityArgumentType::Entity)
            .then(color_node)
            .then(style_node),
    );

    dispatcher.register(
        command("waypoint", DESCRIPTION)
            .requires(PERMISSION)
            .then(literal("list").executes(ListExecutor))
            .then(modify_node),
    );
}
