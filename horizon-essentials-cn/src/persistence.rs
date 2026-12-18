//! Essentials player data, separate from transient requests and menu state.
use mod_api::{ConfigFileError, ConfigPath, ServerHost};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SavedPos {
    pub(crate) dimension: String,
    pub(crate) pos: [f64; 3],
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) guide: Option<crate::guide_npc::Guide>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub(crate) city_staff: HashMap<String, crate::guide_npc::Guide>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) notices: Vec<String>,
    pub(crate) homes: HashMap<u128, HashMap<String, SavedPos>>,
    pub(crate) spawn: Option<SavedPos>,
    pub(crate) survival: Option<SavedPos>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub(crate) harbor_visits: HashMap<u128, u8>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub(crate) lantern_steps: HashMap<u128, u8>,
    pub(crate) balances: HashMap<u128, i64>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub(crate) daily_days: HashMap<u128, i64>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub(crate) bought_titles: HashMap<u128, HashSet<String>>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub(crate) worn_titles: HashMap<u128, String>,
    pub(crate) sidebar_hidden: HashSet<u128>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub(crate) runtime_worlds: HashMap<String, crate::runtime_worlds::WorldRecord>,
}

impl SavedState {
    pub(crate) fn owns_title(&self, uuid: u128, key: &str) -> bool {
        self.bought_titles
            .get(&uuid)
            .is_some_and(|items| items.contains(key))
    }

    pub(crate) fn worn_title(&self, uuid: u128) -> Option<&'static str> {
        let key = self.worn_titles.get(&uuid)?;
        self.owns_title(uuid, key)
            .then(|| crate::title_shop::label(key))
            .flatten()
    }

    pub(crate) fn balance(&self, uuid: u128) -> i64 {
        self.balances.get(&uuid).copied().unwrap_or(100)
    }
}

const FILE: &str = "player-data-v1.json";

pub(crate) fn display_title<'a>(host: &dyn ServerHost, id: u128, custom: &'a str) -> &'a str {
    if !custom.is_empty() {
        return custom;
    }
    read(host, |s| {
        crate::city::display_title(
            custom,
            s.worn_title(id),
            s.harbor_visits.get(&id).copied().unwrap_or_default(),
        )
    })
    .unwrap_or(custom)
}
static STORE: Mutex<Option<SavedState>> = Mutex::new(None);

fn storage_error(error: impl std::fmt::Display) -> String {
    format!("§c[存档] 玩家数据读写失败：{error}")
}

fn load(host: &dyn ServerHost, store: &mut Option<SavedState>) -> Result<(), String> {
    if store.is_some() {
        return Ok(());
    }
    let path = ConfigPath::new(FILE).map_err(storage_error)?;
    let data = match host.data_files().read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(storage_error)?,
        Err(ConfigFileError::NotFound) => SavedState::default(),
        Err(error) => return Err(storage_error(error)),
    };
    *store = Some(data);
    Ok(())
}

pub(crate) fn read<T>(
    host: &dyn ServerHost,
    query: impl FnOnce(&SavedState) -> T,
) -> Result<T, String> {
    let mut store = STORE.lock().unwrap_or_else(|error| error.into_inner());
    load(host, &mut store)?;
    Ok(query(store.as_ref().expect("player data loaded")))
}

pub(crate) fn change<T>(
    host: &dyn ServerHost,
    edit: impl FnOnce(&mut SavedState) -> Result<T, String>,
) -> Result<T, String> {
    let mut store = STORE.lock().unwrap_or_else(|error| error.into_inner());
    load(host, &mut store)?;
    let mut next = store.as_ref().expect("player data loaded").clone();
    let result = edit(&mut next)?;
    let bytes = serde_json::to_vec(&next).map_err(storage_error)?;
    let path = ConfigPath::new(FILE).map_err(storage_error)?;
    // The host replaces the file atomically; failed writes leave live balances and homes intact.
    host.data_files()
        .write(&path, &bytes)
        .map_err(storage_error)?;
    *store = Some(next);
    Ok(result)
}

#[cfg(test)]
mod runtime_world_schema_tests {
    use super::SavedState;

    #[test]
    fn legacy_save_positions_and_balances_round_trip_without_a_new_field() {
        let old = r#"{"spawn":{"dimension":"minecraft:overworld","pos":[4.5,64,5.5]},"survival":{"dimension":"minecraft:overworld","pos":[9,75,10]},"balances":{"17":123}}"#;
        let legacy: SavedState = serde_json::from_str(old).unwrap();
        assert!(legacy.runtime_worlds.is_empty());
        let json = serde_json::to_value(&legacy).unwrap();
        assert!(json.get("runtime_worlds").is_none());
        assert_eq!(json["spawn"]["dimension"], "minecraft:overworld");
        assert_eq!(json["spawn"]["pos"][0], 4.5);
        assert_eq!(json["survival"]["pos"][1], 75.0);
        assert_eq!(json["balances"]["17"], 123);
    }

    #[test]
    fn settings_persist_and_old_readers_ignore_world_manager_field() {
        let json = serde_json::json!({
            "spawn":null, "survival":null, "runtime_worlds":{
                "harbor":{"dimension_type":"minecraft:overworld","generator":"flat","seed":71,"auto_open":true}
            }
        });
        let parsed: SavedState = serde_json::from_value(json).unwrap();
        assert!(parsed.spawn.is_none() && parsed.survival.is_none());
        let new = serde_json::to_value(&parsed).unwrap();
        assert_eq!(new["runtime_worlds"]["harbor"]["seed"], 71);
        assert_eq!(new["runtime_worlds"]["harbor"]["auto_open"], true);
        assert_eq!(new["runtime_worlds"]["harbor"]["public"], false);
        #[derive(serde::Deserialize)]
        struct Old {
            spawn: Option<super::SavedPos>,
            survival: Option<super::SavedPos>,
        }
        let old: Old = serde_json::from_value(new).unwrap();
        assert!(old.spawn.is_none() && old.survival.is_none());
    }
}
