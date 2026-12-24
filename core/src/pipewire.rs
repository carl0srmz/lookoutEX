//! Screens and windows shared through the desktop portal, as a PipeWire
//! client. One connection per portal session (its socket carries only one),
//! open for as long as the share is, keeping each stream's newest frame:
//! compositors only send a frame when something on screen changes.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use image::RgbaImage;
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::VideoFormat;

/// A stream's newest frame, or why there is none.
#[derive(Default)]
pub struct Slot {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    frame: Option<Arc<Frame>>,
    error: Option<String>,
}

struct Frame {
    width: usize,
    height: usize,
    stride: usize,
    format: VideoFormat,
    data: Vec<u8>,
}

/// Where each live stream's frames are, by node id.
pub type Slots = HashMap<u32, Arc<Slot>>;

impl Slot {
    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
        self.changed.notify_all();
    }

    /// The newest frame. A share that was only just opened gets a moment to
    /// deliver its first.
    pub fn grab(&self) -> Result<RgbaImage, String> {
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(error) = &state.error {
                return Err(format!("The screen share ended: {error}"));
            }
            if let Some(frame) = &state.frame {
                let frame = frame.clone();
                drop(state);
                return to_rgba(&frame);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("The shared screen hasn't sent a picture yet.".into());
            }
            state = self.changed.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// A live connection. Dropping it closes the streams.
pub struct Remote {
    pub slots: Slots,
    quit: pw::channel::Sender<()>,
}

impl Remote {
    pub fn open(fd: OwnedFd, nodes: &[u32]) -> Self {
        let slots: Slots = nodes.iter().map(|n| (*n, Arc::default())).collect();
        let (quit, quit_rx) = pw::channel::channel();
        let theirs = slots.clone();
        std::thread::spawn(move || {
            let result = run(fd, &theirs, quit_rx);
            let error = result.err().unwrap_or_else(|| "it was closed".into());
            for slot in theirs.values() {
                slot.set(|s| s.error = Some(s.error.take().unwrap_or(error.clone())));
            }
        });
        Self { slots, quit }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.quit.send(());
    }
}

/// The formats asked for, commonest first.
const FORMATS: [VideoFormat; 8] = [
    VideoFormat::BGRx,
    VideoFormat::BGRA,
    VideoFormat::RGBx,
    VideoFormat::RGBA,
    VideoFormat::xBGR,
    VideoFormat::xRGB,
    VideoFormat::BGR,
    VideoFormat::RGB,
];

/// Bytes per pixel, and where red, green and blue are in them.
fn layout(format: VideoFormat) -> Option<(usize, [usize; 3])> {
    Some(match format {
        VideoFormat::BGRx | VideoFormat::BGRA => (4, [2, 1, 0]),
        VideoFormat::RGBx | VideoFormat::RGBA => (4, [0, 1, 2]),
        VideoFormat::xBGR => (4, [3, 2, 1]),
        VideoFormat::xRGB => (4, [1, 2, 3]),
        VideoFormat::BGR => (3, [2, 1, 0]),
        VideoFormat::RGB => (3, [0, 1, 2]),
        _ => return None,
    })
}

fn to_rgba(frame: &Frame) -> Result<RgbaImage, String> {
    let (size, [r, g, b]) = layout(frame.format).ok_or("the shared screen uses an unknown pixel format")?;
    let mut out = vec![255u8; frame.width * frame.height * 4];
    for (out, row) in out.chunks_exact_mut(frame.width * 4).zip(frame.data.chunks(frame.stride)) {
        for (out, px) in out.chunks_exact_mut(4).zip(row.chunks_exact(size)) {
            (out[0], out[1], out[2]) = (px[r], px[g], px[b]);
        }
    }
    RgbaImage::from_raw(frame.width as u32, frame.height as u32, out).ok_or_else(|| "bad frame size".into())
}

fn serialize(object: spa::pod::Object) -> Result<Vec<u8>, String> {
    use spa::pod::{Value, serialize::PodSerializer};
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object))
        .map(|(c, _)| c.into_inner())
        .map_err(|e| format!("pod: {e:?}"))
}

/// What the stream's callbacks share.
#[derive(Default)]
struct Current {
    info: spa::param::video::VideoInfoRaw,
}

fn run(fd: OwnedFd, slots: &Slots, quit: pw::channel::Receiver<()>) -> Result<(), String> {
    use pw::keys::{MEDIA_CATEGORY, MEDIA_ROLE, MEDIA_TYPE};
    use pw::stream::{StreamFlags, StreamRc, StreamState};
    use spa::param::ParamType;
    use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
    use spa::pod::{self, ChoiceValue, Pod, Property, PropertyFlags, Value};
    use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Rectangle, SpaTypes};

    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
    let context = pw::context::ContextRc::new(&main_loop, None).map_err(|e| e.to_string())?;
    let core = context.connect_fd_rc(fd, None).map_err(|e| format!("couldn't connect to PipeWire: {e}"))?;

    let mut format = pod::object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        pod::property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle { width: 1920, height: 1080 },
            Rectangle { width: 1, height: 1 },
            Rectangle { width: 16384, height: 16384 }
        ),
        // The fastest capture setting takes ten frames a second.
        pod::property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 20, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: 60, denom: 1 }
        ),
    );
    format.properties.insert(2, Property {
        key: FormatProperties::VideoFormat.as_raw(),
        flags: PropertyFlags::empty(),
        value: Value::Choice(ChoiceValue::Id(Choice(ChoiceFlags::empty(), ChoiceEnum::Enum {
            default: spa::utils::Id(FORMATS[0].as_raw()),
            alternatives: FORMATS.iter().map(|f| spa::utils::Id(f.as_raw())).collect(),
        }))),
    });
    let format = serialize(format)?;
    // Plain memory only: a GPU buffer couldn't be read here.
    let memory = (1 << spa::sys::SPA_DATA_MemFd) | (1 << spa::sys::SPA_DATA_MemPtr);
    let buffers = serialize(pod::Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![Property {
            key: spa::sys::SPA_PARAM_BUFFERS_dataType,
            flags: PropertyFlags::empty(),
            value: Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), ChoiceEnum::Flags {
                default: memory,
                flags: vec![memory],
            }))),
        }],
    })?;

    let mut open = Vec::new();
    for (node, slot) in slots {
        let properties = pw::properties::properties! {
            *MEDIA_TYPE => "Video",
            *MEDIA_CATEGORY => "Capture",
            *MEDIA_ROLE => "Screen",
        };
        let stream = StreamRc::new(core.clone(), "LookoutEX", properties).map_err(|e| e.to_string())?;
        let (on_state, on_frame, params) = (slot.clone(), slot.clone(), buffers.clone());
        let listener = stream
            .add_local_listener_with_user_data(Current::default())
            .state_changed(move |_, _, _, new| {
                if let StreamState::Error(e) = new {
                    on_state.set(|s| s.error = Some(e));
                }
            })
            .param_changed(move |stream, current, id, param| {
                let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) else { return };
                if current.info.parse(param).is_ok() {
                    if let Some(pod) = Pod::from_bytes(&params) {
                        let _ = stream.update_params(&mut [pod]);
                    }
                }
            })
            .process(move |stream, current| {
                // Keep only the newest of what is waiting.
                let mut newest = None;
                while let Some(buffer) = stream.dequeue_buffer() {
                    newest = Some(buffer);
                }
                let frame = newest.as_mut().and_then(|b| b.datas_mut().first_mut().and_then(|d| copy(d, &current.info)));
                if let Some(frame) = frame {
                    on_frame.set(|s| s.frame = Some(Arc::new(frame)));
                }
            })
            .register()
            .map_err(|e| e.to_string())?;
        let mut params = [Pod::from_bytes(&format).ok_or("format pod")?];
        stream
            .connect(Direction::Input, Some(*node), StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut params)
            .map_err(|e| format!("couldn't open the shared screen: {e}"))?;
        open.push((stream, listener));
    }

    let stop = main_loop.clone();
    let _quit = quit.attach(main_loop.loop_(), move |()| stop.quit());
    main_loop.run();
    Ok(())
}

/// Copy a whole picture out of a buffer. Buffers without one (cursor moves,
/// frames marked corrupt) are common and skipped.
fn copy(data: &mut spa::buffer::Data, info: &spa::param::video::VideoInfoRaw) -> Option<Frame> {
    let (width, height) = (info.size().width as usize, info.size().height as usize);
    let (size, _) = layout(info.format())?;
    let chunk = data.chunk();
    if chunk.flags().contains(spa::buffer::ChunkFlags::CORRUPTED) || chunk.size() == 0 {
        return None;
    }
    let (offset, stride) = (chunk.offset() as usize, chunk.stride());
    let stride = if stride > 0 { stride as usize } else { width * size };
    if width == 0 || height == 0 || stride < width * size {
        return None;
    }
    let bytes = data.data()?.get(offset..)?.get(..stride * (height - 1) + width * size)?;
    Some(Frame { width, height, stride, format: info.format(), data: bytes.to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_rows_of_any_format_become_rgba() {
        for format in FORMATS {
            let (size, [r, g, b]) = layout(format).unwrap();
            let stride = 2 * size + 5;
            let mut data = vec![7; stride + 2 * size];
            for (y, x) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let at = y * stride + x * size;
                (data[at + r], data[at + g], data[at + b]) = (10, 20, 30);
            }
            let frame = Frame { width: 2, height: 2, stride, format, data };
            assert!(to_rgba(&frame).unwrap().pixels().all(|p| p.0 == [10, 20, 30, 255]), "{format:?}");
        }
    }

    /// Against a running PipeWire and a red test stream; prints how fast it is:
    /// `gst-launch-1.0 videotestsrc pattern=red ! video/x-raw,width=1920,height=1080 ! pipewiresink`
    /// and its node id in `LOOKOUTEX_PW_NODE`.
    #[test]
    #[ignore = "needs a stream to capture"]
    fn reads_a_live_stream() {
        let node: u32 = std::env::var("LOOKOUTEX_PW_NODE").unwrap().parse().unwrap();
        let socket = std::path::Path::new(&std::env::var("XDG_RUNTIME_DIR").unwrap()).join("pipewire-0");
        let fd = std::os::unix::net::UnixStream::connect(socket).unwrap().into();
        let remote = Remote::open(fd, &[node]);
        let first = remote.slots[&node].grab().unwrap();
        let started = Instant::now();
        for _ in 0..50 {
            remote.slots[&node].grab().unwrap();
        }
        println!("{}x{}, {:?} a grab", first.width(), first.height(), started.elapsed() / 50);
        assert!(first.pixels().all(|p| p.0[0] > 240 && p.0[1] < 15 && p.0[2] < 15), "{:?}", first.get_pixel(0, 0));
    }
}
