#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FooterSlots {
    pub(crate) info: Option<usize>,
    pub(crate) back: Option<usize>,
}

/// Preserve every existing action and the last (close) slot. Never resize or displace a page.
pub(crate) fn slots(occupied: &[bool], has_info: bool, has_back: bool) -> FooterSlots {
    if occupied.len() < 18 {
        return FooterSlots::default();
    }
    let info = occupied.len() - 3;
    let back = occupied.len() - 2;
    FooterSlots {
        info: (has_info && !occupied[info]).then_some(info),
        back: (has_back && !occupied[back]).then_some(back),
    }
}

pub(crate) fn wrap_tip(text: &str) -> Vec<String> {
    const MAX_UNITS: usize = 30;
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut width = 0;
    for ch in text.chars() {
        // Approximate conservative capacity for a tooltip: CJK allows half as many glyphs.
        let cost = if ch.is_ascii() { 1 } else { 2 };
        if width + cost > MAX_UNITS {
            if !line.trim().is_empty() {
                lines.push(line.trim().to_owned());
            }
            width = 0;
            line.clear();
        }
        if ch.is_whitespace() && line.is_empty() {
            continue;
        }
        line.push(ch);
        width += cost;
    }
    if !line.trim().is_empty() {
        lines.push(line.trim().to_owned());
    }
    lines
}

pub(crate) fn prompt_hint(usage: &str, back: Option<&str>) -> String {
    let back = back.unwrap_or("/menu");
    format!("请在聊天栏输入 {usage}。返回此功能请用 {back}。")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_and_three_row_pages_use_empty_footer_without_moving_actions() {
        let mut list = [false; 18];
        list[..6].fill(true);
        assert_eq!(
            slots(&list, true, true),
            FooterSlots {
                info: Some(15),
                back: Some(16)
            }
        );
        let mut admin = [false; 27];
        admin[..14].fill(true);
        assert_eq!(
            slots(&admin, true, true),
            FooterSlots {
                info: Some(24),
                back: Some(25)
            }
        );
    }

    #[test]
    fn a_dense_page_never_displaces_original_controls_or_adds_a_row() {
        let mut occupied = [false; 18];
        occupied[16] = true;
        assert_eq!(
            slots(&occupied, true, true),
            FooterSlots {
                info: Some(15),
                back: None
            }
        );
        occupied[15] = true;
        assert_eq!(slots(&occupied, true, true), FooterSlots::default());
    }

    #[test]
    fn absent_actions_do_not_create_fake_navigation_or_instructions() {
        assert_eq!(slots(&[false; 18], false, false), FooterSlots::default());
        assert_eq!(slots(&[false; 9], true, true), FooterSlots::default());
    }

    #[test]
    fn narrow_chinese_tooltip_wraps_without_dropping_text() {
        let text = "默认家和命名家可以分别保存：先确认名字，再选择传送或删除。";
        let wrapped = wrap_tip(text);
        assert!(wrapped.len() > 1);
        assert_eq!(wrapped.concat(), text);
        assert!(wrapped.iter().all(|row| row.chars().count() <= 15));
    }

    #[test]
    fn a_prompt_retains_the_command_and_points_to_its_original_parent() {
        assert_eq!(
            prompt_hint("/delhome <家名>", Some("/menu homes")),
            "请在聊天栏输入 /delhome <家名>。返回此功能请用 /menu homes。"
        );
        assert!(prompt_hint("/example", None).ends_with("/menu。"));
    }
}
