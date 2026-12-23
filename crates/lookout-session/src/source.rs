//! What a recording captures, as data: screens, windows and PipeWire
//! streams by id, cameras by the host's device id. Hosts capture; this
//! crate only names.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CaptureSource {
    #[serde(rename = "monitor")]
    Monitor { id: u32 },
    #[serde(rename = "window")]
    Window { id: u32 },
    #[serde(rename = "pipewire")]
    PipeWire { id: u32 },
}


/// A source as the picker hands it over: screens and windows by numeric
/// id, cameras by the shell's device id. The TypeScript `CaptureSource`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PickedSource {
    Monitor { id: u32 },
    Window { id: u32 },
    Pipewire { id: u32 },
    Camera { id: String },
}

/// What a recording captures.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RecordingSource {
    /// Any mix of monitors, windows and PipeWire streams, with an optional
    /// camera drawn into the corner of the same frame.
    Screen {
        sources: Vec<CaptureSource>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        camera: Option<String>,
    },
    /// One camera, captured by the shell.
    #[serde(rename_all = "camelCase")]
    Camera { device_id: String },
}

impl RecordingSource {
    /// Screens and windows combine, and one camera may join them. A camera
    /// picked alone records alone.
    pub fn from_picked(picked: Vec<PickedSource>) -> Result<Self, String> {
        let mut sources = Vec::new();
        let mut camera = None;
        for p in picked {
            match p {
                PickedSource::Monitor { id } => sources.push(CaptureSource::Monitor { id }),
                PickedSource::Window { id } => sources.push(CaptureSource::Window { id }),
                PickedSource::Pipewire { id } => sources.push(CaptureSource::PipeWire { id }),
                PickedSource::Camera { id } => {
                    if camera.replace(id).is_some() {
                        return Err("only one camera can be recorded".into());
                    }
                }
            }
        }
        match (sources.is_empty(), camera) {
            (false, camera) => Ok(RecordingSource::Screen { sources, camera }),
            (true, Some(device_id)) => Ok(RecordingSource::Camera { device_id }),
            (true, None) => Err("no capture source selected".into()),
        }
    }

    pub fn is_camera(&self) -> bool {
        matches!(self, RecordingSource::Camera { .. })
    }

    pub fn camera_device(&self) -> Option<&str> {
        match self {
            RecordingSource::Camera { device_id } => Some(device_id),
            RecordingSource::Screen { camera, .. } => camera.as_deref(),
        }
    }

    /// Whether any of these PipeWire nodes is one we're recording from.
    pub fn uses_pipewire_node(&self, node_ids: &[u32]) -> bool {
        match self {
            RecordingSource::Screen { sources, .. } => sources.iter().any(|s| match s {
                CaptureSource::PipeWire { id } => node_ids.contains(id),
                _ => false,
            }),
            RecordingSource::Camera { .. } => false,
        }
    }
}
