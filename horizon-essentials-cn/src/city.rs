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
// Persisted role bits must not depend on the order of the menu.
pub(crate) const REGULAR: &str = "渡口熟客";

pub(crate) fn display_title<'a>(custom: &'a str, worn: Option<&'a str>, visits: u8) -> &'a str {
    if !custom.is_empty() {
        custom
    } else if let Some(title) = worn {
        title
    } else if complete(visits) {
        REGULAR
    } else {
        ""
    }
}
const ALL: u8 = 31;

pub(crate) fn quest_bar(mask: u8) -> (i32, String) {
    let count = (mask & ALL).count_ones() as i32;
    let hint = ROLES
        .iter()
        .find_map(|&(role, name, _)| visit(mask, role).map(|_| name));
    let title = match hint {
        Some(name) => format!("街坊初识 {count}/5  ·  下一站 {name}"),
        None => format!("街坊初识 5/5  ·  已解锁「{REGULAR}」"),
    };
    (count, title)
}

pub(crate) const BAR_PREFIX: &str = "horizon_essentials_cn:harbor_quest/";

pub(crate) fn quest_bar_id(id: u128) -> String {
    format!("{BAR_PREFIX}{id:032x}")
}

pub(crate) fn owns_bar(id: &str) -> bool {
    id.strip_prefix(BAR_PREFIX).is_some_and(|suffix| {
        suffix.len() == 32
            && suffix
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

pub(crate) fn visit(mask: u8, role: &str) -> Option<u8> {
    let bit = match role {
        "guide" => 1,
        "boat" => 2,
        "herald" => 4,
        "bank" => 8,
        "warden" => 16,
        _ => return None,
    };
    (mask & bit == 0).then_some(mask | bit)
}

pub(crate) fn complete(mask: u8) -> bool {
    mask & ALL == ALL
}

pub(crate) fn progress(mask: u8) -> String {
    let remaining = ROLES
        .iter()
        .filter_map(|&(role, name, _)| visit(mask, role).map(|_| name))
        .collect::<Vec<_>>();
    if remaining.is_empty() {
        format!(
            "【街坊初识 5/5】已解锁聊天称号「{REGULAR}」，头顶同步显示。管理员称号和已佩戴的商店称号优先。"
        )
    } else {
        format!(
            "【街坊初识 {}/5】还未拜访：{}。",
            5 - remaining.len(),
            remaining.join("、")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_progress_and_id_scope() {
        for mask in 0..=31u8 {
            let (count, title) = quest_bar(mask);
            assert_eq!(count, mask.count_ones() as i32);
            assert_eq!(quest_bar(mask | 0xe0), (count, title.clone()));
            if mask == 31 {
                assert!(title.contains(REGULAR));
            } else {
                assert!(title.contains(ROLES[mask.trailing_ones() as usize].1));
            }
        }
        assert!(owns_bar(&quest_bar_id(0)));
        assert!(owns_bar(&quest_bar_id(u128::MAX)));
        assert!(!owns_bar(
            "minecraft:harbor_quest/00000000000000000000000000000000"
        ));
        assert!(!owns_bar(&format!("{BAR_PREFIX}admin")));
    }
    #[test]
    fn title_priority_and_unequip() {
        assert_eq!(display_title("船长", Some("拾贝人"), 31), "船长");
        assert_eq!(display_title("", Some("拾贝人"), 31), "拾贝人");
        assert_eq!(display_title("", None, 31), REGULAR);
        assert_eq!(display_title("", None, 30), "");
        assert_eq!(display_title("", Some("听潮客"), 0), "听潮客");
    }

    #[test]
    fn every_order_unlocks_once() {
        fn paths(mask: u8) -> usize {
            if complete(mask) {
                assert!(ROLES.iter().all(|r| visit(mask, r.0).is_none()));
                assert!(progress(mask).contains(REGULAR));
                return 1;
            }
            assert!(!progress(mask).contains(REGULAR));
            ROLES
                .iter()
                .filter_map(|r| {
                    visit(mask, r.0).map(|next| {
                        assert_eq!(visit(next, r.0), None);
                        assert!(!progress(next).contains(r.1));
                        paths(next)
                    })
                })
                .sum()
        }
        assert_eq!(paths(0), 120);
        assert_eq!(visit(0, "admin"), None);
        assert!(!complete(0x80));
    }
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
