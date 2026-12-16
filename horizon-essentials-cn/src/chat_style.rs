use mod_api::{ConfigFileError, ConfigPath, ServerHost, Text};
use std::collections::BTreeMap;
use std::sync::Mutex;

const FILE: &str = "horizon_essentials_cn/chat-styles.tsv";
static PROFILES: Mutex<Option<BTreeMap<String, Style>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Color(pub(crate) u32, pub(crate) u32);

pub(crate) const PALETTE: &[(&str, Color)] = &[
    ("海蓝", Color(0x5CC8FF, 0x5CC8FF)),
    ("琥珀", Color(0xFFC567, 0xFFC567)),
    ("樱粉", Color(0xFF8FAC, 0xFF8FAC)),
    ("薄荷绿", Color(0x76E5BC, 0x76E5BC)),
    ("日落渐变", Color(0xFF8C55, 0xFD609B)),
    ("海岸渐变", Color(0x56D7DE, 0x9584F8)),
    ("极光渐变", Color(0xA4EE7C, 0x815FF5)),
];

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) title: String,
    pub(crate) color: Option<Color>,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
}

#[derive(Clone)]
pub(crate) enum Edit {
    Title(String),
    Color(Option<Color>),
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    Reset,
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 16
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn valid_title(title: &str) -> bool {
    title.chars().count() <= 24 && !title.chars().any(|ch| ch.is_control() || ch == '§')
}

pub(crate) fn parse_color(value: &str) -> Option<u32> {
    let hex = value.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

fn read(host: &dyn ServerHost) -> Result<BTreeMap<String, Style>, String> {
    let path = ConfigPath::new(FILE).map_err(|error| error.to_string())?;
    let bytes = match host.config_files().read(&path) {
        Ok(bytes) => bytes,
        Err(ConfigFileError::NotFound) => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.to_string()),
    };
    let input = std::str::from_utf8(&bytes).map_err(|_| "称号文件必须使用 UTF-8".to_owned())?;
    let mut profiles = BTreeMap::new();
    for (index, line) in input.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let invalid = || format!("称号文件第 {} 行格式错误", index + 1);
        let parts: Vec<_> = line.split('\t').collect();
        let [name, color, end, flags, title] = parts.as_slice() else {
            return Err(invalid());
        };
        if !valid_name(name) || !valid_title(title) {
            return Err(invalid());
        }
        let color = match (*color, *end) {
            ("-", "-") => None,
            (start, end) => Some(Color(
                parse_color(start).ok_or_else(invalid)?,
                parse_color(end).ok_or_else(invalid)?,
            )),
        };
        let flags = flags
            .parse::<u8>()
            .ok()
            .filter(|f| *f <= 7)
            .ok_or_else(invalid)?;
        let profile = Style {
            title: (*title).to_owned(),
            color,
            bold: flags & 1 != 0,
            italic: flags & 2 != 0,
            underline: flags & 4 != 0,
        };
        if profiles
            .insert(name.to_ascii_lowercase(), profile)
            .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(profiles)
}

pub(crate) fn load(host: &dyn ServerHost) -> Result<(), String> {
    let profiles = read(host)?;
    *PROFILES.lock().unwrap_or_else(|error| error.into_inner()) = Some(profiles);
    Ok(())
}

pub(crate) fn ensure_loaded(host: &dyn ServerHost) -> Result<(), String> {
    if PROFILES
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .is_some()
    {
        return Ok(());
    }
    load(host)
}

pub(crate) fn get(name: &str) -> Style {
    PROFILES
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .and_then(|map| map.get(&name.to_ascii_lowercase()))
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn names() -> Vec<String> {
    PROFILES
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

pub(crate) fn update(host: &dyn ServerHost, name: &str, edit: Edit) -> Result<(), String> {
    if !valid_name(name) {
        return Err("玩家 ID 不合法".to_owned());
    }
    if let Edit::Title(title) = &edit {
        if !valid_title(title) {
            return Err("称号最多 24 个字，不能包含控制符".to_owned());
        }
    }
    ensure_loaded(host)?;
    let mut cache = PROFILES.lock().unwrap_or_else(|error| error.into_inner());
    let mut proposed = cache.as_ref().expect("profiles loaded").clone();
    let name = name.to_ascii_lowercase();
    let profile = proposed.entry(name.clone()).or_default();
    match edit {
        Edit::Title(title) => profile.title = title,
        Edit::Color(color) => profile.color = color,
        Edit::ToggleBold => profile.bold = !profile.bold,
        Edit::ToggleItalic => profile.italic = !profile.italic,
        Edit::ToggleUnderline => profile.underline = !profile.underline,
        Edit::Reset => *profile = Style::default(),
    }
    if *profile == Style::default() {
        proposed.remove(&name);
    }
    use std::fmt::Write;
    let mut contents = String::from("# player\tstart\tend\tflags\ttitle\n");
    for (player, profile) in &proposed {
        let flags = u8::from(profile.bold)
            | (u8::from(profile.italic) << 1)
            | (u8::from(profile.underline) << 2);
        let colors = match profile.color {
            Some(Color(start, end)) => format!("#{start:06x}\t#{end:06x}"),
            None => "-\t-".to_owned(),
        };
        writeln!(
            &mut contents,
            "{player}\t{colors}\t{flags}\t{}",
            profile.title
        )
        .expect("writing into a string succeeds");
    }
    let path = ConfigPath::new(FILE).map_err(|error| error.to_string())?;
    host.config_files()
        .write(&path, contents.as_bytes())
        .map_err(|error| error.to_string())?;
    *cache = Some(proposed);
    Ok(())
}

pub(crate) fn apply_name(style: &Style, name: &mut Text) {
    if style.bold {
        name.style.bold = Some(true);
    }
    if style.italic {
        name.style.italic = Some(true);
    }
    if style.underline {
        name.style.underlined = Some(true);
    }
    let Some(Color(start, end)) = style.color else {
        return;
    };
    if start == end {
        name.style.color = Some(format!("#{start:06x}"));
        return;
    }
    let plain = name.plain();
    let intervals = plain.chars().count().saturating_sub(1).max(1) as u32;
    let mut styled = Text::literal("");
    styled.style = name.style.clone();
    for (index, ch) in plain.chars().enumerate() {
        let channel = |shift: u32| {
            let from = (start >> shift) & 255;
            let to = (end >> shift) & 255;
            (from * (intervals - index as u32) + to * index as u32) / intervals
        };
        let rgb = channel(16) << 16 | channel(8) << 8 | channel(0);
        let mut letter = Text::literal(ch.to_string());
        letter.style.color = Some(format!("#{rgb:06x}"));
        styled.children.push(letter);
    }
    *name = styled;
}
pub(crate) const BADGES: [(&str, char); 5] = [
    ("红石精英", '\u{e300}'),
    ("创世之星", '\u{e301}'),
    ("深海领主", '\u{e302}'),
    ("建筑大师", '\u{e303}'),
    ("屠龙勇士", '\u{e304}'),
];

pub(crate) fn title_display(title: &str, graphics: bool) -> Option<mod_api::Text> {
    if title.is_empty() {
        return None;
    }
    if graphics {
        if let Some((_, glyph)) = BADGES.iter().find(|(label, _)| *label == title) {
            let mut art = mod_api::Text::literal(glyph.to_string());
            art.style.font = Some("horizon_menu:badges".into());
            art.style.color = Some("white".into());
            art.style.shadow_color = Some(0);
            return Some(art);
        }
    }
    let mut text = mod_api::Text::literal(format!("[{title}]"));
    text.style.color = Some("gold".into());
    Some(text)
}

/// Shared chat/team prefix so rendered badges keep the same visual gap in both places.
pub(crate) fn title_prefix(title: &str, graphics: bool) -> Option<mod_api::Text> {
    let display = title_display(title, graphics)?;
    let gap = if display.style.font.as_deref() == Some("horizon_menu:badges") {
        "  "
    } else {
        " "
    };
    Some(
        mod_api::Text::literal("")
            .append(display)
            .append(mod_api::Text::literal(gap)),
    )
}

#[cfg(test)]
mod title_prefix_tests {
    use super::{BADGES, title_prefix};

    #[test]
    fn graphical_and_plain_gaps_leave_the_nickname_separate() {
        for (label, glyph) in BADGES {
            let art = title_prefix(label, true).expect("known badge");
            assert_eq!(art.plain(), format!("{glyph}  "));
            assert_eq!(
                art.children[0].style.font.as_deref(),
                Some("horizon_menu:badges")
            );
            let plain = title_prefix(label, false).expect("text fallback");
            assert_eq!(plain.plain(), format!("[{label}] "));
            assert!(plain.children[0].style.font.is_none());
        }
    }

    #[test]
    fn custom_titles_keep_the_text_fallback_even_with_the_pack() {
        let custom = title_prefix("我的称号", true).expect("custom title");
        assert_eq!(custom.plain(), "[我的称号] ");
        assert!(title_prefix("", true).is_none());
        assert!(title_prefix("", false).is_none());
    }
}
