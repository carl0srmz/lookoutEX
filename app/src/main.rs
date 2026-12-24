//! LookoutEX: record your screen and webcam to a timelapse video.

// The component library offers more than these three screens use.
#![allow(dead_code)]
// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod images;
mod motion;
mod mp4;
mod platform;
mod recorder;
mod screens;
mod session;
mod speedrun;
mod store;
mod theme;
mod ui;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui_kit::gpui::{
    AnyElement, ElementId, InteractiveElement, StatefulInteractiveElement, SharedString,
    App, AppContext, Bounds, Context, Decorations, Entity, IntoElement, MouseButton, ParentElement, Render, RenderImage, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, canvas, div, px, size,
};

use crate::screens::source_picker::{PickerEvent, Sel, SourcePicker};
use crate::session::{Session, State};
use crate::ui::button::{BtnSize, Button, Variant};
use crate::theme::{Theme, eid};
use crate::ui::text::TextExt;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    New,
    Current,
    Finalized,
}

enum Screen {
    Home(Tab),
    Recording {
        recording: recorder::Recording,
        preview: Option<(Arc<RenderImage>, f32)>,
        /// Finish was pressed, as opposed to saving for later.
        finish: bool,
    },
    Finishing,
}

struct Main {
    picker: Entity<SourcePicker>,
    screen: Screen,
    notice: Option<String>,
    /// The unfinished recording the picker will add to.
    resuming: Option<PathBuf>,
    /// The "unfinished recording" popup shown at launch.
    popup: Option<(PathBuf, State)>,
    current: Vec<(PathBuf, State)>,
    finalized: Vec<PathBuf>,
}

fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

impl Main {
    fn new(cx: &mut Context<Self>) -> Self {
        let picker = cx.new(|cx| SourcePicker::new("Start Recording".into(), cx));
        cx.subscribe(&picker, |this, _, ev: &PickerEvent, cx| {
            match ev {
                PickerEvent::Submit(sources) => this.start(sources, cx),
                PickerEvent::CaptureError(error) => this.notice = Some(error.clone()),
            }
            cx.notify();
        })
        .detach();
        let current = session::unfinished(&session::root());
        let popup = current.first().cloned();
        let finalized = session::finalized(&session::videos());
        Self { picker, screen: Screen::Home(Tab::New), notice: None, resuming: None, popup, current, finalized }
    }

    fn show(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.current = session::unfinished(&session::root());
        self.finalized = session::finalized(&session::videos());
        self.screen = Screen::Home(tab);
        self.set_resuming(None, cx);
        if tab == Tab::New {
            // Restarts the camera preview.
            self.picker.update(cx, |p, cx| p.relist(cx));
        } else {
            // No camera light while looking at the lists.
            self.picker.update(cx, |p, cx| p.suspend(cx));
        }
    }

    fn set_resuming(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        let label = if dir.is_some() { "Resume Recording" } else { "Start Recording" };
        self.picker.update(cx, |p, cx| {
            p.submit_label = label.into();
            cx.notify();
        });
        self.resuming = dir;
    }

    /// Sources don't survive a restart, so resuming goes through the picker.
    fn resume(&mut self, dir: PathBuf, camera: Option<String>, cx: &mut Context<Self>) {
        self.popup = None;
        self.notice = None;
        self.show(Tab::New, cx);
        self.set_resuming(Some(dir), cx);
        if let Some(camera) = camera {
            self.picker.update(cx, |p, cx| p.use_camera(camera, cx));
        }
    }

    fn start(&mut self, selected: &[Sel], cx: &mut Context<Self>) {
        let setup = recorder::Setup {
            sources: selected.iter().filter_map(Sel::capture).collect(),
            camera: selected.iter().find_map(|s| match s {
                Sel::Camera(id) => Some(id.clone()),
                _ => None,
            }),
            camera_size: app::store(cx).camera_size(),
            interval: Duration::from_millis(app::store(cx).capture_interval_ms()),
            timer: app::store(cx).timer_size(),
        };
        let session = match &self.resuming {
            Some(dir) => Session::open(dir),
            None => Session::create(&session::root(), &chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()),
        };
        let mut session = match session {
            Ok(session) => session,
            Err(e) => {
                self.notice = Some(e);
                return;
            }
        };
        session.state.camera = setup.camera.clone();
        let state = app::state(cx);
        let recording = recorder::Recording::start(state.core.clone(), state.camera.clone(), state.rt.clone(), setup, session);
        self.notice = None;
        self.set_resuming(None, cx);
        self.screen = Screen::Recording { recording, preview: None, finish: false };

        // Follow the recording thread until it closes the file.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let going = this.update(cx, |this, cx| this.poll(cx)).unwrap_or(false);
                if !going {
                    break;
                }
            }
        })
        .detach();
    }

    /// Returns whether there is still a recording to follow.
    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let Screen::Recording { recording, preview, finish } = &mut self.screen else { return false };
        let (frame, done) = {
            let mut s = recording.status.lock();
            (s.preview.take(), s.done.take())
        };
        if let Some(frame) = frame {
            let aspect = frame.width() as f32 / frame.height().max(1) as f32;
            if let Some((old, _)) = preview.replace((images::rgba_to_render_image(frame), aspect)) {
                cx.drop_image(old, None);
            }
        }
        cx.notify();
        let Some((session, result)) = done else { return true };
        let finish = *finish;
        // Stop sharing the screen; the picker offers the same shares again.
        app::state(cx).core.release_screencast();
        self.picker.update(cx, |p, cx| p.forget_casts(cx));
        match result {
            Ok(()) if finish => self.finalize(session, cx),
            result => {
                self.notice = result.err();
                session.discard_if_empty();
                self.show(Tab::Current, cx);
            }
        }
        false
    }

    fn finalize(&mut self, session: Session, cx: &mut Context<Self>) {
        self.popup = None;
        self.notice = None;
        self.screen = Screen::Finishing;
        let work = cx.background_spawn(async move { session.finalize(&session::videos()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(_) => this.show(Tab::Finalized, cx),
                    Err(e) => {
                        this.notice = Some(e);
                        this.show(Tab::Current, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn tabs(&self, tab: Tab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let entry = |id: &'static str, label: String, to: Tab, cx: &mut Context<Self>| {
            Button::new(id, label)
                .variant(if tab == to { Variant::Primary } else { Variant::Ghost })
                .size(BtnSize::Sm)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.notice = None;
                    this.show(to, cx);
                    cx.notify();
                }))
        };
        div()
            .flex()
            .justify_center()
            .gap(px(6.0))
            .pt(px(12.0))
            .child(entry("tab-new", "New recording".into(), Tab::New, cx))
            .child(entry("tab-current", format!("Current recordings ({})", self.current.len()), Tab::Current, cx))
            .child(entry("tab-finalized", "Finalized recordings".into(), Tab::Finalized, cx))
    }

    fn list(&self, tab: Tab, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let row = |title: String, detail: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(t.bg_surface)
                .child(
                    div()
                        .flex_1()
                        .child(div().ts(13.0).w600().child(title))
                        .child(div().ts(11.0).text_color(t.text_tertiary).child(detail)),
                )
        };
        let rows: Vec<AnyElement> = match tab {
            Tab::Current => self
                .current
                .iter()
                .map(|(dir, state)| {
                    let key = session::name(dir);
                    let (dir, again, camera) = (dir.clone(), dir.clone(), state.camera.clone());
                    row(key.clone(), format!("{} recorded · not finished", clock(state.elapsed_ms)))
                        .child(button(eid("resume", &key), "Resume", move |this, cx| this.resume(dir.clone(), camera.clone(), cx), cx))
                        .child(button(
                            eid("finish", &key),
                            "Finish",
                            move |this, cx| match Session::open(&again) {
                                Ok(session) => this.finalize(session, cx),
                                Err(e) => this.notice = Some(e),
                            },
                            cx,
                        ))
                        .into_any_element()
                })
                .collect(),
            _ => self
                .finalized
                .iter()
                .map(|path| {
                    let key = session::name(path);
                    let size = path.metadata().map(|m| m.len()).unwrap_or(0) as f64 / 1e6;
                    let (file, folder) = (path.clone(), session::videos());
                    row(key.clone(), format!("{size:.1} MB"))
                        .child(button(eid("play", &key), "Play", move |_, _| open(&file), cx))
                        .child(button(eid("folder", &key), "Folder", move |_, _| open(&folder), cx))
                        .into_any_element()
                })
                .collect(),
        };
        let empty = rows.is_empty().then(|| div().ts(13.0).text_color(t.text_tertiary).text_center().child("Nothing here yet."));
        div()
            .id("recordings")
            .size_full()
            .overflow_y_scroll()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(rows)
            .children(empty)
            .into_any_element()
    }

    fn popup(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (dir, state) = self.popup.clone()?;
        let (name, more) = (session::name(&dir), self.current.len().saturating_sub(1));
        let camera = state.camera.clone();
        Some(
            div()
                .id("popup")
                .occlude()
                .absolute()
                .inset_0()
                .bg(theme::black(0.7))
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(12.0))
                        .p(px(20.0))
                        .rounded(px(12.0))
                        .bg(t.bg_body)
                        .border_1()
                        .border_color(t.border_default)
                        .child(div().ts(16.0).w600().child("You have an unfinished recording"))
                        .child(div().ts(12.0).text_color(t.text_secondary).child(format!("{name} · {} recorded", clock(state.elapsed_ms))))
                        .children((more > 0).then(|| div().ts(12.0).text_color(t.text_tertiary).child(format!("and {more} more"))))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(button("popup-resume", "Resume", move |this, cx| this.resume(dir.clone(), camera.clone(), cx), cx))
                                .child(button(
                                    "popup-all",
                                    "Show all",
                                    |this, cx| {
                                        this.popup = None;
                                        this.show(Tab::Current, cx);
                                    },
                                    cx,
                                ))
                                .child(button("popup-later", "Later", |this, _| this.popup = None, cx)),
                        ),
                ),
        )
    }
}

fn open(path: &std::path::Path) {
    if let Err(e) = open::that_detached(path) {
        log::warn!("couldn't open {}: {e}", path.display());
    }
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, f: impl Fn(&mut Main, &mut Context<Main>) + 'static, cx: &mut Context<Main>) -> Button {
    Button::new(id, label)
        .variant(Variant::Secondary)
        .size(BtnSize::Md)
        .on_click(cx.listener(move |this, _, _, cx| {
            f(this, cx);
            cx.notify();
        }))
}

/// The recording options above the picker.
fn settings(cx: &mut Context<Main>) -> impl IntoElement + use<> {
    let store = app::store(cx);
    let (ms, timer) = (store.capture_interval_ms(), !store.hide_timer);
    let rate = format!("Capture every {}s ({}× speed)", ms as f32 / 1000.0, recorder::FPS * ms / 1000);
    div()
        .flex()
        .justify_center()
        .gap(px(8.0))
        .pt(px(12.0))
        .child(
            Button::new("interval", rate).variant(Variant::Secondary).size(BtnSize::Sm).on_click(cx.listener(|_, _, _, cx| {
                let now = app::store(cx).capture_interval_ms();
                let i = store::INTERVALS_MS.iter().position(|ms| *ms == now).unwrap_or(0);
                app::store_mut(cx).capture_interval_ms = Some(store::INTERVALS_MS[(i + 1) % store::INTERVALS_MS.len()]);
                app::store(cx).save();
                cx.notify();
            })),
        )
        .child(
            Button::new("timer", if timer { "Speedrun timer: on" } else { "Speedrun timer: off" })
                .variant(Variant::Secondary)
                .size(BtnSize::Sm)
                .on_click(cx.listener(|_, _, _, cx| {
                    app::store_mut(cx).hide_timer ^= true;
                    app::store(cx).save();
                    cx.notify();
                })),
        )
}

/// Our own title bar, where the desktop leaves drawing one to the app (GNOME).
fn title_bar(window: &Window, t: &Theme) -> Option<impl IntoElement + use<>> {
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return None;
    }
    let control = |id: &'static str, label: &'static str, name: &'static str| {
        Button::new(id, label).aria_label(name).variant(Variant::Ghost).size(BtnSize::Sm)
    };
    Some(
        div()
            .id("title-bar")
            .flex()
            .flex_none()
            .items_center()
            .pl(px(12.0))
            .pr(px(4.0))
            .h(px(36.0))
            .bg(t.bg_surface)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(div().flex_1().ts(13.0).w600().child("LookoutEX"))
            .child(
                div()
                    .flex()
                    // Pressing a button isn't dragging the window.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(control("minimize", "–", "Minimize").on_click(|_, window, _| window.minimize_window()))
                    .child(control("close", "×", "Close").on_click(|_, window, _| window.remove_window())),
            ),
    )
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx).clone();
        let root = div().relative().size_full().bg(t.bg_body).text_color(t.text_primary).flex().flex_col();
        let root = root.children(title_bar(window, &t));
        let column = || div().size_full().max_w(px(480.0)).mx_auto().p(px(16.0)).flex().flex_col().gap(px(12.0)).items_center();
        let notice = self.notice.clone().map(|n| div().p(px(12.0)).ts(12.0).text_color(t.text_error).child(n));
        match &self.screen {
            Screen::Home(tab) => {
                let tab = *tab;
                let root = root.child(self.tabs(tab, cx)).children(notice);
                let root = if tab == Tab::New {
                    let banner = self.resuming.as_ref().map(|dir| {
                        div()
                            .flex()
                            .justify_center()
                            .items_center()
                            .gap(px(8.0))
                            .pt(px(8.0))
                            .ts(12.0)
                            .child(format!("Resuming {}: pick what to capture", session::name(dir)))
                            .child(button("cancel-resume", "Cancel", |this, cx| this.show(Tab::Current, cx), cx))
                    });
                    root.children(banner)
                        .child(settings(cx))
                        .child(div().flex_1().min_h(px(0.0)).child(self.picker.clone()))
                } else {
                    root.child(div().flex_1().min_h(px(0.0)).child(self.list(tab, &t, cx)))
                };
                root.children(self.popup(&t, cx))
            }
            Screen::Finishing => root.child(column().justify_center().child(div().ts(14.0).child("Finishing the video..."))),
            Screen::Recording { recording, preview, .. } => {
                let paused = recording.paused.load(Ordering::Relaxed);
                let (frames, recorded, error) = {
                    let s = recording.status.lock();
                    (s.frames, s.elapsed.as_secs(), s.error.clone())
                };
                let title = if paused { "Paused" } else { "Recording" };
                let preview = preview.clone().map(|(img, aspect)| {
                    let mut b = div().relative().w_full().rounded(px(10.0)).overflow_hidden().bg(t.bg_sunken);
                    b.style().aspect_ratio = Some(aspect);
                    b.child(
                        canvas(|_, _, _| (), move |bounds, _, window, _| {
                            ui::paint::paint_fit_image(bounds, img.clone(), aspect, false, 1.0, 0.0, window)
                        })
                        .absolute()
                        .inset_0(),
                    )
                });
                root.child(
                    column()
                        .children(preview)
                        .child(div().ts(16.0).w600().child(title))
                        .child(div().ts(32.0).w600().child(format!("{:02}:{:02}:{:02}", recorded / 3600, recorded / 60 % 60, recorded % 60)))
                        .child(div().ts(12.0).text_color(t.text_secondary).child(format!("{frames} frames captured")))
                        .children(error.map(|e| div().ts(12.0).text_color(t.text_error).child(e)))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(button(
                                    "pause",
                                    if paused { "Resume" } else { "Pause" },
                                    |this, _| {
                                        if let Screen::Recording { recording, .. } = &this.screen {
                                            recording.paused.fetch_xor(true, Ordering::Relaxed);
                                        }
                                    },
                                    cx,
                                ))
                                .child(button(
                                    "later",
                                    "Save for later",
                                    |this, _| {
                                        if let Screen::Recording { recording, .. } = &this.screen {
                                            recording.stop();
                                        }
                                    },
                                    cx,
                                ))
                                .child(button(
                                    "finish",
                                    "Finish",
                                    |this, _| {
                                        if let Screen::Recording { recording, finish, .. } = &mut this.screen {
                                            *finish = true;
                                            recording.stop();
                                        }
                                    },
                                    cx,
                                )),
                        ),
                )
            }
        }
    }
}

/// The menu bar, which is where Cmd+Q comes from.
#[cfg(target_os = "macos")]
fn app_menu(cx: &mut App) {
    use gpui_kit::gpui::{self, KeyBinding, Menu, MenuItem};
    gpui::actions!(lookoutex, [Quit]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
    cx.set_menus([Menu::new("LookoutEX").items([MenuItem::action("Quit LookoutEX", Quit)])]);
}

/// The AppImage's fallback libraries are for this process, not for the video
/// player or file manager it opens.
#[cfg(target_os = "linux")]
fn restore_library_path() {
    let Some(path) = std::env::var_os("LOOKOUTEX_LD_LIBRARY_PATH") else { return };
    // SAFETY: called before any other thread exists.
    unsafe {
        std::env::remove_var("LOOKOUTEX_LD_LIBRARY_PATH");
        if path.is_empty() {
            std::env::remove_var("LD_LIBRARY_PATH");
        } else {
            std::env::set_var("LD_LIBRARY_PATH", path);
        }
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    restore_library_path();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    let rt = runtime.handle().clone();
    gpui_kit::platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        cx.text_system()
            .add_fonts(assets::FONTS.iter().map(|b| Cow::Borrowed(*b)).collect())
            .expect("load bundled fonts");
        let families = cx.text_system().all_font_names().into_iter().map(Into::into).collect::<Vec<_>>();
        ui::text::init_family(&families);
        cx.set_global(app::Store(store::Persisted::load()));
        cx.set_global(theme::Theme::dark());
        app::init(cx, rt.clone());
        ui::focus::install(cx);
        #[cfg(target_os = "macos")]
        app_menu(cx);
        // Closing the window quits; dropping a live recording finishes its file.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(480.0), px(720.0)), cx))),
            titlebar: Some(TitlebarOptions { title: Some("LookoutEX".into()), ..Default::default() }),
            app_id: Some(store::APP_ID.into()),
            ..Default::default()
        };
        cx.open_window(options, |_, cx| cx.new(Main::new)).expect("open the window");
    });
    runtime.shutdown_timeout(Duration::from_secs(3));
}
