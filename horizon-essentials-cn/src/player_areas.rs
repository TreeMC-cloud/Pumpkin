//! Damage callbacks carry a network entity ID. Login and world changes use UUIDs.
pub(crate) const CITY: &str = "horizon_essentials_cn:harbor";
pub(crate) const LAND: &str = "minecraft:overworld";

pub(crate) fn area(dimension: &str) -> Option<&'static str> {
    match dimension {
        CITY => Some(CITY),
        LAND => Some(LAND),
        _ => None,
    }
}

use std::collections::BTreeMap;

pub(crate) struct Players(BTreeMap<u32, (u128, &'static str)>);

impl Players {
    pub(crate) const fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub(crate) fn change(
        &mut self,
        uuid: u128,
        id: Option<u32>,
        destination: Option<&'static str>,
    ) {
        self.0.retain(|_, (key, _)| *key != uuid);
        if let (Some(id), Some(zone)) = (id, destination) {
            self.record(uuid, id, zone);
        } else if let Some(id) = id {
            self.0.remove(&id);
        }
    }

    pub(crate) fn record(&mut self, uuid: u128, id: u32, zone: &'static str) {
        self.0.insert(id, (uuid, zone));
    }

    pub(crate) fn lookup(&self, id: i32) -> Option<&'static str> {
        let id = u32::try_from(id).ok()?;
        self.0.get(&id).map(|&(_, zone)| zone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teleports_and_respawns_invalidate_old_ids() {
        let mut players = Players::new();
        players.change(11, Some(7), area(LAND));
        players.change(22, Some(8), area(CITY));
        players.change(11, Some(7), area(CITY));
        assert_eq!(players.lookup(7), Some(CITY));
        players.change(11, Some(9), area(LAND));
        assert_eq!(players.lookup(7), None);
        assert_eq!(players.lookup(9), Some(LAND));
        players.change(11, Some(9), area("minecraft:the_nether"));
        assert_eq!(players.lookup(9), None);
        assert_eq!(players.lookup(8), Some(CITY));
        players.change(22, None, None);
        assert_eq!(players.lookup(8), None);
    }

    #[test]
    fn unknown_or_reused_id_cannot_inherit_protection() {
        let mut players = Players::new();
        players.change(1, Some(42), Some(CITY));
        players.change(2, Some(42), None);
        assert_eq!(players.lookup(42), None);
        players.change(2, Some(42), Some(LAND));
        players.change(1, None, None);
        assert_eq!(players.lookup(42), Some(LAND));
        players.change(2, None, Some(CITY));
        assert_eq!(players.lookup(42), None);
        assert_eq!(players.lookup(-1), None);
    }
}
