//! Appends a timelapse to a [`Session`]: one frame every [`Setup::interval`],
//! played back at [`FPS`].

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use image::RgbaImage;
use lookoutex_core::{CaptureSource, Core, overlay_camera};
use openh264::encoder::{
    BitRate, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, Profile, QpRange, RateControlMode, VuiConfig,
};
use openh264::formats::YUVSlices;
use openh264::{OpenH264API, Timestamp};
use parking_lot::Mutex;

use crate::platform::camera::Camera;
use crate::session::Session;
use crate::speedrun::SpeedrunTimer;

pub const FPS: u64 = 30;

pub struct Setup {
    pub sources: Vec<CaptureSource>,
    pub camera: Option<String>,
    pub camera_size: f32,
    pub interval: Duration,
    /// The timer's size, if it is drawn.
    pub timer: Option<f32>,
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
    /// Set once, when capturing has ended and the session is on disk.
    pub done: Option<(Session, Result<(), String>)>,
}

pub struct Recording {
    pub status: Arc<Mutex<Status>>,
    pub paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Recording {
    pub fn start(core: Arc<Core>, camera: Arc<Camera>, rt: tokio::runtime::Handle, setup: Setup, mut session: Session) -> Self {
        let status = Arc::new(Mutex::new(Status {
            frames: session.state.frames,
            elapsed: session.elapsed(),
            ..Status::default()
        }));
        let paused = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, p, q) = (status.clone(), paused.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            #[cfg(target_os = "macos")]
            let _awake = crate::platform::permissions::stay_awake();
            let result = record(&core, &camera, &rt, &setup, &mut session, &s, &p, &q);
            camera.stop();
            s.lock().done = Some((session, result));
        });
        Self { status, paused, stop, thread: Some(thread) }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Recording {
    /// Closing the window or quitting keeps the recording for later.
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
    session: &mut Session,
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
    let mut timer = if setup.timer.is_some() { Some(SpeedrunTimer::new()?) } else { None };
    let mut elapsed = session.elapsed();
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
                if let (Some(timer), Some(size)) = (&mut timer, setup.timer) {
                    timer.draw(&mut frame, elapsed, size);
                }
                if writer.is_none() {
                    let (w, h) = session.state.size.unwrap_or_else(|| fit((frame.width(), frame.height()), MAX_SIZE));
                    session.state.size = Some((w, h));
                    session.trim()?;
                    writer = Some(Writer::new(&session.video(), w, h)?);
                }
                let w = writer.as_mut().expect("just made");
                w.push(&frame)?;
                session.state.frames += 1;
                session.state.elapsed_ms = elapsed.as_millis() as u64;
                session.state.bytes = Some(w.sync()?);
                session.save()?;
                let slow = (now.elapsed() > setup.interval * 3 / 2)
                    .then(|| format!("This computer can only capture every {:.1}s.", now.elapsed().as_secs_f32()));
                let mut s = status.lock();
                s.frames = session.state.frames;
                s.error = problem.or(slow);
                s.preview = Some(frame);
            }
            Err(e) => status.lock().error = Some(e),
        }
    }
    // Keeps the timer right when resumed.
    session.state.elapsed_ms = elapsed.as_millis() as u64;
    match writer {
        Some(w) => {
            w.sync()?;
            session.save()
        }
        None => Err(status.lock().error.clone().unwrap_or_else(|| "Stopped before the first frame.".into())),
    }
}

/// One frame, and what was missing from it.
fn grab(core: &Core, camera: &Camera, rt: &tokio::runtime::Handle, setup: &Setup) -> Result<(RgbaImage, Option<String>), String> {
    let camera_frame = |id: &str| -> Result<RgbaImage, String> {
        let frame = rt.block_on(camera.grab(id));
        if frame.is_err() {
            // Unplugged, or asleep: reopen so a later frame has it.
            let _ = rt.block_on(camera.start(id));
        }
        frame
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

/// The most the encoder takes, as (long side, short side).
const MAX_SIZE: (u32, u32) = (3840, 2160);

/// `size` scaled down, if it must be, to fit within `max`.
fn fit((w, h): (u32, u32), (long, short): (u32, u32)) -> (u32, u32) {
    let (max_w, max_h) = if w >= h { (long, short) } else { (short, long) };
    let scale = f64::min(max_w as f64 / w as f64, max_h as f64 / h as f64).min(1.0);
    ((w as f64 * scale) as u32, (h as f64 * scale) as u32)
}

/// Encodes frames onto the end of a raw H.264 file. Every frame is written
/// whole as it is captured, so whatever was captured stays.
struct Writer {
    encoder: Encoder,
    file: File,
    width: u32,
    height: u32,
    frames: u64,
    yuv: Vec<u8>,
}

impl Writer {
    fn new(path: &Path, width: u32, height: u32) -> Result<Self, String> {
        // H.264 wants even dimensions, and this encoder at least 16.
        let (width, height) = (width.max(16) & !1, height.max(16) & !1);
        // Up to about 12 Mbit/s of 30 fps video at 1080p; still screens use far less.
        let bitrate = (f64::from(width * height) * 6.0).max(1_000_000.0) as u32;
        let config = EncoderConfig::new()
            .rate_control_mode(RateControlMode::Quality)
            .bitrate(BitRate::from_bps(bitrate))
            .qp(QpRange::new(10, 30))
            .max_frame_rate(FrameRate::from_hz(FPS as f32))
            .intra_frame_period(IntraFramePeriod::from_num_frames(FPS as u32 * 2))
            .profile(Profile::High)
            .vui(VuiConfig::bt709())
            .skip_frames(false);
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), config).map_err(|e| e.to_string())?;
        let file = File::options()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("Couldn't open the recording: {e}"))?;
        Ok(Self { encoder, file, width, height, frames: 0, yuv: vec![0; (width * height * 3 / 2) as usize] })
    }

    fn push(&mut self, frame: &RgbaImage) -> Result<(), String> {
        let (w, h) = (self.width, self.height);
        if frame.width().wrapping_sub(w) <= 1 && frame.height().wrapping_sub(h) <= 1 {
            to_yuv(frame, w, h, &mut self.yuv);
        } else {
            // A resized window is letterboxed into the size the file started with.
            let mut canvas = RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
            let scale = f64::min(w as f64 / frame.width() as f64, h as f64 / frame.height() as f64);
            let (fw, fh) = (((frame.width() as f64 * scale) as u32).max(1), ((frame.height() as f64 * scale) as u32).max(1));
            let fitted = image::imageops::resize(frame, fw, fh, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut canvas, &fitted, ((w - fw) / 2).into(), ((h - fh) / 2).into());
            to_yuv(&canvas, w, h, &mut self.yuv);
        }
        let (w, h) = (w as usize, h as usize);
        let (y, uv) = self.yuv.split_at(w * h);
        let (u, v) = uv.split_at(w * h / 4);
        let picture = YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2));
        let at = Timestamp::from_millis(self.frames * 1000 / FPS);
        let bits = self.encoder.encode_at(&picture, at).map_err(|e| format!("Couldn't encode: {e}"))?.to_vec();
        if bits.is_empty() {
            return Err("Couldn't encode: the encoder returned nothing.".into());
        }
        self.file.write_all(&bits).map_err(|e| format!("Couldn't save the video: {e}"))?;
        self.frames += 1;
        Ok(())
    }

    /// Make sure it survives a power cut. Returns the file's length.
    fn sync(&self) -> Result<u64, String> {
        self.file.sync_data().and_then(|()| self.file.metadata()).map(|m| m.len()).map_err(|e| format!("Couldn't save the video: {e}"))
    }
}

/// The top-left `w`×`h` of `frame` as planar 4:2:0, BT.709 limited range.
fn to_yuv(frame: &RgbaImage, w: u32, h: u32, out: &mut [u8]) {
    let (w, h, stride) = (w as usize, h as usize, frame.width() as usize * 4);
    let rgba = frame.as_raw();
    let (luma, chroma) = out.split_at_mut(w * h);
    let (us, vs) = chroma.split_at_mut(w * h / 4);
    for y in 0..h {
        let row = &rgba[y * stride..][..w * 4];
        for (px, out) in row.chunks_exact(4).zip(&mut luma[y * w..][..w]) {
            let [r, g, b] = [px[0] as i32, px[1] as i32, px[2] as i32];
            *out = ((11966 * r + 40254 * g + 4064 * b + (16 << 16) + 32768) >> 16) as u8;
        }
    }
    for y in 0..h / 2 {
        let (top, bottom) = (&rgba[y * 2 * stride..][..w * 4], &rgba[(y * 2 + 1) * stride..][..w * 4]);
        for x in 0..w / 2 {
            let sum = |c: usize| {
                let i = x * 8 + c;
                top[i] as i32 + top[i + 4] as i32 + bottom[i] as i32 + bottom[i + 4] as i32
            };
            let [r, g, b] = [sum(0), sum(1), sum(2)];
            us[y * w / 2 + x] = ((-6596 * r - 22189 * g + 28785 * b + (128 << 18) + 131072) >> 18) as u8;
            vs[y * w / 2 + x] = ((28785 * r - 26145 * g - 2640 * b + (128 << 18) + 131072) >> 18) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("lookoutex {name} {}", std::process::id()))
    }

    /// `None` without ffprobe, as under Wine.
    fn probe(path: &Path) -> Option<String> {
        let out = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-count_frames", "-show_entries", "stream=width,height,nb_read_frames:format=duration", "-of", "csv=p=0"])
            .arg(path)
            .output()
            .inspect_err(|e| eprintln!("video not checked, no ffprobe: {e}"))
            .ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().replace('\n', " "))
    }

    #[test]
    fn a_recording_survives_being_cut_off_and_resumed() {
        let root = temp("resume");
        let red = |w, h| RgbaImage::from_pixel(w, h, image::Rgba([200, 40, 40, 255]));
        let mut session = Session::create(&root, "one").unwrap();
        assert!(Session::open(&session.dir).is_err(), "a second copy is locked out");
        // Three frames, then gone without a clean finish.
        let mut w = Writer::new(&session.video(), 321, 241).unwrap();
        for _ in 0..3 {
            w.push(&red(321, 241)).unwrap();
        }
        session.state.bytes = Some(w.sync().unwrap());
        drop(w);
        // Power lost half way through writing a fourth.
        File::options().append(true).open(session.video()).unwrap().write_all(&[0, 0, 0, 1, 0x41, 0x9a, 0x02, 0x33, 0, 0]).unwrap();
        session.state.frames = 3;
        session.state.size = Some((321, 241));
        session.save().unwrap();
        let dir = session.dir.clone();
        drop(session);

        assert_eq!(crate::session::unfinished(&root).len(), 1);
        let mut session = Session::open(&dir).unwrap();
        session.trim().unwrap();
        let mut w = Writer::new(&session.video(), 321, 241).unwrap();
        for _ in 0..3 {
            w.push(&red(640, 360)).unwrap();
        }
        session.state.bytes = Some(w.sync().unwrap());
        drop(w);

        let out = session.finalize(&root.join("videos")).unwrap();
        assert!(probe(&out).is_none_or(|p| p == "320,240,6 0.200000"));
        assert!(!dir.exists());
        assert_eq!(crate::session::finalized(&root.join("videos")), [out]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Needs a real webcam: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn records_from_the_real_webcam() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let camera = Arc::new(Camera::new());
        let id = crate::platform::camera::list_devices().first().expect("a webcam").id.clone();
        let root = temp("cam");
        let mut session = Session::create(&root, "cam").unwrap();
        let core = Core::new(|_| {});
        // Record, leave, resume, finish.
        for part in 1..=2 {
            let setup = Setup { sources: vec![], camera: Some(id.clone()), camera_size: 0.25, interval: Duration::from_millis(500), timer: Some(0.2) };
            let recording = Recording::start(core.clone(), camera.clone(), rt.handle().clone(), setup, session);
            std::thread::sleep(Duration::from_secs(4));
            recording.stop();
            let (kept, result) = loop {
                if let Some(done) = recording.status.lock().done.take() {
                    break done;
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            assert_eq!(result, Ok(()));
            assert!(kept.state.frames >= 5 * part, "{}", kept.state.frames);
            session = kept;
        }
        let frames = session.state.frames;
        let out = session.finalize(&root.join("videos")).unwrap();
        assert!(probe(&out).is_none_or(|p| p.contains(&format!(",{frames} "))));
        std::fs::remove_dir_all(root).unwrap();
    }
}
