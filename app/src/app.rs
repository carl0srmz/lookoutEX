//! App-wide handles.

use std::future::Future;
use std::sync::Arc;

use gpui_kit::gpui::{App, AppContext, Entity, EventEmitter, Global};
use lookoutex_core::Core;

use crate::platform::camera::Camera;
use crate::store::Persisted;

/// The compositor stopped a share; these PipeWire nodes are dead.
pub struct CastsRevoked(pub Vec<u32>);

pub struct Events;
impl EventEmitter<CastsRevoked> for Events {}

pub struct AppState {
    pub core: Arc<Core>,
    pub rt: tokio::runtime::Handle,
    pub camera: Arc<Camera>,
    pub events: Entity<Events>,
}
impl Global for AppState {}

pub struct Store(pub Persisted);
impl Global for Store {}

pub fn state(cx: &App) -> &AppState {
    cx.global::<AppState>()
}

pub fn store(cx: &App) -> &Persisted {
    &cx.global::<Store>().0
}

pub fn store_mut(cx: &mut App) -> &mut Persisted {
    &mut cx.global_mut::<Store>().0
}

/// Run `fut` on the tokio runtime and await it from GPUI.
pub fn tokio<F, T>(cx: &App, fut: F) -> impl Future<Output = T> + 'static
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let handle = state(cx).rt.spawn(fut);
    async move {
        match handle.await {
            Ok(v) => v,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }
}

pub fn init(cx: &mut App, rt: tokio::runtime::Handle) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let core = Core::new(move |nodes| {
        let _ = tx.send(nodes);
    });
    let events = cx.new(|_| Events);
    cx.set_global(AppState { core, rt, camera: Arc::new(Camera::new()), events: events.clone() });
    cx.spawn(async move |cx| {
        while let Some(nodes) = rx.recv().await {
            events.update(cx, |_, cx| cx.emit(CastsRevoked(nodes)));
        }
    })
    .detach();
}
