//! Screen capture: monitors, windows and PipeWire portal streams, plus the
//! camera overlay drawn onto them.

pub mod capture;
#[cfg(target_os = "linux")]
mod crop;
#[cfg(target_os = "linux")]
mod pipewire;
pub mod screencast;
pub mod sources;
#[cfg(target_os = "windows")]
mod win_app_name;

use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::Mutex;

use image::{DynamicImage, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureSource {
    Monitor { id: u32 },
    Window { id: u32 },
    PipeWire { id: u32 },
}

#[derive(Serialize)]
pub struct CaptureResult {
    pub base64: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: usize,
}

/// One per process, shared behind an [`Arc`]: the live screencast sessions.
pub struct Core {
    /// Holding these is what lets us close them.
    #[cfg(target_os = "linux")]
    pub screencast_sessions: Mutex<Vec<screencast::ScreencastSession>>,
    #[cfg(target_os = "linux")]
    /// Told the node ids when the compositor stops a share under us.
    on_revoked: Box<dyn Fn(Vec<u32>) + Send + Sync>,
}

impl Core {
    pub fn new(on_revoked: impl Fn(Vec<u32>) + Send + Sync + 'static) -> Arc<Self> {
        #[cfg(not(target_os = "linux"))]
        drop(on_revoked);
        Arc::new(Self {
            #[cfg(target_os = "linux")]
            screencast_sessions: Mutex::default(),
            #[cfg(target_os = "linux")]
            on_revoked: Box::new(on_revoked),
        })
    }

    /// The selected sources side by side, scaled to fit. Blocks.
    pub fn grab(&self, sources: &[CaptureSource], max_w: u32, max_h: u32) -> Result<DynamicImage, String> {
        let streams = self.streams();
        let grab = || {
            capture::take_stitched_screenshots_image_with_blacklist(
                sources,
                max_w,
                max_h,
                &streams,
                &[],
                capture::ResizeQuality::Recorded,
            )
        };
        // Our threads have no pool of their own, so what AppKit autoreleases would pile up.
        #[cfg(target_os = "macos")]
        return objc2::rc::autoreleasepool(|_| grab());
        #[cfg(not(target_os = "macos"))]
        grab()
    }
}

/// Live portal streams by node id. Only Linux has them.
#[cfg(target_os = "linux")]
use pipewire::Slots as Streams;
#[cfg(not(target_os = "linux"))]
type Streams = ();

/// Draw the camera into the bottom-right corner, fitted within `size` (a
/// fraction) of the frame's width and height.
pub fn overlay_camera(screen: &mut RgbaImage, camera: &RgbaImage, size: f32) {
    let margin = screen.width() / 64;
    let fit = |len: u32| ((len as f32 * size) as u32).max(1);
    let (w, h) = (fit(screen.width()), fit(screen.height()));
    let scale = f64::min(w as f64 / camera.width() as f64, h as f64 / camera.height() as f64);
    let (w, h) = (
        ((camera.width() as f64 * scale) as u32).max(1),
        ((camera.height() as f64 * scale) as u32).max(1),
    );
    let small = image::imageops::thumbnail(camera, w, h);
    let x = screen.width().saturating_sub(w + margin);
    let y = screen.height().saturating_sub(h + margin);
    image::imageops::replace(screen, &small, x.into(), y.into());
}

#[cfg(test)]
pub(crate) mod test_support {
    #[cfg(windows)]
    pub fn rss_kb() -> u64 {
        use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size_of_val(&counters) as u32) }.expect("memory info");
        counters.WorkingSetSize as u64 / 1024
    }

    #[cfg(windows)]
    pub fn gdi_object_count() -> u32 {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};
        unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
    }

    #[cfg(not(windows))]
    pub fn rss_kb() -> u64 {
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p"])
            .arg(std::process::id().to_string())
            .output()
            .expect("ps");
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_lands_bottom_right_at_the_chosen_size() {
        let solid = |w, h, c| RgbaImage::from_pixel(w, h, image::Rgba(c));
        for (size, w) in [(0.25, 160), (0.5, 320)] {
            let mut screen = solid(640, 360, [0, 0, 0, 255]);
            overlay_camera(&mut screen, &solid(1280, 720, [255, 0, 0, 255]), size);
            let red = screen.pixels().filter(|p| p.0[0] == 255).count() as u32;
            assert_eq!(red, w * w * 9 / 16);
            assert_eq!(screen.get_pixel(629, 349).0, [255, 0, 0, 255]);
            assert_eq!(screen.get_pixel(639, 359).0, [0, 0, 0, 255]);
        }
    }
}
