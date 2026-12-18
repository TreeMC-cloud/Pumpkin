use crate::chat_style::{self, Edit};
use crate::menu_footer;
mod shop;
use crate::sidebar_profile::{Builder as SidebarProfileBuilder, Profile as SidebarProfile};
use mod_api::{Compound, PlayerRef, ServerHost, Tag, Text};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

const CLOCK_MARKER: &str = "horizon_essentials_menu_clock";
static CLOCK_ITEM: OnceLock<mod_api::ItemKey> = OnceLock::new();

pub(crate) fn register_clock(registrar: &mut dyn mod_api::Registrar) {
    let _ = CLOCK_ITEM.set(registrar.item_key("minecraft:clock"));
    let _ = ICON_KEYS.set(Icon::ITEMS.map(|id| registrar.item_key(id)));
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
    sidebar_profile: Option<Arc<SidebarProfile>>,
    starter_guide: bool,
}

fn parse_config(input: &str) -> Result<MenuConfig, usize> {
    let mut title = None;
    let mut description = None;
    let mut buttons = Vec::new();
    let mut pack_url = None;
    let mut pack_sha1 = None;
    let mut sidebar = SidebarProfileBuilder::default();
    let mut starter_guide = None;
    for (index, line) in input.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let error = index + 1;
        let (key, value) = line.split_once('=').ok_or(error)?;
        let key = key.trim();
        let value = value.trim();
        if sidebar.setting(key, value).map_err(|_| error)? {
            continue;
        }
        match key {
            "starter_guide" if starter_guide.is_none() => {
                starter_guide = Some(match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(error),
                });
                continue;
            }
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
        match key {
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
            pack.prompt = Some(Text::literal(
                "下载世界图标与旅行者手册插图。跳过也能进服。",
            ));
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
        sidebar_profile: sidebar.finish().map_err(|_| 0usize)?.map(Arc::new),
        starter_guide: starter_guide.unwrap_or(false),
    })
}

fn starter_guide_enabled() -> bool {
    CONFIG
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .is_some_and(|menu| menu.starter_guide)
}

pub(crate) fn sidebar_profile() -> Option<Arc<SidebarProfile>> {
    CONFIG
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .and_then(|menu| menu.sidebar_profile.clone())
}

#[cfg(test)]
mod sidebar_menu_config_tests {
    use super::{DEFAULT_CONFIG, parse_config};

    #[test]
    fn shipped_menu_keeps_the_original_sidebar_mode() {
        let old = parse_config(DEFAULT_CONFIG).ok().expect("shipped menu");
        assert!(old.sidebar_profile.is_none());
    }

    #[test]
    fn opt_in_profile_preserves_existing_menu_and_pack() {
        let existing = format!(
            "{DEFAULT_CONFIG}\npack_url=https://example.invalid/panel-v10.zip\n\
             pack_sha1=5bb29d9a149fa1c592ee0a2c5126b227f5385935\n"
        );
        let before = parse_config(&existing).ok().unwrap();
        let opted_in = format!(
            "{existing}sidebar_custom=true\nsidebar_title=生存\n\
             sidebar_line=在线 | %server_online%/%server_max_players%\n"
        );
        let after = parse_config(&opted_in).ok().unwrap();
        assert_eq!(after.title, before.title);
        assert_eq!(after.description, before.description);
        assert_eq!(after.buttons, before.buttons);
        assert!(after.pack == before.pack);
        assert_eq!(after.sidebar_profile.as_ref().unwrap().rows.len(), 1);
    }

    #[test]
    fn invalid_new_values_report_the_rejected_line() {
        let after = format!(
            "{DEFAULT_CONFIG}\nsidebar_custom=true\nsidebar_title=生存\n\
             sidebar_line=在线 | %other_server_online%\n"
        );
        match parse_config(&after) {
            Ok(_) => panic!("unknown placeholders must not affect the active configuration"),
            Err(line) => assert_eq!(
                after.lines().nth(line - 1),
                Some("sidebar_line=在线 | %other_server_online%")
            ),
        }
    }
}

pub(crate) const NPC_PACK: &str = "06c02bb1be5e66c13685c749d62ec583064ba794";
pub(crate) const V13_PACK: &str = "6b4370223258226ee51b81ad957cba4176ba5c08";
const V14_PACK: &str = "379a6e9ddc57f8afb4dd221e8210b0c0abc98753";
const V15_PACK: &str = "f6ec17ad6853f66b8d1610116d4fbab846b45cce";
use crate::pack_trace::Attempt;
static LAST_PACK: Mutex<Option<HashMap<u128, Attempt>>> = Mutex::new(None);

fn track_offer(uuid: u128, pack: u128, sent: bool) {
    LAST_PACK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(uuid, Attempt::begin(pack, if sent { -1 } else { -2 }));
}
fn pack_message(status: i32) -> &'static str {
    match status {
        0 => "§a[渡渡鸟] 材质包已加载。输入 /city 打开图片菜单。",
        1 => "§e[渡渡鸟] 已拒绝材质包，使用文字菜单。可用 /menupack 重新请求。",
        2 => "§c[渡渡鸟] 材质包下载失败，请检查网络后输入 /menupack。",
        3 => "§b[渡渡鸟] 已接受材质包，等待下载完成。",
        4 => "§b[渡渡鸟] 材质包下载完成，等待客户端加载。",
        5 => "§c[渡渡鸟] 客户端拒绝了下载链接，请联系管理员。",
        6 => "§c[渡渡鸟] 已下载，但客户端加载失败。暂用文字菜单。",
        7 => "§e[渡渡鸟] 客户端已丢弃该材质包，可输入 /menupack 重试。",
        -2 => "§c[渡渡鸟] 发送材质包请求失败，可用 /menupack 重试。",
        _ => "§e[渡渡鸟] 等待客户端回应。没有弹窗时请检查服务器资源包设置，输入 /menupack 重试。",
    }
}
pub(crate) fn report(host: &mut dyn ServerHost, p: PlayerRef) {
    let expected = CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|c| c.pack.as_ref().map(|pack| pack.id));
    let state = LAST_PACK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(&p.uuid()).copied());
    let text = match (expected, state) {
        (None, _) => "目前没有配置服务器材质包。",
        (Some(id), Some(attempt)) if id == attempt.pack => pack_message(attempt.status),
        _ => pack_message(-1),
    };
    let _ = p.tell(host, Text::literal(text));
}

static PACKS_READY: Mutex<Option<HashMap<u128, u128>>> = Mutex::new(None);

fn apply_pack_status(
    ready: &mut HashMap<u128, u128>,
    expected: Option<u128>,
    uuid: u128,
    reported: u128,
    status: i32,
) {
    if expected != Some(reported) {
        return;
    }
    if status == 0 {
        ready.insert(uuid, reported);
    } else if ready.get(&uuid) == Some(&reported) {
        ready.remove(&uuid);
    }
}

pub(crate) fn pack_status(host: &mut dyn ServerHost, uuid: u128, pack: u128, status: i32) {
    // Keep the CONFIG -> PACKS_READY lock order used when rendering a menu. Holding CONFIG
    // here prevents a config reload from advancing the pack between checking and recording it.
    let config = CONFIG.lock().unwrap_or_else(|error| error.into_inner());
    let expected = config
        .as_ref()
        .and_then(|menu| menu.pack.as_ref())
        .map(|offer| offer.id);
    let mut ready = PACKS_READY
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    apply_pack_status(
        ready.get_or_insert_with(HashMap::new),
        expected,
        uuid,
        pack,
        status,
    );
    drop(ready);
    if expected != Some(pack) || !(0..=7).contains(&status) {
        return;
    }
    let changed = {
        let mut last = LAST_PACK.lock().unwrap_or_else(|e| e.into_inner());
        let attempts = last.get_or_insert_with(HashMap::new);
        match attempts.get_mut(&uuid) {
            Some(a) if a.pack == pack => a.update(status),
            _ => {
                attempts.insert(uuid, Attempt::begin(pack, status));
                true
            }
        }
    };
    drop(config);
    if changed && let Some(p) = host.player(uuid) {
        let _ = p.tell(host, Text::literal(pack_message(status)));
    }
}

fn pack_identity(offer: &mod_api::ResourcePackOffer) -> (u128, &str) {
    (offer.id, offer.sha1.as_str())
}

fn pack_offer_changed(
    previous: Option<&mod_api::ResourcePackOffer>,
    next: Option<&mod_api::ResourcePackOffer>,
) -> bool {
    previous.map(pack_identity) != next.map(pack_identity)
}

pub(crate) fn forget_pack(uuid: u128) {
    if let Some(m) = LAST_PACK.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if let Some(attempt) = m.remove(&uuid) {
            attempt.finish();
        }
    }
    if let Some(ready) = PACKS_READY
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_mut()
    {
        ready.remove(&uuid);
    }
}

#[derive(Clone, Copy)]
struct Panel {
    city: bool,
    submenus: bool,
    board: bool,
    toolbar: bool,
    badges: bool,
}

pub(crate) fn title_pack_ready(uuid: u128) -> bool {
    ready_panel(uuid).is_some_and(|panel| panel.badges)
}

pub(crate) fn npc_badge_ready(uuid: u128) -> bool {
    matches!(
        applied_pack_sha1(uuid).as_deref(),
        Some(NPC_PACK) | Some(V13_PACK) | Some(V14_PACK) | Some(V15_PACK)
    )
}

/// The SHA of the pack this viewer actually applied, not the offered/pending pack.
pub(crate) fn applied_pack_sha1(uuid: u128) -> Option<String> {
    let config = CONFIG.lock().unwrap_or_else(|error| error.into_inner());
    let pack = config.as_ref()?.pack.as_ref()?;
    let ready = PACKS_READY
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    (ready.as_ref()?.get(&uuid) == Some(&pack.id)).then(|| pack.sha1.clone())
}

fn ready_panel(uuid: u128) -> Option<Panel> {
    let config = CONFIG.lock().unwrap_or_else(|error| error.into_inner());
    let pack = config.as_ref()?.pack.as_ref()?;
    let file = pack.url.rsplit('/').next()?;
    if !file.starts_with("horizon-traveller-panel-")
        || !file.ends_with(".zip")
        || PACKS_READY
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .and_then(|ready| ready.get(&uuid))
            != Some(&pack.id)
    {
        return None;
    }
    let board = file == "horizon-traveller-panel-v15.zip" && pack.sha1 == V15_PACK;
    let submenus = board
        || (file == "horizon-traveller-panel-v13.zip" && pack.sha1 == V13_PACK)
        || (file == "horizon-traveller-panel-v14.zip" && pack.sha1 == V14_PACK);
    let city = submenus
        || (file == "horizon-traveller-panel-v12.zip" && pack.sha1 == NPC_PACK)
        || file == "horizon-traveller-panel-v11.zip"
            && pack.sha1 == "63a5fb47e10e1d23933465a132cbd0347885ba4b";
    Some(Panel {
        board,
        city,
        submenus,
        toolbar: city
            || matches!(
                file,
                "horizon-traveller-panel-v9.zip" | "horizon-traveller-panel-v10.zip"
            ),
        badges: city || file == "horizon-traveller-panel-v10.zip",
    })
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
        let id = pack.id;
        let sent = player.push_resource_pack(host, pack).is_ok();
        track_offer(uuid, id, sent);
        if !sent {
            let _ = player.tell(host, Text::literal(pack_message(-2)));
        } else {
            let _ = player.tell(
                host,
                Text::literal("§b[渡渡鸟] 已发送材质包邀请，输入 /packstatus 查看状态。"),
            );
        }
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
            "Menu requires title, description, at least one button, and both pack_url and pack_sha1 if using a resource pack; an enabled custom sidebar also needs sidebar_title and at least one sidebar_line".to_owned()
        } else {
            format!("Invalid menu configuration at line {line}")
        }
    })?;
    let new_pack = next.pack.clone();
    let (old_pack, pack_changed) = {
        let mut config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
        let old_pack = config.replace(next).and_then(|menu| menu.pack);
        let changed = pack_offer_changed(old_pack.as_ref(), new_pack.as_ref());
        if changed {
            // Old readiness cannot revive if a previously-used pack is enabled again.
            let mut ready = PACKS_READY.lock().unwrap_or_else(|e| e.into_inner());
            *ready = None;
            *LAST_PACK.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        (old_pack, changed)
    };
    if pack_changed {
        for player in host.players().server_players() {
            if let Some(old) = &old_pack {
                let _ = player.pop_resource_pack(host, Some(old.id));
            }
            if let Some(new) = &new_pack {
                let result = player.push_resource_pack(host, new.clone());
                track_offer(player.uuid(), new.id, result.is_ok());
            }
        }
    }
    Ok(())
}

fn player_list(host: &dyn ServerHost, viewer: PlayerRef, requested: usize) -> Page {
    const PAGE_SIZE: usize = 14;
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
        .map(|name| Button::new(name, &format!("/tpa {name}"), Icon::Player))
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
    actions.push(command("返回玩家传送", "/menu player_teleport"));
    let description = if names.is_empty() {
        "当前没有其他在线玩家。".to_owned()
    } else {
        format!(
            "第 {current}/{pages} 页 · {} 位可选玩家。点击发送传送请求。",
            names.len()
        )
    };
    form("选择在线玩家", &description, actions)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Quest,
    Travel,
    Shop,
    Team,
    Guild,
    Player,
    Rank,
    Settings,
    Spawn,
    Home,
    Money,
    Clock,
    Admin,
    Back,
    Close,
    Action,
}

impl Icon {
    const ITEMS: [&'static str; 16] = [
        "minecraft:book",
        "minecraft:ender_pearl",
        "minecraft:emerald",
        "minecraft:shield",
        "minecraft:white_banner",
        "minecraft:player_head",
        "minecraft:golden_helmet",
        "minecraft:comparator",
        "minecraft:compass",
        "minecraft:red_bed",
        "minecraft:gold_ingot",
        "minecraft:clock",
        "minecraft:command_block",
        "minecraft:arrow",
        "minecraft:barrier",
        "minecraft:paper",
    ];
}

static ICON_KEYS: OnceLock<[mod_api::ItemKey; Icon::ITEMS.len()]> = OnceLock::new();

#[derive(Clone)]
enum Action {
    Shop(crate::title_shop::Action),
    Patrol,
    Run(String),
    Prompt { usage: String, back: Option<String> },
    PageInfo(String),
    Unavailable,
    Notice(&'static str),
    ReadOnly,
    EditStyle { name: String, edit: Edit },
    Close,
}

struct Button {
    label: String,
    icon: Icon,
    action: Action,
}

impl Button {
    fn new(label: &str, line: &str, icon: Icon) -> Self {
        Self {
            label: label.to_owned(),
            icon,
            action: Action::Run(line.to_owned()),
        }
    }

    fn unavailable(label: &str, icon: Icon) -> Self {
        Self {
            label: label.to_owned(),
            icon,
            action: Action::Unavailable,
        }
    }
}

struct Page {
    title: String,
    description: String,
    buttons: Vec<Option<Button>>,
    main: bool,
}

struct OpenMenu {
    window: i32,
    actions: Vec<Option<Action>>,
}

static OPEN_MENUS: Mutex<Option<HashMap<u128, OpenMenu>>> = Mutex::new(None);

fn command(label: &str, line: &str) -> Button {
    let icon = if label.starts_with("返回") || label.ends_with("一页") {
        Icon::Back
    } else {
        Icon::Action
    };
    Button::new(label, line, icon)
}

fn submit(label: &str, usage: &str) -> Button {
    Button {
        label: label.to_owned(),
        icon: Icon::Action,
        action: Action::Prompt {
            usage: usage.to_owned(),
            back: None,
        },
    }
}

fn submit_from(label: &str, usage: &str, back: &str) -> Button {
    let mut button = submit(label, usage);
    if let Action::Prompt { back: previous, .. } = &mut button.action {
        *previous = Some(back.to_owned());
    }
    button
}

fn form(title: &str, description: &str, buttons: Vec<Button>) -> Page {
    Page {
        title: title.to_owned(),
        description: description.to_owned(),
        buttons: buttons.into_iter().map(Some).collect(),
        main: false,
    }
}

fn page(title: &str, description: &str, mut actions: Vec<Button>) -> Page {
    actions.push(command("返回主菜单", "/menu"));
    form(title, description, actions)
}

fn entry(title: &str, description: &str, mut action: Button, back: &str) -> Page {
    if let Action::Prompt { back: previous, .. } = &mut action.action {
        *previous = Some(back.to_owned());
    }
    form(
        title,
        description,
        vec![action, command("返回上一级", back)],
    )
}

fn main_page(admin: bool) -> Page {
    let config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let defaults = parse_config(DEFAULT_CONFIG).expect("embedded menu config is valid");
    let config = config.as_ref().unwrap_or(&defaults);
    let configured = |route, icon| {
        config
            .buttons
            .iter()
            .find(|(_, line)| *line == route)
            .map(|(label, line)| Button::new(label, line, icon))
    };
    let mut buttons = vec![
        Some(Button::new("任务 · 渡渡鸟", "/menu city", Icon::Quest)),
        configured("/menu teleport", Icon::Travel),
        Some(Button::new("商店 · 聊天称号", "/menu shop", Icon::Shop)),
        Some(Button::unavailable("组队", Icon::Team)),
        Some(Button::unavailable("公会", Icon::Guild)),
        Some(Button::unavailable("好友", Icon::Player)),
        Some(Button::unavailable("排行", Icon::Rank)),
        configured("/menu info", Icon::Settings),
    ];
    for (label, line) in &config.buttons {
        let icon = match *line {
            "/spawn" => Icon::Spawn,
            "/menu homes" => Icon::Home,
            "/menu economy" => Icon::Money,
            _ => continue,
        };
        buttons.push(Some(Button::new(label, line, icon)));
    }
    buttons.push(Some(Button::new(
        "领取旅行时钟",
        "/menu clock",
        Icon::Clock,
    )));
    if admin {
        buttons.push(Some(Button::new("管理工具", "/menu admin", Icon::Admin)));
    }
    Page {
        title: config.title.clone(),
        description: config.description.clone(),
        buttons,
        main: true,
    }
}

// After a 9-slot banner: three 3×2 cards, three 3×1 cards and two smaller cards.
const CARD_AREAS: [(usize, usize, usize); 8] = [
    (9, 3, 2),
    (12, 3, 2),
    (15, 3, 2),
    (27, 3, 1),
    (30, 3, 1),
    (33, 3, 1),
    (37, 2, 1),
    (41, 3, 1),
];

const TOOLBAR: [(Icon, usize, usize); 6] = [
    (Icon::Spawn, 45, 2),
    (Icon::Home, 47, 1),
    (Icon::Money, 48, 2),
    (Icon::Clock, 50, 1),
    (Icon::Admin, 51, 2),
    (Icon::Close, 53, 1),
];

fn panel_title(title: &str, layout: u32, buttons: Option<&[Option<Button>]>) -> Text {
    let glyph = char::from_u32(0xE200 + layout).expect("panel variant");
    let mut layers = format!("{glyph}\u{e204}");
    if let Some(buttons) = buttons {
        for (i, (icon, _, _)) in TOOLBAR.iter().enumerate() {
            if matches!(icon, Icon::Close)
                || buttons.iter().flatten().any(|button| button.icon == *icon)
            {
                layers.push(char::from_u32(0xE210 + i as u32).expect("toolbar glyph"));
                layers.push('\u{e204}');
            }
        }
    }
    let mut art = Text::literal(layers);
    art.style.font = Some("horizon_menu:panel".into());
    art.style.color = Some("white".into());
    art.style.shadow_color = Some(0);
    Text::literal("").append(art).append(Text::literal(title))
}

fn invisible_button(
    host: &mut dyn ServerHost,
    key: mod_api::ItemKey,
    label: &str,
    hint: &str,
) -> Option<mod_api::ItemStack> {
    let mut stack = mod_api::ItemStack::new(key, 1)?;
    stack
        .apply_components(&Compound::from([(
            "minecraft:item_model".into(),
            Tag::String("horizon_menu:invisible".into()),
        )]))
        .ok()?;
    stack
        .set_display(host, Some(&Text::literal(label)), &[Text::literal(hint)])
        .ok()?;
    Some(stack)
}

fn destination_slots(first: usize) -> impl Iterator<Item = usize> {
    (0..3).flat_map(move |row| (0..3).map(move |column| first + row * 9 + column))
}

fn show(host: &mut dyn ServerHost, player: PlayerRef, mut page: Page, key: &str) {
    const MAIN_SLOTS: [usize; 8] = [1, 3, 5, 7, 10, 12, 14, 16];
    let ready = ready_panel(player.uuid());
    let custom = match key {
        "board" if ready.is_some_and(|panel| panel.board) => Some(0x2B),
        "city" if ready.is_some_and(|panel| panel.city) => Some(0x20),
        "pier" if ready.is_some_and(|panel| panel.city) => Some(0x21),
        "homes" if ready.is_some_and(|panel| panel.submenus) => Some(0x22),
        "economy" if ready.is_some_and(|panel| panel.submenus) => Some(0x23),
        "info" if ready.is_some_and(|panel| panel.submenus) => Some(0x24),
        "worlds" if ready.is_some_and(|panel| panel.submenus) => Some(0x25),
        "ferry" if ready.is_some_and(|panel| panel.submenus) => Some(0x26),
        "inn" if ready.is_some_and(|panel| panel.submenus) => Some(0x27),
        "welcome" if ready.is_some_and(|panel| panel.submenus) => Some(0x28),
        "player_teleport" if ready.is_some_and(|panel| panel.submenus) => Some(0x29),
        "teleport" if ready.is_some_and(|panel| panel.submenus) => Some(0x2A),
        _ => None,
    }
    .filter(|_| page.buttons.len() == 8);
    if custom.is_some() {
        let admin = player.permission_level(host).is_some_and(|v| v >= 2);
        page.buttons
            .extend(main_page(admin).buttons.into_iter().skip(8));
        page.main = true;
    }
    let panel = if page.main { ready } else { None };
    let art = panel.is_some();
    let toolbar = panel.is_some_and(|panel| panel.toolbar);
    let badges = title_pack_ready(player.uuid());
    let destinations = badges && key == "teleport" && custom.is_none();
    let rows: u8 = if destinations {
        4
    } else if art {
        6
    } else if page.main || page.buttons.len() > 8 {
        3
    } else {
        2
    };
    let size = usize::from(rows) * 9;
    let mut stacks = vec![None; size];
    let mut actions = vec![None; size];
    let keys = ICON_KEYS.get().expect("menu icons registered");
    let close = Button {
        label: "关闭菜单".to_owned(),
        icon: Icon::Close,
        action: Action::Close,
    };
    let preview_title = enabled_badge_preview(key)
        .and_then(|(index, _)| chat_style::BADGES.get(index).map(|(title, _)| *title))
        .and_then(|title| chat_style::title_display(title, badges));
    let title = if art {
        let layout =
            u32::from(page.buttons[1].is_some()) | (u32::from(page.buttons[7].is_some()) << 1);
        panel_title(
            &page.title,
            custom.unwrap_or(layout),
            toolbar.then_some(&page.buttons[8..]),
        )
    } else if destinations {
        let mut image = Text::literal("\u{e305}\u{e306}");
        image.style.font = Some("horizon_menu:destinations".into());
        image.style.color = Some("white".into());
        image.style.shadow_color = Some(0);
        Text::literal("")
            .append(image)
            .append(Text::literal(&page.title))
    } else if let Some(preview) = preview_title {
        Text::literal("")
            .append(preview)
            .append(Text::literal(format!("  {}", page.title)))
    } else {
        Text::literal(&page.title)
    };
    let mut footer = Vec::new();
    let mut alias_slot = None;
    // Keep the illustrated main and both teleport layouts byte-for-byte in their original slots.
    if !page.main && key != "teleport" {
        let occupied: Vec<_> = (0..size)
            .map(|slot| page.buttons.get(slot).is_some_and(Option::is_some))
            .collect();
        let existing_back = page.buttons.iter().rev().flatten().find_map(|button| {
            if let Action::Run(line) = &button.action
                && button.label.starts_with("返回")
                && (line == "/menu" || line.starts_with("/menu "))
            {
                Some((button.label.as_str(), line.as_str()))
            } else {
                None
            }
        });
        let slots = menu_footer::slots(
            &occupied,
            !page.description.trim().is_empty(),
            existing_back.is_some(),
        );
        if let Some(slot) = slots.info {
            footer.push((
                slot,
                Button {
                    label: "页面说明".to_owned(),
                    icon: Icon::Quest,
                    action: Action::PageInfo(page.description.clone()),
                },
            ));
        }
        if let Some((slot, (label, line))) = slots.back.zip(existing_back) {
            alias_slot = Some(slot);
            footer.push((slot, Button::new(label, line, Icon::Back)));
        }
    }
    let positions: Vec<_> = if art {
        for ((first, cols, rows), button) in CARD_AREAS.into_iter().zip(page.buttons.drain(..8)) {
            let Some(button) = button else { continue };
            let hint = if matches!(button.action, Action::Unavailable) {
                "尚未开放"
            } else {
                "点击选择"
            };
            let stack = invisible_button(host, keys[Icon::Action as usize], &button.label, hint);
            for y in 0..rows {
                for x in 0..cols {
                    let slot = first + y * 9 + x;
                    stacks[slot] = stack.clone();
                    actions[slot] = Some(button.action.clone());
                }
            }
        }
        if toolbar {
            for button in page.buttons.drain(..).flatten() {
                let Some((_, first, width)) =
                    TOOLBAR.iter().find(|(icon, _, _)| *icon == button.icon)
                else {
                    continue;
                };
                let stack =
                    invisible_button(host, keys[Icon::Action as usize], &button.label, "点击选择");
                for slot in *first..*first + *width {
                    stacks[slot] = stack.clone();
                    actions[slot] = Some(button.action.clone());
                }
            }
        }
        (45..size - 1).take(page.buttons.len()).collect()
    } else if destinations {
        for (first, button) in [1, 5].into_iter().zip(page.buttons.drain(..2).flatten()) {
            let hint = match &button.action {
                Action::Notice(message) => *message,
                _ => "点击传送",
            };
            let stack = invisible_button(host, keys[Icon::Action as usize], &button.label, hint);
            for slot in destination_slots(first) {
                stacks[slot] = stack.clone();
                actions[slot] = Some(button.action.clone());
            }
        }
        (27..size - 1).take(page.buttons.len()).collect()
    } else if page.main {
        MAIN_SLOTS
            .into_iter()
            .chain(18..size - 1)
            .take(page.buttons.len())
            .collect()
    } else {
        (0..size - 1).take(page.buttons.len()).collect()
    };
    for (slot, button) in positions
        .into_iter()
        .zip(page.buttons.drain(..))
        .filter_map(|(slot, button)| button.map(|button| (slot, button)))
        .chain(footer)
        .chain([(size - 1, close)])
    {
        if toolbar && button.icon == Icon::Close {
            stacks[slot] = invisible_button(
                host,
                keys[Icon::Action as usize],
                &button.label,
                "关闭旅行者手册",
            );
            actions[slot] = Some(button.action);
            continue;
        }
        let Some(mut stack) = mod_api::ItemStack::new(keys[button.icon as usize], 1) else {
            continue;
        };
        let hint = match &button.action {
            Action::Shop(action) => shop::hint(*action),
            Action::Patrol => "查看下一盏灯，站在灯下可登记",
            Action::Unavailable => "尚未开放",
            Action::Notice(message) => *message,
            Action::ReadOnly => "仅显示当前状态，不会修改称号",
            Action::EditStyle { .. } => "点击保存并立即应用",
            Action::Run(line) if line.starts_with("/menu badge_") => "点击预览，不会发放",
            Action::Prompt { .. } => "点击查看指令，不会执行",
            Action::PageInfo(_) => "点击查看页面说明",
            Action::Close => "关闭旅行者手册",
            Action::Run(_) if page.main => &page.description,
            Action::Run(_) => "点击选择",
        };
        let mut lore = vec![Text::literal(hint)];
        if let Action::PageInfo(text) = &button.action {
            lore.extend(menu_footer::wrap_tip(text).into_iter().map(Text::literal));
        } else if !page.main && alias_slot != Some(slot) && !page.description.is_empty() {
            lore.push(Text::literal(&page.description));
        }
        let mut label = Text::literal(&button.label);
        if badges
            && let Action::Run(line) = &button.action
            && let Some((index, _)) = line.strip_prefix("/menu ").and_then(enabled_badge_preview)
            && let Some((title, _)) = chat_style::BADGES.get(index)
            && let Some(preview) = chat_style::title_display(title, true)
        {
            lore.insert(0, preview);
        }
        if let Action::EditStyle {
            edit: Edit::Color(Some(color)),
            ..
        } = &button.action
        {
            label.style.color = Some(format!("#{:06x}", color.0));
        }
        if stack.set_display(host, Some(&label), &lore).is_ok() {
            if matches!(button.icon, Icon::Player)
                && matches!(&button.action, Action::Run(line) if line.starts_with("/tpa ") || line.starts_with("/menu style_"))
            {
                let profile = Compound::from([(
                    "minecraft:profile".into(),
                    Tag::compound([("name", Tag::String(button.label.as_str().into()))]),
                )]);
                let _ = stack.apply_components(&profile);
            }
            stacks[slot] = Some(stack);
            actions[slot] = Some(button.action);
        }
    }
    let uuid = player.uuid();
    match host.open_menu(uuid, rows, title, stacks, mod_api::MenuReplace::InPlace) {
        Ok(Some(window)) => {
            OPEN_MENUS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(uuid, OpenMenu { window, actions });
        }
        _ => {
            let _ = player.tell(
                host,
                Text::literal("菜单暂时打不开。输入 /help_cn 查看基础指令。"),
            );
        }
    }
}

pub(crate) fn forget_menu(uuid: u128, window: Option<i32>) {
    let mut open = OPEN_MENUS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(open) = open.as_mut() {
        if open
            .get(&uuid)
            .is_some_and(|menu| window.is_none_or(|id| menu.window == id))
        {
            open.remove(&uuid);
        }
    }
}

pub(crate) fn click(host: &mut dyn ServerHost, event: &mod_api::MenuClickedEvent) {
    if event.mode != 0 || !(0..=1).contains(&event.button) {
        return;
    }
    let Ok(slot) = usize::try_from(event.slot) else {
        return;
    };
    let action = OPEN_MENUS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|menus| menus.get(&event.uuid))
        .filter(|menu| menu.window == event.window)
        .and_then(|menu| menu.actions.get(slot))
        .cloned()
        .flatten();
    let Some(action) = action else { return };
    let Some(player) = host
        .players()
        .server_players()
        .into_iter()
        .find(|p| p.uuid() == event.uuid)
    else {
        return;
    };
    match action {
        Action::Shop(action) => shop::click(host, player, action),
        Action::Patrol => {
            host.close_menu(event.uuid);
            crate::patrol(host, player);
        }
        Action::Run(line) if line == "/menu" => open(host, player, "main"),
        Action::Run(line) if line.starts_with("/menu ") && line != "/menu clock" => {
            open(host, player, &line[6..])
        }
        Action::Run(line) => {
            host.close_menu(event.uuid);
            if line == "/menu clock" {
                give_clock(host, player);
            } else {
                crate::run_menu_command(host, player, &line);
            }
        }
        Action::Prompt { usage, back } => {
            host.close_menu(event.uuid);
            let hint = menu_footer::prompt_hint(&usage, back.as_deref());
            let _ = player.tell(host, Text::literal(hint));
        }
        Action::PageInfo(text) => {
            let _ = player.tell(host, Text::literal(text));
        }
        Action::Unavailable => {
            let _ = player.tell(host, Text::literal("这个功能尚未开放。"));
        }
        Action::Notice(message) => {
            // Keep destination choices open when the selected point is unavailable.
            let _ = player.tell(host, Text::literal(message));
        }
        Action::ReadOnly => {}
        Action::EditStyle { name, edit } => apply_style(host, player, &name, edit),
        Action::Close => host.close_menu(event.uuid),
    }
}

pub(crate) fn apply_style(host: &mut dyn ServerHost, admin: PlayerRef, name: &str, edit: Edit) {
    if !admin.permission_level(host).is_some_and(|level| level >= 2) {
        return;
    }
    match chat_style::update(host, name, edit) {
        Ok(()) => open(host, admin, &format!("style_{name}")),
        Err(error) => {
            let _ = admin.tell(host, Text::literal(format!("玩家样式保存失败：{error}")));
        }
    }
}

fn style_button(label: &str, name: &str, icon: Icon, edit: Edit) -> Button {
    Button {
        label: label.to_owned(),
        icon,
        action: Action::EditStyle {
            name: name.to_owned(),
            edit,
        },
    }
}

fn style_picker(host: &dyn ServerHost, requested: usize) -> Page {
    const PAGE_SIZE: usize = 12;
    let mut names: Vec<_> = host
        .players()
        .server_players()
        .into_iter()
        .filter_map(|p| p.name(host))
        .filter(|name| chat_style::valid_name(name))
        .collect();
    names.extend(chat_style::names());
    names.sort_unstable_by_key(|name| name.to_ascii_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let pages = names.len().div_ceil(PAGE_SIZE).max(1);
    let current = requested.clamp(1, pages);
    let mut actions: Vec<_> = names
        .iter()
        .skip((current - 1) * PAGE_SIZE)
        .take(PAGE_SIZE)
        .map(|name| Button::new(name, &format!("/menu style_{name}"), Icon::Player))
        .collect();
    if current > 1 {
        actions.push(command("上一页", &format!("/menu styles_{}", current - 1)));
    }
    if current < pages {
        actions.push(command("下一页", &format!("/menu styles_{}", current + 1)));
    }
    actions.push(submit("按 ID 查找离线玩家", "/chatstyle open <玩家ID>"));
    actions.push(command("返回管理工具", "/menu admin"));
    form(
        "玩家聊天样式",
        &format!("选择玩家 · 第 {current}/{pages} 页"),
        actions,
    )
}

fn style_editor(name: &str) -> Page {
    let style = chat_style::get(name);
    let state = |on| if on { "开" } else { "关" };
    let title = if style.title.is_empty() {
        "无称号"
    } else {
        &style.title
    };
    let color = match style.color {
        None => "原版".to_owned(),
        Some(chat_style::Color(start, end)) if start == end => format!("#{start:06X}"),
        Some(chat_style::Color(start, end)) => format!("#{start:06X} → #{end:06X}"),
    };
    form(
        &format!(
            "{name} · {}",
            if style.title.chars().count() > 4 {
                "自定义"
            } else {
                title
            }
        ),
        &format!("玩家：{name} · 当前称号：{title} · ID 颜色：{color}"),
        chat_style::BADGES
            .iter()
            .enumerate()
            .map(|(index, (badge, _))| {
                let label = if *badge == style.title {
                    format!("{badge} · 已佩戴")
                } else {
                    format!("{badge} · 预览")
                };
                Button::new(&label, &format!("/menu badge_{index}_{name}"), Icon::Quest)
            })
            .chain([
                submit_from(
                    "输入自定义称号",
                    &format!("/chatstyle title {name} <称号>"),
                    &format!("/menu style_{name}"),
                ),
                style_button("清除称号", name, Icon::Close, Edit::Title(String::new())),
                Button::new(
                    "ID 颜色与渐变",
                    &format!("/menu palette_{name}"),
                    Icon::Settings,
                ),
                style_button(
                    &format!("ID 粗体：{}", state(style.bold)),
                    name,
                    Icon::Action,
                    Edit::ToggleBold,
                ),
                style_button(
                    &format!("ID 斜体：{}", state(style.italic)),
                    name,
                    Icon::Action,
                    Edit::ToggleItalic,
                ),
                style_button(
                    &format!("ID 下划线：{}", state(style.underline)),
                    name,
                    Icon::Action,
                    Edit::ToggleUnderline,
                ),
                style_button("重置全部样式", name, Icon::Close, Edit::Reset),
                command("返回玩家列表", "/menu styles_1"),
                equipped_title_button(name, &style.title),
            ])
            .collect(),
    )
}

fn equipped_title_button(name: &str, current: &str) -> Button {
    let shown = if current.is_empty() {
        "无称号"
    } else {
        current
    };
    let label = format!("当前佩戴：{shown}");
    if let Some(index) = chat_style::BADGES
        .iter()
        .position(|(badge, _)| *badge == current)
    {
        Button::new(&label, &format!("/menu badge_{index}_{name}"), Icon::Quest)
    } else {
        Button {
            label,
            icon: Icon::Rank,
            action: Action::ReadOnly,
        }
    }
}

fn enabled_badge_preview(key: &str) -> Option<(usize, &str)> {
    let (index, name) = key.strip_prefix("badge_")?.split_once('_')?;
    let index = index.parse::<usize>().ok()?;
    (index < chat_style::BADGES.len() && chat_style::valid_name(name)).then_some((index, name))
}

fn badge_preview(name: &str, index: usize) -> Page {
    let style = chat_style::get(name);
    badge_preview_for(name, index, &style.title)
}

fn badge_preview_for(name: &str, index: usize, current: &str) -> Page {
    let (title, _) = chat_style::BADGES[index];
    let equipped = current == title;
    let current = if current.is_empty() {
        "无称号"
    } else {
        current
    };
    let hint = if equipped {
        format!("玩家：{name} · 当前佩戴：{title}。此页只预览。")
    } else {
        format!("玩家：{name} · 当前佩戴：{current} · 正在预览：{title}。确认发放前不会变更。")
    };
    let back = command("返回玩家样式", &format!("/menu style_{name}"));
    let mut actions = Vec::new();
    if !equipped {
        actions.push(style_button(
            "确认发放此称号",
            name,
            Icon::Quest,
            Edit::Title(title.to_owned()),
        ));
    }
    actions.push(back);
    let header = if equipped {
        "称号预览 · 已佩戴"
    } else {
        "称号预览 · 未佩戴"
    };
    form(header, &hint, actions)
}

fn destinations_page(_host: &dyn ServerHost) -> Page {
    form(
        "快捷传送",
        "选好目的地即可安全传送。",
        vec![
            command("渡渡鸟主城", "/harbor"),
            command("生存大陆", "/survival"),
            command("玩家传送", "/menu player_teleport"),
            command("回主城 · /spawn", "/spawn"),
            command("活动世界", "/worlds tp events"),
            command("世界与渡口", "/menu worlds"),
            command("传送码头", "/menu pier"),
            command("返回主菜单", "/menu"),
        ],
    )
}

fn player_teleport_page() -> Page {
    form(
        "玩家传送",
        "传送请求需要对方同意。",
        vec![
            command("选择在线玩家", "/menu tpa_list_1"),
            command("接受收到的请求", "/tpaccept"),
            command("拒绝收到的请求", "/tpdeny"),
            command("输入玩家名传送", "/menu tpa"),
            command("前往渡渡鸟", "/harbor"),
            command("前往生存大陆", "/survival"),
            command("传送码头", "/menu pier"),
            command("返回快捷传送", "/menu teleport"),
        ],
    )
}
fn style_palette(name: &str) -> Page {
    let mut actions: Vec<_> = chat_style::PALETTE
        .iter()
        .map(|&(label, color)| style_button(label, name, Icon::Settings, Edit::Color(Some(color))))
        .collect();
    actions.push(style_button(
        "还原原版颜色",
        name,
        Icon::Action,
        Edit::Color(None),
    ));
    actions.push(submit(
        "自定义颜色或渐变",
        &format!("/chatstyle color {name} <#起始色> [#结束色]"),
    ));
    actions.push(command("返回玩家样式", &format!("/menu style_{name}")));
    form(
        &format!("ID 颜色 · {name}"),
        "渐变按玩家 ID 的字符过渡。",
        actions,
    )
}

fn information_page(guide: bool) -> Page {
    let mut info = page(
        "服务器与设置",
        "查看服务器信息，或调整个人显示。",
        vec![
            command("服务器与在线信息", "/serverinfo"),
            command("查看当前延迟", "/ping"),
            command("开启或关闭侧栏", "/sb"),
            command("中文指令帮助", "/help_cn"),
            command("渡渡鸟服务大厅", "/menu city"),
            command("世界与渡口", "/menu worlds"),
            command(
                "预览个人变量",
                "/papi %player_name% | %eco_balance% | %player_ping%ms",
            ),
        ],
    );
    if guide {
        // Append after the existing return button; none of the original slots move.
        info.buttons
            .push(Some(Button::new("新手两步", "/menu guide", Icon::Action)));
    }
    info
}

fn starter_guide_page() -> Page {
    form(
        "新手两步",
        "先选目的地。找到安全落脚点后，再把它保存为家。",
        vec![
            Button::new("1. 选择目的地", "/menu teleport", Icon::Travel),
            Button::new("2. 打开我的家", "/menu homes", Icon::Home),
            command("返回服务器与设置", "/menu info"),
        ],
    )
}

pub(crate) fn open(host: &mut dyn ServerHost, player: PlayerRef, key: &str) {
    let admin = player
        .permission_level(host)
        .is_some_and(|level| level >= 2);
    let page = match key {
        "main" => main_page(admin),
        "shop" => shop::catalog(host, player),
        "homes" => form(
            "我的家园",
            "默认家与命名家可以分别保存。",
            vec![
                command("回到默认家", "/home"),
                command("在当前位置设置默认家", "/sethome"),
                command("前往命名家", "/menu home_go"),
                command("设置命名家", "/menu home_set"),
                command("删除一个家", "/menu home_remove"),
                command("安家驿站", "/menu inn"),
                command("前往渡渡鸟", "/harbor"),
                command("返回主菜单", "/menu"),
            ],
        ),
        "home_go" => entry(
            "前往命名家",
            "请输入之前保存的名字。",
            submit("确认传送", "/home <家名>"),
            "/menu homes",
        ),
        "home_set" => entry(
            "设置命名家",
            "将当前位置保存为这个名字。",
            submit("确认保存", "/sethome <家名>"),
            "/menu homes",
        ),
        "home_remove" => entry(
            "删除一个家",
            "删除后无法恢复。默认家的名字是 default。",
            submit("确认删除", "/delhome <家名>"),
            "/menu homes",
        ),
        "city" => form(
            "渡渡鸟 · 服务大厅",
            "选择一位街坊，或翻开新客手册。",
            vec![
                Button::new("报信人 · 小满｜公告栏", "/menu board", Icon::Quest),
                Button::new("船夫 · 江远｜传送码头", "/menu pier", Icon::Travel),
                Button::new("引路人 · 小渡｜问路", "/menu ferry", Icon::Player),
                Button::new("账房 · 沈掌柜｜金币与转账", "/menu economy", Icon::Money),
                Button::new("驿丞 · 林舟｜安家驿站", "/menu inn", Icon::Home),
                Button::new("初来乍到 · 新客手册", "/menu welcome", Icon::Settings),
                command("世界与渡口", "/menu worlds"),
                command("返回主菜单", "/menu"),
            ],
        ),
        "board" | "bulletins" => {
            let illustrated = ready_panel(player.uuid()).is_some_and(|panel| panel.board);
            let mut actions = Vec::new();
            let mut note = |label: String, text: String| {
                actions.push(Button {
                    label,
                    icon: Icon::Quest,
                    action: Action::PageInfo(text),
                })
            };
            if key == "bulletins" || !illustrated {
                match crate::persistence::read(host, |s| s.notices.clone()) {
                    Ok(items) => {
                        for (i, item) in items.iter().take(6).enumerate() {
                            if let Some(t) = crate::city::notice(item) {
                                note(
                                    format!(
                                        "第 {} 号 · {}",
                                        i + 1,
                                        t.chars().take(14).collect::<String>()
                                    ),
                                    t,
                                );
                            }
                        }
                    }
                    Err(_) => note("临时公告暂不可读".into(), "请稍后重新打开公告栏。".into()),
                }
            }
            if key == "bulletins" {
                if actions.is_empty() {
                    actions.push(Button {
                        label: "暂无快讯".into(),
                        icon: Icon::Quest,
                        action: Action::PageInfo("小满还没有收到新消息，稍后再来看看吧。".into()),
                    });
                }
                actions.push(command("返回公告栏", "/menu board"));
                form("小满 · 渡口快讯", "点选快讯查看全文。", actions)
            } else {
                note("渡口告示 · 出行前".into(),"输入 /spawn 或 /harbor 可到渡渡鸟主城广场。回生存大陆请用 /survival。想去其他世界，先点下方「查看开放世界」。".into());
                note(
                "旅人守则 · 建造与交易".into(),
                "请保留公共道路与他人建筑。转账前当面核对玩家名与金额。管理员不会索要账号密码。"
                    .into(),
            );
                actions.push(Button {
                    label: "雾港巡灯 · 查看线索或登记".into(),
                    icon: Icon::Quest,
                    action: Action::Patrol,
                });
                if illustrated {
                    actions.push(command("查看渡口快讯", "/menu bulletins"));
                    actions.push(command("传送码头", "/menu pier"));
                    actions.push(command("新客手册", "/menu welcome"));
                }
                actions.push(command("查看开放世界", "/worlds list"));
                actions.push(command("返回服务大厅", "/menu city"));
                form("小满 · 渡口公告栏", "点选告示查看全文。", actions)
            }
        }
        "pier" => form(
            "渡渡鸟 · 传送码头",
            "选好目的地再出发。",
            vec![
                command("主城广场 · /spawn", "/spawn"),
                destinations_page(host)
                    .buttons
                    .remove(1)
                    .expect("survival card"),
                command("玩家传送", "/menu player_teleport"),
                command("渡口入口 · /harbor", "/harbor"),
                command("活动世界 · 入口", "/worlds tp events"),
                command("当前世界", "/worlds where"),
                command("开放世界", "/worlds list"),
                command("返回服务大厅", "/menu city"),
            ],
        ),
        "inn" => form(
            "林舟 · 安家驿站",
            "先找到安全落脚处，再记录家的位置。",
            vec![
                command("我的家园", "/menu homes"),
                command("回到默认家", "/home"),
                command("拜访好友", "/menu player_teleport"),
                command("在当前位置设置默认家", "/sethome"),
                command("领取旅行时钟", "/menu clock"),
                command("前往传送码头", "/menu pier"),
                command("前往渡渡鸟", "/harbor"),
                command("返回服务大厅", "/menu city"),
            ],
        ),
        "welcome" => form(
            "新客手册 · 初到渡渡鸟",
            "按顺序熟悉渡口，也可以随时回来。",
            vec![
                command("一 · 查阅渡口告示", "/menu board"),
                command("二 · 领取旅行时钟", "/menu clock"),
                command("三 · 前往渡渡鸟主城", "/harbor"),
                command("四 · 了解可去的世界", "/worlds list"),
                command("五 · 到驿站学习安家", "/menu inn"),
                command("六 · 了解转账与余额", "/menu economy"),
                command("七 · 咨询渡口向导", "/menu ferry"),
                command("返回服务大厅", "/menu city"),
            ],
        ),
        "cityadmin" if admin => form(
            "主城管理",
            "角色代号 guide、boat、herald、bank、warden",
            vec![
                submit("发布公告", "/citypost add <正文>"),
                submit("撤下公告", "/citypost remove <序号>"),
                submit("绑定村民 · 主手右键", "/citynpc bind <角色代号>"),
                submit("查询角色", "/citynpc status <角色代号>"),
                submit("解除绑定", "/citynpc clear <角色代号>"),
                command("查看公告栏", "/menu board"),
                command("返回管理工具", "/menu admin"),
            ],
        ),
        "worlds" => form(
            "世界与渡口",
            "传送前会检查目标世界和落点。",
            vec![
                command("渡渡鸟 · 主城广场", "/harbor"),
                command("回主城广场 · /spawn", "/spawn"),
                command("活动世界", "/worlds tp events"),
                command("查看所在世界", "/worlds where"),
                command("查看开放世界", "/worlds list"),
                command("渡口向导", "/menu ferry"),
                command("传送码头", "/menu pier"),
                command("返回服务器与设置", "/menu info"),
            ],
        ),
        "ferry" => form(
            "渡口向导",
            "想去哪里？我可以帮你认路。",
            vec![
                command("初到此地", "/harborguide first"),
                command("如何前往朋友身边", "/harborguide routes"),
                command("前往渡渡鸟主城", "/harbor"),
                command("查看渡渡鸟状态", "/worlds info harbor"),
                command("查看活动世界", "/worlds info events"),
                command("前往码头", "/menu pier"),
                command("查看公告栏", "/menu board"),
                command("返回服务大厅", "/menu city"),
            ],
        ),
        "teleport" => destinations_page(host),
        "player_teleport" => player_teleport_page(),
        key if key.starts_with("tpa_list_") => {
            player_list(host, player, key["tpa_list_".len()..].parse().unwrap_or(1))
        }
        "tpa" => entry(
            "发起传送请求",
            "输入想前往的在线玩家。",
            submit("发送请求", "/tpa <玩家>"),
            "/menu player_teleport",
        ),
        "economy" => form(
            "金币与转账",
            "查询自己的余额，或向在线玩家转账。",
            vec![
                command("查看金币余额", "/bal"),
                command("向玩家转账", "/menu pay"),
                command("渡渡鸟服务大厅", "/menu city"),
                command("前往传送码头", "/menu pier"),
                command("我的家园", "/menu homes"),
                command("新客手册", "/menu welcome"),
                command("渡口公告栏", "/menu board"),
                command("返回主菜单", "/menu"),
            ],
        ),
        "pay" => entry(
            "向玩家转账",
            "确认玩家和金额后再提交。",
            submit("确认转账", "/pay <玩家> <金额>"),
            "/menu economy",
        ),
        "info" => information_page(starter_guide_enabled()),
        "guide" if starter_guide_enabled() => starter_guide_page(),
        key if admin && enabled_badge_preview(key).is_some() => {
            let _ = chat_style::ensure_loaded(host);
            match enabled_badge_preview(key) {
                Some((index, name)) => badge_preview(name, index),
                None => return,
            }
        }
        key if admin && key.starts_with("styles_") => {
            let _ = chat_style::ensure_loaded(host);
            style_picker(host, key["styles_".len()..].parse().unwrap_or(1))
        }
        key if admin
            && key
                .strip_prefix("style_")
                .is_some_and(chat_style::valid_name) =>
        {
            let _ = chat_style::ensure_loaded(host);
            style_editor(&key["style_".len()..])
        }
        key if admin
            && key
                .strip_prefix("palette_")
                .is_some_and(chat_style::valid_name) =>
        {
            style_palette(&key["palette_".len()..])
        }
        "admin" if admin => page(
            "管理工具",
            "此页操作需要管理员权限。",
            vec![
                Button::new("玩家称号与 ID 样式", "/menu styles_1", Icon::Player),
                command("将这里设为主城", "/menu spawn_set"),
                command("将这里设为生存大陆", "/menu survival_set"),
                command("增加玩家金币", "/menu eco_give"),
                command("扣减玩家金币", "/menu eco_take"),
                command("设定玩家余额", "/menu eco_set"),
                command("主城与公告管理", "/menu cityadmin"),
            ],
        ),
        "spawn_set" if admin => entry(
            "设置主城",
            "主城会改为你当前站立的位置。",
            command("确认设置主城", "/setspawn"),
            "/menu admin",
        ),
        "survival_set" if admin => entry(
            "设置生存大陆传送点",
            "请站在玩家可以安全落地的位置。",
            command("确认设置生存大陆传送点", "/setsurvival"),
            "/menu admin",
        ),
        "eco_give" if admin => entry(
            "增加玩家金币",
            "输入在线玩家与金额。",
            submit("确认增加", "/eco give <玩家> <金额>"),
            "/menu admin",
        ),
        "eco_take" if admin => entry(
            "扣减玩家金币",
            "输入在线玩家与金额。",
            submit("确认扣减", "/eco take <玩家> <金额>"),
            "/menu admin",
        ),
        "eco_set" if admin => entry(
            "设定玩家余额",
            "此操作会替换该玩家的当前余额。",
            submit("确认设定", "/eco set <玩家> <金额>"),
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

    show(host, player, page, key);
}

#[cfg(test)]
mod display_regression_tests {
    use super::{
        Action, Edit, badge_preview_for, destination_slots, enabled_badge_preview,
        equipped_title_button,
    };

    #[test]
    fn equipped_preview_has_no_edit_action() {
        let page = badge_preview_for("Player_One", 2, "深海领主");
        assert_eq!(page.title, "称号预览 · 已佩戴");
        assert!(page.description.contains("当前佩戴：深海领主"));
        assert_eq!(page.buttons.len(), 1);
        assert!(matches!(
            page.buttons[0].as_ref().map(|button| &button.action),
            Some(Action::Run(_))
        ));
    }

    #[test]
    fn candidate_preview_displays_current_title_and_explicit_confirmation() {
        let page = badge_preview_for("CustomUser", 0, "我的称号");
        assert_eq!(page.title, "称号预览 · 未佩戴");
        assert!(page.description.contains("当前佩戴：我的称号"));
        assert!(page.description.contains("正在预览：红石精英"));
        assert_eq!(page.buttons.len(), 2);
        match page.buttons[0].as_ref().map(|button| &button.action) {
            Some(Action::EditStyle {
                name,
                edit: Edit::Title(title),
            }) => {
                assert_eq!(name, "CustomUser");
                assert_eq!(title, "红石精英");
            }
            _ => panic!("preview must require its explicit confirmation to edit"),
        }
    }

    #[test]
    fn current_badge_links_to_preview_not_to_title_edit() {
        let current = equipped_title_button("Player_One", "深海领主");
        assert_eq!(current.label, "当前佩戴：深海领主");
        let Action::Run(line) = current.action else {
            panic!("preset badge must open its preview");
        };
        assert_eq!(
            line.strip_prefix("/menu ").and_then(enabled_badge_preview),
            Some((2, "Player_One"))
        );
    }

    #[test]
    fn no_title_and_custom_title_are_read_only() {
        for (shown, title) in [("无称号", ""), ("我的称号", "我的称号")] {
            let status = equipped_title_button("Player_One", title);
            assert_eq!(status.label, format!("当前佩戴：{shown}"));
            assert!(matches!(status.action, Action::ReadOnly));
        }
    }

    #[test]
    fn destination_cards_cover_all_eighteen_original_slots() {
        assert_eq!(
            destination_slots(1).collect::<Vec<_>>(),
            [1, 2, 3, 10, 11, 12, 19, 20, 21]
        );
        assert_eq!(
            destination_slots(5).collect::<Vec<_>>(),
            [5, 6, 7, 14, 15, 16, 23, 24, 25]
        );
    }
}

#[cfg(test)]
mod pack_selector_tests {
    use super::{apply_pack_status, pack_offer_changed};
    use mod_api::ResourcePackOffer;
    use std::collections::HashMap;

    fn offer(id: u128, marker: char) -> ResourcePackOffer {
        let mut offer = ResourcePackOffer::new(id, "https://example.invalid/pack.zip");
        offer.sha1 = marker.to_string().repeat(40);
        offer
    }

    #[test]
    fn late_a_success_or_failure_never_overwrites_applied_b() {
        let mut ready = HashMap::new();
        apply_pack_status(&mut ready, Some(2), 17, 2, 0);
        for status in 0..=7 {
            apply_pack_status(&mut ready, Some(2), 17, 1, status);
            assert_eq!(ready.get(&17), Some(&2));
        }
    }

    #[test]
    fn old_success_is_ignored_before_b_applies_or_when_pack_is_disabled() {
        let mut ready = HashMap::new();
        for expected in [Some(2), None] {
            apply_pack_status(&mut ready, expected, 17, 1, 0);
            assert!(!ready.contains_key(&17));
        }
    }

    #[test]
    fn current_pending_or_failure_is_text_and_current_applied_is_per_viewer() {
        let mut ready = HashMap::new();
        apply_pack_status(&mut ready, Some(2), 22, 2, 0);
        for status in 1..=7 {
            apply_pack_status(&mut ready, Some(2), 17, 2, status);
            assert!(!ready.contains_key(&17));
            apply_pack_status(&mut ready, Some(2), 17, 2, 0);
            assert_eq!(ready.get(&17), Some(&2));
            apply_pack_status(&mut ready, Some(2), 17, 2, status);
            assert!(!ready.contains_key(&17));
            assert_eq!(ready.get(&22), Some(&2));
        }
    }

    #[test]
    fn same_pack_reload_never_reoffers_but_changed_identity_does() {
        let old = offer(1, 'a');
        let mut same = old.clone();
        same.url = "https://mirror.example.invalid/pack.zip".to_owned();
        assert!(!pack_offer_changed(Some(&old), Some(&same)));
        assert!(!pack_offer_changed(None, None));
        assert!(pack_offer_changed(None, Some(&old)));
        assert!(pack_offer_changed(Some(&old), None));
        assert!(pack_offer_changed(Some(&old), Some(&offer(2, 'b'))));
        assert!(pack_offer_changed(Some(&old), Some(&offer(1, 'b'))));
    }
}

#[cfg(test)]
mod starter_guide_tests {
    use super::{Action, DEFAULT_CONFIG, Page, information_page, parse_config, starter_guide_page};

    fn actions(page: Page) -> Vec<(String, String)> {
        page.buttons
            .into_iter()
            .map(|button| {
                let button = button.expect("guide pages should have configured slots");
                let Action::Run(line) = button.action else {
                    panic!("guide buttons should only follow real local public routes");
                };
                (button.label, line)
            })
            .collect()
    }

    #[test]
    fn guide_is_off_unless_configured() {
        assert!(!parse_config(DEFAULT_CONFIG).unwrap().starter_guide);
        let disabled = format!("{DEFAULT_CONFIG}\nstarter_guide=false\n");
        assert!(!parse_config(&disabled).unwrap().starter_guide);
        let enabled = format!("{DEFAULT_CONFIG}\nstarter_guide=true\n");
        assert!(parse_config(&enabled).unwrap().starter_guide);
    }

    #[test]
    fn invalid_and_duplicate_guide_settings_are_rejected() {
        for setting in [
            "starter_guide=maybe",
            "starter_guide=true\nstarter_guide=false",
        ] {
            let input = format!("{DEFAULT_CONFIG}\n{setting}\n");
            assert_eq!(parse_config(&input).err(), Some(input.lines().count()));
        }
    }

    #[test]
    fn guide_does_not_reorder_the_settings_or_remove_return() {
        let before = actions(information_page(false));
        let after = actions(information_page(true));
        assert_eq!(&after[..before.len()], &before);
        assert_eq!(before.last().unwrap().1, "/menu");
        assert_eq!(after.last().unwrap().1, "/menu guide");
    }

    #[test]
    fn two_steps_do_not_teleport_or_save_a_home_themselves() {
        let routes = actions(starter_guide_page())
            .into_iter()
            .map(|(_, route)| route)
            .collect::<Vec<_>>();
        assert_eq!(routes, ["/menu teleport", "/menu homes", "/menu info"]);
    }
}
