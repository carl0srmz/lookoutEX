//! What survives a restart: `~/.config/lookoutex/state.json`.

use lookoutex_core::screencast::StreamInfo;
use serde::{Deserialize, Serialize};

pub const APP_ID: &str = "lookoutex";

/// Smallest and largest, as fractions of the recording's width.
pub const CAMERA_SIZES: (f32, f32) = (0.1, 0.6);
pub const TIMER_SIZES: (f32, f32) = (0.1, 0.4);

/// The capture intervals on offer, slowest first.
pub const INTERVALS_MS: [u64; 5] = [2000, 1000, 500, 200, 100];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedCast {
    pub token: String,
    pub streams: Vec<StreamInfo>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Persisted {
    pub saved_casts: Vec<SavedCast>,
    pub camera_size: Option<f32>,
    pub capture_interval_ms: Option<u64>,
    pub hide_timer: bool,
    pub timer_size: Option<f32>,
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

    pub fn capture_interval_ms(&self) -> u64 {
        self.capture_interval_ms.filter(|ms| INTERVALS_MS.contains(ms)).unwrap_or(2000)
    }

    /// The timer's size, or `None` when it is off.
    pub fn timer_size(&self) -> Option<f32> {
        (!self.hide_timer).then(|| self.timer_size.unwrap_or(0.2).clamp(TIMER_SIZES.0, TIMER_SIZES.1))
    }

    /// Camera size as a fraction of the recording.
    pub fn camera_size(&self) -> f32 {
        self.camera_size.unwrap_or(0.25)
    }
}
