use mod_api::{NETWORK_NBT_QUOTA, ServerChatEvent, ServerHost, ServerPacketEvent, Tag, Text};
use std::collections::HashMap;
use std::sync::Mutex;

struct SenderName {
    plain: Tag,
    graphical: Tag,
}

static SENDERS: Mutex<Option<HashMap<u128, SenderName>>> = Mutex::new(None);

const PLAYER_CHAT: i32 = 66;

pub(crate) fn watch(host: &mut dyn ServerHost) {
    if host.game_protocol_version() == 777 {
        host.watch_outgoing_packets(&[PLAYER_CHAT], true);
    }
}

// The 26.3 PlayerChat body puts the bound sender component after the signed
// message and filter mask. Preserve the signed bytes and replace only that component.
fn sender_component(body: &[u8]) -> Option<(u128, usize, usize, Tag)> {
    fn take<'a>(data: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
        let (head, tail) = data.split_at_checked(length)?;
        *data = tail;
        Some(head)
    }

    fn varint(data: &mut &[u8]) -> Option<usize> {
        let mut value = 0;
        for shift in (0..35).step_by(7) {
            let byte = take(data, 1)?[0];
            value |= usize::from(byte & 127) << shift;
            if byte & 128 == 0 {
                return (value <= i32::MAX as usize).then_some(value);
            }
        }
        None
    }

    let mut tail = body;
    varint(&mut tail)?; // global index
    let sender = u128::from_be_bytes(take(&mut tail, 16)?.try_into().ok()?);
    varint(&mut tail)?; // sender's index
    if take(&mut tail, 1)?[0] != 0 {
        take(&mut tail, 256)?;
    }
    let message_len = varint(&mut tail)?;
    take(&mut tail, message_len)?;
    take(&mut tail, 16)?; // timestamp and salt
    let last_seen = varint(&mut tail)?;
    if last_seen > 20 {
        return None;
    }
    for _ in 0..last_seen {
        if varint(&mut tail)? == 0 {
            take(&mut tail, 256)?;
        }
    }
    if take(&mut tail, 1)?[0] != 0 {
        let (_, size) = Tag::from_network_bytes(tail, Some(NETWORK_NBT_QUOTA)).ok()?;
        take(&mut tail, size)?;
    }
    match varint(&mut tail)? {
        0 | 1 => {}
        2 => {
            let longs = varint(&mut tail)?;
            take(&mut tail, longs.checked_mul(8)?)?;
        }
        _ => return None,
    }
    if varint(&mut tail)? == 0 {
        return None; // Inline custom chat type; leave its layout intact.
    }
    let start = body.len() - tail.len();
    let (name, size) = Tag::from_network_bytes(tail, Some(NETWORK_NBT_QUOTA)).ok()?;
    Some((sender, start, start + size, name))
}

fn colored(label: String, color: &str) -> Text {
    let mut text = Text::literal(label);
    text.style.color = Some(color.to_owned());
    text
}

pub(crate) fn forget(uuid: u128) {
    if let Some(names) = SENDERS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_mut()
    {
        names.remove(&uuid);
    }
}

pub(crate) fn remember(host: &dyn ServerHost, event: &ServerChatEvent<'_>) {
    let Some(player) = host.player(event.player) else {
        return;
    };
    let style = crate::chat_style::get(event.username);
    let mut name = Text::literal(event.username);
    crate::chat_style::apply_name(&style, &mut name);
    let (symbol, world, color) = match crate::player_dimension(host, player).as_deref() {
        Some("minecraft:overworld") => ("⛰", "主世界", "#79C88A"),
        Some("minecraft:the_nether") => ("♨", "下界", "#EB876F"),
        Some("minecraft:the_end") => ("☄", "末地", "#BEA3EC"),
        Some(crate::protection::CITY) => ("⚓", "渡渡鸟", "#67CEC8"),
        _ => ("◇", "其他世界", "gray"),
    };
    let prefix = Text::literal("")
        .append(colored(format!("{symbol} "), "white"))
        .append(colored(format!("[{world}] "), color));
    let title = if style.title.is_empty() {
        crate::persistence::read(host, |s| {
            s.worn_title(event.player).unwrap_or_else(|| {
                if s.harbor_visits
                    .get(&event.player)
                    .is_some_and(|m| crate::city::complete(*m))
                {
                    crate::city::REGULAR
                } else {
                    ""
                }
            })
        })
        .unwrap_or("")
    } else {
        style.title.as_str()
    };
    let sender_name = |graphics| {
        let mut prefix = prefix.clone();
        if let Some(title) = crate::chat_style::title_prefix(title, graphics) {
            prefix = prefix.append(title);
        }
        host.text_to_nbt(&prefix.append(name.clone()))
    };
    let (Ok(plain), Ok(graphical)) = (sender_name(false), sender_name(true)) else {
        return;
    };
    SENDERS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(event.player, SenderName { plain, graphical });
}

pub(crate) fn decorate(event: &mut ServerPacketEvent<'_>) {
    if event.packet_id != PLAYER_CHAT {
        return;
    }
    let Some((sender, start, end, original_name)) = sender_component(event.body) else {
        return;
    };
    let graphics = crate::menu::title_pack_ready(event.player);
    let Some(mut tag) = SENDERS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .and_then(|names| names.get(&sender))
        .map(|name| {
            if graphics {
                &name.graphical
            } else {
                &name.plain
            }
        })
        .cloned()
    else {
        return;
    };
    if let (Tag::Compound(overlay), Tag::Compound(original)) = (&mut tag, original_name) {
        for (key, value) in original {
            if matches!(
                &*key.to_string_lossy(),
                "click_event" | "hover_event" | "insertion"
            ) {
                overlay.insert(key, value);
            }
        }
    }
    let Ok(bytes) = tag.to_network_bytes() else {
        return;
    };
    event.body.splice(start..end, bytes);
}
