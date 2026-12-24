//! LookoutEX: record your screen and webcam to a timelapse video.

// The component library offers more than these three screens use.
#![allow(dead_code)]

mod app;
mod assets;
mod images;
mod motion;
mod platform;
mod previews;
mod recorder;
mod screens;
mod speedrun;
mod store;
mod theme;
mod ui;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui_kit::gpui::prelude::FluentBuilder;
use gpui_kit::gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render, RenderImage, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, canvas, div, px, size,
};

use crate::screens::source_picker::{PickerEvent, Sel, SourcePicker};
use crate::ui::button::{BtnSize, Button, Variant};
use crate::ui::text::TextExt;

enum Screen {
    Picking,
    Recording {
        recording: recorder::Recording,
        preview: Option<(Arc<RenderImage>, f32)>,
        path: PathBuf,
    },
    Saved(Result<PathBuf, String>),
}

struct Main {
    picker: Entity<SourcePicker>,
    screen: Screen,
    notice: Option<String>,
}

impl Main {
    fn new(cx: &mut Context<Self>) -> Self {
        let picker = cx.new(|cx| SourcePicker::new("Start Recording".into(), cx));
        cx.subscribe(&picker, |this, _, ev: &PickerEvent, cx| {
            match ev {
                PickerEvent::Submit(sources) => this.start(sources, cx),
                PickerEvent::CaptureError { error, .. } => this.notice = Some(error.clone()),
            }
            cx.notify();
        })
        .detach();
        Self { picker, screen: Screen::Picking, notice: None }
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
            timer: !app::store(cx).hide_timer,
        };
        let path = dirs::video_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default()
            .join("LookoutEX")
            .join(chrono::Local::now().format("%Y-%m-%d_%H-%M-%S.mp4").to_string());
        let state = app::state(cx);
        let recording = recorder::Recording::start(state.core.clone(), state.camera.clone(), state.rt.clone(), setup, path.clone());
        self.notice = None;
        self.screen = Screen::Recording { recording, preview: None, path };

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
        let Screen::Recording { recording, preview, .. } = &mut self.screen else { return false };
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
        let Some(result) = done else { return true };
        self.screen = Screen::Saved(result);
        // Stop sharing the screen; the picker offers the same shares again.
        app::state(cx).core.release_screencast();
        self.picker.update(cx, |p, cx| p.forget_casts(cx));
        false
    }
}

fn button(id: &'static str, label: &'static str, f: impl Fn(&mut Main, &mut Context<Main>) + 'static, cx: &mut Context<Main>) -> Button {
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

impl Render for Main {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx).clone();
        let root = div().size_full().bg(t.bg_body).text_color(t.text_primary).flex().flex_col();
        let column = || div().size_full().max_w(px(480.0)).mx_auto().p(px(16.0)).flex().flex_col().gap(px(12.0)).items_center();
        match &self.screen {
            Screen::Picking => root
                .children(self.notice.clone().map(|n| div().p(px(12.0)).ts(12.0).text_color(t.text_error).child(n)))
                .child(settings(cx))
                .child(div().flex_1().min_h(px(0.0)).child(self.picker.clone())),
            Screen::Recording { recording, preview, path } => {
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
                        .child(div().ts(12.0).text_color(t.text_secondary).child(format!("{frames} frames · saving to {}", path.display())))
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
                                    "stop",
                                    "Stop and save",
                                    |this, _| {
                                        if let Screen::Recording { recording, .. } = &this.screen {
                                            recording.stop();
                                        }
                                    },
                                    cx,
                                )),
                        ),
                )
            }
            Screen::Saved(result) => {
                let (title, detail, folder) = match result {
                    Ok(path) => ("Saved", path.display().to_string(), path.parent().map(PathBuf::from)),
                    Err(e) => ("Nothing was saved", e.clone(), None),
                };
                root.child(
                    column()
                        .justify_center()
                        .child(div().ts(16.0).w600().child(title))
                        .child(div().ts(12.0).text_color(t.text_secondary).child(detail))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .when_some(folder, |d, folder| {
                                    d.child(button(
                                        "open",
                                        "Open folder",
                                        move |_, _| {
                                            if let Err(e) = open::that_detached(&folder) {
                                                log::warn!("couldn't open {}: {e}", folder.display());
                                            }
                                        },
                                        cx,
                                    ))
                                })
                                .child(button("again", "New recording", |this, cx| {
                                    this.screen = Screen::Picking;
                                    // Restarts the camera preview.
                                    this.picker.update(cx, |p, cx| p.relist(cx));
                                }, cx)),
                        ),
                )
            }
        }
    }
}

fn main() {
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
        previews::init(cx);
        cx.set_global(screens::source_picker::RowStates::default());
        app::init(cx, rt.clone());
        ui::focus::install(cx);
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
