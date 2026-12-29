//! Lets Lumus' own pages use the microphone.
//!
//! The web view asks the user first. In the window of live mode nobody can see or click that
//! question, so it would wait for ever and hear nothing. Lumus only listens after the user
//! pressed the microphone or turned live mode on, and Windows has a switch of its own.
use tauri::webview::{PermissionKind, PermissionResponse};

pub fn may(kind: PermissionKind) -> PermissionResponse {
    match kind {
        PermissionKind::Microphone => PermissionResponse::Allow,
        _ => PermissionResponse::Default,
    }
}

/// The web view keeps an earlier "Block" for good and never asks again. This takes it back.
#[cfg(windows)]
pub fn unblock(window: &tauri::WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::SetPermissionStateCompletedHandler;
    use windows_core::{Interface, HSTRING};
    let Ok(url) = window.url() else { return };
    let r = window.with_webview(move |w| {
        let origin = HSTRING::from(url.origin().ascii_serialization());
        let done = SetPermissionStateCompletedHandler::create(Box::new(|r| {
            if let Err(e) = r {
                tracing::warn!("the microphone was not allowed: {e}");
            }
            Ok(())
        }));
        let set = || unsafe {
            let view = w.controller().CoreWebView2()?;
            let profile = view.cast::<ICoreWebView2_13>()?.Profile()?;
            profile.cast::<ICoreWebView2Profile4>()?.SetPermissionState(
                COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
                &origin,
                COREWEBVIEW2_PERMISSION_STATE_ALLOW,
                &done,
            )
        };
        // Older web views do not have this. There the question is still answered above.
        if let Err(e) = set() {
            tracing::warn!("the microphone could not be allowed ahead: {e}");
        }
    });
    if let Err(e) = r {
        tracing::warn!("no web view to allow the microphone in: {e}");
    }
}

#[cfg(not(windows))]
pub fn unblock(_: &tauri::WebviewWindow) {}
