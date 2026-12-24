//! What to record: screens, windows and one camera, each added with "Add +",
//! over a live preview of the frame exactly as it will be recorded.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::gpui::{
    AnyElement, Bounds, Context, EventEmitter, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, Pixels, Render, RenderImage, SharedString, StatefulInteractiveElement, Styled,
    Task, Window, canvas, div, px,
};
use image::RgbaImage;
use lookoutex_core::CaptureSource;
use lookoutex_core::screencast::{Cast, StreamInfo};
use lookoutex_core::sources::CaptureSourceList;

use crate::app::{self, store, store_mut};
use crate::platform::camera::CameraDevice;
use crate::speedrun::SpeedrunTimer;
use crate::store::{CAMERA_SIZES, SavedCast, TIMER_SIZES};
use crate::theme::{Theme, eid, theme};
use crate::ui::button::{BtnSize, Button, Variant};
use crate::ui::paint;
use crate::ui::text::TextExt;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Sel {
    Monitor(u32),
    Window(u32),
    Pipewire(u32),
    Camera(String),
}

impl Sel {
    pub fn capture(&self) -> Option<CaptureSource> {
        match self {
            Sel::Monitor(id) => Some(CaptureSource::Monitor { id: *id }),
            Sel::Window(id) => Some(CaptureSource::Window { id: *id }),
            Sel::Pipewire(id) => Some(CaptureSource::PipeWire { id: *id }),
            Sel::Camera(_) => None,
        }
    }

    fn key(&self) -> String {
        format!("{self:?}")
    }
}

/// Screens and windows add up; a new camera replaces the old one.
fn add(selected: &mut Vec<Sel>, sel: Sel) {
    if matches!(sel, Sel::Camera(_)) {
        selected.retain(|s| !matches!(s, Sel::Camera(_)));
    }
    if !selected.contains(&sel) {
        selected.push(sel);
    }
}

pub enum PickerEvent {
    Submit(Vec<Sel>),
    CaptureError(String),
}

/// How far the "Add +" menu is open.
#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Closed,
    Kind,
    Screens,
    Cameras,
}

#[derive(Clone, Copy)]
enum Resize {
    Camera,
    Timer,
}

pub struct SourcePicker {
    selected: Vec<Sel>,
    menu: Menu,
    /// Screens and windows to choose from (X11; Wayland has its own dialog).
    sources: Option<CaptureSourceList>,
    cameras: Vec<CameraDevice>,
    /// Wayland: the live portal streams.
    casts: Vec<StreamInfo>,
    casting: bool,
    is_wayland: bool,
    pub submit_label: SharedString,
    preview: Option<(Arc<RenderImage>, f32)>,
    preview_task: Option<Task<()>>,
    preview_error: Option<String>,
    /// Where the preview image was last painted, for drag-to-resize.
    preview_rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    dragging: Option<Resize>,
}

impl EventEmitter<PickerEvent> for SourcePicker {}

impl SourcePicker {
    pub fn new(submit_label: SharedString, cx: &mut Context<Self>) -> Self {
        let events = app::state(cx).events.clone();
        cx.subscribe(&events, |p, _, ev: &app::CastsRevoked, cx| p.forget_casts_where(|id| ev.0.contains(&id), cx))
            .detach();
        let mut picker = Self {
            selected: Vec::new(),
            menu: Menu::Closed,
            sources: None,
            cameras: Vec::new(),
            casts: Vec::new(),
            casting: false,
            is_wayland: cfg!(target_os = "linux") && std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty()),
            submit_label,
            preview: None,
            preview_task: None,
            preview_error: None,
            preview_rect: Default::default(),
            dragging: None,
        };
        picker.relist(cx);
        picker
    }

    /// Re-read what can be added (something may have been plugged in or opened).
    pub fn relist(&mut self, cx: &mut Context<Self>) {
        let wayland = self.is_wayland;
        let found = app::tokio(cx, async move {
            tokio::task::spawn_blocking(move || {
                let sources = (!wayland).then(lookoutex_core::sources::list_capture_sources);
                (sources, crate::platform::camera::list_devices())
            })
            .await
            .unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let (sources, cameras) = found.await;
            this.update(cx, |this, cx| {
                match sources {
                    Some(Ok(list)) => this.sources = Some(list),
                    Some(Err(e)) => cx.emit(PickerEvent::CaptureError(e)),
                    None => {}
                }
                this.cameras = cameras;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Stop the preview and turn the camera off.
    pub fn suspend(&mut self, cx: &mut Context<Self>) {
        self.preview_task = None;
        self.set_preview(None, cx);
        app::state(cx).camera.stop();
    }

    /// Add this camera beside whatever else is picked (resuming).
    pub fn use_camera(&mut self, id: String, cx: &mut Context<Self>) {
        add(&mut self.selected, Sel::Camera(id));
        cx.notify();
    }

    /// The portal casts were released: their nodes are dead.
    pub fn forget_casts(&mut self, cx: &mut Context<Self>) {
        self.forget_casts_where(|_| true, cx);
    }

    fn forget_casts_where(&mut self, dead: impl Fn(u32) -> bool, cx: &mut Context<Self>) {
        self.casts.retain(|c| !dead(c.node_id));
        self.selected.retain(|s| !matches!(s, Sel::Pipewire(id) if dead(*id)));
        cx.notify();
    }

    fn set_preview(&mut self, next: Option<(Arc<RenderImage>, f32)>, cx: &mut Context<Self>) {
        if let Some((old, _)) = std::mem::replace(&mut self.preview, next) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    fn pick(&mut self, sel: Sel, cx: &mut Context<Self>) {
        add(&mut self.selected, sel);
        self.menu = Menu::Closed;
        cx.notify();
    }

    fn remove(&mut self, sel: &Sel, cx: &mut Context<Self>) {
        self.selected.retain(|s| s != sel);
        if let Sel::Pipewire(node) = sel {
            // Stops sharing it, and forgets it from "same as last time".
            self.casts.retain(|c| c.node_id != *node);
            let keep: Vec<u32> = self.casts.iter().map(|c| c.node_id).collect();
            app::state(cx).core.keep_screencast_nodes(&keep);
            store_mut(cx).saved_casts.retain(|c| c.streams.iter().any(|s| keep.contains(&s.node_id)));
            store(cx).save();
        }
        if matches!(sel, Sel::Camera(_)) {
            app::state(cx).camera.stop();
        }
        if self.selected.is_empty() {
            self.suspend(cx);
        }
        cx.notify();
    }

    /// Wayland: ask the portal for one more share, or reopen the last ones.
    fn share(&mut self, restore: bool, cx: &mut Context<Self>) {
        if self.casting {
            return;
        }
        self.casting = true;
        self.menu = Menu::Closed;
        cx.notify();
        let tokens: Vec<String> =
            if restore { store(cx).saved_casts.iter().map(|c| c.token.clone()).collect() } else { Vec::new() };
        let first = self.casts.is_empty();
        let core = app::state(cx).core.clone();
        let fut = app::tokio(cx, async move {
            if tokens.is_empty() {
                let cast = if first { core.request_screencast(None).await } else { core.add_screencast(None).await };
                return cast.map(|c| vec![c]);
            }
            let mut casts: Vec<Cast> = Vec::new();
            for token in tokens {
                let cast = if casts.is_empty() && first {
                    core.request_screencast(Some(token)).await
                } else {
                    core.add_screencast(Some(token)).await
                };
                match cast {
                    Ok(cast) => casts.push(cast),
                    Err(e) if casts.is_empty() => return Err(e),
                    Err(e) => log::warn!("[sources] reopening a share failed: {e}"),
                }
            }
            Ok(casts)
        });
        cx.spawn(async move |this, cx| {
            let result = fut.await;
            this.update(cx, |this, cx| {
                this.casting = false;
                match result {
                    Ok(casts) => this.took_casts(casts, restore, cx),
                    // Closing the dialog is not an error.
                    Err(e) if e.to_lowercase().contains("cancel") => {}
                    Err(e) => cx.emit(PickerEvent::CaptureError(e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn took_casts(&mut self, casts: Vec<Cast>, restored: bool, cx: &mut Context<Self>) {
        let saved = casts
            .iter()
            .filter_map(|c| c.restore_token.clone().map(|token| SavedCast { token, streams: c.streams.clone() }));
        // A restored share replaces its own remembered entry (tokens rotate).
        if restored || self.casts.is_empty() {
            store_mut(cx).saved_casts = saved.collect();
        } else {
            store_mut(cx).saved_casts.extend(saved);
        }
        store(cx).save();
        for stream in casts.into_iter().flat_map(|c| c.streams) {
            add(&mut self.selected, Sel::Pipewire(stream.node_id));
            self.casts.push(stream);
        }
    }

    fn name(&self, sel: &Sel) -> String {
        let sources = self.sources.as_ref();
        match sel {
            Sel::Monitor(id) => sources
                .and_then(|s| s.monitors.iter().find(|m| m.id == *id))
                .map_or("Screen".into(), |m| format!("Screen {} ({}×{})", m.name, m.width, m.height)),
            Sel::Window(id) => sources
                .and_then(|s| s.windows.iter().find(|w| w.id == *id))
                .map_or("Window".into(), |w| format!("Window: {}", if w.title.is_empty() { &w.app_name } else { &w.title })),
            Sel::Pipewire(node) => {
                let n = self.casts.iter().position(|c| c.node_id == *node).unwrap_or(0) + 1;
                let kind = self.casts.iter().find(|c| c.node_id == *node).and_then(|c| c.source_type.as_deref());
                format!("Shared {} {n}", if kind == Some("window") { "window" } else { "screen" })
            }
            Sel::Camera(id) => {
                let label = self.cameras.iter().find(|c| &c.id == id).map(|c| c.label.as_str());
                format!("Camera: {}", label.filter(|l| !l.is_empty()).unwrap_or("unnamed"))
            }
        }
    }

    /// Draw the preview (~10 fps, screens ~1 fps) for as long as something is picked.
    fn ensure_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_task.is_some() || self.selected.is_empty() {
            return;
        }
        let state = app::state(cx);
        let (rt, camera, core) = (state.rt.clone(), state.camera.clone(), state.core.clone());
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            let mut screen: Option<(Vec<CaptureSource>, Instant, RgbaImage)> = None;
            let mut open: Option<String> = None;
            let mut timer = SpeedrunTimer::new().inspect_err(|e| log::warn!("[timer] {e}")).ok();
            loop {
                let Ok((selected, camera_size, timer_size)) =
                    this.update(cx, |p, cx| (p.selected.clone(), store(cx).camera_size(), store(cx).timer_size()))
                else {
                    break;
                };
                let sources: Vec<CaptureSource> = selected.iter().filter_map(Sel::capture).collect();
                let wanted = selected.iter().find_map(|s| match s {
                    Sel::Camera(id) => Some(id.clone()),
                    _ => None,
                });
                let mut error = None;
                if wanted != open {
                    camera.stop();
                    open = None;
                    if let Some(id) = wanted {
                        let (c, i) = (camera.clone(), id.clone());
                        match rt.spawn(async move { c.start(&i).await }).await {
                            Ok(Ok(())) => open = Some(id),
                            Ok(Err(e)) => error = Some(format!("Camera: {e}")),
                            Err(e) => error = Some(format!("Camera: {e}")),
                        }
                    }
                }
                if sources.is_empty() {
                    screen = None;
                } else if screen.as_ref().is_none_or(|(s, at, _)| *s != sources || at.elapsed() >= Duration::from_secs(1)) {
                    let (core, wanted) = (core.clone(), sources.clone());
                    match rt.spawn_blocking(move || core.grab(&wanted, 960, 540)).await {
                        Ok(Ok(image)) => screen = Some((sources.clone(), Instant::now(), image.into_rgba8())),
                        Ok(Err(e)) => error = Some(e),
                        Err(e) => error = Some(e.to_string()),
                    }
                }
                let cam = match &open {
                    Some(id) => {
                        let (c, i) = (camera.clone(), id.clone());
                        let frame = rt.spawn(async move { c.grab(&i).await }).await.ok().and_then(Result::ok);
                        frame
                    }
                    None => None,
                };
                let frame = match (&screen, cam) {
                    (Some((_, _, screen)), cam) => {
                        let mut out = screen.clone();
                        if let Some(cam) = cam {
                            lookoutex_core::overlay_camera(&mut out, &cam, camera_size);
                        }
                        Some(out)
                    }
                    (None, cam) => cam,
                };
                let next = frame.map(|mut frame| {
                    if let (Some(timer), Some(size)) = (timer.as_mut(), timer_size) {
                        timer.draw(&mut frame, Duration::ZERO, size);
                    }
                    let aspect = frame.width() as f32 / frame.height().max(1) as f32;
                    (crate::images::rgba_to_render_image(frame), aspect)
                });
                let alive = this.update(cx, |p, cx| {
                    p.preview_error = error;
                    p.set_preview(next, cx);
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
        }));
    }

    fn has_screen(&self) -> bool {
        self.selected.iter().any(|s| s.capture().is_some())
    }

    /// The camera is an inset, and so resizable, only beside a screen.
    fn camera_inset(&self) -> bool {
        self.has_screen() && self.selected.iter().any(|s| matches!(s, Sel::Camera(_)))
    }

    /// Resize whatever is being dragged so its free edge follows the pointer.
    fn drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let (Some(what), Some(rect)) = (self.dragging, self.preview_rect.get()) else { return };
        let width = f32::from(rect.size.width).max(1.0);
        let from_left = f32::from(x - rect.origin.x) / width;
        match what {
            Resize::Camera => self.set_size(what, 1.0 - from_left, cx),
            Resize::Timer => self.set_size(what, from_left, cx),
        }
    }

    fn set_size(&mut self, what: Resize, size: f32, cx: &mut Context<Self>) {
        match what {
            Resize::Camera => store_mut(cx).camera_size = Some(size.clamp(CAMERA_SIZES.0, CAMERA_SIZES.1)),
            Resize::Timer => store_mut(cx).timer_size = Some(size.clamp(TIMER_SIZES.0, TIMER_SIZES.1)),
        }
        store(cx).save();
        cx.notify();
    }

    fn preview_box(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let aspect = self.preview.as_ref().map_or(16.0 / 9.0, |p| p.1.max(1.2));
        let mut b = div().id("preview").relative().w_full().flex_none().rounded(px(10.0)).overflow_hidden().bg(t.bg_sunken);
        b.style().aspect_ratio = Some(aspect);
        let Some((image, shape)) = self.preview.clone() else {
            let hint = if self.selected.is_empty() { "Add a screen or a camera" } else { "Starting preview..." };
            return b
                .flex()
                .items_center()
                .justify_center()
                .ts(13.0)
                .text_color(t.text_tertiary)
                .child(hint)
                .into_any_element();
        };
        let rect = self.preview_rect.clone();
        b.child(
            canvas(|_, _, _| (), move |bounds, _, window, _| {
                // The same "contain" box paint_fit_image uses.
                let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let (w, h) = if shape > bw / bh.max(1.0) { (bw, bw / shape) } else { (bh * shape, bh) };
                rect.set(Some(Bounds {
                    origin: gpui_kit::gpui::point(bounds.origin.x + px((bw - w) / 2.0), bounds.origin.y + px((bh - h) / 2.0)),
                    size: gpui_kit::gpui::size(px(w), px(h)),
                }));
                paint::paint_fit_image(bounds, image.clone(), shape, false, 1.0, 0.0, window)
            })
            .absolute()
            .inset_0(),
        )
        .on_mouse_down(MouseButton::Left, cx.listener(|p, ev: &MouseDownEvent, _, cx| {
            let Some(rect) = p.preview_rect.get() else { return };
            // Left half grabs the timer, right half the camera.
            let left = ev.position.x < rect.origin.x + rect.size.width / 2.0;
            let timer = !store(cx).hide_timer;
            p.dragging = match (timer, p.camera_inset()) {
                (true, true) => Some(if left { Resize::Timer } else { Resize::Camera }),
                (true, false) => Some(Resize::Timer),
                (false, true) => Some(Resize::Camera),
                (false, false) => None,
            };
            p.drag(ev.position.x, cx);
        }))
        .on_mouse_move(cx.listener(|p, ev: &MouseMoveEvent, _, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                p.drag(ev.position.x, cx);
            }
        }))
        .into_any_element()
    }

    fn size_row(&self, what: Resize, label: String, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let step = |id: &'static str, text: &'static str, by: f32, cx: &mut Context<Self>| {
            Button::new(eid(id, label.split(' ').next().unwrap_or_default()), text)
                .variant(Variant::Secondary)
                .size(BtnSize::Sm)
                .on_click(cx.listener(move |p, _, _, cx| {
                    let now = match what {
                        Resize::Camera => store(cx).camera_size(),
                        Resize::Timer => store(cx).timer_size().unwrap_or_default(),
                    };
                    p.set_size(what, now + by, cx);
                }))
        };
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .ts(12.0)
            .text_color(t.text_secondary)
            .child(step("smaller", "Smaller", -0.05, cx))
            .child(label.clone())
            .child(step("bigger", "Bigger", 0.05, cx))
    }

    fn menu(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let option = |id: String, label: String, cx: &mut Context<Self>, f: Box<dyn Fn(&mut Self, &mut Context<Self>)>| {
            Button::new(eid("add", &id), label)
                .variant(Variant::Secondary)
                .size(BtnSize::Md)
                .full_width()
                .on_click(cx.listener(move |p, _, _, cx| f(p, cx)))
                .into_any_element()
        };
        let open = |menu: Menu| -> Box<dyn Fn(&mut Self, &mut Context<Self>)> {
            Box::new(move |p, cx| {
                p.menu = menu;
                p.relist(cx);
                cx.notify();
            })
        };
        let pick = |sel: Sel| -> Box<dyn Fn(&mut Self, &mut Context<Self>)> { Box::new(move |p, cx| p.pick(sel.clone(), cx)) };
        let mut out = Vec::new();
        match self.menu {
            Menu::Closed => {
                let label = if self.casting { "Waiting for the share dialog..." } else { "Add +" };
                out.push(option("open".into(), label.into(), cx, open(Menu::Kind)));
            }
            Menu::Kind => {
                let screens: Box<dyn Fn(&mut Self, &mut Context<Self>)> = if !self.is_wayland {
                    let open = open(Menu::Screens);
                    Box::new(move |p, cx| match crate::platform::permissions::screen() {
                        Ok(()) => open(p, cx),
                        Err(e) => cx.emit(PickerEvent::CaptureError(e)),
                    })
                } else if self.casts.is_empty() && !store(cx).saved_casts.is_empty() {
                    open(Menu::Screens)
                } else {
                    Box::new(|p, cx| p.share(false, cx))
                };
                out.push(option("screen".into(), "Screen or window".into(), cx, screens));
                out.push(option("camera".into(), "Camera".into(), cx, open(Menu::Cameras)));
            }
            Menu::Screens if self.is_wayland => {
                out.push(option("new".into(), "Choose a screen or window".into(), cx, Box::new(|p, cx| p.share(false, cx))));
                out.push(option("last".into(), "Same as last time".into(), cx, Box::new(|p, cx| p.share(true, cx))));
            }
            Menu::Screens => {
                let all = self.sources.iter().flat_map(|s| {
                    let monitors = s.monitors.iter().map(|m| Sel::Monitor(m.id));
                    monitors.chain(s.windows.iter().map(|w| Sel::Window(w.id)))
                });
                for sel in all.filter(|s| !self.selected.contains(s)) {
                    out.push(option(sel.key(), self.name(&sel), cx, pick(sel.clone())));
                }
            }
            Menu::Cameras => {
                for camera in &self.cameras {
                    let sel = Sel::Camera(camera.id.clone());
                    out.push(option(sel.key(), self.name(&sel), cx, pick(sel.clone())));
                }
            }
        }
        if self.menu != Menu::Closed {
            out.push(
                Button::new("add-cancel", "Cancel")
                    .variant(Variant::Ghost)
                    .size(BtnSize::Sm)
                    .full_width()
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.menu = Menu::Closed;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        out
    }
}

impl Render for SourcePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        self.ensure_preview(cx);
        let preview = self.preview_box(&t, cx);
        let camera = self
            .camera_inset()
            .then(|| self.size_row(Resize::Camera, format!("Camera {:.0}%", store(cx).camera_size() * 100.0), &t, cx));
        let timer = store(cx)
            .timer_size()
            .filter(|_| !self.selected.is_empty())
            .map(|size| self.size_row(Resize::Timer, format!("Timer {:.0}%", size * 100.0), &t, cx));
        let added: Vec<AnyElement> = self
            .selected
            .clone()
            .into_iter()
            .map(|sel| {
                let (key, name) = (sel.key(), self.name(&sel));
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(t.bg_surface)
                    .child(div().flex_1().min_w(px(0.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().ts(13.0).child(name))
                    .child(
                        Button::new(eid("remove", &key), "Remove")
                            .variant(Variant::Ghost)
                            .size(BtnSize::Sm)
                            .on_click(cx.listener(move |p, _, _, cx| p.remove(&sel, cx))),
                    )
                    .into_any_element()
            })
            .collect();
        let menu = self.menu(cx);
        let ready = !self.selected.is_empty();
        div()
            .size_full()
            .max_w(px(480.0))
            .mx_auto()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .id("picker")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(preview)
                    .children(self.preview_error.clone().map(|e| div().ts(12.0).text_color(t.text_error).child(e)))
                    .children(camera)
                    .children(timer)
                    .children(added)
                    .children(menu),
            )
            .child(
                Button::new("submit", self.submit_label.clone())
                    .variant(Variant::Primary)
                    .size(BtnSize::Md)
                    .full_width()
                    .disabled(!ready)
                    .on_click(cx.listener(|p, _, _, cx| {
                        let selected = p.selected.clone();
                        if !selected.is_empty() {
                            // The recorder takes the camera over.
                            p.suspend(cx);
                            p.menu = Menu::Closed;
                            cx.emit(PickerEvent::Submit(selected));
                        }
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_add_up_and_a_new_camera_replaces_the_old() {
        let mut selected = Vec::new();
        for sel in [Sel::Camera("a".into()), Sel::Monitor(1), Sel::Window(2), Sel::Monitor(1), Sel::Camera("b".into())] {
            add(&mut selected, sel);
        }
        assert_eq!(selected, [Sel::Monitor(1), Sel::Window(2), Sel::Camera("b".into())]);
    }
}
