use mod_api::Hooks;
use persistence::SavedPos;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

mod chat_packets;
mod chat_style;
mod harbor_writer;
mod menu;
mod menu_footer;
mod nameplates;
mod pack_trace;
mod sidebar_art;
mod sidebar_profile;

mod city;
mod daily;
mod guide_npc;
mod harbor_bounds;
mod harbor_guide;
mod lantern;
mod persistence;
mod player_areas;
mod protection;
mod quest_bar;
mod return_guard;
mod runtime_worlds;
mod title_shop;

#[derive(Default)]
struct PluginState {
    tpa_requests: HashMap<u128, u128>,
    tick_counter: u64,
}

static STATE: OnceLock<Mutex<PluginState>> = OnceLock::new();

fn state() -> &'static Mutex<PluginState> {
    STATE.get_or_init(|| Mutex::new(PluginState::default()))
}

struct PlayerDisplay {
    name: String,
    ping: String,
    position: [String; 3],
    online: String,
    maximum: String,
    balance: String,
}

impl PlayerDisplay {
    fn capture(
        host: &dyn mod_api::ServerHost,
        player: mod_api::PlayerRef,
        online_count: usize,
        max_players: u32,
    ) -> Self {
        let name = player.name(host).unwrap_or_else(|| "玩家".to_string());
        let ping = player.latency(host).unwrap_or(0).to_string();
        let position = player
            .entity()
            .position(host)
            .unwrap_or([0.0, 64.0, 0.0])
            .map(|coordinate| format!("{coordinate:.1}"));
        let balance = persistence::read(host, |data| data.balance(player.uuid()))
            .map(|balance| balance.to_string())
            .unwrap_or_else(|_| "—".to_owned());
        Self {
            name,
            ping,
            position,
            online: online_count.to_string(),
            maximum: max_players.to_string(),
            balance,
        }
    }

    fn legacy(&self, template: &str) -> String {
        template
            .replace("%player_name%", &self.name)
            .replace("%player_ping%", &self.ping)
            .replace("%player_x%", &self.position[0])
            .replace("%player_y%", &self.position[1])
            .replace("%player_z%", &self.position[2])
            .replace("%server_online%", &self.online)
            .replace("%server_max_players%", &self.maximum)
            .replace("%eco_balance%", &self.balance)
            .replace("%vault_balance%", &self.balance)
    }

    fn profile_values(&self) -> sidebar_profile::Values<'_> {
        sidebar_profile::Values {
            name: &self.name,
            ping: &self.ping,
            x: &self.position[0],
            y: &self.position[1],
            z: &self.position[2],
            online: &self.online,
            maximum: &self.maximum,
            balance: &self.balance,
        }
    }
}

fn resolve_papi(
    template: &str,
    host: &dyn mod_api::ServerHost,
    player: mod_api::PlayerRef,
    online_count: usize,
    max_players: u32,
) -> String {
    PlayerDisplay::capture(host, player, online_count, max_players).legacy(template)
}

fn sidebar_glyph(glyph: char) -> mod_api::Text {
    let mut text = mod_api::Text::literal(glyph.to_string());
    text.style.font = Some(sidebar_art::FONT.to_owned());
    text.style.color = Some("white".to_owned());
    text.style.shadow_color = Some(0);
    text
}

fn build_sidebar(
    host: &dyn mod_api::ServerHost,
    player: mod_api::PlayerRef,
    online_count: usize,
    max_players: u32,
    profile: Option<&sidebar_profile::Profile>,
) -> mod_api::Sidebar {
    let display = PlayerDisplay::capture(host, player, online_count, max_players);
    if let Some(profile) = profile {
        let values = display.profile_values();
        let mut title = mod_api::Text::literal(profile.title.render(&values));
        title.style.color = Some("#EAC478".to_owned());
        title.style.bold = Some(true);
        let art = profile
            .art
            .as_ref()
            .filter(|art| art.ready_for(menu::applied_pack_sha1(player.uuid()).as_deref()));
        if art.is_some_and(|art| art.badge) {
            title = mod_api::Text::literal("")
                .append(sidebar_glyph(sidebar_art::BADGE))
                .append(mod_api::Text::literal(" "))
                .append(title);
        }
        let mut rows = Vec::new();
        if art.is_some_and(|art| art.separator) {
            rows.push(mod_api::SidebarLine::new(
                sidebar_glyph(sidebar_art::SEPARATOR),
                None,
            ));
        }
        rows.extend(profile.rows.iter().enumerate().map(|(index, row)| {
            let mut left = mod_api::Text::literal(row.left.render(&values));
            left.style.color = Some("#E2E8EF".to_owned());
            if let Some(icon) = art.and_then(|art| art.icons[index]) {
                left = mod_api::Text::literal("")
                    .append(sidebar_glyph(icon.glyph()))
                    .append(mod_api::Text::literal(" "))
                    .append(left);
            }
            let right = row.right.as_ref().map(|template| {
                let mut value = mod_api::Text::literal(template.render(&values));
                value.style.color = Some("#9CDCC4".to_owned());
                value
            });
            mod_api::SidebarLine::new(left, right)
        }));
        return mod_api::Sidebar::new(title, rows);
    }

    let title = mod_api::Text::literal("§6§lHorizon 中文服");
    let templates = [
        "§7玩家: §f%player_name%",
        "§7金币: §e%eco_balance% 币",
        "§7延迟: §a%player_ping% ms",
        "§7在线: §b%server_online%/%server_max_players%",
        "§7坐标: §f%player_x%, %player_y%, %player_z%",
        "§8输入 /menu 打开功能菜单",
    ];
    let lines = templates
        .into_iter()
        .map(|left| mod_api::SidebarLine::new(mod_api::Text::literal(display.legacy(left)), None))
        .collect();
    mod_api::Sidebar::new(title, lines)
}

fn reply_to(host: &mut dyn mod_api::ServerHost, sender: Option<mod_api::PlayerRef>, msg: &str) {
    if let Some(p) = sender {
        let _ = p.tell(host, mod_api::Text::literal(msg));
    } else {
        let _ = host.messages().broadcast(mod_api::Text::literal(msg));
    }
}

#[derive(Default)]
pub struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, registrar: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        menu::register_clock(registrar);
        // The pinned host cannot register the optional Harbor build ticket controller.
    }

    fn register_commands(
        &self,
        _: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::RegisterCommandsEvent<'_>,
    ) {
        event.commands.extend([
            mod_api::Command::new("menu"),
            mod_api::Command::new("menupack"),
            mod_api::Command::new("packstatus"),
            mod_api::Command::op("chatstyle open <player_id:word>", 2),
            mod_api::Command::op("chatstyle title <player_id:word> <value:text>", 2),
            mod_api::Command::op("chatstyle color <player_id:word> <value:text>", 2),
            mod_api::Command::new("menu <page:word>"),
            mod_api::Command::op("essentials_menu_reload <config:text>", 4),
            mod_api::Command::new("ping"),
            mod_api::Command::new("serverinfo"),
            mod_api::Command::new("help_cn"),
            mod_api::Command::new("daily"),
            mod_api::Command::new("harborguide"),
            mod_api::Command::new("harborguide first"),
            mod_api::Command::new("harborguide routes"),
            mod_api::Command::new("harborguide locals"),
            mod_api::Command::new("spawn"),
            mod_api::Command::op("setspawn", 2),
            mod_api::Command::new("survival"),
            mod_api::Command::op("setsurvival", 2),
            mod_api::Command::new("city"),
            mod_api::Command::new("board"),
            mod_api::Command::new("lantern"),
            mod_api::Command::op("citypost add <body:text>", 2),
            mod_api::Command::op("citypost remove <number:integer>", 2),
            mod_api::Command::op("citysite prepare", 4),
            mod_api::Command::op("citysite open", 4),
            mod_api::Command::op("citysite close", 4),
            mod_api::Command::op("citysite staff", 4),
            mod_api::Command::op("citysite status", 4),
            mod_api::Command::op("citynpc bind <role:word>", 2),
            mod_api::Command::op("citynpc clear <role:word>", 2),
            mod_api::Command::op("citynpc status <role:word>", 2),
            mod_api::Command::op("guide_npc bind", 2),
            mod_api::Command::op("guide_npc clear", 2),
            mod_api::Command::op("guide_npc status", 2),
            mod_api::Command::new("harbor"),
            mod_api::Command::op("harborbuild status", 2),
            mod_api::Command::op(
                "harborbuild survey <x:integer> <y:integer> <z:integer> <sha:word>",
                2,
            ),
            mod_api::Command::op("harborbuild stop", 2),
            mod_api::Command::new("worlds"),
            mod_api::Command::new("worlds list"),
            mod_api::Command::new("worlds where"),
            mod_api::Command::new("worlds info <world:word>"),
            mod_api::Command::new("worlds tp <world:word>"),
            mod_api::Command::op("worlds create <world:word> <generator:word> <seed:word>", 2),
            mod_api::Command::op("worlds load <world:word>", 2),
            mod_api::Command::op("worlds unload <world:word>", 2),
            mod_api::Command::op("worlds setspawn <world:word>", 2),
            mod_api::Command::op("worlds publish <world:word>", 2),
            mod_api::Command::op("worlds unpublish <world:word>", 2),
            mod_api::Command::new("sethome"),
            mod_api::Command::new("sethome <name:word>"),
            mod_api::Command::new("home"),
            mod_api::Command::new("home <name:word>"),
            mod_api::Command::new("delhome"),
            mod_api::Command::new("delhome <name:word>"),
            mod_api::Command::new("tpa <target:player>"),
            mod_api::Command::new("tpaccept"),
            mod_api::Command::new("tpdeny"),
            mod_api::Command::new("money"),
            mod_api::Command::new("bal"),
            mod_api::Command::new("pay <target:player> <amount:integer>"),
            mod_api::Command::op("eco give <target:player> <amount:integer>", 2),
            mod_api::Command::op("eco take <target:player> <amount:integer>", 2),
            mod_api::Command::op("eco set <target:player> <amount:integer>", 2),
            mod_api::Command::new("sb"),
            mod_api::Command::new("papi <text:text>"),
        ]);
    }

    fn right_click_item(
        &self,
        host: mod_api::HostSide,
        event: &mut mod_api::RightClickItemEvent<'_>,
    ) -> mod_api::Flow {
        let mod_api::HostSide::Server(host) = host else {
            return mod_api::Flow::Continue;
        };
        if !menu::is_clock(event.click.stack) {
            return mod_api::Flow::Continue;
        }
        let player = host
            .players()
            .server_players()
            .into_iter()
            .find(|player| player.uuid() == event.click.player);
        if let Some(player) = player {
            menu::open(host, player, "main");
            *event.cancellation_result = mod_api::InteractionResult::Consume;
            return mod_api::Flow::Cancel;
        }
        mod_api::Flow::Continue
    }

    fn player_logged_in(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::PlayerLoggedInEvent<'_>,
    ) {
        protection::refresh_player(host, event.player, None);
        let _ = chat_style::ensure_loaded(host);
        let _ = persistence::read(host, |_| ());
        chat_packets::watch(host);
        menu::forget_pack(event.player);
        guide_npc::forget(event.player);
        menu::offer_pack(host, event.player);
    }

    fn player_changed_dimension(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::PlayerChangedDimensionEvent<'_>,
    ) {
        protection::refresh_player(host, event.player, Some(event.to));
    }

    fn player_respawned(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::PlayerRespawnedEvent<'_>,
    ) {
        protection::refresh_player(host, event.player, None);
    }

    fn player_logged_out(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::PlayerLoggedOutEvent<'_>,
    ) {
        quest_bar::remove(host, event.player);
        protection::forget_player(event.player);
        chat_packets::forget(event.player);
        nameplates::forget_viewer(event.player);
        guide_npc::forget(event.player);
        menu::forget_menu(event.player, None);
        menu::forget_pack(event.player);
    }

    fn entity_interact(
        &self,
        side: mod_api::HostSide,
        event: &mut mod_api::EntityInteractEvent<'_>,
    ) -> Option<mod_api::InteractionResult> {
        guide_npc::click(side, event)
    }

    fn menu_clicked(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::MenuClickedEvent,
    ) {
        menu::click(host, event);
    }

    fn menu_closed(&self, _: &mut dyn mod_api::ServerHost, event: &mut mod_api::MenuClosedEvent) {
        menu::forget_menu(event.uuid, Some(event.window));
    }

    fn resource_pack_status_v2(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::ResourcePackStatusV2Event<'_>,
    ) {
        menu::pack_status(host, event.player, event.pack, event.status);
    }

    fn server_chat(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::ServerChatEvent<'_>,
    ) -> mod_api::Flow {
        chat_packets::remember(host, event);
        mod_api::Flow::Continue
    }

    fn server_packet(
        &self,
        _: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::ServerPacketEvent<'_>,
    ) -> mod_api::Flow {
        chat_packets::decorate(event);
        mod_api::Flow::Continue
    }

    fn break_block(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::BreakBlockEvent<'_>,
    ) -> mod_api::Flow {
        if acting_is_op(host) {
            return mod_api::Flow::Continue;
        }
        protection::deny(protection::protected(host.dimension(), event.pos))
    }

    fn entity_place(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::EntityPlaceEvent,
    ) -> mod_api::Flow {
        if acting_is_op(host) {
            return mod_api::Flow::Continue;
        }
        let dim = host.dimension();
        let mut blocked = protection::protected(dim, [event.pos.x, event.pos.y, event.pos.z]);
        if !blocked && let mod_api::Placement::Multi(ref blocks) = event.placement {
            blocked = blocks
                .iter()
                .any(|b| protection::protected(dim, [b.pos.x, b.pos.y, b.pos.z]));
        }
        protection::deny(blocked)
    }

    fn bucket_empty(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::BucketEmptyEvent<'_>,
    ) -> mod_api::Flow {
        if uuid_is_op(host, event.player) {
            return mod_api::Flow::Continue;
        }
        protection::deny(protection::protected(host.dimension(), event.pos))
    }

    fn block_ignite(
        &self,
        _: &dyn mod_api::LevelHost,
        event: &mut mod_api::BlockIgniteEvent<'_>,
    ) -> mod_api::Flow {
        protection::deny(protection::protected(
            match &event.dimension {
                mod_api::LevelDimension::Overworld => protection::LAND,
                mod_api::LevelDimension::Custom(key)
                    if mod_api::LevelKey::try_from(protection::CITY.to_owned())
                        .ok()
                        .as_ref()
                        == Some(key) =>
                {
                    protection::CITY
                }
                _ => return mod_api::Flow::Continue,
            },
            [event.pos.x, event.pos.y, event.pos.z],
        ))
    }

    fn explosion_start(
        &self,
        _: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::ExplosionStartEvent<'_>,
    ) -> mod_api::Flow {
        protection::deny(protection::explosion(
            event.explosion.dimension,
            event.explosion.center,
            event.explosion.radius,
        ))
    }

    fn mob_spawn_placement_check(
        &self,
        _: &dyn mod_api::Host,
        event: &mut mod_api::MobSpawnPlacementCheckEvent<'_>,
    ) {
        if event.dimension == protection::CITY && return_guard::hostile(event.kind) {
            *event.result = mod_api::SpawnCheck::Fail;
        }
    }

    fn living_change_target(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::LivingChangeTargetEvent<'_>,
    ) -> mod_api::Flow {
        let Some(target) = *event.new_target else {
            return mod_api::Flow::Continue;
        };
        let mob = event.mob.entity();
        let Some(city) = host.level(protection::CITY) else {
            return mod_api::Flow::Continue;
        };
        if mob.level(host) == Some(city)
            && target.entity().level(host) == Some(city)
            && mob
                .kind(host)
                .is_some_and(|kind| return_guard::hostile(&kind.id(host)))
            && target
                .entity()
                .kind(host)
                .is_some_and(|kind| return_guard::sheltered(&kind.id(host)))
        {
            // Cancelling retains the old target. Clear the replacement instead.
            *event.new_target = None;
        }
        mod_api::Flow::Continue
    }

    fn living_incoming_damage(
        &self,
        _: &mut dyn mod_api::LevelRandomHost,
        event: &mut mod_api::LivingIncomingDamageEvent<'_>,
    ) -> mod_api::Flow {
        if event.kind != "minecraft:player" {
            return mod_api::Flow::Continue;
        }
        let cause = event.source.damage_type;
        let blocked = match protection::player_area(event.entity) {
            Some(protection::CITY) => return_guard::harbor_hit(cause),
            Some(protection::LAND) => {
                return_guard::protects(event.kind, cause, event.victim.position)
            }
            _ => false,
        };
        protection::deny(blocked)
    }

    fn attack_entity(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::AttackEntityEvent<'_>,
    ) -> mod_api::Flow {
        if acting_is_op(host) {
            return mod_api::Flow::Continue;
        }
        protection::deny(event.dimension == protection::CITY)
    }

    fn player_move(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::PlayerMoveEvent,
    ) -> mod_api::Flow {
        if host.dimension() != protection::CITY || uuid_is_op(host, event.player) {
            return mod_api::Flow::Continue;
        }
        protection::deny(protection::leave_bounds(
            host.dimension(),
            event.from,
            event.to,
        ))
    }

    fn server_tick(
        &self,
        host: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::ServerTickEvent<'_>,
    ) {
        protection::tick();
        pack_trace::tick(host);
        guide_npc::tick();
        runtime_worlds::tick(host);
        harbor_writer::server_tick(host);
        let should_update = {
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            s.tick_counter += 1;
            s.tick_counter % 20 == 0
        };
        if !should_update {
            return;
        }
        let levels = host.levels().list_levels();
        let mut online = Vec::new();
        let mut areas = player_areas::Players::new();
        let mut visitors = Vec::new();
        let land = host.level(protection::LAND);
        let city = host.level(protection::CITY);
        for lvl in levels {
            if let Some(players) = lvl.online_players(host) {
                let zone = if Some(lvl) == land {
                    Some(protection::LAND)
                } else if Some(lvl) == city {
                    visitors.extend_from_slice(&players);
                    Some(protection::CITY)
                } else {
                    None
                };
                if let Some(zone) = zone {
                    for p in &players {
                        areas.record(p.uuid(), p.entity().id(), zone);
                    }
                }
                online.extend(players);
            }
        }
        protection::reconcile(areas);
        quest_bar::refresh(host, &visitors);
        let online_count = online.len();
        let max_players = host.server_max_players().unwrap_or(20);
        nameplates::refresh(host, &online);
        let sidebar_profile = menu::sidebar_profile();
        for player in online {
            let hidden =
                persistence::read(host, |data| data.sidebar_hidden.contains(&player.uuid()))
                    .unwrap_or(false);
            if !hidden {
                let sb = build_sidebar(
                    host,
                    player,
                    online_count,
                    max_players,
                    sidebar_profile.as_deref(),
                );
                let _ = player.set_sidebar(host, Some(sb));
            }
        }
    }

    fn level_tick_post(&self, host: mod_api::HostSide, event: &mut mod_api::LevelTickPostEvent) {
        if let mod_api::HostSide::Server(host) = host {
            harbor_writer::level_tick(host, event.level);
            guide_npc::install(host, event.level);
            protection::sample(host, event.level);
        }
    }

    fn level_save(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::LevelSaveEvent<'_>,
    ) {
        harbor_writer::level_saved(host, event.dimension);
    }

    fn entity_travel_to_dimension(
        &self,
        _: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::EntityTravelToDimensionEvent,
    ) -> mod_api::Flow {
        if harbor_writer::locked() && event.dimension.to_string() == "horizon_essentials_cn:harbor"
        {
            return mod_api::Flow::Cancel;
        }
        mod_api::Flow::Continue
    }

    fn run_mod_command(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::RunModCommandEvent<'_>,
    ) -> mod_api::Flow {
        let cmd = match event.command.literals.first().map(String::as_str) {
            Some(c) => c,
            None => return mod_api::Flow::Continue,
        };
        let sender_player = match event.source {
            mod_api::CommandSource::Player { player, .. } => Some(*player),
            _ => None,
        };
        match cmd {
            "lantern" => {
                if let Some(p) = sender_player {
                    patrol(host, p);
                }
                return mod_api::Flow::Cancel;
            }
            "city" | "board" => {
                if let Some(p) = sender_player {
                    menu::open(host, p, cmd);
                }
                return mod_api::Flow::Cancel;
            }
            "citysite" => {
                if matches!(event.source, mod_api::CommandSource::Console { .. }) {
                    if event.command.literals.get(1).is_some_and(|s| s == "staff") {
                        guide_npc::REGISTER.store(true, std::sync::atomic::Ordering::Relaxed);
                        return mod_api::Flow::Cancel;
                    }
                    if let Some(op @ ("open" | "close")) =
                        event.command.literals.get(1).map(String::as_str)
                    {
                        let msg = runtime_worlds::commission(host, op == "open")
                            .unwrap_or_else(|err| err);
                        reply_to(host, None, &msg);
                        return mod_api::Flow::Cancel;
                    }
                    let prepare = event
                        .command
                        .literals
                        .get(1)
                        .is_some_and(|s| s == "prepare");
                    let message = runtime_worlds::site(host, prepare).unwrap_or_else(|e| e);
                    let city_ok = match protection::ready(host, true) {
                        Ok(()) => "city=ready".to_owned(),
                        Err(why) => format!("city=blocked({why})"),
                    };
                    let land_ok = match protection::ready(host, false) {
                        Ok(()) => "return=ready".to_owned(),
                        Err(why) => format!("return=blocked({why})"),
                    };
                    reply_to(host, None, &format!("{message} | {city_ok} | {land_ok}"));
                }
                return mod_api::Flow::Cancel;
            }
            "citypost" => {
                if let Some(p) = sender_player
                    && p.permission_level(host).is_some_and(|v| v >= 2)
                {
                    let reply = persistence::change(host, |s| {
                        match (
                            event.command.literals.get(1).map(String::as_str),
                            event.command.argument("body"),
                            event.command.argument("number"),
                        ) {
                            (Some("add"), Some(mod_api::CommandArgumentValue::String(t)), _) => {
                                city::post(&mut s.notices, t)?
                            }
                            (
                                Some("remove"),
                                _,
                                Some(mod_api::CommandArgumentValue::Integer(i)),
                            ) if *i > 0 && (*i as usize) <= s.notices.len() => {
                                s.notices.remove(*i as usize - 1);
                            }
                            _ => return Err("请核对公告内容或序号。".into()),
                        }
                        Ok("公告栏已更新。".to_owned())
                    })
                    .unwrap_or_else(|e| e);
                    reply_to(host, Some(p), &reply);
                }
                return mod_api::Flow::Cancel;
            }
            "guide_npc" | "citynpc" => {
                if let Some(p) = sender_player {
                    let op = event
                        .command
                        .literals
                        .get(1)
                        .map_or("status", String::as_str);
                    let role = match event.command.argument("role") {
                        Some(mod_api::CommandArgumentValue::String(r)) => r.as_str(),
                        _ if cmd == "guide_npc" => "guide",
                        _ => "",
                    };
                    let result = guide_npc::manage(host, p, op, role)
                        .map(str::to_owned)
                        .unwrap_or_else(|e| e);
                    reply_to(host, Some(p), &result);
                }
                return mod_api::Flow::Cancel;
            }
            "daily" => {
                if let Some(player) = sender_player {
                    claim_daily(host, player);
                }
                return mod_api::Flow::Cancel;
            }
            "harborguide" => {
                // This book has no world effects or sessions. Never fall back to broadcast.
                if let Some(player) = sender_player {
                    let topic = event.command.literals.get(1).map(String::as_str);
                    show_handbook(host, player, topic);
                }
                return mod_api::Flow::Cancel;
            }
            "harborbuild" => {
                let action = event
                    .command
                    .literals
                    .get(1)
                    .map_or("status", String::as_str);
                let hash = match event.command.argument("sha") {
                    Some(mod_api::CommandArgumentValue::String(value)) => Some(value.as_str()),
                    _ => None,
                };
                let integer = |name| match event.command.argument(name) {
                    Some(mod_api::CommandArgumentValue::Integer(value)) => {
                        i32::try_from(*value).ok()
                    }
                    _ => None,
                };
                let origin = integer("x")
                    .zip(integer("y"))
                    .zip(integer("z"))
                    .map(|((x, y), z)| [x, y, z]);
                let message = harbor_writer::command(host, sender_player, action, hash, origin);
                reply_to(host, sender_player, &message);
                return mod_api::Flow::Cancel;
            }
            "harbor" | "worlds" => {
                let word = |key| match event.command.argument(key) {
                    Some(mod_api::CommandArgumentValue::String(value)) => Some(value.as_str()),
                    _ => None,
                };
                let reply = if cmd == "harbor" {
                    runtime_worlds::command(
                        host,
                        sender_player,
                        "visit",
                        Some("harbor"),
                        None,
                        None,
                    )
                } else {
                    let op = event.command.literals.get(1).map_or("list", String::as_str);
                    runtime_worlds::command(
                        host,
                        sender_player,
                        op,
                        word("world"),
                        word("generator"),
                        word("seed"),
                    )
                };
                reply_to(host, sender_player, &reply);
                return mod_api::Flow::Cancel;
            }
            "essentials_menu_reload" => {
                if !matches!(event.source, mod_api::CommandSource::Console { .. }) {
                    return mod_api::Flow::Cancel;
                }
                let Some(mod_api::CommandArgumentValue::String(config)) =
                    event.command.argument("config")
                else {
                    return mod_api::Flow::Cancel;
                };
                let reply = match chat_style::load(host).and_then(|()| menu::reload(host, config)) {
                    Ok(()) => "Essentials menu config applied".to_owned(),
                    Err(error) => format!("Essentials menu config rejected: {error}"),
                };
                reply_to(host, sender_player, &reply);
                return mod_api::Flow::Cancel;
            }
            "chatstyle" => {
                let Some(player) = sender_player else {
                    return mod_api::Flow::Cancel;
                };
                if !player
                    .permission_level(host)
                    .is_some_and(|level| level >= 2)
                {
                    return mod_api::Flow::Cancel;
                }
                let Some(mod_api::CommandArgumentValue::String(name)) =
                    event.command.argument("player_id")
                else {
                    return mod_api::Flow::Cancel;
                };
                if !chat_style::valid_name(name) {
                    reply_to(host, sender_player, "玩家 ID 不合法。");
                    return mod_api::Flow::Cancel;
                }
                let operation = event.command.literals.get(1).map(String::as_str);
                if operation == Some("open") {
                    menu::open(host, player, &format!("style_{name}"));
                    return mod_api::Flow::Cancel;
                }
                let Some(mod_api::CommandArgumentValue::String(value)) =
                    event.command.argument("value")
                else {
                    return mod_api::Flow::Cancel;
                };
                let edit = match operation {
                    Some("title") => Some(chat_style::Edit::Title(value.trim().to_owned())),
                    Some("color") => {
                        let colors: Vec<_> = value.split_whitespace().collect();
                        match colors.as_slice() {
                            [color] => {
                                chat_style::parse_color(color).map(|c| chat_style::Color(c, c))
                            }
                            [start, end] => chat_style::parse_color(start)
                                .zip(chat_style::parse_color(end))
                                .map(|(start, end)| chat_style::Color(start, end)),
                            _ => None,
                        }
                        .map(|color| chat_style::Edit::Color(Some(color)))
                    }
                    _ => None,
                };
                if let Some(edit) = edit {
                    menu::apply_style(host, player, name, edit);
                } else {
                    reply_to(host, sender_player, "请输入一个或两个 #RRGGBB 颜色值。");
                }
                return mod_api::Flow::Cancel;
            }
            "packstatus" => {
                if let Some(p) = sender_player {
                    menu::report(host, p);
                }
                return mod_api::Flow::Cancel;
            }
            "menupack" => {
                if let Some(player) = sender_player {
                    menu::offer_pack(host, player.uuid());
                }
                return mod_api::Flow::Cancel;
            }
            "menu" => {
                if let Some(player) = sender_player {
                    let page = match event.command.argument("page") {
                        Some(mod_api::CommandArgumentValue::String(page)) => page.as_str(),
                        _ => "main",
                    };
                    if page == "clock" {
                        menu::give_clock(host, player);
                    } else {
                        menu::open(host, player, page);
                    }
                }
                return mod_api::Flow::Cancel;
            }
            _ => {}
        }
        let sub = event.command.literals.get(1).map_or("", String::as_str);
        run_player_command(host, sender_player, cmd, sub, |name| {
            event.command.argument(name)
        })
    }
}

fn acting_is_op(host: &dyn mod_api::ServerHost) -> bool {
    host.players()
        .acting_player()
        .and_then(|p| p.permission_level(host))
        .is_some_and(|level| level >= 2)
}

fn uuid_is_op(host: &dyn mod_api::ServerHost, uuid: u128) -> bool {
    host.player(uuid)
        .and_then(|p| p.permission_level(host))
        .is_some_and(|level| level >= 2)
}

fn show_handbook(
    host: &mut dyn mod_api::ServerHost,
    player: mod_api::PlayerRef,
    topic: Option<&str>,
) {
    if let Some(page) = harbor_guide::page(topic) {
        let mut text = page.to_owned();
        if topic == Some("locals") {
            let progress = persistence::read(host, |s| {
                city::progress(
                    s.harbor_visits
                        .get(&player.uuid())
                        .copied()
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_else(|e| e);
            text.push('\n');
            text.push_str(&progress);
        }
        let _ = player.tell(host, mod_api::Text::literal(text));
    }
}

fn claim_daily(host: &dyn mod_api::ServerHost, player: mod_api::PlayerRef) {
    let id = player.uuid();
    // Offline last_played is a save timestamp. Only query an online caller.
    let Some(online) = host.player(id) else {
        return;
    };
    let now = host.player_last_played(id);
    let message = persistence::change(host, |s| {
        let (day, coins) = daily::claim(now, s.daily_days.get(&id).copied(), s.balance(id))?;
        s.daily_days.insert(id, day);
        s.balances.insert(id, coins);
        Ok(format!(
            "签到成功，获得 {} 金币，余额 {coins} 金币。",
            daily::REWARD
        ))
    })
    .unwrap_or_else(|e| e);
    let _ = online.tell(host, mod_api::Text::literal(message));
}

fn run_menu_command(host: &mut dyn mod_api::ServerHost, player: mod_api::PlayerRef, line: &str) {
    let mut parts = line.trim_start_matches('/').splitn(2, ' ');
    let Some(command) = parts.next() else { return };
    let value = parts.next();
    let route = match line {
        "/harbor" => Some(("visit", Some("harbor"))),
        "/worlds tp events" => Some(("tp", Some("events"))),
        "/worlds info events" => Some(("info", Some("events"))),
        "/worlds info harbor" => Some(("info", Some("harbor"))),
        "/worlds where" => Some(("where", None)),
        "/worlds list" => Some(("list", None)),
        _ => None,
    };
    if let Some((op, world)) = route {
        let reply = runtime_worlds::command(host, Some(player), op, world, None, None);
        reply_to(host, Some(player), &reply);
        return;
    }
    if command == "daily" {
        claim_daily(host, player);
        return;
    }
    if command == "harborguide" {
        show_handbook(host, player, value);
        return;
    }
    if matches!(command, "setspawn" | "setsurvival")
        && !player
            .permission_level(host)
            .is_some_and(|level| level >= 2)
    {
        return;
    }
    let target = if command == "tpa" {
        value
            .and_then(|name| {
                host.players().server_players().into_iter().find(|target| {
                    target
                        .name(host)
                        .is_some_and(|actual| actual.eq_ignore_ascii_case(name))
                })
            })
            .map(mod_api::CommandArgumentValue::Player)
    } else {
        None
    };
    let text = value.map(|text| mod_api::CommandArgumentValue::String(text.to_owned()));
    run_player_command(host, Some(player), command, "", |key| match key {
        "target" => target.as_ref(),
        "text" => text.as_ref(),
        _ => None,
    });
}

fn player_dimension(host: &dyn mod_api::ServerHost, player: mod_api::PlayerRef) -> Option<String> {
    // The pinned SDK generates this read on PlayerRef, not on the Players service.
    player.dimension(host).map(|id| id.to_string())
}

fn patrol(host: &mut dyn mod_api::ServerHost, player: mod_api::PlayerRef) {
    let id = player.uuid();
    let result = (|| -> Result<String, String> {
        if player_dimension(host, player).as_deref() != Some(protection::CITY) {
            return Ok(
                "【雾港巡灯】先用 /harbor 前往主城，再输入 /lantern 寻找第一盏未点亮的灯。".into(),
            );
        }
        let pos = player
            .entity()
            .position(host)
            .ok_or("暂时无法确认位置，请稍后再试。")?;
        let step = persistence::read(host, |s| {
            s.lantern_steps.get(&id).copied().unwrap_or_default()
        })?;
        if !lantern::advance(step, pos) {
            return Ok(lantern::hint(step));
        }
        persistence::change(host, |s| {
            let n = s.lantern_steps.entry(id).or_default();
            if !lantern::advance(*n, pos) {
                return Err(lantern::hint(*n));
            }
            *n += 1;
            Ok(format!("灯火已记入巡灯簿。{}", lantern::hint(*n)))
        })
    })();
    let _ = player.tell(host, mod_api::Text::literal(result.unwrap_or_else(|e| e)));
}

fn vanilla_player_position(
    host: &dyn mod_api::ServerHost,
    player: mod_api::PlayerRef,
) -> Option<SavedPos> {
    let dimension = player_dimension(host, player)?;
    let pos = player.entity().position(host)?;
    (runtime_worlds::is_vanilla(&dimension) && runtime_worlds::valid_position(pos))
        .then_some(SavedPos { dimension, pos })
}

fn run_player_command<'a>(
    host: &mut dyn mod_api::ServerHost,
    sender_player: Option<mod_api::PlayerRef>,
    cmd: &str,
    sub: &str,
    argument: impl Fn(&str) -> Option<&'a mod_api::CommandArgumentValue>,
) -> mod_api::Flow {
    let reply: String = match cmd {
        "ping" => {
            if let Some(p) = sender_player {
                let ms = p.latency(host).unwrap_or(0);
                format!("§a[系统] Pong! 当前延迟: {} ms", ms)
            } else {
                "§a[系统] Pong! 服务器响应正常。".to_string()
            }
        }
        "serverinfo" => {
            let max_p = host.server_max_players().unwrap_or(20);
            let mut count = 0usize;
            for lvl in host.levels().list_levels() {
                if let Some(ps) = lvl.online_players(host) {
                    count += ps.len();
                }
            }
            format!(
                "§b[渡渡鸟] Horizon 26.3 | 中文插件套件 v0.2.0 | 在线: {}/{}",
                count, max_p
            )
        }
        "help_cn" => concat!(
            "§e=== Horizon 中文基础指令 ===\n",
            "§a/city §7渡渡鸟服务大厅 · §a/board §7公告栏\n",
            "§a/menu §7- 打开中文功能菜单\n",
            "§a/ping §7- 查看实时延迟 | §a/serverinfo §7- 服务器信息\n",
            "§a/spawn §7- 回主城 | §a/setspawn §7- 设主城(OP)\n",
            "§a/sethome [名] §7- 设家 | §a/home [名] §7- 回家 | §a/delhome [名] §7- 删家\n",
            "§a/tpa <玩家> §7- 请求传送 | §a/tpaccept §7/ §a/tpdeny\n",
            "§a/money §7(§a/bal§7) - 查余额 | §a/pay <玩家> <金额> §7- 转账\n",
            "§a/eco give|take|set <玩家> <金额> §7- 管理经济(OP)\n",
            "§a/sb §7- 开关侧边栏记分板 | §a/papi <文本> §7- 测试PAPI变量"
        )
        .to_string(),
        "setspawn" | "setsurvival" => {
            if runtime_worlds::city_configured(host) {
                reply_to(host, sender_player, "渡渡鸟固定落点受保护，未更改。");
                return mod_api::Flow::Cancel;
            }
            let survival = cmd == "setsurvival";
            let label = if survival { "生存大陆" } else { "主城" };
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            if let Some(saved) = vanilla_player_position(host, p) {
                let pos = saved.pos;
                persistence::change(host, |data| {
                    let target = if survival {
                        &mut data.survival
                    } else {
                        &mut data.spawn
                    };
                    *target = Some(saved);
                    Ok(format!(
                        "§a[{label}] 传送点已设为 ({:.1}, {:.1}, {:.1})。",
                        pos[0], pos[1], pos[2]
                    ))
                })
                .unwrap_or_else(|error| error)
            } else {
                "§c[错误] 无法确认安全的原版世界坐标；旧位置没有更改。".to_string()
            }
        }
        "spawn" | "survival" => {
            let survival = cmd == "survival";
            let label = if survival { "生存大陆" } else { "主城" };
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            let fixed_city = runtime_worlds::city_configured(host);
            if !survival && fixed_city {
                let msg =
                    runtime_worlds::command(host, Some(p), "visit", Some("harbor"), None, None);
                reply_to(host, Some(p), &msg);
                return mod_api::Flow::Cancel;
            }
            // A commissioned harbor only checks RETURN. Never send a player to
            // a different saved coordinate using that pad's readiness result.
            let saved = if fixed_city {
                Ok(None)
            } else {
                persistence::read(host, |data| {
                    if survival {
                        data.survival.clone()
                    } else {
                        data.spawn.clone()
                    }
                })
            };
            let target = match saved {
                Ok(Some(target)) => target,
                Ok(None) => match protection::ready(host, false) {
                    Ok(()) => SavedPos {
                        dimension: protection::LAND.to_owned(),
                        pos: protection::RETURN,
                    },
                    Err(why) => {
                        reply_to(
                            host,
                            sender_player,
                            &format!("§e[传送] {label}安全落点暂未就绪：{why}；你仍在原地。"),
                        );
                        return mod_api::Flow::Cancel;
                    }
                },
                Err(error) => {
                    reply_to(host, sender_player, &error);
                    return mod_api::Flow::Cancel;
                }
            };
            if !runtime_worlds::is_vanilla(&target.dimension)
                || !runtime_worlds::valid_position(target.pos)
            {
                reply_to(host, sender_player, "§c目标存档维度或坐标未知；没有传送。");
                return mod_api::Flow::Cancel;
            }
            if p.entity()
                .teleport_to_level(host, &target.dimension, target.pos, None)
            {
                format!(
                    "§a[传送] 已传送至{label} ({:.1}, {:.1}, {:.1})。",
                    target.pos[0], target.pos[1], target.pos[2]
                )
            } else {
                "§c[错误] 传送失败，请确认目标坐标有效。".to_string()
            }
        }
        "sethome" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            let name = match argument("name") {
                Some(mod_api::CommandArgumentValue::String(v)) => v.clone(),
                _ => "default".to_string(),
            };
            if let Some(saved) = vanilla_player_position(host, p) {
                let pos = saved.pos;
                persistence::change(host, |data| {
                    data.homes
                        .entry(p.uuid())
                        .or_default()
                        .insert(name.clone(), saved);
                    Ok(format!(
                        "§a[家] 已设置家 '{}' ({:.1}, {:.1}, {:.1})。",
                        name, pos[0], pos[1], pos[2]
                    ))
                })
                .unwrap_or_else(|error| error)
            } else {
                "§c[错误] 无法确认安全的原版世界坐标；旧位置没有更改。".to_string()
            }
        }
        "home" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            let name = match argument("name") {
                Some(mod_api::CommandArgumentValue::String(v)) => v.clone(),
                _ => "default".to_string(),
            };
            let saved = match persistence::read(host, |data| {
                data.homes
                    .get(&p.uuid())
                    .and_then(|homes| homes.get(&name))
                    .cloned()
            }) {
                Ok(saved) => saved,
                Err(error) => {
                    reply_to(host, sender_player, &error);
                    return mod_api::Flow::Cancel;
                }
            };
            match saved {
                Some(home)
                    if !runtime_worlds::is_vanilla(&home.dimension)
                        || !runtime_worlds::valid_position(home.pos) =>
                {
                    "§c[家] 原存档维度或坐标未知；没有传送。".to_string()
                }
                Some(home) => {
                    if p.entity()
                        .teleport_to_level(host, &home.dimension, home.pos, None)
                    {
                        format!(
                            "§a[家] 已传送至 '{}' ({:.1}, {:.1}, {:.1})。",
                            name, home.pos[0], home.pos[1], home.pos[2]
                        )
                    } else {
                        "§c[家] 传送失败。".to_string()
                    }
                }
                None => format!("§c[家] 未找到名为 '{}' 的家坐标。", name),
            }
        }
        "delhome" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            let name = match argument("name") {
                Some(mod_api::CommandArgumentValue::String(v)) => v.clone(),
                _ => "default".to_string(),
            };
            persistence::change(host, |data| {
                if data
                    .homes
                    .get_mut(&p.uuid())
                    .and_then(|homes| homes.remove(&name))
                    .is_none()
                {
                    return Err(format!("§c[家] 未找到名为 '{}' 的家坐标。", name));
                }
                Ok(format!("§a[家] 已删除家坐标 '{}'。", name))
            })
            .unwrap_or_else(|error| error)
        }
        "tpa" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            let Some(mod_api::CommandArgumentValue::Player(target)) = argument("target").cloned()
            else {
                reply_to(host, sender_player, "§c[传送] 请指定在线玩家。");
                return mod_api::Flow::Cancel;
            };
            if target.uuid() == p.uuid() {
                "§c[传送] 不能向自己发送传送请求。".to_string()
            } else {
                let from_name = p.name(host).unwrap_or_else(|| "玩家".to_string());
                let to_name = target.name(host).unwrap_or_else(|| "玩家".to_string());
                let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
                s.tpa_requests.insert(target.uuid(), p.uuid());
                let _ = target.tell(
                    host,
                    mod_api::Text::literal(&format!(
                        "§a[传送] {} 请求传送到你身边，输入 /tpaccept 同意或 /tpdeny 拒绝。",
                        from_name
                    )),
                );
                format!("§a[传送] 已向 {} 发送传送请求。", to_name)
            }
        }
        "tpaccept" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            let Some(dest) = vanilla_player_position(host, p) else {
                reply_to(
                    host,
                    sender_player,
                    "§e[传送] 当前只可接受到原版世界的请求。河港请走公开入口。",
                );
                return mod_api::Flow::Cancel;
            };
            let req_uuid = {
                let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
                s.tpa_requests.remove(&p.uuid())
            };
            let Some(from_uuid) = req_uuid else {
                reply_to(host, sender_player, "§c[传送] 当前没有待处理的传送请求。");
                return mod_api::Flow::Cancel;
            };
            let Some(from_player) = host.player(from_uuid) else {
                reply_to(host, sender_player, "§c[传送] 请求方已离线。");
                return mod_api::Flow::Cancel;
            };
            {
                if from_player
                    .entity()
                    .teleport_to_level(host, &dest.dimension, dest.pos, None)
                {
                    let _ = from_player.tell(
                        host,
                        mod_api::Text::literal("§a[传送] 对方已同意，正在传送！"),
                    );
                    "§a[传送] 已同意请求并完成传送！".to_string()
                } else {
                    "§c[传送] 传送执行失败。".to_string()
                }
            }
        }
        "tpdeny" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[错误] 仅玩家可执行此指令。");
                return mod_api::Flow::Cancel;
            };
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            if s.tpa_requests.remove(&p.uuid()).is_some() {
                "§e[传送] 已拒绝传送请求。".to_string()
            } else {
                "§c[传送] 当前没有待处理的传送请求。".to_string()
            }
        }
        "money" | "bal" => {
            let Some(p) = sender_player else {
                reply_to(
                    host,
                    None,
                    "§c[经济] 控制台无余额，请用 /eco give|take|set。",
                );
                return mod_api::Flow::Cancel;
            };
            persistence::read(host, |data| {
                format!("§e[经济] 当前余额: §6{} 金币", data.balance(p.uuid()))
            })
            .unwrap_or_else(|error| error)
        }
        "pay" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[经济] 仅玩家可转账。");
                return mod_api::Flow::Cancel;
            };
            let Some(mod_api::CommandArgumentValue::Player(target)) = argument("target").cloned()
            else {
                reply_to(host, sender_player, "§c[经济] 请指定在线玩家。");
                return mod_api::Flow::Cancel;
            };
            let Some(mod_api::CommandArgumentValue::Integer(amount)) = argument("amount").cloned()
            else {
                reply_to(host, sender_player, "§c[经济] 请输入有效金额。");
                return mod_api::Flow::Cancel;
            };
            if amount <= 0 || target.uuid() == p.uuid() {
                "§c[经济] 转账金额必须大于 0 且不能转给自己。".to_string()
            } else {
                let amt = i64::from(amount);
                match persistence::change(host, |data| {
                    let cur = data.balance(p.uuid());
                    if cur < amt {
                        return Err(format!("§c[经济] 余额不足（当前 {} 金币）。", cur));
                    }
                    let new_target = data
                        .balance(target.uuid())
                        .checked_add(amt)
                        .ok_or_else(|| "§c[经济] 对方的余额将超过上限。".to_owned())?;
                    data.balances.insert(p.uuid(), cur - amt);
                    data.balances.insert(target.uuid(), new_target);
                    Ok(cur - amt)
                }) {
                    Ok(remaining) => {
                        let t_name = target.name(host).unwrap_or_else(|| "玩家".to_string());
                        let p_name = p.name(host).unwrap_or_else(|| "玩家".to_string());
                        let _ = target.tell(
                            host,
                            mod_api::Text::literal(format!(
                                "§a[经济] 收到 {} 转账 {} 金币。",
                                p_name, amt
                            )),
                        );
                        format!(
                            "§a[经济] 已向 {} 转账 {} 金币，剩余 {} 金币。",
                            t_name, amt, remaining
                        )
                    }
                    Err(error) => error,
                }
            }
        }
        "eco" => {
            let Some(mod_api::CommandArgumentValue::Player(target)) = argument("target").cloned()
            else {
                reply_to(host, sender_player, "§c[经济] 请指定在线玩家。");
                return mod_api::Flow::Cancel;
            };
            let Some(mod_api::CommandArgumentValue::Integer(amount)) = argument("amount").cloned()
            else {
                reply_to(host, sender_player, "§c[经济] 请输入整数金额。");
                return mod_api::Flow::Cancel;
            };
            let amt = i64::from(amount);
            let update: fn(i64, i64) -> Option<i64> = match sub {
                "give" => i64::checked_add,
                "take" => i64::checked_sub,
                "set" => |_: i64, value: i64| Some(value),
                _ => return mod_api::Flow::Continue,
            };
            match persistence::change(host, |data| {
                let next = update(data.balance(target.uuid()), amt)
                    .ok_or_else(|| "§c[经济] 余额将超过上限。".to_owned())?
                    .max(0);
                data.balances.insert(target.uuid(), next);
                Ok(next)
            }) {
                Ok(next) => {
                    let t_name = target.name(host).unwrap_or_else(|| "玩家".to_string());
                    format!("§a[经济] 已将 {} 的余额调整为 {} 金币。", t_name, next)
                }
                Err(error) => error,
            }
        }
        "sb" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[记分板] 仅玩家可切换侧边栏。");
                return mod_api::Flow::Cancel;
            };
            match persistence::change(host, |data| {
                if data.sidebar_hidden.remove(&p.uuid()) {
                    Ok(false)
                } else {
                    data.sidebar_hidden.insert(p.uuid());
                    Ok(true)
                }
            }) {
                Ok(true) => {
                    quest_bar::remove(host, p.uuid());
                    let _ = p.set_sidebar(host, None);
                    "§e[记分板] 已隐藏侧边栏和主城任务进度条。".to_string()
                }
                Ok(false) => "§a[记分板] 已开启侧边栏和主城任务进度条。".to_string(),
                Err(error) => error,
            }
        }
        "papi" => {
            let Some(p) = sender_player else {
                reply_to(host, None, "§c[PAPI] 仅玩家可测试变量。");
                return mod_api::Flow::Cancel;
            };
            let text = match argument("text") {
                Some(mod_api::CommandArgumentValue::String(v)) => v.clone(),
                _ => "%player_name% | %eco_balance% | %player_ping%ms".to_string(),
            };
            let max_p = host.server_max_players().unwrap_or(20);
            let mut count = 0usize;
            for lvl in host.levels().list_levels() {
                if let Some(ps) = lvl.online_players(host) {
                    count += ps.len();
                }
            }
            let out = resolve_papi(&text, &*host, p, count, max_p);
            format!("§b[PAPI] §f{}", out)
        }
        _ => return mod_api::Flow::Continue,
    };
    reply_to(host, sender_player, &reply);
    mod_api::Flow::Cancel
}
