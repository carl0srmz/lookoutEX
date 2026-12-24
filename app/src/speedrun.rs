//! LiveSplit's own timer (livesplit-core), drawn into the bottom-left corner.

use std::time::Duration;

use image::RgbaImage;
use livesplit_core::component::timer::Component;
use livesplit_core::layout::{Layout, LayoutState};
use livesplit_core::rendering::software::Renderer;
use livesplit_core::{Run, Segment, TimeSpan, Timer, TimingMethod};

pub struct SpeedrunTimer {
    timer: Timer,
    layout: Layout,
    state: LayoutState,
    renderer: Renderer,
}

impl SpeedrunTimer {
    pub fn new() -> Result<Self, String> {
        let mut run = Run::new();
        run.push_segment(Segment::new(""));
        let mut timer = Timer::new(run).map_err(|e| e.to_string())?;
        // "Game time" that we set ourselves, so pauses don't count.
        timer.set_current_timing_method(TimingMethod::GameTime);
        timer.start();
        timer.initialize_game_time();
        timer.pause_game_time();
        let mut layout = Layout::new();
        layout.push(Component::new());
        Ok(Self { timer, layout, state: LayoutState::default(), renderer: Renderer::new() })
    }

    /// Draw `elapsed` over the frame, `size` of its width.
    pub fn draw(&mut self, frame: &mut RgbaImage, elapsed: Duration, size: f32) {
        self.timer.set_game_time(TimeSpan::from_seconds(elapsed.as_secs_f64()));
        self.layout.update_state(&mut self.state, &self.timer.snapshot());
        let width = ((frame.width() as f32 * size) as u32).clamp(100, frame.width().max(100));
        // LiveSplit scales text by height: this leaves room for "10:00:00.00".
        let height = width * 9 / 50;
        self.renderer.render(&self.state, [width, height]);
        let Some(image) = RgbaImage::from_raw(width, height, self.renderer.image_data().to_vec()) else {
            log::warn!("[timer] unexpected image size");
            return;
        };
        let margin = frame.width() / 64;
        let y = frame.height().saturating_sub(height + margin);
        image::imageops::overlay(frame, &image, margin.into(), y.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_a_green_counting_timer_bottom_left() {
        let mut timer = SpeedrunTimer::new().unwrap();
        let mut at = |secs| {
            let mut frame = RgbaImage::from_pixel(1280, 720, image::Rgba([90, 90, 200, 255]));
            timer.draw(&mut frame, Duration::from_secs_f64(secs), 0.2);
            frame
        };
        let (a, b) = (at(36_725.5), at(36_727.5));
        if let Ok(path) = std::env::var("LOOKOUTEX_TIMER_PNG") {
            a.save(path).unwrap();
        }
        // Ten hours in, the left edge of the box is still clear of digits.
        let margin = 1280 / 64;
        assert!((720 - margin - 256 * 9 / 50..720 - margin).all(|y| a.get_pixel(margin + 1, y).0[1] < 50));
        assert_ne!(a, b, "the digits advance");
        let green: Vec<(u32, u32)> = a
            .enumerate_pixels()
            .filter(|(_, _, p)| p.0[1] > 150 && p.0[0] < 120 && p.0[2] < 180)
            .map(|(x, y, _)| (x, y))
            .collect();
        assert!(green.len() > 200);
        assert!(green.iter().all(|&(x, y)| x < 1280 / 4 && y > 720 * 3 / 4));
    }
}
