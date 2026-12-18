//! A private, stateless traveler handbook. Not an entity, a quest or a teleport.
pub(crate) fn page(topic: Option<&str>) -> Option<&'static str> {
    match topic {
        None => Some(
            "【一页渡口路引】\n第一次来？ /harborguide first\n找目的地？ /harborguide routes\n找渡口向导？ /harborguide locals",
        ),
        Some("first") => Some(
            "【初到此地】\n① /worlds where 查看当前世界。\n② /menu teleport 自选目的地，不会替你传送。\n③ 到安全的落脚处，再用 /sethome 营地 记下来；下次输入 /home 营地。设家不等于领地保护。",
        ),
        Some("routes") => Some(
            "【去哪里】\n/menu teleport 里可选主城广场、生存大陆或玩家传送。/spawn 和 /harbor 都到渡渡鸟主城广场。用 /survival 返回生存大陆。\n生存大陆提示未设置时，请返回菜单选其他去处；不必反复点。\n要去朋友身边，用 /tpa 玩家名，请对方确认。",
        ),
        Some("locals") => Some(
            "【渡渡鸟 · 港务簿】\n用 /harbor 前往渡渡鸟主城，主手右键拜访五位街坊，集齐印章可获聊天称号「渡口熟客」。",
        ),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_names_each_topic() {
        for name in ["first", "routes", "locals"] {
            assert!(
                page(None)
                    .unwrap()
                    .contains(&format!("/harborguide {name}"))
            );
            assert!(page(Some(name)).is_some());
        }
    }
    #[test]
    fn invalid_is_not_a_command() {
        for t in [
            "",
            "op",
            "/op",
            "close",
            "../routes",
            "ROUTES",
            "first extra",
            "spawn",
        ] {
            assert_eq!(page(Some(t)), None);
        }
    }
    #[test]
    fn explains_visits() {
        let t = page(Some("locals")).unwrap();
        assert!(t.contains("/harbor"));
        assert!(t.contains("渡口熟客"));
    }
    #[test]
    fn fail_closed_harbor_and_survival() {
        let t = page(Some("routes")).unwrap();
        for s in [
            "/spawn",
            "/harbor",
            "主城广场",
            "/survival",
            "未设置",
            "返回",
        ] {
            assert!(t.contains(s));
        }
    }
    #[test]
    fn home_is_not_a_claim() {
        assert!(page(Some("first")).unwrap().contains("设家不等于领地保护"));
    }
    #[test]
    fn reconnect_and_repetition_are_read_only() {
        for t in [None, Some("routes"), Some("first"), Some("locals")] {
            let a = page(t);
            for _ in 0..30 {
                assert_eq!(a, page(t));
            }
        }
    }
}
