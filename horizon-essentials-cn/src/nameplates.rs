use mod_api::{ClientboundPlayPacket, PlayerRef, ServerHost, TeamPacketSpec, TeamParameters, Text};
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
    let titled: Vec<_> = players
        .iter()
        .filter_map(|player| {
            let username = player.name(host)?;
            let title = crate::chat_style::get(&username).title;
            (!title.is_empty()).then_some((player.uuid(), username, title))
        })
        .collect();

    let mut viewers = VIEWERS.lock().unwrap_or_else(|e| e.into_inner());
    let viewers = viewers.get_or_insert_with(HashMap::new);
    for &viewer in players {
        let graphics = crate::menu::title_pack_ready(viewer.uuid());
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
            let next = Nameplate {
                username: username.clone(),
                title: title.clone(),
                graphics,
            };
            let previous = visible.get(uuid);
            if previous == Some(&next) {
                continue;
            }
            let Some(prefix) = crate::chat_style::title_display(title, graphics) else {
                continue;
            };
            let mut parameters = TeamParameters::new();
            parameters.prefix = Text::literal("").append(prefix).append(Text::literal(" "));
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
