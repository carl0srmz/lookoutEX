//! Records a timelapse to a local MP4: one frame every [`Setup::interval`],
//! played back at [`FPS`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use image::RgbaImage;
use lookoutex_core::{CaptureSource, Core, overlay_camera};
use parking_lot::Mutex;

use crate::platform::camera::Camera;
use crate::speedrun::SpeedrunTimer;

pub const FPS: u64 = 30;

pub struct Setup {
    pub sources: Vec<CaptureSource>,
    pub camera: Option<String>,
    pub camera_size: f32,
    pub interval: Duration,
    pub timer: bool,
}

#[derive(Default)]
pub struct Status {
    pub frames: u64,
    /// Time recorded, pauses excluded.
    pub elapsed: Duration,
    /// The latest problem; cleared by the next good frame.
    pub error: Option<String>,
    /// The newest frame, until the UI takes it.
    pub preview: Option<RgbaImage>,
    /// Set once, when the file is closed.
    pub done: Option<Result<PathBuf, String>>,
}

pub struct Recording {
    pub status: Arc<Mutex<Status>>,
    pub paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Recording {
    pub fn start(core: Arc<Core>, camera: Arc<Camera>, rt: tokio::runtime::Handle, setup: Setup, path: PathBuf) -> Self {
        let status = Arc::new(Mutex::new(Status::default()));
        let paused = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, p, q) = (status.clone(), paused.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let result = record(&core, &camera, &rt, &setup, &path, &s, &p, &q);
            camera.stop();
            s.lock().done = Some(result.map(|()| path));
        });
        Self { status, paused, stop, thread: Some(thread) }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Recording {
    /// Closing the window or quitting still finishes the file.
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record(
    core: &Core,
    camera: &Camera,
    rt: &tokio::runtime::Handle,
    setup: &Setup,
    path: &Path,
    status: &Mutex<Status>,
    paused: &AtomicBool,
    stop: &AtomicBool,
) -> Result<(), String> {
    if let Some(id) = &setup.camera {
        if let Err(e) = rt.block_on(camera.start(id)) {
            status.lock().error = Some(format!("Camera failed to start: {e}"));
        }
    }
    let mut writer: Option<Writer> = None;
    let mut timer = if setup.timer { Some(SpeedrunTimer::new()?) } else { None };
    let mut elapsed = Duration::ZERO;
    let mut last = Instant::now();
    let mut due = last;
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        if !paused.load(Ordering::Relaxed) {
            elapsed += now - last;
        }
        last = now;
        status.lock().elapsed = elapsed;
        if paused.load(Ordering::Relaxed) || now < due {
            std::thread::sleep(due.saturating_duration_since(now).clamp(Duration::from_millis(5), Duration::from_millis(50)));
            continue;
        }
        due = now + setup.interval;
        match grab(core, camera, rt, setup) {
            Ok((mut frame, problem)) => {
                if let Some(timer) = &mut timer {
                    timer.draw(&mut frame, elapsed);
                }
                if writer.is_none() {
                    writer = Some(Writer::new(path, frame.width(), frame.height())?);
                }
                let w = writer.as_mut().expect("just made");
                w.push(&frame)?;
                let slow = (now.elapsed() > setup.interval * 3 / 2)
                    .then(|| format!("This computer can only capture every {:.1}s.", now.elapsed().as_secs_f32()));
                let mut s = status.lock();
                s.frames = w.frames;
                s.error = problem.or(slow);
                s.preview = Some(frame);
            }
            Err(e) => status.lock().error = Some(e),
        }
    }
    match writer {
        Some(w) => w.finish(),
        None => Err(status.lock().error.clone().unwrap_or_else(|| "Stopped before the first frame.".into())),
    }
}

/// One frame, and what was missing from it.
fn grab(core: &Core, camera: &Camera, rt: &tokio::runtime::Handle, setup: &Setup) -> Result<(RgbaImage, Option<String>), String> {
    let camera_frame = |id: &str| -> Result<RgbaImage, String> {
        let frame = rt.block_on(camera.grab(id));
        let decoded = frame.and_then(|f| image::load_from_memory(&f.jpeg).map_err(|e| e.to_string()));
        if decoded.is_err() {
            // Unplugged, or asleep: reopen so a later frame has it.
            let _ = rt.block_on(camera.start(id));
        }
        decoded.map(|i| i.into_rgba8())
    };
    if setup.sources.is_empty() {
        let id = setup.camera.as_deref().ok_or("Nothing selected to record.")?;
        return Ok((camera_frame(id)?, None));
    }
    let mut screen = core.grab(&setup.sources, 1920, 1080)?.into_rgba8();
    let mut problem = None;
    if let Some(id) = &setup.camera {
        // A dead camera must not cost the screen recording.
        match camera_frame(id) {
            Ok(cam) => overlay_camera(&mut screen, &cam, setup.camera_size),
            Err(e) => problem = Some(format!("Camera missing: {e}")),
        }
    }
    Ok((screen, problem))
}

struct Writer {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    width: u32,
    height: u32,
    frames: u64,
}

impl Writer {
    fn new(path: &Path, width: u32, height: u32) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(path.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
        // H.264 wants even dimensions.
        let (width, height) = (width.max(2) & !1, height.max(2) & !1);
        // Fragmented, so a crash loses seconds of work rather than the file.
        let pipeline = gst::parse::launch(
            "appsrc name=src format=time block=true ! videoconvert ! video/x-raw,format=I420 ! \
             x264enc tune=zerolatency speed-preset=veryfast key-int-max=30 ! \
             mp4mux fragment-duration=1000 ! filesink name=out",
        )
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "not a pipeline")?;
        let src = pipeline
            .by_name("src")
            .ok_or("no source")?
            .downcast::<gst_app::AppSrc>()
            .map_err(|_| "not an appsrc")?;
        src.set_caps(Some(
            &gst::Caps::builder("video/x-raw")
                .field("format", "RGBA")
                .field("width", width as i32)
                .field("height", height as i32)
                .field("framerate", gst::Fraction::new(FPS as i32, 1))
                .build(),
        ));
        pipeline.by_name("out").ok_or("no sink")?.set_property("location", path.to_str().ok_or("path is not UTF-8")?);
        pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        Ok(Self { pipeline, src, width, height, frames: 0 })
    }

    fn push(&mut self, frame: &RgbaImage) -> Result<(), String> {
        let (w, h) = (self.width, self.height);
        // A resized window is letterboxed into the size the file started with.
        let mut canvas = RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
        if frame.width() >= w && frame.height() >= h && frame.width() - w <= 1 && frame.height() - h <= 1 {
            image::imageops::replace(&mut canvas, frame, 0, 0);
        } else {
            let scale = f64::min(w as f64 / frame.width() as f64, h as f64 / frame.height() as f64);
            let (fw, fh) = (((frame.width() as f64 * scale) as u32).max(1), ((frame.height() as f64 * scale) as u32).max(1));
            let fitted = image::imageops::resize(frame, fw, fh, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut canvas, &fitted, ((w - fw) / 2).into(), ((h - fh) / 2).into());
        }
        let mut buffer = gst::Buffer::from_slice(canvas.into_raw());
        let at = |n: u64| gst::ClockTime::from_nseconds(n * 1_000_000_000 / FPS);
        let b = buffer.get_mut().ok_or("buffer in use")?;
        b.set_pts(at(self.frames));
        b.set_duration(at(1));
        self.src.push_buffer(buffer).map_err(|e| format!("Couldn't encode: {e}"))?;
        self.frames += 1;
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        self.src.end_of_stream().map_err(|e| e.to_string())?;
        let bus = self.pipeline.bus().ok_or("no bus")?;
        match bus.timed_pop_filtered(gst::ClockTime::from_seconds(30), &[gst::MessageType::Eos, gst::MessageType::Error]) {
            Some(m) => match m.view() {
                gst::MessageView::Error(e) => Err(format!("Couldn't save the video: {}", e.error())),
                _ => Ok(()),
            },
            None => Err("Timed out saving the video.".into()),
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a real webcam: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn records_from_the_real_webcam() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let camera = Arc::new(Camera::new());
        let id = crate::platform::camera::list_devices().first().expect("a webcam").id.clone();
        let path = std::env::temp_dir().join(format!("lookoutex-cam-{}.mp4", std::process::id()));
        let setup = Setup { sources: vec![], camera: Some(id), camera_size: 0.25, interval: Duration::from_millis(500), timer: true };
        let recording = Recording::start(Core::new(|_| {}), camera, rt.handle().clone(), setup, path.clone());
        std::thread::sleep(Duration::from_secs(5));
        recording.stop();
        let done = loop {
            if let Some(done) = recording.status.lock().done.take() {
                break done;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        assert_eq!(done, Ok(path.clone()));
        assert!(recording.status.lock().frames >= 6);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn writes_a_playable_mp4_even_when_the_source_changes_size() {
        let path = std::env::temp_dir().join(format!("lookoutex test {}.mp4", std::process::id()));
        let mut w = Writer::new(&path, 321, 241).unwrap();
        for (width, height) in [(321, 241), (321, 241), (640, 360)] {
            w.push(&RgbaImage::from_pixel(width, height, image::Rgba([200, 40, 40, 255]))).unwrap();
        }
        w.finish().unwrap();
        let out = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-count_frames", "-show_entries", "stream=width,height,nb_read_frames", "-of", "csv=p=0"])
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "320,240,3");
        std::fs::remove_file(path).unwrap();
    }
}
