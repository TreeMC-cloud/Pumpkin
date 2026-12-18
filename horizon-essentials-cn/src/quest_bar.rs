//! Only the reserved, per-player harbor bars belong to this plugin.
use crate::{city, lantern, persistence};
use mod_api::{BossBarColor, PlayerRef, ServerHost, Text};
use std::collections::HashMap;

pub(crate) fn remove(host: &mut dyn ServerHost, id: u128) {
    if let Some(bar) = host.boss_bar(&city::quest_bar_id(id)) {
        bar.remove(host);
    }
}

pub(crate) fn refresh(host: &mut dyn ServerHost, visitors: &[PlayerRef]) {
    let mut wanted = HashMap::new();
    if !visitors.is_empty() {
        let _ = persistence::read(host, |state| {
            for &player in visitors {
                let id = player.uuid();
                if !state.sidebar_hidden.contains(&id) {
                    let mask = state.harbor_visits.get(&id).copied().unwrap_or_default();
                    let step = state.lantern_steps.get(&id).copied().unwrap_or_default();
                    wanted.insert(city::quest_bar_id(id), (player, mask, step));
                }
            }
        });
    }
    // Custom bars survive restarts. Sweep stale entries even after an unclean shutdown.
    for bar in host.boss_bars() {
        let Some(id) = bar.id(host) else { continue };
        if !city::owns_bar(&id) {
            continue;
        }
        if let Some(&(player, mask, step)) = wanted.get(&id)
            && bar
                .players(host)
                .is_some_and(|players| players.len() == 1 && players[0].uuid() == player.uuid())
        {
            wanted.remove(&id);
            let (value, title) = lantern::active_bar(step).unwrap_or_else(|| city::quest_bar(mask));
            if bar.value(host) != Some(value)
                || bar
                    .name(host)
                    .ok()
                    .flatten()
                    .is_none_or(|name| name.plain() != title)
            {
                let _ = bar.set_name(host, Text::literal(title));
                bar.set_value(host, value);
                bar.set_color(host, color(value));
            }
        } else {
            bar.remove(host);
        }
    }
    for (id, (player, mask, step)) in wanted {
        let (value, title) = lantern::active_bar(step).unwrap_or_else(|| city::quest_bar(mask));
        if let Ok(Some(bar)) = host.create_boss_bar(&id, Text::literal(title)) {
            bar.set_max(host, 5);
            bar.set_value(host, value);
            bar.set_color(host, color(value));
            if !bar.add_player(host, player) {
                bar.remove(host);
            }
        }
    }
}

fn color(value: i32) -> BossBarColor {
    if value == 5 {
        BossBarColor::Green
    } else {
        BossBarColor::Blue
    }
}
