use std::borrow::Cow;

use crate::command::argument_types::{
    argument_type::ArgumentType, coordinates::block_pos::BlockPosArgumentType,
    nbt_path::NbtPathArgumentType,
};
use crate::command::commands::data::{
    BlockDataAccessor, DataAccessor, EntityDataAccessor, StorageDataAccessor,
};
use pumpkin_nbt::tag::NbtTag;
use pumpkin_util::math::position::BlockPos;

use pumpkin_protocol::NumberFormat;
use pumpkin_util::text::{
    ScoreContent, TextComponent, TextComponentBase, TextContent, hover::HoverEvent,
};

pub use pumpkin_command::argument_types::component::ComponentArgumentType;

use crate::command::{
    CommandSource, argument_types::entity::NOT_SINGLE_ENTITY_ERROR_TYPE,
    argument_types::entity_selector::parser::EntitySelectorParser,
    context::command_context::CommandContext, errors::command_syntax_error::CommandSyntaxError,
    string_reader::StringReader,
};
use crate::entity::EntityBase;

pub fn get_resolved(
    context: &CommandContext,
    argument: &str,
) -> Result<TextComponent, CommandSyntaxError> {
    let text = ComponentArgumentType::get(context, argument)?;
    resolve(
        text,
        context.source.as_ref(),
        context.source.entity.as_deref(),
    )
}

pub fn resolve(
    mut text: TextComponent,
    source: &CommandSource,
    recipient: Option<&dyn EntityBase>,
) -> Result<TextComponent, CommandSyntaxError> {
    resolve_contents(&mut text.0, source, recipient, 0)?;
    Ok(text)
}

const MAX_DEPTH: usize = 100;

fn resolve_contents(
    component: &mut TextComponentBase,
    source: &CommandSource,
    recipient: Option<&dyn EntityBase>,
    depth: usize,
) -> Result<(), CommandSyntaxError> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    for child in &mut component.extra {
        resolve_contents(child, source, recipient, depth + 1)?;
    }
    let mut resolved = Vec::new();
    match component.content.as_mut() {
        TextContent::Nbt {
            nbt,
            interpret,
            storage,
            entity,
            block,
        } => {
            for tag in resolve_nbt(
                nbt,
                storage.as_deref(),
                entity.as_deref(),
                block.as_deref(),
                source,
            ) {
                let mut text = if *interpret {
                    if let NbtTag::String(value) = &tag {
                        serde_json::from_str::<TextComponent>(value)
                            .unwrap_or_else(|_| TextComponent::text(value.to_string()))
                    } else if let Ok(text) = TextComponent::try_from_nbt(&tag) {
                        text
                    } else {
                        continue;
                    }
                } else if let NbtTag::String(value) = tag {
                    TextComponent::text(value.to_string())
                } else {
                    TextComponent::text(tag.to_string())
                };
                if *interpret {
                    resolve_contents(&mut text.0, source, recipient, depth + 1)?;
                }
                if !resolved.is_empty() {
                    resolved.push(TextComponent::text(", ").0);
                }
                resolved.push(text.0);
            }
            *component.content = TextContent::Text {
                text: Cow::Borrowed(""),
            };
        }
        TextContent::EntityNames {
            selector,
            separator,
        } => {
            for entity in find_entities(selector, source) {
                if !resolved.is_empty() {
                    resolved.push(
                        TextComponent::text(separator.as_deref().unwrap_or(", ").to_owned()).0,
                    );
                }
                resolved.push(entity.get_display_name().0);
            }
            *component.content = TextContent::Text {
                text: Cow::Borrowed(""),
            };
        }
        TextContent::Score { score } => {
            let resolved = lookup(score, source, recipient)?.0;
            *component.content = TextContent::Text {
                text: Cow::Borrowed(""),
            };
            component.extra.insert(0, resolved);
        }
        TextContent::Translate { with, .. } | TextContent::Custom { with, .. } => {
            for child in with {
                resolve_contents(child, source, recipient, depth + 1)?;
            }
        }
        _ => {}
    }
    component.extra.splice(0..0, resolved);
    let names = match component.style.hover_event.as_mut() {
        Some(HoverEvent::ShowText { value }) => Some(value),
        Some(HoverEvent::ShowEntity { name, .. }) => name.as_mut(),
        _ => None,
    };
    if let Some(names) = names {
        for child in names {
            resolve_contents(child, source, recipient, depth + 1)?;
        }
    }
    Ok(())
}

fn lookup(
    score: &ScoreContent,
    source: &CommandSource,
    recipient: Option<&dyn EntityBase>,
) -> Result<TextComponent, CommandSyntaxError> {
    let Some(server) = source.server.as_ref() else {
        return Ok(TextComponent::empty());
    };
    let name = if score.name == "*" {
        recipient.map_or_else(|| score.name.clone(), EntityBase::get_scoreboard_name)
    } else if score.name.starts_with('@')
        && let Ok(selector) =
            EntitySelectorParser::new(&mut StringReader::new(&score.name), true).parse_and_consume()
    {
        match selector.find_entities(source)?.as_slice() {
            [] => score.name.clone(),
            [entity] => entity.get_scoreboard_name(),
            _ => return Err(NOT_SINGLE_ENTITY_ERROR_TYPE.create_without_context()),
        }
    } else {
        score.name.clone()
    };
    let scoreboard = server
        .scoreboard
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(value) = scoreboard.get_score(&name, &score.objective) else {
        return Ok(TextComponent::empty());
    };
    let format = value.number_format.as_ref().or_else(|| {
        scoreboard
            .get_objective(&score.objective)?
            .number_format
            .as_ref()
    });
    let number = || TextComponent::text(value.value.0.to_string());
    Ok(match format {
        Some(NumberFormat::Blank) => TextComponent::empty(),
        Some(NumberFormat::Fixed(text)) => text.clone(),
        Some(NumberFormat::Styled(style)) => {
            let mut text = number();
            (*text.0.style).clone_from(style);
            text
        }
        None => number(),
    })
}

fn find_entities(selector: &str, source: &CommandSource) -> Vec<std::sync::Arc<dyn EntityBase>> {
    EntitySelectorParser::new(&mut StringReader::new(selector), true)
        .parse_and_consume()
        .and_then(|selector| selector.find_entities(source))
        .unwrap_or_default()
}

fn resolve_nbt(
    path: &str,
    storage: Option<&str>,
    entity: Option<&str>,
    block: Option<&str>,
    source: &CommandSource,
) -> Vec<NbtTag> {
    let mut reader = StringReader::new(path);
    let Ok(path) = ArgumentType::<CommandSource>::parse(&NbtPathArgumentType, &mut reader) else {
        return Vec::new();
    };
    if reader.can_read_char() {
        return Vec::new();
    }
    let compounds = if let Some(storage) = storage {
        let Some(server) = source.server.clone() else {
            return Vec::new();
        };
        let id = if storage.contains(':') {
            storage.to_string()
        } else {
            format!("minecraft:{storage}")
        };
        StorageDataAccessor::new(id, server)
            .get_data()
            .into_iter()
            .collect()
    } else if let Some(selector) = entity {
        find_entities(selector, source)
            .into_iter()
            .filter_map(|entity| EntityDataAccessor::new(entity).get_data().ok())
            .collect()
    } else if let (Some(block), Some(world)) = (block, source.world.as_ref()) {
        let mut reader = StringReader::new(block);
        let Ok(coordinates) =
            ArgumentType::<CommandSource>::parse(&BlockPosArgumentType, &mut reader)
        else {
            return Vec::new();
        };
        if reader.can_read_char() {
            return Vec::new();
        }
        let pos = BlockPos::floored_v(coordinates.resolve(source));
        BlockDataAccessor::new(pos, world.clone())
            .and_then(|accessor| accessor.get_data())
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    compounds
        .into_iter()
        .flat_map(|compound| path.get(&NbtTag::Compound(compound)).unwrap_or_default())
        .collect()
}
