//! Unfinished recordings. Each is a folder holding the H.264 stream captured
//! so far and its state, so it survives quitting, crashes and shutdowns. A
//! raw stream can simply be appended to; [`Session::finalize`] wraps it in MP4.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use serde::{Deserialize, Serialize};

use crate::recorder::{FPS, run_to_end};
use crate::store::APP_ID;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub frames: u64,
    pub elapsed_ms: u64,
    /// Set by the first frame; later ones are fitted to it.
    pub size: Option<(u32, u32)>,
    pub camera: Option<String>,
}

/// An open recording. Holding it holds the lock, so no second copy of the app
/// can append to or finish the same one.
pub struct Session {
    pub dir: PathBuf,
    pub state: State,
    _lock: File,
}

pub fn root() -> PathBuf {
    dirs::data_dir().unwrap_or_else(std::env::temp_dir).join(APP_ID).join("recordings")
}

pub fn videos() -> PathBuf {
    dirs::video_dir().or_else(dirs::home_dir).unwrap_or_default().join("LookoutEX")
}

/// Unfinished recordings, newest first.
pub fn unfinished(root: &Path) -> Vec<(PathBuf, State)> {
    let mut all: Vec<(PathBuf, State)> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let state = serde_json::from_slice(&fs::read(e.path().join("state.json")).ok()?).ok()?;
            Some((e.path(), state))
        })
        .filter(|(_, s): &(_, State)| s.frames > 0)
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all
}

/// Finished videos, newest first.
pub fn finalized(videos: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(videos)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "mp4"))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all
}

pub fn name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

impl Session {
    pub fn create(root: &Path, name: &str) -> Result<Self, String> {
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let mut dir = root.join(name);
        let mut n = 1;
        while let Err(e) = fs::create_dir(&dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.to_string());
            }
            n += 1;
            dir = root.join(format!("{name}-{n}"));
        }
        Self::open(&dir)
    }

    pub fn open(dir: &Path) -> Result<Self, String> {
        let lock = File::create(dir.join("lock")).map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| "This recording is already open.".to_string())?;
        let state = match fs::read(dir.join("state.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Damaged recording: {e}"))?,
            Err(_) => State::default(),
        };
        Ok(Self { dir: dir.to_path_buf(), state, _lock: lock })
    }

    pub fn video(&self) -> PathBuf {
        self.dir.join("video.h264")
    }

    pub fn elapsed(&self) -> Duration {
        Duration::from_millis(self.state.elapsed_ms)
    }

    /// Flush the video, then replace the state file in one step.
    pub fn save(&self) -> Result<(), String> {
        let write = || -> std::io::Result<()> {
            if let Ok(video) = File::open(self.video()) {
                video.sync_data()?;
            }
            let tmp = self.dir.join("state.tmp");
            let mut file = File::create(&tmp)?;
            file.write_all(&serde_json::to_vec(&self.state)?)?;
            file.sync_data()?;
            fs::rename(tmp, self.dir.join("state.json"))
        };
        write().map_err(|e| format!("Couldn't save the recording: {e}"))
    }

    /// Delete a recording that never got a frame.
    pub fn discard_if_empty(self) {
        if self.state.frames == 0 {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    /// Write the MP4 into `videos`, then delete the unfinished recording. On
    /// failure the recording is kept.
    pub fn finalize(self, videos: &Path) -> Result<PathBuf, String> {
        gst::init().map_err(|e| e.to_string())?;
        fs::create_dir_all(videos).map_err(|e| e.to_string())?;
        let stem = name(&self.dir);
        let out = videos.join(format!("{stem}.mp4"));
        if out.exists() {
            return Err(format!("{} already exists.", out.display()));
        }
        let partial = videos.join(format!("{stem}.partial"));
        let pipeline = gst::parse::launch(
            "filesrc name=in ! h264parse name=parse ! video/x-h264,stream-format=avc,alignment=au ! \
             mp4mux faststart=true ! filesink name=out",
        )
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "not a pipeline")?;
        let set = |element: &str, path: &Path| -> Result<(), String> {
            let path = path.to_str().ok_or("path is not UTF-8")?;
            pipeline.by_name(element).ok_or("missing element")?.set_property("location", path);
            Ok(())
        };
        set("in", &self.video())?;
        set("out", &partial)?;
        // A raw stream has no timestamps: number the frames.
        let count = std::sync::atomic::AtomicU64::new(0);
        pipeline
            .by_name("parse")
            .and_then(|p| p.static_pad("src"))
            .ok_or("no parser pad")?
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(gst::PadProbeData::Buffer(buffer)) = &mut info.data {
                    let n = count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let at = |n: u64| gst::ClockTime::from_nseconds(n * 1_000_000_000 / FPS);
                    let buffer = buffer.make_mut();
                    buffer.set_pts(at(n));
                    buffer.set_dts(at(n));
                    buffer.set_duration(at(1));
                }
                gst::PadProbeReturn::Ok
            });
        let result = pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())
            .and_then(|_| run_to_end(&pipeline));
        let _ = pipeline.set_state(gst::State::Null);
        result?;
        fs::rename(&partial, &out).map_err(|e| e.to_string())?;
        if let Err(e) = fs::remove_dir_all(&self.dir) {
            log::warn!("couldn't remove {}: {e}", self.dir.display());
        }
        Ok(out)
    }
}
