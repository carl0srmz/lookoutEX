//! What survives a restart: `~/.config/lookoutex/state.json`.

use lookoutex_core::screencast::StreamInfo;
use serde::{Deserialize, Serialize};

pub const APP_ID: &str = "lookoutex";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedCast {
    pub token: String,
    pub streams: Vec<StreamInfo>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Persisted {
    pub saved_casts: Vec<SavedCast>,
    pub last_monitor_selection: Vec<u32>,
    pub camera_size: Option<f32>,
}

fn path() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join(APP_ID).join("state.json")
}

impl Persisted {
    pub fn load() -> Self {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = path();
        let result = std::fs::create_dir_all(path.parent().expect("has a parent"))
            .and_then(|()| std::fs::write(&path, serde_json::to_vec_pretty(self)?));
        if let Err(e) = result {
            log::warn!("[store] couldn't save: {e}");
        }
    }

    /// Camera size as a fraction of the recording.
    pub fn camera_size(&self) -> f32 {
        self.camera_size.unwrap_or(0.25)
    }
}
