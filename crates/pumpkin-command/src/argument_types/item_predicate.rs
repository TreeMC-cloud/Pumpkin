use pumpkin_data::data_component::DataComponent;
use pumpkin_data::data_component_impl::{CustomDataImpl, DataComponentImpl, read_data};
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{RegistryKey, get_tag_ids};
use pumpkin_data::translation;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_nbt::tag::NbtTag;
use pumpkin_util::identifier::Identifier;
use pumpkin_util::text::TextComponent;

use crate::argument_types::FromStringReader;
use crate::argument_types::item::{ERROR_MALFORMED_COMPONENT, ERROR_UNKNOWN_COMPONENT};
use crate::argument_types::nbt_path::compare_nbt;
use crate::snbt::SnbtParser;

use crate::argument_types::argument_type::{ArgumentType, JavaClientArgumentType};
use crate::context::command_context::CommandContext;
use crate::errors::command_syntax_error::CommandSyntaxError;
use crate::errors::error_types::CommandErrorType;
use crate::string_reader::StringReader;
use crate::suggestion::suggestions::{Suggestions, SuggestionsBuilder};

pub const ERROR_UNKNOWN_ITEM: CommandErrorType<1> = CommandErrorType::new(
    translation::java::ARGUMENT_ITEM_ID_INVALID,
    translation::java::ARGUMENT_ITEM_ID_INVALID,
);

pub const ERROR_UNKNOWN_TAG: CommandErrorType<1> = CommandErrorType::new(
    translation::java::ARGUMENTS_ITEM_TAG_UNKNOWN,
    translation::java::ARGUMENTS_ITEM_TAG_UNKNOWN,
);

pub const ERROR_UNKNOWN_PREDICATE: CommandErrorType<1> = CommandErrorType::new(
    translation::java::ARGUMENTS_ITEM_PREDICATE_UNKNOWN,
    translation::java::ARGUMENTS_ITEM_PREDICATE_UNKNOWN,
);

pub const ERROR_MALFORMED_PREDICATE: CommandErrorType<2> = CommandErrorType::new(
    translation::java::ARGUMENTS_ITEM_PREDICATE_MALFORMED,
    translation::java::ARGUMENTS_ITEM_PREDICATE_MALFORMED,
);

const COUNT_ID: &str = "minecraft:count";

#[derive(Clone)]
pub enum ItemPredicate {
    Item(&'static Item),
    Tag(Vec<u16>),
    Any,
    /// A base predicate narrowed by `[...]`: one alternative of every entry has to match.
    Filtered(Box<Self>, Vec<Vec<ComponentTest>>),
}

/// One term of an item predicate's `[...]`.
#[derive(Clone)]
pub struct ComponentTest {
    negated: bool,
    check: ComponentCheck,
}

#[derive(Clone)]
enum ComponentCheck {
    /// `count` without a value, which every stack has.
    Always,
    /// The `count` pseudo component, an inclusive range.
    Count {
        min: i32,
        max: i32,
    },
    Present(DataComponent),
    Equals(Box<dyn DataComponentImpl>),
    /// `custom_data~{...}`
    CustomDataContains(NbtTag),
}

impl ComponentTest {
    fn test(&self, stack: &ItemStack) -> bool {
        let result = match &self.check {
            ComponentCheck::Always => true,
            ComponentCheck::Count { min, max } => {
                (*min..=*max).contains(&i32::from(stack.item_count))
            }
            ComponentCheck::Present(component) => stack.has_data_component(*component),
            ComponentCheck::Equals(expected) => stack
                .get_data_component_by_id(expected.get_self_enum())
                .is_some_and(|actual| expected.equal(actual)),
            ComponentCheck::CustomDataContains(expected) => {
                let data = stack
                    .get_data_component::<CustomDataImpl>()
                    .map_or_else(NbtCompound::new, |data| data.data.clone());
                compare_nbt(expected, &NbtTag::Compound(data))
            }
        };
        result != self.negated
    }
}

impl ItemPredicate {
    #[must_use]
    pub fn test(&self, stack: &ItemStack) -> bool {
        match self {
            Self::Any => true,
            Self::Item(item) => stack.get_item().id == item.id,
            Self::Tag(tag) => tag.contains(&stack.get_item().id),
            Self::Filtered(base, tests) => {
                base.test(stack)
                    && tests
                        .iter()
                        .all(|alternatives| alternatives.iter().any(|test| test.test(stack)))
            }
        }
    }
}

pub struct ItemPredicateArgumentType;

impl<S: crate::source::CommandSource> ArgumentType<S> for ItemPredicateArgumentType {
    type Item = ItemPredicate;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Item, CommandSyntaxError> {
        if reader.peek() == Some('#') {
            reader.skip();
            let start = reader.cursor();
            while let Some(c) = reader.peek() {
                if c.is_alphanumeric() || c == '_' || c == ':' || c == '/' || c == '.' || c == '-' {
                    reader.skip();
                } else {
                    break;
                }
            }
            let tag_str = &reader.string()[start..reader.cursor()];
            let normalized = if tag_str.contains(':') {
                tag_str.to_string()
            } else {
                format!("minecraft:{tag_str}")
            };
            let stripped = normalized.strip_prefix("minecraft:").unwrap_or(&normalized);

            let tag_ids = get_tag_ids(RegistryKey::Item, &normalized)
                .or_else(|| get_tag_ids(RegistryKey::Item, stripped));

            let items = match tag_ids {
                Some(ids) => ids.to_vec(),
                None => {
                    return Err(ERROR_UNKNOWN_TAG.create(reader, TextComponent::text(normalized)));
                }
            };

            with_components(ItemPredicate::Tag(items), reader)
        } else {
            let start = reader.cursor();
            while let Some(c) = reader.peek() {
                if c.is_alphanumeric()
                    || c == '_'
                    || c == ':'
                    || c == '/'
                    || c == '.'
                    || c == '-'
                    || c == '*'
                {
                    reader.skip();
                } else {
                    break;
                }
            }
            let item_str = &reader.string()[start..reader.cursor()];
            if item_str == "*" {
                return with_components(ItemPredicate::Any, reader);
            }

            let normalized = if item_str.contains(':') {
                item_str.to_string()
            } else {
                format!("minecraft:{item_str}")
            };
            let stripped = normalized.strip_prefix("minecraft:").unwrap_or(&normalized);

            let item = Item::from_registry_key(&normalized)
                .or_else(|| Item::from_registry_key(stripped))
                .ok_or_else(|| {
                    ERROR_UNKNOWN_ITEM.create(reader, TextComponent::text(normalized))
                })?;

            with_components(ItemPredicate::Item(item), reader)
        }
    }

    fn client_side_parser(&self) -> JavaClientArgumentType {
        JavaClientArgumentType::ItemPredicate
    }

    fn examples(&self) -> Vec<String> {
        vec![
            "stick".to_string(),
            "minecraft:stick".to_string(),
            "#stick".to_string(),
            "#stick[custom_data~{foo:bar}]".to_string(),
        ]
    }

    fn list_suggestions(
        &self,
        _context: &CommandContext<S>,
        builder: SuggestionsBuilder,
    ) -> Suggestions {
        builder.build()
    }
}

/// Parses the optional `[...]` after the base predicate: `,` separates terms that all have to
/// match, `|` separates alternatives.
fn with_components(
    base: ItemPredicate,
    reader: &mut StringReader,
) -> Result<ItemPredicate, CommandSyntaxError> {
    if reader.peek() != Some('[') {
        return Ok(base);
    }
    reader.skip();
    reader.skip_whitespace();
    if reader.peek() == Some(']') {
        reader.skip();
        return Ok(base);
    }
    let mut conditions = Vec::new();
    loop {
        let mut alternatives = vec![parse_component_test(reader)?];
        while reader.peek() == Some('|') {
            reader.skip();
            alternatives.push(parse_component_test(reader)?);
        }
        conditions.push(alternatives);
        if reader.peek() != Some(',') {
            break;
        }
        reader.skip();
    }
    reader.expect(']')?;
    Ok(ItemPredicate::Filtered(Box::new(base), conditions))
}

fn parse_component_test(reader: &mut StringReader) -> Result<ComponentTest, CommandSyntaxError> {
    reader.skip_whitespace();
    let negated = reader.peek() == Some('!');
    if negated {
        reader.skip();
        reader.skip_whitespace();
    }
    let start = reader.cursor();
    let id = Identifier::from_reader(reader)?.to_string();
    reader.skip_whitespace();
    let operator = reader.peek().filter(|c| matches!(c, '=' | '~'));
    let component = DataComponent::try_from_name(&id);
    if id != COUNT_ID && component.is_none() {
        reader.set_cursor(start);
        let error = if operator == Some('~') {
            &ERROR_UNKNOWN_PREDICATE
        } else {
            &ERROR_UNKNOWN_COMPONENT
        };
        return Err(error.create(reader, TextComponent::text(id)));
    }
    let Some(operator) = operator else {
        let check = component.map_or(ComponentCheck::Always, ComponentCheck::Present);
        return Ok(ComponentTest { negated, check });
    };
    reader.skip();
    reader.skip_whitespace();
    let value_start = reader.cursor();
    let tag = SnbtParser::parse_for_commands(reader)?;
    let check = match (component, operator) {
        (None, _) => count_range(&tag),
        (Some(component), '=') => read_data(component, &tag).map(ComponentCheck::Equals),
        (Some(DataComponent::CustomData), _) => {
            matches!(tag, NbtTag::Compound(_)).then_some(ComponentCheck::CustomDataContains(tag))
        }
        // The other `~` predicates aren't implemented.
        (Some(_), _) => None,
    };
    let Some(check) = check else {
        let value = reader.string()[value_start..reader.cursor()].to_string();
        reader.set_cursor(value_start);
        let error = if operator == '~' {
            &ERROR_MALFORMED_PREDICATE
        } else {
            &ERROR_MALFORMED_COMPONENT
        };
        return Err(error.create(reader, TextComponent::text(id), TextComponent::text(value)));
    };
    reader.skip_whitespace();
    Ok(ComponentTest { negated, check })
}

/// Vanilla `MinMaxBounds.Ints`: a number or `{min:..,max:..}`.
fn count_range(tag: &NbtTag) -> Option<ComponentCheck> {
    if let NbtTag::Compound(range) = tag {
        return Some(ComponentCheck::Count {
            min: range.get_numeric_int("min").unwrap_or(i32::MIN),
            max: range.get_numeric_int("max").unwrap_or(i32::MAX),
        });
    }
    let count = tag.extract_int()?;
    Some(ComponentCheck::Count {
        min: count,
        max: count,
    })
}

impl ItemPredicateArgumentType {
    pub fn get<S: crate::source::CommandSource>(
        context: &CommandContext<S>,
        name: &str,
    ) -> Result<ItemPredicate, CommandSyntaxError> {
        Ok(context.get_argument::<ItemPredicate>(name)?.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::DummySource;

    fn parse(input: &str) -> Result<ItemPredicate, CommandSyntaxError> {
        ArgumentType::<DummySource>::parse(
            &ItemPredicateArgumentType,
            &mut StringReader::new(input),
        )
    }

    #[test]
    fn component_filters_narrow_the_match() {
        let sword = ItemStack::new(1, &Item::DIAMOND_SWORD);
        let stone = ItemStack::new(3, &Item::STONE);
        for (input, sword_matches, stone_matches) in [
            ("*[damage]", true, false),
            ("*[!damage]", false, true),
            ("*[damage=0]", true, false),
            ("*[damage=5]", false, false),
            ("*[custom_data|custom_data]", false, false),
            ("*[custom_data|damage]", true, false),
            ("*[count=3]", false, true),
            ("*[count~{min:2},!damage]", false, true),
        ] {
            let predicate = parse(input).unwrap();
            assert_eq!(predicate.test(&sword), sword_matches, "{input} on a sword");
            assert_eq!(predicate.test(&stone), stone_matches, "{input} on stone");
        }
    }

    #[test]
    fn filters_that_cannot_be_evaluated_are_rejected() {
        for input in [
            "*[not_a_component]",
            "*[enchantments~[]]",
            "*[damage",
            "*[damage,]",
        ] {
            assert!(parse(input).is_err(), "{input}");
        }
    }
}
