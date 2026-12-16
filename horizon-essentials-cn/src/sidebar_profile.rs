use crate::sidebar_art::{Art, Builder as ArtBuilder};

pub(crate) const MAX_LINES: usize = 15;
const MAX_TITLE_CHARS: usize = 48;
const MAX_LINE_CHARS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Ping,
    X,
    Y,
    Z,
    Online,
    Maximum,
    Balance,
}

impl Field {
    fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "player_name" => Self::Name,
            "player_ping" => Self::Ping,
            "player_x" => Self::X,
            "player_y" => Self::Y,
            "player_z" => Self::Z,
            "server_online" => Self::Online,
            "server_max_players" => Self::Maximum,
            "eco_balance" | "vault_balance" => Self::Balance,
            _ => return None,
        })
    }

    fn value<'a>(self, values: &Values<'a>) -> &'a str {
        match self {
            Self::Name => values.name,
            Self::Ping => values.ping,
            Self::X => values.x,
            Self::Y => values.y,
            Self::Z => values.z,
            Self::Online => values.online,
            Self::Maximum => values.maximum,
            Self::Balance => values.balance,
        }
    }
}

pub(crate) struct Values<'a> {
    pub(crate) name: &'a str,
    pub(crate) ping: &'a str,
    pub(crate) x: &'a str,
    pub(crate) y: &'a str,
    pub(crate) z: &'a str,
    pub(crate) online: &'a str,
    pub(crate) maximum: &'a str,
    pub(crate) balance: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    Variable(Field),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Template(Vec<Part>);

impl Template {
    fn parse(template: &str) -> Result<Self, Error> {
        let mut parts = Vec::new();
        let mut start = 0;
        let mut tail = template;
        while let Some(index) = tail.find('%') {
            let offset = start + index;
            if offset > start {
                parts.push(Part::Literal(template[start..offset].to_owned()));
            }
            let after = &template[offset + 1..];
            if after.starts_with('%') {
                parts.push(Part::Literal("%".to_owned()));
                start = offset + 2;
            } else {
                let (key, _) = after.split_once('%').ok_or(Error::UnclosedPlaceholder)?;
                let field = Field::parse(key).ok_or(Error::UnknownPlaceholder)?;
                parts.push(Part::Variable(field));
                start = offset + key.len() + 2;
            }
            tail = &template[start..];
        }
        if !tail.is_empty() {
            parts.push(Part::Literal(tail.to_owned()));
        }
        Ok(Self(parts))
    }

    pub(crate) fn render(&self, values: &Values<'_>) -> String {
        let mut out = String::new();
        for part in &self.0 {
            out.push_str(match part {
                Part::Literal(literal) => literal,
                Part::Variable(field) => field.value(values),
            });
        }
        out
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    DuplicateSetting,
    InvalidSwitch,
    Empty,
    TooLong,
    UnsafeChar,
    UnknownPlaceholder,
    UnclosedPlaceholder,
    InvalidColumns,
    TooManyRows,
    MissingTitle,
    MissingRows,
    GraphicOptions,
}

fn validate(value: &str, limit: usize) -> Result<(), Error> {
    if value.is_empty() {
        return Err(Error::Empty);
    }
    if value.chars().count() > limit {
        return Err(Error::TooLong);
    }
    if value.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '§' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                    | '\u{e000}'..='\u{f8ff}'
                    | '\u{f0000}'..='\u{ffffd}'
                    | '\u{100000}'..='\u{10fffd}'
            )
    }) {
        return Err(Error::UnsafeChar);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) left: Template,
    pub(crate) right: Option<Template>,
}

impl Row {
    fn parse(value: &str) -> Result<Self, Error> {
        let value = value.trim();
        validate(value, MAX_LINE_CHARS)?;
        let (left, right) = match value.split_once('|') {
            Some((left, right))
                if !left.trim().is_empty() && !right.trim().is_empty() && !right.contains('|') =>
            {
                (left.trim(), Some(Template::parse(right.trim())?))
            }
            Some(_) => return Err(Error::InvalidColumns),
            None => (value, None),
        };
        Ok(Self {
            left: Template::parse(left)?,
            right,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Profile {
    pub(crate) title: Template,
    pub(crate) rows: Vec<Row>,
    pub(crate) art: Option<Art>,
}

#[derive(Default)]
pub(crate) struct Builder {
    enabled: Option<bool>,
    title: Option<Template>,
    rows: Vec<Row>,
    art: ArtBuilder,
}

impl Builder {
    /// Returns false for keys owned by the existing menu config.
    pub(crate) fn setting(&mut self, key: &str, value: &str) -> Result<bool, Error> {
        let value = value.trim();
        if self
            .art
            .setting(key, value)
            .map_err(|_| Error::GraphicOptions)?
        {
            return Ok(true);
        }
        match key {
            "sidebar_custom" => {
                if self.enabled.is_some() {
                    return Err(Error::DuplicateSetting);
                }
                self.enabled = Some(match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(Error::InvalidSwitch),
                });
            }
            "sidebar_title" => {
                if self.title.is_some() {
                    return Err(Error::DuplicateSetting);
                }
                validate(value, MAX_TITLE_CHARS)?;
                self.title = Some(Template::parse(value)?);
            }
            "sidebar_line" => {
                if self.rows.len() >= MAX_LINES {
                    return Err(Error::TooManyRows);
                }
                self.rows.push(Row::parse(value)?);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(crate) fn finish(self) -> Result<Option<Profile>, Error> {
        if self.enabled != Some(true) {
            return Ok(None);
        }
        let title = self.title.ok_or(Error::MissingTitle)?;
        if self.rows.is_empty() {
            return Err(Error::MissingRows);
        }
        let art = self
            .art
            .finish(self.rows.len())
            .map_err(|_| Error::GraphicOptions)?;
        Ok(Some(Profile {
            title,
            rows: self.rows,
            art,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player() -> Values<'static> {
        Values {
            name: "Traveler",
            ping: "38",
            x: "1.5",
            y: "64.0",
            z: "-2.1",
            online: "8",
            maximum: "25",
            balance: "72",
        }
    }

    #[test]
    fn legacy_menu_keys_and_default_state_do_not_enable_the_profile() {
        let mut b = Builder::default();
        assert_eq!(b.setting("title", "地图"), Ok(false));
        b.setting("sidebar_title", "生存指南").unwrap();
        b.setting("sidebar_line", "金币 | %eco_balance%").unwrap();
        assert_eq!(b.finish(), Ok(None));
    }

    #[test]
    fn enabling_requires_configuration_and_disabling_keeps_the_original_mode() {
        let mut b = Builder::default();
        b.setting("sidebar_custom", "true").unwrap();
        assert_eq!(b.finish(), Err(Error::MissingTitle));
        let mut b = Builder::default();
        b.setting("sidebar_title", "生存").unwrap();
        b.setting("sidebar_custom", "true").unwrap();
        assert_eq!(b.finish(), Err(Error::MissingRows));
        let mut b = Builder::default();
        b.setting("sidebar_title", "生存").unwrap();
        b.setting("sidebar_custom", "false").unwrap();
        assert_eq!(b.finish(), Ok(None));
    }

    #[test]
    fn two_column_and_single_column_rows_render_the_same_per_player_snapshot() {
        let mut b = Builder::default();
        b.setting("sidebar_custom", "true").unwrap();
        b.setting("sidebar_title", "%player_name% · 生存").unwrap();
        b.setting("sidebar_line", "金币 | %eco_balance% 币")
            .unwrap();
        b.setting("sidebar_line", "在线 %server_online%/%server_max_players%")
            .unwrap();
        b.setting("sidebar_line", "%player_x%, %player_y%, %player_z%")
            .unwrap();
        let p = b.finish().unwrap().unwrap();
        let v = player();
        assert_eq!(p.title.render(&v), "Traveler · 生存");
        assert_eq!(p.rows[0].left.render(&v), "金币");
        assert_eq!(p.rows[0].right.as_ref().unwrap().render(&v), "72 币");
        assert_eq!(p.rows[1].left.render(&v), "在线 8/25");
        assert!(p.rows[1].right.is_none());
        assert_eq!(p.rows[2].left.render(&v), "1.5, 64.0, -2.1");
    }

    #[test]
    fn variables_are_not_reparsed_and_a_percent_can_be_escaped() {
        let t = Template::parse("%player_name% | %% | %player_ping%ms | %vault_balance%").unwrap();
        let mut v = player();
        v.name = "%eco_balance%";
        assert_eq!(t.render(&v), "%eco_balance% | % | 38ms | 72");
    }

    #[test]
    fn rejects_dangling_or_unknown_variables_and_unsafe_layout() {
        let mut b = Builder::default();
        assert_eq!(
            b.setting("sidebar_line", "问好 %world%"),
            Err(Error::UnknownPlaceholder)
        );
        assert_eq!(
            b.setting("sidebar_line", "延迟 %player_ping"),
            Err(Error::UnclosedPlaceholder)
        );
        assert_eq!(
            b.setting("sidebar_line", "一 | 二 | 三"),
            Err(Error::InvalidColumns)
        );
        assert_eq!(
            b.setting("sidebar_line", "一 |"),
            Err(Error::InvalidColumns)
        );
        assert_eq!(b.setting("sidebar_title", "§a生存"), Err(Error::UnsafeChar));
        assert_eq!(
            b.setting("sidebar_title", "\u{202e}生存"),
            Err(Error::UnsafeChar)
        );
        assert_eq!(
            b.setting("sidebar_title", &"中".repeat(49)),
            Err(Error::TooLong)
        );
        assert_eq!(b.setting("sidebar_custom", "1"), Err(Error::InvalidSwitch));
        assert_eq!(b.setting("sidebar_custom", "true"), Ok(true));
        assert_eq!(
            b.setting("sidebar_custom", "false"),
            Err(Error::DuplicateSetting)
        );
    }

    #[test]
    fn keeps_exactly_fifteen_rows_at_the_vanilla_limit() {
        let mut b = Builder::default();
        b.setting("sidebar_custom", "true").unwrap();
        b.setting("sidebar_title", "标题").unwrap();
        for i in 1..=MAX_LINES {
            b.setting("sidebar_line", &format!("栏目 {i}")).unwrap();
        }
        assert_eq!(
            b.setting("sidebar_line", "额外一行"),
            Err(Error::TooManyRows)
        );
        assert_eq!(b.finish().unwrap().unwrap().rows.len(), 15);
    }
}
