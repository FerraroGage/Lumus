#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod ears;
mod live;

use lumus_core::paths::Paths;
use lumus_core::Core;
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    if std::env::args().nth(1).as_deref() == Some(lumus_core::proc::UNSEEN) {
        lumus_core::proc::unseen_main();
    }
    if std::env::args().nth(1).as_deref() == Some(lumus_core::live::voice::VOICE) {
        lumus_core::live::voice::voice_main();
    }
    if let Ok(exe) = std::env::current_exe() {
        lumus_core::proc::allow_unseen(exe);
    }
    let root = Paths::default_root();
    // Claude Code starts the app this way to use the models as tools.
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        if let Err(e) = tauri::async_runtime::block_on(lumus_core::mcp::bridge(root)) {
            eprintln!("{e:#}");
        }
        // Reading from the other end can hang on, so do not wait for it.
        std::process::exit(0);
    }
    let _log = start_log(&root);
    std::panic::set_hook(Box::new(|p| tracing::error!("crash: {p}")));
    tracing::info!("Lumus {} starting", env!("CARGO_PKG_VERSION"));

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_denylist(&[live::WINDOW])
                .build(),
        )
        .invoke_handler(commands::handler())
        .setup(move |app| {
            // After the single-instance check, so a second launch does not end the first.
            lumus_core::proc::bind_children_to_self();
            let h = app.handle().clone();
            let core = Core::new(root.clone(), move |e| match &e {
                lumus_core::Event::Live { what } => live::show(&h, what, &e),
                _ => {
                    if matches!(e, lumus_core::Event::TurnDone { .. }) {
                        blink(&h);
                    }
                    let _ = h.emit_to("main", "core", e);
                }
            })?;
            let scope = app.asset_protocol_scope();
            scope.allow_directory(core.paths.images(), false)?;
            scope.allow_directory(core.paths.attachments(), false)?;
            scope.allow_directory(core.paths.pasted(), false)?;
            let c = core.clone();
            tauri::async_runtime::spawn(async move { c.start() });
            tauri::async_runtime::spawn(lumus_core::update::keep_current(core.clone()));
            let dark = core.settings().theme == "dark";
            app.manage(core);
            let main = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Lumus")
                .inner_size(1240.0, 800.0)
                .min_inner_size(760.0, 540.0)
                // What shows before the page has painted, instead of a white flash.
                .background_color(if dark { (35, 30, 25).into() } else { (250, 247, 240).into() })
                // The UI only ever shows its own pages; links open in the browser.
                .on_navigation(|u| {
                    matches!(u.scheme(), "tauri" | "about")
                        || matches!(
                            u.host_str(),
                            Some("tauri.localhost" | "localhost" | "127.0.0.1")
                        )
                })
                .on_permission_request(|_, k| ears::may(k))
                .build()?;
            ears::unblock(&main);
            let h = app.handle().clone();
            tauri::async_runtime::spawn(async move { live::follow_settings(&h).await });
            Ok(())
        })
        .build(tauri::generate_context!());

    match app {
        Ok(app) => app.run(|h, e| {
            // The window of live mode must not keep the app going on its own.
            if let tauri::RunEvent::WindowEvent { label, event, .. } = &e {
                match event {
                    tauri::WindowEvent::Destroyed if label == "main" => live::end(h),
                    // Nobody can see that window, so whoever closes it means Lumus.
                    tauri::WindowEvent::CloseRequested { .. } if label == live::WINDOW => {
                        if let Some(w) = h.get_webview_window("main") {
                            let _ = w.close();
                        }
                    }
                    _ => {}
                }
            }
            if let tauri::RunEvent::Exit = e {
                if let Some(c) = h.try_state::<std::sync::Arc<Core>>() {
                    tauri::async_runtime::block_on(c.shutdown());
                    lumus_core::update::install_on_exit(&c);
                }
            }
        }),
        Err(e) => {
            tracing::error!("could not start: {e:#}");
            commands::fatal(&format!("Lumus could not start.\n\n{e}"));
            std::process::exit(1);
        }
    }
}

/// Shows in the taskbar that an answer is done, when Lumus is not in front.
fn blink(app: &tauri::AppHandle) {
    let wanted = app
        .try_state::<std::sync::Arc<Core>>()
        .is_some_and(|c| c.settings().blink);
    let Some(w) = app.get_webview_window("main").filter(|_| wanted) else {
        return;
    };
    if !w.is_focused().unwrap_or(true) {
        let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
}

fn start_log(root: &std::path::Path) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let dir = root.join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("lumus")
        .filename_suffix("log")
        .max_log_files(7)
        .build(dir)
        .ok()?;
    let (w, guard) = tracing_appender::non_blocking(file);
    tracing_subscriber::fmt()
        .with_writer(w)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("LUMUS_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    Some(guard)
}
