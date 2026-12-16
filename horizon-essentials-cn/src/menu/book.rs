use super::{Action, Page};
use mod_api::{ClientboundPlayPacket, PlayerRef, ServerHost, Text};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering},
};

// Registry IDs from the bundled Java 26.3 reports. Never send this layout to another protocol.
const LECTERN_MENU: u32 = 17;
const WRITTEN_BOOK: u32 = 1372;
const WRITTEN_BOOK_CONTENT: u32 = 57;
const WINDOW: u32 = 127;
static NEXT: AtomicU32 = AtomicU32::new(1);
static SESSIONS: Mutex<Option<HashMap<u128, Session>>> = Mutex::new(None);

struct Session {
    token: u32,
    actions: Vec<Option<Action>>,
}

pub(super) fn forget(uuid: u128) {
    if let Some(sessions) = SESSIONS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .as_mut()
    {
        sessions.remove(&uuid);
    }
}

pub(super) fn choose(uuid: u128, token: u32, index: usize) -> Option<Action> {
    let mut guard = SESSIONS.lock().unwrap_or_else(|err| err.into_inner());
    let session = guard.as_mut()?.get(&uuid)?;
    (session.token == token).then_some(())?;
    let action = session.actions.get(index)?.clone()?;
    guard.as_mut()?.remove(&uuid);
    Some(action)
}

fn varint(value: u32, bytes: &mut Vec<u8>) {
    let mut remaining = value;
    while remaining > 127 {
        bytes.push((remaining as u8 & 127) | 128);
        remaining >>= 7;
    }
    bytes.push(remaining as u8);
}

fn string(value: &str, bytes: &mut Vec<u8>) {
    varint(value.len() as u32, bytes);
    bytes.extend(value.as_bytes());
}

fn segment(label: &str, token: u32, index: usize) -> Value {
    json!({
        "text": label,
        "color": "#203656",
        "click_event": {"action": "run_command", "command": format!("/menuselect {token} {index}")}
    })
}

fn hitbox(index: usize, token: u32, active: bool, width: char) -> Value {
    let mut style = if active {
        segment(&width.to_string(), token, index)
    } else {
        json!({"text":width.to_string()})
    };
    style["font"] = json!("horizon_menu:book");
    style
}

fn page_text(page: &Page, token: u32, art: bool) -> Vec<Value> {
    let mut lines = Vec::new();
    let mut index = 0;
    if art {
        let mask =
            u32::from(page.buttons[1].is_some()) | (u32::from(page.buttons[7].is_some()) << 1);
        let glyph = char::from_u32(0xe200 + mask).expect("book panel");
        lines.push(json!({"text":glyph.to_string(), "font":"horizon_menu:book", "color":"white", "shadow_color":0}));
        lines.push(json!({"text":"\n\n"}));
        for card_row in [[0, 1, 2], [3, 4, 5], [6, 7, usize::MAX]] {
            let height = if card_row[0] == 0 { 3 } else { 2 };
            for _ in 0..height {
                for card in card_row.into_iter().filter(|&card| card != usize::MAX) {
                    let active = page.buttons.get(card).is_some_and(Option::is_some);
                    let width = if card_row[0] == 6 {
                        '\u{e212}'
                    } else {
                        '\u{e211}'
                    };
                    lines.push(hitbox(card, token, active, width));
                }
                lines.push(json!({"text":"\n"}));
            }
        }
        index = 8;
    } else {
        lines.push(json!({"text":format!("{}\n",page.title),"bold":true,"color":"#52401c"}));
    }
    for (i, button) in page.buttons.iter().enumerate().skip(index) {
        let Some(button) = button else { continue };
        lines.push(segment(&button.label, token, i));
        lines.push(json!({"text":"\n"}));
    }
    lines
}

fn packet(name: &str, body: Vec<u8>) -> ClientboundPlayPacket {
    ClientboundPlayPacket::new(
        mod_api::Identifier::parse(name).expect("valid packet ID"),
        body,
    )
}

pub(super) fn open(host: &mut dyn ServerHost, player: PlayerRef, page: &Page, art: bool) -> bool {
    if host.game_protocol_version() != 777 {
        return false;
    }
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut pages = Vec::new();
    for chunk in page_text(page, token, art).chunks(if art { 64 } else { 22 }) {
        let component = json!({"text":"","extra":chunk}).to_string();
        let Ok(Some(text)) = host.text_from_json(&component) else {
            return false;
        };
        let Ok(tag) = host.text_to_nbt(&text) else {
            return false;
        };
        let Ok(data) = tag.to_network_bytes() else {
            return false;
        };
        pages.push(data);
    }
    let Ok(tag) = host.text_to_nbt(&Text::literal(&page.title)) else {
        return false;
    };
    let Ok(title) = tag.to_network_bytes() else {
        return false;
    };
    let mut screen = Vec::new();
    varint(WINDOW, &mut screen);
    varint(LECTERN_MENU, &mut screen);
    screen.extend(title);
    let mut contents = Vec::new();
    for v in [WINDOW, 0, 1, 1, WRITTEN_BOOK, 1, 0, WRITTEN_BOOK_CONTENT] {
        varint(v, &mut contents);
    }
    string("Horizon", &mut contents);
    contents.push(0);
    string("Horizon", &mut contents);
    varint(0, &mut contents);
    varint(pages.len() as u32, &mut contents);
    for page in pages {
        contents.extend(page);
        contents.push(0);
    }
    contents.extend([1, 0]); // resolved book, no carried item
    if host
        .player_send_packet(player, packet("minecraft:open_screen", screen))
        .is_err()
    {
        return false;
    }
    if host
        .player_send_packet(player, packet("minecraft:container_set_content", contents))
        .is_err()
    {
        let _ = host.player_send_packet(
            player,
            packet("minecraft:container_close", vec![WINDOW as u8]),
        );
        return false;
    }
    SESSIONS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            player.uuid(),
            Session {
                token,
                actions: page
                    .buttons
                    .iter()
                    .map(|button| button.as_ref().map(|button| button.action.clone()))
                    .collect(),
            },
        );
    true
}
