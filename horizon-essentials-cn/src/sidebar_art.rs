pub(crate) const FONT: &str = "horizon_sidebar:ui";
pub(crate) const BADGE: char = '\u{e400}';
pub(crate) const SEPARATOR: char = '\u{e401}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowIcon {
    Online,
    Gold,
    Ping,
    Shortcut,
}

impl RowIcon {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "online" => Self::Online,
            "gold" => Self::Gold,
            "ping" => Self::Ping,
            "shortcut" => Self::Shortcut,
            _ => return None,
        })
    }

    pub(crate) const fn glyph(self) -> char {
        match self {
            Self::Online => '\u{e402}',
            Self::Gold => '\u{e403}',
            Self::Ping => '\u{e404}',
            Self::Shortcut => '\u{e405}',
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Art {
    pub(crate) sha1: String,
    pub(crate) badge: bool,
    pub(crate) separator: bool,
    pub(crate) icons: [Option<RowIcon>; 15],
}

impl Art {
    pub(crate) fn ready_for(&self, applied_pack_sha: Option<&str>) -> bool {
        applied_pack_sha == Some(self.sha1.as_str())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ArtError {
    BadSha,
    MissingSha,
    InvalidToggle,
    Duplicate,
    InvalidRow,
    InvalidIcon,
    TooManyRows,
}

#[derive(Default)]
pub(crate) struct Builder {
    sha1: Option<String>,
    badge: Option<bool>,
    separator: Option<bool>,
    icons: [Option<RowIcon>; 15],
}

fn set_switch(slot: &mut Option<bool>, value: &str) -> Result<(), ArtError> {
    if slot.is_some() {
        return Err(ArtError::Duplicate);
    }
    *slot = Some(match value {
        "true" => true,
        "false" => false,
        _ => return Err(ArtError::InvalidToggle),
    });
    Ok(())
}

impl Builder {
    pub(crate) fn setting(&mut self, key: &str, value: &str) -> Result<bool, ArtError> {
        match key {
            "sidebar_art_sha1" => {
                if self.sha1.is_some() {
                    return Err(ArtError::Duplicate);
                }
                if value.len() != 40 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(ArtError::BadSha);
                }
                self.sha1 = Some(value.to_ascii_lowercase());
            }
            "sidebar_badge" => set_switch(&mut self.badge, value)?,
            "sidebar_separator" => set_switch(&mut self.separator, value)?,
            key if key.starts_with("sidebar_icon_") => {
                let suffix = &key["sidebar_icon_".len()..];
                let row = suffix.parse::<usize>().map_err(|_| ArtError::InvalidRow)?;
                if !(1..=self.icons.len()).contains(&row) || row.to_string() != suffix {
                    return Err(ArtError::InvalidRow);
                }
                let icon = &mut self.icons[row - 1];
                if icon.is_some() {
                    return Err(ArtError::Duplicate);
                }
                *icon = Some(RowIcon::parse(value).ok_or(ArtError::InvalidIcon)?);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(crate) fn finish(self, text_rows: usize) -> Result<Option<Art>, ArtError> {
        let badge = self.badge.unwrap_or(false);
        let separator = self.separator.unwrap_or(false);
        if !badge && !separator && self.icons.iter().all(Option::is_none) {
            return Ok(None);
        }
        if text_rows + usize::from(separator) > self.icons.len() {
            return Err(ArtError::TooManyRows);
        }
        if self.icons[text_rows..].iter().any(Option::is_some) {
            return Err(ArtError::InvalidRow);
        }
        Ok(Some(Art {
            sha1: self.sha1.ok_or(ArtError::MissingSha)?,
            badge,
            separator,
            icons: self.icons,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SHA: &str = "1234567890123456789012345678901234567890";
    const DIFFERENT: &str = "abcdefabcdefabcdefabcdefabcdefabcdefabcd";

    #[test]
    fn default_plain_and_explicit_off_do_not_need_pack_hash() {
        assert_eq!(Builder::default().finish(4), Ok(None));
        let mut maker = Builder::default();
        maker.setting("sidebar_badge", "false").unwrap();
        maker.setting("sidebar_separator", "false").unwrap();
        assert_eq!(maker.finish(4), Ok(None));
    }

    #[test]
    fn only_the_exact_successfully_applied_pack_activates_decoration() {
        let mut maker = Builder::default();
        maker.setting("sidebar_art_sha1", SHA).unwrap();
        maker.setting("sidebar_badge", "true").unwrap();
        maker.setting("sidebar_icon_2", "gold").unwrap();
        let art = maker.finish(4).unwrap().unwrap();
        assert!(art.ready_for(Some(SHA)));
        assert!(!art.ready_for(None)); // before APPLIED, rejected, failed or reset on reconnect
        assert!(!art.ready_for(Some(DIFFERENT))); // an earlier/different pack is not enough
        assert_eq!(art.icons[0], None);
        assert_eq!(art.icons[1].map(RowIcon::glyph), Some('\u{e403}'));
    }

    #[test]
    fn enabling_graphics_without_a_pack_digest_is_rejected() {
        let mut maker = Builder::default();
        maker.setting("sidebar_badge", "true").unwrap();
        assert_eq!(maker.finish(1), Err(ArtError::MissingSha));
    }

    #[test]
    fn separator_uses_one_existing_line_of_capacity() {
        let mut maker = Builder::default();
        maker.setting("sidebar_art_sha1", SHA).unwrap();
        maker.setting("sidebar_separator", "true").unwrap();
        assert_eq!(maker.finish(15), Err(ArtError::TooManyRows));
        let mut maker = Builder::default();
        maker.setting("sidebar_art_sha1", SHA).unwrap();
        maker.setting("sidebar_separator", "true").unwrap();
        assert!(maker.finish(14).unwrap().unwrap().separator);
    }

    #[test]
    fn row_icon_settings_cannot_refer_to_missing_rows_or_unknown_glyphs() {
        let mut maker = Builder::default();
        assert_eq!(
            maker.setting("sidebar_icon_00", "online"),
            Err(ArtError::InvalidRow)
        );
        assert_eq!(
            maker.setting("sidebar_icon_16", "online"),
            Err(ArtError::InvalidRow)
        );
        assert_eq!(
            maker.setting("sidebar_icon_3", "invented"),
            Err(ArtError::InvalidIcon)
        );
        maker.setting("sidebar_icon_3", "ping").unwrap();
        assert_eq!(
            maker.setting("sidebar_icon_3", "gold"),
            Err(ArtError::Duplicate)
        );
        assert_eq!(maker.finish(2), Err(ArtError::InvalidRow));
    }

    #[test]
    fn sha_is_validated_and_normalized_without_touching_text_fields() {
        let mut maker = Builder::default();
        assert_eq!(
            maker.setting("sidebar_art_sha1", "bad"),
            Err(ArtError::BadSha)
        );
        assert_eq!(maker.setting("sidebar_title", "生存"), Ok(false));
        maker
            .setting("sidebar_art_sha1", &DIFFERENT.to_ascii_uppercase())
            .unwrap();
        maker.setting("sidebar_badge", "true").unwrap();
        assert!(maker.finish(1).unwrap().unwrap().ready_for(Some(DIFFERENT)));
    }
}
