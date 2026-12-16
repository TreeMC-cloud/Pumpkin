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
    pub(crate) homes: HashMap<u128, HashMap<String, SavedPos>>,
    pub(crate) spawn: Option<SavedPos>,
    pub(crate) survival: Option<SavedPos>,
    pub(crate) balances: HashMap<u128, i64>,
    pub(crate) sidebar_hidden: HashSet<u128>,
}

impl SavedState {
    pub(crate) fn balance(&self, uuid: u128) -> i64 {
        self.balances.get(&uuid).copied().unwrap_or(100)
    }
}

const FILE: &str = "player-data-v1.json";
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
