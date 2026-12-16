use mod_api::{Compound, PlayerRef, ServerHost, Tag, Text};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const CLOCK_MARKER: &str = "horizon_essentials_menu_clock";
static CLOCK_ITEM: OnceLock<mod_api::ItemKey> = OnceLock::new();

pub(crate) fn register_clock(registrar: &mut dyn mod_api::Registrar) {
    let _ = CLOCK_ITEM.set(registrar.item_key("minecraft:clock"));
}

pub(crate) fn is_clock(stack: &mod_api::ItemStack) -> bool {
    if CLOCK_ITEM.get() != Some(&stack.item()) {
        return false;
    }
    let Some(components) = stack.components() else {
        return false;
    };
    let Some((_, Tag::Compound(data))) = components
        .as_nbt()
        .iter()
        .find(|(key, _)| key.to_string_lossy() == "minecraft:custom_data")
    else {
        return false;
    };
    data.iter()
        .any(|(key, value)| key.to_string_lossy() == CLOCK_MARKER && matches!(value, Tag::Byte(1)))
}

pub(crate) fn give_clock(host: &mut dyn ServerHost, player: PlayerRef) {
    let Some(mut clock) = CLOCK_ITEM
        .get()
        .and_then(|&key| mod_api::ItemStack::new(key, 1))
    else {
        let _ = player.tell(host, Text::literal("旅行时钟暂时无法领取。"));
        return;
    };
    let patch = Compound::from([(
        "minecraft:custom_data".into(),
        Tag::compound([(CLOCK_MARKER, Tag::Byte(1))]),
    )]);
    let name = Text::literal("旅行时钟");
    let lore = [Text::literal("右键打开旅行者手册")];
    let result = clock.apply_components(&patch).is_ok()
        && clock.set_display(host, Some(&name), &lore).is_ok()
        && player.give_stack(host, clock).is_ok();
    let message = if result {
        "已领取旅行时钟。手持它右键打开菜单。"
    } else {
        "领取失败，请检查背包空间。"
    };
    let _ = player.tell(host, Text::literal(message));
}

const DEFAULT_CONFIG: &str = include_str!("../menu.conf");
static CONFIG: Mutex<Option<MenuConfig>> = Mutex::new(None);
static LOADED_PACKS: OnceLock<Mutex<HashMap<u128, u128>>> = OnceLock::new();
const LINKS: &[(&str, &str)] = &[
    ("spawn", "/spawn"),
    ("homes", "/menu homes"),
    ("teleport", "/menu teleport"),
    ("economy", "/menu economy"),
    ("info", "/menu info"),
];

struct MenuConfig {
    title: String,
    description: String,
    buttons: Vec<(String, &'static str)>,
    pack: Option<mod_api::ResourcePackOffer>,
}

fn parse_config(input: &str) -> Result<MenuConfig, usize> {
    let mut title = None;
    let mut description = None;
    let mut buttons = Vec::new();
    let mut pack_url = None;
    let mut pack_sha1 = None;
    for (index, line) in input.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let error = index + 1;
        let (key, value) = line.split_once('=').ok_or(error)?;
        let value = value.trim();
        match key.trim() {
            "pack_url"
                if pack_url.is_none()
                    && value.starts_with("https://")
                    && value.len() <= 512
                    && value.bytes().all(|c| c.is_ascii_graphic()) =>
            {
                pack_url = Some(value);
                continue;
            }
            "pack_sha1"
                if pack_sha1.is_none()
                    && value.len() == 40
                    && value.bytes().all(|c| c.is_ascii_hexdigit()) =>
            {
                pack_sha1 = Some(value);
                continue;
            }
            _ => {}
        }
        if value.is_empty() || value.chars().count() > 60 || value.chars().any(char::is_control) {
            return Err(error);
        }
        match key.trim() {
            "title" if title.is_none() => title = Some(value.to_owned()),
            "description" if description.is_none() => description = Some(value.to_owned()),
            key => {
                let (_, command) = LINKS.iter().find(|(id, _)| *id == key).ok_or(error)?;
                if buttons.iter().any(|(_, existing)| existing == command) {
                    return Err(error);
                }
                buttons.push((value.to_owned(), *command));
            }
        }
    }
    if buttons.is_empty() {
        return Err(0);
    }
    let pack = match (pack_url, pack_sha1) {
        (Some(url), Some(sha1)) => {
            let id = u128::from_str_radix(&sha1[..32], 16).map_err(|_| 0usize)?;
            let mut pack = mod_api::ResourcePackOffer::new(id, url);
            pack.sha1 = sha1.to_ascii_lowercase();
            pack.prompt = Some(Text::literal("加载旅行者手册的菜单插图"));
            Some(pack)
        }
        (None, None) => None,
        _ => return Err(0),
    };
    Ok(MenuConfig {
        title: title.ok_or(0usize)?,
        description: description.ok_or(0usize)?,
        buttons,
        pack,
    })
}

fn loaded_packs() -> &'static Mutex<HashMap<u128, u128>> {
    LOADED_PACKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn forget_pack(player: u128) {
    loaded_packs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&player);
}

pub(crate) fn pack_status(player: u128, pack: u128, status: i32) {
    let config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    if config
        .as_ref()
        .and_then(|config| config.pack.as_ref())
        .map(|offer| offer.id)
        != Some(pack)
    {
        return;
    }
    if status == 0 {
        loaded_packs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(player, pack);
    } else if matches!(status, 1 | 2 | 5 | 6 | 7) {
        let mut loaded = loaded_packs().lock().unwrap_or_else(|e| e.into_inner());
        if loaded.get(&player) == Some(&pack) {
            loaded.remove(&player);
        }
    }
}

pub(crate) fn offer_pack(host: &mut dyn ServerHost, uuid: u128) {
    let config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let Some(pack) = config.as_ref().and_then(|config| config.pack.clone()) else {
        return;
    };
    drop(config);
    if let Some(player) = host
        .players()
        .server_players()
        .into_iter()
        .find(|player| player.uuid() == uuid)
    {
        let _ = player.push_resource_pack(host, pack);
    }
}

pub(crate) fn reload(host: &mut dyn ServerHost, encoded: &str) -> Result<(), String> {
    if encoded.len() > 8192 || !encoded.is_ascii() || encoded.len() % 2 != 0 {
        return Err("Invalid menu configuration payload".into());
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Invalid menu configuration payload")?;
    let input = std::str::from_utf8(&bytes).map_err(|_| "Expected UTF-8")?;
    let next = parse_config(input).map_err(|line| {
        if line == 0 {
            "Menu requires title, description, at least one button, and both pack_url and pack_sha1 if using a resource pack".to_owned()
        } else {
            format!("Invalid menu configuration at line {line}")
        }
    })?;
    let new_pack = next.pack.clone();
    let previous = CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(next);
    let old_pack = previous.and_then(|config| config.pack);
    if old_pack != new_pack {
        for player in host.players().server_players() {
            if let Some(old) = &old_pack {
                let _ = player.pop_resource_pack(host, Some(old.id));
            }
            if let Some(new) = &new_pack {
                let _ = player.push_resource_pack(host, new.clone());
            }
        }
    }
    Ok(())
}

fn styled(value: &str, color: &str, bold: bool) -> Tag {
    Tag::compound([
        ("text", s(value)),
        ("color", s(color)),
        ("bold", Tag::Byte(i8::from(bold))),
    ])
}

fn s(value: &str) -> Tag {
    Tag::String(value.into())
}

fn button(label: &str, kind: &str, field: &str, value: &str) -> Tag {
    button_with_label(styled(label, "aqua", true), kind, field, value)
}

fn button_with_label(label: Tag, kind: &str, field: &str, value: &str) -> Tag {
    Tag::compound([
        ("label", label),
        ("width", Tag::Int(280)),
        (
            "action",
            Tag::compound([("type", s(kind)), (field, s(value))]),
        ),
    ])
}

fn player_button(name: &str) -> Tag {
    let head = Tag::compound([
        ("type", s("object")),
        ("object", s("player")),
        ("player", Tag::compound([("name", s(name))])),
    ]);
    let label = Tag::compound([
        ("text", s("")),
        (
            "extra",
            Tag::List(vec![head, styled(&format!("  {name}"), "aqua", true)]),
        ),
    ]);
    button_with_label(
        label,
        "minecraft:run_command",
        "command",
        &format!("/tpa {name}"),
    )
}

fn player_list(host: &dyn ServerHost, viewer: PlayerRef, requested: usize) -> Compound {
    const PAGE_SIZE: usize = 5;
    let mut names: Vec<_> = host
        .players()
        .server_players()
        .into_iter()
        .filter(|player| player.uuid() != viewer.uuid())
        .filter_map(|player| player.name(host))
        .filter(|name| {
            (1..=16).contains(&name.len())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        .collect();
    names.sort_unstable_by_key(|name| name.to_ascii_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

    let pages = names.len().div_ceil(PAGE_SIZE).max(1);
    let current = requested.clamp(1, pages);
    let mut actions: Vec<_> = names
        .iter()
        .skip((current - 1) * PAGE_SIZE)
        .take(PAGE_SIZE)
        .map(|name| player_button(name))
        .collect();
    if current > 1 {
        actions.push(command(
            "上一页",
            &format!("/menu tpa_list_{}", current - 1),
        ));
    }
    if current < pages {
        actions.push(command(
            "下一页",
            &format!("/menu tpa_list_{}", current + 1),
        ));
    }
    actions.push(command("手动输入玩家 ID", "/menu tpa"));
    actions.push(command("返回玩家传送", "/menu teleport"));
    let description = if names.is_empty() {
        "当前没有其他在线玩家。".to_owned()
    } else {
        format!(
            "第 {current}/{pages} 页 · {} 位可选玩家。点击发送传送请求。",
            names.len()
        )
    };
    form("选择在线玩家", &description, &[], actions)
}

fn command(label: &str, line: &str) -> Tag {
    button(label, "minecraft:run_command", "command", line)
}

fn submit(label: &str, template: &str) -> Tag {
    button(label, "minecraft:dynamic/run_command", "template", template)
}

fn input(key: &str, label: &str, max_length: i32) -> Tag {
    Tag::compound([
        ("type", s("minecraft:text")),
        ("key", s(key)),
        ("label", s(label)),
        ("width", Tag::Int(280)),
        ("max_length", Tag::Int(max_length)),
    ])
}

fn form(
    title: &str,
    description: &str,
    fields: &[(&str, &str, i32)],
    actions: Vec<Tag>,
) -> Compound {
    let mut dialog = Compound::from([
        ("type".into(), s("minecraft:multi_action")),
        ("title".into(), styled(title, "gold", true)),
        ("columns".into(), Tag::Int(1)),
        ("can_close_with_escape".into(), Tag::Byte(1)),
        ("pause".into(), Tag::Byte(0)),
        ("after_action".into(), s("close")),
        (
            "exit_action".into(),
            Tag::compound([
                ("label", styled("关闭菜单", "gray", false)),
                ("width", Tag::Int(280)),
            ]),
        ),
        (
            "body".into(),
            Tag::compound([
                ("type", s("minecraft:plain_message")),
                ("contents", styled(description, "gray", false)),
                ("width", Tag::Int(280)),
            ]),
        ),
        ("actions".into(), Tag::List(actions)),
    ]);
    if !fields.is_empty() {
        dialog.insert(
            "inputs".into(),
            Tag::List(
                fields
                    .iter()
                    .map(|&(key, label, len)| input(key, label, len))
                    .collect(),
            ),
        );
    }
    dialog
}

fn page(title: &str, description: &str, mut actions: Vec<Tag>) -> Compound {
    actions.push(command("返回主菜单", "/menu"));
    form(title, description, &[], actions)
}

fn entry(
    title: &str,
    description: &str,
    fields: &[(&str, &str, i32)],
    action: Tag,
    back: &str,
) -> Compound {
    form(
        title,
        description,
        fields,
        vec![action, command("返回上一级", back)],
    )
}

fn illustrated_menu(page_number: usize, actions: Vec<Tag>) -> Compound {
    let cards = [
        (
            "horizon_menu:buttons_large",
            "\u{e100}",
            "/menu unavailable_tasks",
            70,
        ),
        (
            "horizon_menu:buttons_large",
            "\u{e101}",
            "/menu teleport",
            70,
        ),
        (
            "horizon_menu:buttons_large",
            "\u{e102}",
            "/menu unavailable_shop",
            70,
        ),
        (
            "horizon_menu:buttons_medium",
            "\u{e103}",
            "/menu unavailable_team",
            48,
        ),
        (
            "horizon_menu:buttons_medium",
            "\u{e104}",
            "/menu unavailable_guild",
            48,
        ),
        (
            "horizon_menu:buttons_medium",
            "\u{e105}",
            "/menu unavailable_friends",
            48,
        ),
        (
            "horizon_menu:buttons_small",
            "\u{e106}",
            "/menu unavailable_ranking",
            32,
        ),
        ("horizon_menu:buttons_small", "\u{e107}", "/menu info", 32),
    ];
    let page_number = page_number.clamp(1, 4);
    let mut body = Vec::new();
    for (font, glyph, line, height) in &cards[(page_number - 1) * 2..page_number * 2] {
        let rows = ((*height + 8) / 9) as usize;
        body.push(Tag::compound([
            ("type", s("minecraft:plain_message")),
            ("width", Tag::Int(280)),
            (
                "contents",
                Tag::compound([
                    ("text", s(&format!("{glyph}{}", "\n".repeat(rows)))),
                    ("font", s(font)),
                    (
                        "click_event",
                        Tag::compound([("action", s("run_command")), ("command", s(line))]),
                    ),
                ]),
            ),
        ]));
    }
    let mut navigation = actions;
    if page_number > 1 {
        navigation.push(command(
            "上一页",
            &format!("/menu cards_{}", page_number - 1),
        ));
    }
    if page_number < 4 {
        navigation.push(command(
            "下一页",
            &format!("/menu cards_{}", page_number + 1),
        ));
    }
    let mut dialog = form(
        "Horizon · 旅行者手册",
        &format!("图形菜单 · 第 {page_number}/4 页"),
        &[],
        navigation,
    );
    let body_key = "body".into();
    let description = dialog.remove(&body_key).expect("menu has body");
    body.insert(0, description);
    dialog.insert(body_key, Tag::List(body));
    dialog
}

pub(crate) fn open(host: &mut dyn ServerHost, player: PlayerRef, key: &str) {
    let admin = player
        .permission_level(host)
        .is_some_and(|level| level >= 2);
    let target = ("target", "在线玩家名称", 16);
    let amount = ("amount", "金额（整数）", 10);
    let name = ("name", "家的名称（一个词）", 32);
    let dialog = match key {
        "main" => {
            let config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
            let defaults = parse_config(DEFAULT_CONFIG).expect("embedded menu config is valid");
            let config = config.as_ref().unwrap_or(&defaults);
            let mut actions: Vec<_> = config
                .buttons
                .iter()
                .map(|(label, line)| command(label, line))
                .collect();
            actions.push(command("领取旅行时钟", "/menu clock"));
            if admin {
                actions.push(command("管理工具", "/menu admin"));
            }
            let art_ready = config.pack.as_ref().is_some_and(|pack| {
                loaded_packs()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&player.uuid())
                    == Some(&pack.id)
            });
            let mut dialog = form(&config.title, &config.description, &[], actions);
            if art_ready {
                if let Some(Tag::List(actions)) = dialog.remove(&"actions".into()) {
                    dialog = illustrated_menu(1, actions);
                }
            }
            dialog
        }
        key if key.starts_with("cards_") => {
            let pack_ready = {
                let config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
                config
                    .as_ref()
                    .and_then(|config| config.pack.as_ref())
                    .is_some_and(|pack| {
                        loaded_packs()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&player.uuid())
                            == Some(&pack.id)
                    })
            };
            if !pack_ready {
                let _ = player.tell(
                    host,
                    Text::literal("请先加载菜单资源包。输入 /menu 使用普通菜单。"),
                );
                return;
            }
            let page = key["cards_".len()..].parse().unwrap_or(1);
            illustrated_menu(page, vec![command("返回主菜单", "/menu")])
        }
        key if key.starts_with("unavailable_") => {
            let _ = player.tell(host, Text::literal("这个功能尚未开放。"));
            return;
        }
        "homes" => page(
            "我的家",
            "默认家与命名家可以分别保存。",
            vec![
                command("回到默认家", "/home"),
                command("在当前位置设置默认家", "/sethome"),
                command("前往命名家", "/menu home_go"),
                command("设置命名家", "/menu home_set"),
                command("删除一个家", "/menu home_remove"),
            ],
        ),
        "home_go" => entry(
            "前往命名家",
            "请输入之前保存的名字。",
            &[name],
            submit("确认传送", "/home $(name)"),
            "/menu homes",
        ),
        "home_set" => entry(
            "设置命名家",
            "将当前位置保存为这个名字。",
            &[name],
            submit("确认保存", "/sethome $(name)"),
            "/menu homes",
        ),
        "home_remove" => entry(
            "删除一个家",
            "删除后无法恢复。默认家的名字是 default。",
            &[name],
            submit("确认删除", "/delhome $(name)"),
            "/menu homes",
        ),
        "teleport" => page(
            "玩家传送",
            "传送请求需要对方同意。",
            vec![
                command("选择在线玩家", "/menu tpa_list_1"),
                command("接受收到的请求", "/tpaccept"),
                command("拒绝收到的请求", "/tpdeny"),
            ],
        ),
        key if key.starts_with("tpa_list_") => {
            player_list(host, player, key["tpa_list_".len()..].parse().unwrap_or(1))
        }
        "tpa" => entry(
            "发起传送请求",
            "输入想前往的在线玩家。",
            &[target],
            submit("发送请求", "/tpa $(target)"),
            "/menu teleport",
        ),
        "economy" => page(
            "金币与转账",
            "查询自己的余额，或向在线玩家转账。",
            vec![
                command("查看金币余额", "/bal"),
                command("向玩家转账", "/menu pay"),
            ],
        ),
        "pay" => entry(
            "向玩家转账",
            "确认玩家和金额后再提交。",
            &[target, amount],
            submit("确认转账", "/pay $(target) $(amount)"),
            "/menu economy",
        ),
        "info" => page(
            "服务器与设置",
            "查看服务器信息，或调整个人显示。",
            vec![
                command("服务器与在线信息", "/serverinfo"),
                command("查看当前延迟", "/ping"),
                command("开启或关闭侧栏", "/sb"),
                command("中文指令帮助", "/help_cn"),
                command(
                    "预览个人变量",
                    "/papi %player_name% | %eco_balance% | %player_ping%ms",
                ),
            ],
        ),
        "admin" if admin => page(
            "管理工具",
            "此页操作需要管理员权限。",
            vec![
                command("将这里设为主城", "/menu spawn_set"),
                command("增加玩家金币", "/menu eco_give"),
                command("扣减玩家金币", "/menu eco_take"),
                command("设定玩家余额", "/menu eco_set"),
            ],
        ),
        "spawn_set" if admin => entry(
            "设置主城",
            "主城会改为你当前站立的位置。",
            &[],
            command("确认设置主城", "/setspawn"),
            "/menu admin",
        ),
        "eco_give" if admin => entry(
            "增加玩家金币",
            "输入在线玩家与金额。",
            &[target, amount],
            submit("确认增加", "/eco give $(target) $(amount)"),
            "/menu admin",
        ),
        "eco_take" if admin => entry(
            "扣减玩家金币",
            "输入在线玩家与金额。",
            &[target, amount],
            submit("确认扣减", "/eco take $(target) $(amount)"),
            "/menu admin",
        ),
        "eco_set" if admin => entry(
            "设定玩家余额",
            "此操作会替换该玩家的当前余额。",
            &[target, amount],
            submit("确认设定", "/eco set $(target) $(amount)"),
            "/menu admin",
        ),
        _ => {
            let _ = player.tell(
                host,
                Text::literal("这个菜单不存在，或你没有使用权限。输入 /menu 返回。"),
            );
            return;
        }
    };

    if !player.show_dialog(host, &dialog) {
        let _ = player.tell(
            host,
            Text::literal("菜单暂时打不开。输入 /help_cn 仍可使用基础指令。"),
        );
    }
}
