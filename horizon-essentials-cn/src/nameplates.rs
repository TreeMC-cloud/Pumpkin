use mod_api::{ClientboundPlayPacket, PlayerRef, ServerHost, TeamPacketSpec, TeamParameters};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, PartialEq, Eq)]
struct Nameplate {
    username: String,
    title: String,
    graphics: bool,
}

type ViewerNameplates = HashMap<u128, Nameplate>;
static VIEWERS: Mutex<Option<HashMap<u128, ViewerNameplates>>> = Mutex::new(None);

pub(crate) fn forget_viewer(uuid: u128) {
    if let Some(viewers) = VIEWERS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        viewers.remove(&uuid);
    }
}

pub(crate) fn refresh(host: &mut dyn ServerHost, players: &[PlayerRef]) {
    let mut titled: Vec<_> = players
        .iter()
        .filter_map(|player| {
            let username = player.name(host)?;
            let custom = crate::chat_style::get(&username).title;
            let title = crate::persistence::display_title(host, player.uuid(), &custom);
            (!title.is_empty()).then(|| (player.uuid(), username, title.to_owned()))
        })
        .collect();

    let npcs = crate::guide_npc::roster(host);
    for &id in &npcs {
        let h = format!("{id:032x}");
        let member = format!(
            "{}-{}-{}-{}-{}",
            &h[..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..]
        );
        titled.push((id, member, "NPC".to_owned()));
    }
    let mut viewers = VIEWERS.lock().unwrap_or_else(|e| e.into_inner());
    let viewers = viewers.get_or_insert_with(HashMap::new);
    for &viewer in players {
        let graphics = crate::menu::title_pack_ready(viewer.uuid());
        let npc_graphics = crate::menu::npc_badge_ready(viewer.uuid());
        let visible = viewers.entry(viewer.uuid()).or_default();
        visible.retain(|&uuid, _| {
            if titled.iter().any(|(id, _, _)| *id == uuid) {
                return true;
            }
            !send(
                host,
                viewer,
                TeamPacketSpec::Remove {
                    name: team_name(uuid),
                },
            )
        });
        for (uuid, username, title) in &titled {
            let npc = npcs.contains(uuid);
            let graphics = if npc { npc_graphics } else { graphics };
            let next = Nameplate {
                username: username.clone(),
                title: title.clone(),
                graphics,
            };
            let previous = visible.get(uuid);
            if previous == Some(&next) {
                continue;
            }
            let prefix = if npc && graphics {
                let mut badge = mod_api::Text::literal("\u{e320}");
                badge.style.font = Some("horizon_menu:badges".into());
                badge.style.color = Some("white".into());
                badge.style.shadow_color = Some(0);
                mod_api::Text::literal("")
                    .append(badge)
                    .append(mod_api::Text::literal("  "))
            } else if let Some(text) = crate::chat_style::title_prefix(title, graphics) {
                text
            } else {
                continue;
            };
            let mut parameters = TeamParameters::new();
            parameters.prefix = prefix;
            parameters.options = 1;
            let name = team_name(*uuid);
            let packet = if previous.is_some() {
                TeamPacketSpec::Update { name, parameters }
            } else {
                TeamPacketSpec::Create {
                    name,
                    parameters,
                    players: vec![username.clone()],
                }
            };
            if send(host, viewer, packet) {
                visible.insert(*uuid, next);
            }
        }
    }
}

fn team_name(uuid: u128) -> String {
    format!("he{:014x}", uuid & 0x00ff_ffff_ffff_ffff)
}

fn send(host: &mut dyn ServerHost, viewer: PlayerRef, team: TeamPacketSpec) -> bool {
    let Ok(body) = host.team_packet_body(team) else {
        return false;
    };
    let Ok(id) = mod_api::Identifier::parse("minecraft:set_player_team") else {
        return false;
    };
    host.player_send_packet(viewer, ClientboundPlayPacket::new(id, body))
        .is_ok()
}
