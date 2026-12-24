//! Unfinished recordings. Each is a folder holding the H.264 stream captured
//! so far and its state, so it survives quitting, crashes and shutdowns. A
//! raw stream can simply be appended to; [`Session::finalize`] wraps it in MP4.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::mp4;
use crate::recorder::FPS;
use crate::store::APP_ID;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub frames: u64,
    pub elapsed_ms: u64,
    /// Set by the first frame; later ones are fitted to it.
    pub size: Option<(u32, u32)>,
    pub camera: Option<String>,
    /// Bytes of video known to be whole. Anything after was cut off mid-write.
    pub bytes: Option<u64>,
}

/// An open recording. Holding it holds the lock, so no second copy of the app
/// can append to or finish the same one.
pub struct Session {
    pub dir: PathBuf,
    pub state: State,
    _lock: File,
}

pub fn root() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join(APP_ID).join("recordings")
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

    /// Drop a frame that was cut off mid-write.
    pub fn trim(&self) -> Result<(), String> {
        let trim = |bytes| -> std::io::Result<()> {
            let video = File::options().write(true).open(self.video())?;
            if video.metadata()?.len() > bytes { video.set_len(bytes) } else { Ok(()) }
        };
        self.state.bytes.map_or(Ok(()), trim).map_err(|e| format!("Couldn't open the recording: {e}"))
    }

    /// Replace the state file in one step.
    pub fn save(&self) -> Result<(), String> {
        let write = || -> std::io::Result<()> {
            let tmp = self.dir.join("state.tmp");
            let mut file = File::create(&tmp)?;
            file.write_all(&serde_json::to_vec(&self.state)?)?;
            file.sync_data()?;
            let mut tries = 0;
            // On Windows this fails while, say, an antivirus has the old file open.
            while let Err(e) = fs::rename(&tmp, self.dir.join("state.json")) {
                tries += 1;
                if !cfg!(windows) || tries > 20 {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(())
        };
        write().map_err(|e| format!("Couldn't save the recording: {e}"))
    }

    /// Delete a recording that never got a frame.
    pub fn discard_if_empty(self) {
        if self.state.frames == 0 {
            self.delete();
        }
    }

    fn delete(self) {
        let Self { dir, _lock, .. } = self;
        // Windows won't delete a file that is still open.
        drop(_lock);
        if let Err(e) = fs::remove_dir_all(&dir) {
            log::warn!("couldn't remove {}: {e}", dir.display());
        }
    }

    /// Write the MP4 into `videos`, then delete the unfinished recording. On
    /// failure the recording is kept.
    pub fn finalize(self, videos: &Path) -> Result<PathBuf, String> {
        fs::create_dir_all(videos).map_err(|e| e.to_string())?;
        let stem = name(&self.dir);
        let out = videos.join(format!("{stem}.mp4"));
        if out.exists() {
            return Err(format!("{} already exists.", out.display()));
        }
        let partial = videos.join(format!("{stem}.partial"));
        self.trim()?;
        let (w, h) = self.state.size.ok_or("The recording has no video in it.")?;
        if let Err(e) = mp4::wrap(&self.video(), &partial, (w & !1, h & !1), FPS as u32) {
            let _ = fs::remove_file(&partial);
            return Err(e);
        }
        fs::rename(&partial, &out).map_err(|e| e.to_string())?;
        self.delete();
        Ok(out)
    }
}
