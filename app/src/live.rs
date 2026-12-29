//! The window of live mode: see-through, above everything, and out of the way of the mouse.

use lumus_core::live::hands::{self, Key};
use lumus_core::live::Now;
use lumus_core::{Core, Event};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

pub const WINDOW: &str = "live";

/// Set while the shortcut is watched, and while live mode is open.
static KEYS: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
static BUSY: std::sync::LazyLock<Arc<AtomicBool>> = std::sync::LazyLock::new(Default::default);
static MAKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn core(h: &AppHandle) -> Option<Arc<Core>> {
    h.try_state::<Arc<Core>>().map(|c| c.inner().clone())
}

/// Makes the window and the shortcut when live mode is on, and takes them away when it is off.
pub async fn follow_settings(h: &AppHandle) {
    let _one = MAKING.lock().await;
    let Some(core) = core(h) else { return };
    let all = core.settings();
    let set = all.live;
    if !set.on {
        if let Some(k) = KEYS.lock().unwrap().take() {
            k.store(false, Ordering::Relaxed);
        }
        hands::veil(0);
        if let Some(w) = h.get_webview_window(WINDOW) {
            let _ = w.destroy();
        }
        return;
    }
    if let Some(w) = h.get_webview_window(WINDOW) {
        let _ = w.emit_to(WINDOW, "wake", set.wake);
        let _ = w.emit_to(WINDOW, "sound", &all.sound);
    } else {
        let made = WebviewWindowBuilder::new(h, WINDOW, WebviewUrl::App("live.html".into()))
            .title("Lumus live")
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .focusable(false)
            .resizable(false)
            .inner_size(1.0, 1.0)
            .position(0.0, 0.0)
            .on_navigation(|u| {
                matches!(u.scheme(), "tauri" | "about")
                    || matches!(u.host_str(), Some("tauri.localhost" | "localhost"))
            })
            .on_permission_request(|_, k| crate::ears::may(k))
            .build();
        match made {
            Ok(w) => {
                let _ = w.set_ignore_cursor_events(true);
                #[cfg(windows)]
                if let Ok(p) = w.hwnd() {
                    hands::veil(p.0 as isize);
                }
            }
            Err(e) => return tracing::error!("live mode has no window: {e:#}"),
        }
    }
    let mut keys = KEYS.lock().unwrap();
    if keys.is_none() {
        let on = Arc::new(AtomicBool::new(true));
        let app = h.clone();
        let free = hands::watch_keys(on.clone(), BUSY.clone(), move |k| {
            let app = app.clone();
            // The core needs the runtime, which this thread is not a part of.
            tauri::async_runtime::spawn(async move { pressed(&app, k) });
        });
        if !free {
            tracing::warn!("another program already uses Ctrl+Alt+L");
        }
        *keys = Some(on);
    }
}

fn pressed(h: &AppHandle, k: Key) {
    let Some(c) = core(h) else { return };
    match k {
        Key::Call if c.live.is_open() => c.live_close(),
        Key::Call => {
            if let Err(e) = c.live_open() {
                tracing::error!("live mode did not open: {e:#}");
            }
        }
        // First it stops what it does, then it goes away.
        Key::Escape if c.live.is_working() => c.live_hush(),
        Key::Escape => c.live_close(),
    }
}

/// Passes on what happens, and gives the window the size it needs.
pub fn show(h: &AppHandle, what: &Now, e: &Event) {
    if let Some(w) = h.get_webview_window(WINDOW) {
        match what {
            Now::Open => {
                BUSY.store(true, Ordering::Relaxed);
                let at = w.cursor_position().ok();
                let screen = at
                    .and_then(|p| w.monitor_from_point(p.x, p.y).ok().flatten())
                    .or_else(|| w.primary_monitor().ok().flatten());
                if let Some(m) = screen {
                    let _ = w.set_position(PhysicalPosition::new(m.position().x, m.position().y));
                    let _ = w.set_size(PhysicalSize::new(m.size().width, m.size().height));
                }
                let _ = w.set_always_on_top(true);
            }
            // The page tells when its way out is played, see `live_gone`.
            Now::Close => {
                BUSY.store(false, Ordering::Relaxed);
                let _ = w.set_ignore_cursor_events(true);
            }
            Now::Ask { .. } => {
                let _ = w.set_ignore_cursor_events(false);
            }
            Now::Answered { .. } => {
                let _ = w.set_ignore_cursor_events(true);
            }
            _ => {}
        }
    }
    let _ = h.emit_to(WINDOW, "live", e);
}

/// Almost nothing is left of the window while nobody talks to it.
#[tauri::command]
pub async fn live_gone(window: tauri::WebviewWindow, core: tauri::State<'_, Arc<Core>>) -> Result<(), String> {
    if window.label() == WINDOW && !core.live.is_open() {
        let _ = window.set_size(PhysicalSize::new(1u32, 1u32));
    }
    Ok(())
}

/// Where a point of the desktop is inside of the window.
#[tauri::command]
pub async fn live_point(window: tauri::WebviewWindow, x: i32, y: i32) -> Result<(f64, f64), String> {
    let p = window.outer_position().map_err(|e| e.to_string())?;
    let s = window.scale_factor().map_err(|e| e.to_string())?;
    Ok(((x - p.x) as f64 / s, (y - p.y) as f64 / s))
}

pub fn end(h: &AppHandle) {
    if let Some(k) = KEYS.lock().unwrap().take() {
        k.store(false, Ordering::Relaxed);
    }
    if h.get_webview_window(WINDOW).is_some() {
        h.exit(0);
    }
}
