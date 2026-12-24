//! Webcam capture, through each system's own API: V4L2 on Linux, Media
//! Foundation on Windows, AVFoundation on macOS. A backend keeps its newest
//! raw frame in a [`FrameSlot`]; [`Camera::grab`] turns it into a picture.

use std::sync::Arc;
use std::time::{Duration, Instant};

use image::RgbaImage;
use parking_lot::Mutex;

#[cfg_attr(target_os = "macos", path = "camera_macos.rs")]
#[cfg_attr(target_os = "windows", path = "camera_windows.rs")]
#[cfg_attr(target_os = "linux", path = "camera_linux.rs")]
mod imp;

pub use imp::list_devices;

#[derive(Clone, Debug, PartialEq)]
pub struct CameraDevice {
    pub id: String,
    pub label: String,
}

const NO_FRAME: &str = "no camera frame — the stream isn't ready or has ended";

/// Frames older than this mean the stream has stopped delivering.
const STALE_AFTER: Duration = Duration::from_secs(5);

/// The newest frame a backend has seen, in whatever form it arrived, and when.
struct RawFrame {
    width: u32,
    height: u32,
    pixels: Pixels,
    at: Instant,
}

/// Tightly packed.
#[allow(dead_code, reason = "each system produces some of these")]
enum Pixels {
    /// BGRA or BGRX.
    Bgra(Vec<u8>),
    Yuyv(Vec<u8>),
    Nv12(Vec<u8>),
    Jpeg(Vec<u8>),
}

type FrameSlot = Arc<Mutex<Option<Arc<RawFrame>>>>;

pub struct Camera(imp::Camera);

impl Camera {
    pub fn new() -> Self {
        Self(imp::Camera::new())
    }

    /// Open the camera and wait for it to deliver a frame.
    pub async fn start(&self, id: &str) -> Result<(), String> {
        self.0.start(id).await
    }

    /// The latest frame, mirrored like a selfie view.
    pub async fn grab(&self, _id: &str) -> Result<RgbaImage, String> {
        let frame = self.0.slot().and_then(|slot| slot.lock().clone()).ok_or(NO_FRAME)?;
        if frame.at.elapsed() > STALE_AFTER {
            return Err(NO_FRAME.into());
        }
        tokio::task::spawn_blocking(move || {
            let mut picture = decode(&frame)?;
            image::imageops::flip_horizontal_in_place(&mut picture);
            Ok(picture)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Release the device, which turns its light off.
    pub fn stop(&self) {
        self.0.stop();
    }
}

/// For the backends: wait for the first frame after starting.
async fn wait_first_frame(slot: &FrameSlot) -> Result<(), String> {
    for _ in 0..80 {
        if slot.lock().is_some() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("the camera didn't produce a frame".into())
}

fn decode(frame: &RawFrame) -> Result<RgbaImage, String> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut out = vec![255u8; w * h * 4];
    let short = || "the camera sent an incomplete frame".to_string();
    match &frame.pixels {
        Pixels::Jpeg(bytes) => {
            let picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg);
            return picture.map(|i| i.into_rgba8()).map_err(|e| format!("the camera sent an unreadable frame: {e}"));
        }
        Pixels::Bgra(data) => {
            let data = data.get(..w * h * 4).ok_or_else(short)?;
            for (out, px) in out.chunks_exact_mut(4).zip(data.chunks_exact(4)) {
                out[..3].copy_from_slice(&[px[2], px[1], px[0]]);
            }
        }
        Pixels::Yuyv(data) => {
            let data = data.get(..w * h * 2).ok_or_else(short)?;
            for (out, px) in out.chunks_exact_mut(8).zip(data.chunks_exact(4)) {
                out[..3].copy_from_slice(&rgb(px[0], px[1], px[3]));
                out[4..7].copy_from_slice(&rgb(px[2], px[1], px[3]));
            }
        }
        Pixels::Nv12(data) => {
            let (luma, chroma) = data.get(..w * h * 3 / 2).ok_or_else(short)?.split_at(w * h);
            for (i, out) in out.chunks_exact_mut(4).enumerate() {
                let (x, y) = (i % w, i / w);
                let c = y / 2 * w + x / 2 * 2;
                out[..3].copy_from_slice(&rgb(luma[i], chroma[c], chroma[c + 1]));
            }
        }
    }
    RgbaImage::from_raw(frame.width, frame.height, out).ok_or_else(short)
}

/// BT.601 limited range, what webcams send.
fn rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let (y, u, v) = (298 * (y as i32 - 16), u as i32 - 128, v as i32 - 128);
    let clamp = |c: i32| ((c + 128) >> 8).clamp(0, 255) as u8;
    [clamp(y + 409 * v), clamp(y - 100 * u - 208 * v), clamp(y + 516 * u)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pixel_layout_decodes_to_the_same_red() {
        let layouts = [
            Pixels::Bgra([0, 0, 255, 0].repeat(4)),
            Pixels::Yuyv([81, 90, 81, 240].repeat(2)),
            Pixels::Nv12(vec![81, 81, 81, 81, 90, 240]),
        ];
        for pixels in layouts {
            let picture = decode(&RawFrame { width: 2, height: 2, pixels, at: Instant::now() }).unwrap();
            for px in picture.pixels() {
                assert!(px.0[0] >= 253 && px.0[1] <= 2 && px.0[2] <= 2 && px.0[3] == 255, "{px:?}");
            }
        }
        let cut = RawFrame { width: 4, height: 4, pixels: Pixels::Yuyv(vec![0; 9]), at: Instant::now() };
        assert!(decode(&cut).is_err());
    }
}
