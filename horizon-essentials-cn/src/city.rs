//! Text only. Never interpret notices as commands, chat components or placeholders.
pub(crate) const ROLES: [(&str, &str, &str); 5] = [
    ("guide", "引路人 · 小渡", "ferry"),
    ("boat", "船夫 · 江远", "pier"),
    ("herald", "报信人 · 小满", "board"),
    ("bank", "账房 · 沈掌柜", "economy"),
    ("warden", "驿丞 · 林舟", "inn"),
];
pub(crate) fn route(role: &str) -> Option<&'static str> {
    ROLES.iter().find(|r| r.0 == role).map(|r| r.2)
}
pub(crate) fn notice(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() || text.chars().count() > 96 || value.chars().any(|c| {
        c.is_control()
            || matches!(c,'§'|'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    }) {
        return None;
    }
    Some(text.to_owned())
}
pub(crate) fn post(items: &mut Vec<String>, text: &str) -> Result<(), String> {
    let msg = notice(text).ok_or("公告须为 1 至 96 字的单行纯文字。")?;
    if items.contains(&msg) {
        return Err("公告已存在。".into());
    }
    if items.len() >= 6 {
        return Err("公告栏已满，请先撤下一条。".into());
    }
    items.insert(0, msg);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roles_are_fixed() {
        for (id, _, dest) in ROLES {
            assert_eq!(route(id), Some(dest));
        }
        assert_eq!(route("admin"), None);
    }
    #[test]
    fn valid_unicode() {
        assert_eq!(notice("  渡口开放  ").as_deref(), Some("渡口开放"));
        assert!(notice(&"渡".repeat(96)).is_some());
    }
    #[test]
    fn bad_content() {
        for t in ["", "  ", "a\nb", "§4", "\u{202e}test", &"渡".repeat(97)] {
            assert!(notice(t).is_none())
        }
    }
    #[test]
    fn no_hidden_eviction() {
        let mut a = Vec::new();
        for i in 1..=6 {
            post(&mut a, &i.to_string()).unwrap();
        }
        assert!(post(&mut a, "7").is_err());
        assert_eq!(a[0], "6");
        assert_eq!(a[5], "1");
    }
    #[test]
    fn no_duplicates() {
        let mut a = Vec::new();
        post(&mut a, "渡口").unwrap();
        assert!(post(&mut a, " 渡口 ").is_err());
    }
}
