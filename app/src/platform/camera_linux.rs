//! V4L2: works on every distribution, with nothing else installed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use v4l::buffer::Type;
use v4l::capability::Flags;
use v4l::io::mmap::Stream;
use v4l::io::traits::CaptureStream;
use v4l::video::Capture;
use v4l::{Device, Format, FourCC};

use super::*;

/// The formats we decode, best first. MJPEG is what gives webcams their full
/// frame rate above 640×480.
const FORMATS: [&[u8; 4]; 3] = [b"MJPG", b"YUYV", b"NV12"];

struct Running {
    stop: Arc<AtomicBool>,
    slot: FrameSlot,
    thread: JoinHandle<()>,
}

pub struct Camera(Mutex<Option<Running>>);

impl Camera {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub async fn start(&self, id: &str) -> Result<(), String> {
        self.stop();
        let slot = FrameSlot::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, opened) = tokio::sync::oneshot::channel();
        let thread = {
            let (id, slot, stop) = (id.to_string(), slot.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut ready = Some(ready);
                if let Err(e) = run(&id, &slot, &stop, &mut ready) {
                    match ready {
                        Some(ready) => drop(ready.send(Err(e))),
                        None => log::warn!("[camera] {e}"),
                    }
                }
                *slot.lock() = None;
            })
        };
        *self.0.lock() = Some(Running { stop, slot: slot.clone(), thread });
        let result = match opened.await.unwrap_or(Err("the camera thread exited".into())) {
            Ok(()) => wait_first_frame(&slot).await,
            Err(e) => Err(e),
        };
        if result.is_err() {
            self.stop();
        }
        result
    }

    pub fn slot(&self) -> Option<FrameSlot> {
        self.0.lock().as_ref().map(|r| r.slot.clone())
    }

    pub fn stop(&self) {
        let running = self.0.lock().take();
        if let Some(r) = running {
            r.stop.store(true, Ordering::Relaxed);
            // The device must be free before it can be opened again.
            let _ = r.thread.join();
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop();
    }
}

type Ready = Option<tokio::sync::oneshot::Sender<Result<(), String>>>;

fn run(id: &str, slot: &FrameSlot, stop: &AtomicBool, ready: &mut Ready) -> Result<(), String> {
    let device = Device::with_path(id).map_err(|e| format!("couldn't open {id}: {e}"))?;
    let format = pick_format(&device)?;
    let mut stream = Stream::with_buffers(&device, Type::VideoCapture, 4).map_err(|e| match e.raw_os_error() {
        Some(16) => "another program is using it".to_string(),
        _ => e.to_string(),
    })?;
    // Bounds how long `stop` can take.
    stream.set_timeout(Duration::from_millis(500));
    if let Some(ready) = ready.take() {
        let _ = ready.send(Ok(()));
    }
    let (w, h) = (format.width as usize, format.height as usize);
    let mut failures = 0;
    while !stop.load(Ordering::Relaxed) {
        let (data, used) = match stream.next() {
            Ok((data, meta)) => {
                failures = 0;
                (data, meta.bytesused as usize)
            }
            // Slow to start, or a hiccup; a dead one goes stale and is reopened.
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut && failures < 20 => {
                failures += 1;
                continue;
            }
            Err(e) => return Err(format!("the camera stopped: {e}")),
        };
        let data = &data[..used.min(data.len())];
        let pixels = match &format.fourcc.repr {
            b"MJPG" => Pixels::Jpeg(data.to_vec()),
            b"YUYV" => Pixels::Yuyv(pack(data, w * 2, format.stride as usize, h)),
            _ => Pixels::Nv12(pack(data, w, format.stride as usize, h * 3 / 2)),
        };
        *slot.lock() = Some(Arc::new(RawFrame { width: format.width, height: format.height, pixels, at: Instant::now() }));
    }
    Ok(())
}

/// Copy rows without the padding between them.
fn pack(data: &[u8], row: usize, stride: usize, rows: usize) -> Vec<u8> {
    if stride <= row {
        return data.to_vec();
    }
    data.chunks(stride).take(rows).flat_map(|line| &line[..row.min(line.len())]).copied().collect()
}

fn pick_format(device: &Device) -> Result<Format, String> {
    let offered = device.enum_formats().map_err(|e| e.to_string())?;
    for fourcc in FORMATS.map(FourCC::new) {
        if !offered.iter().any(|f| f.fourcc == fourcc) {
            continue;
        }
        // The driver answers with the nearest it can do.
        let size = if &fourcc.repr == b"MJPG" { (1280, 720) } else { (640, 480) };
        if let Ok(got) = device.set_format(&Format::new(size.0, size.1, fourcc)) {
            if got.fourcc == fourcc && got.width > 0 && got.height > 0 {
                return Ok(got);
            }
        }
    }
    Err("this camera's picture formats aren't supported".into())
}

pub fn list_devices() -> Vec<CameraDevice> {
    let mut nodes = v4l::context::enum_devices();
    nodes.sort_by_key(|n| n.index());
    nodes
        .iter()
        .filter_map(|node| {
            let device = Device::with_path(node.path()).ok()?;
            let caps = device.query_caps().ok()?;
            let usable = caps.capabilities.contains(Flags::VIDEO_CAPTURE)
                && device.enum_formats().ok()?.iter().any(|f| FORMATS.contains(&&f.fourcc.repr));
            usable.then(|| CameraDevice { id: node.path().display().to_string(), label: caps.card })
        })
        .collect()
}
