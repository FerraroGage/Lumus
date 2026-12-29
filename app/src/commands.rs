use lumus_core::catalog::Role;
use lumus_core::claude::{self, ClaudeStatus};
use lumus_core::connect::Kind;
use lumus_core::downloads::{self, HubFile, HubRepo};
use lumus_core::images::{self, ImageRequest};
use lumus_core::settings::Settings;
use lumus_core::store::{self, Chat, ChatInfo, ImageInfo};
use lumus_core::update::{self, Update};
use lumus_core::Route;
use lumus_core::{
    engines::Engine, tools, CancellationToken, Core, Decision, Event, HubPick, Overview,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

type C<'a> = State<'a, Arc<Core>>;
type R<T> = Result<T, String>;

fn say<T>(r: anyhow::Result<T>) -> R<T> {
    r.map_err(|e| format!("{e:#}"))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> R<T> {
    say(tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(e.into())))
}

static DRAWING: Mutex<Option<CancellationToken>> = Mutex::new(None);

#[tauri::command]
async fn overview(core: C<'_>) -> R<Overview> {
    let c = core.inner().clone();
    blocking(move || Ok(c.overview())).await
}

#[tauri::command]
async fn set_settings(app: AppHandle, core: C<'_>, mut settings: Settings) -> R<()> {
    // These change only through their own commands, which may finish while the page still
    // shows the old ones.
    let now = core.settings();
    settings.services = now.services;
    settings.connected = now.connected;
    settings.connectors = now.connectors;
    say(core.set_settings(settings).await)?;
    crate::live::follow_settings(&app).await;
    Ok(())
}

#[tauri::command]
async fn live_open(core: C<'_>) -> R<()> {
    say(core.live_open())
}

#[tauri::command]
async fn live_close(core: C<'_>) -> R<()> {
    core.live_close();
    Ok(())
}

/// Only the window of live mode has the microphone and the card with the question.
fn from_live(w: &tauri::WebviewWindow) -> R<()> {
    if w.label() == crate::live::WINDOW {
        Ok(())
    } else {
        Err("This belongs to live mode.".into())
    }
}

#[tauri::command]
async fn live_heard(window: tauri::WebviewWindow, core: C<'_>, wav: String, over: bool) -> R<bool> {
    use base64::Engine as _;
    from_live(&window)?;
    let b = base64::engine::general_purpose::STANDARD
        .decode(wav)
        .map_err(|e| e.to_string())?;
    let c = core.inner().clone();
    say(c.live_heard(&b, over).await)
}

#[tauri::command]
async fn live_answer(window: tauri::WebviewWindow, core: C<'_>, id: String, yes: bool) -> R<()> {
    from_live(&window)?;
    core.live_answer(&id, yes);
    Ok(())
}

#[tauri::command]
async fn live_ready(window: tauri::WebviewWindow, core: C<'_>) -> R<serde_json::Value> {
    from_live(&window)?;
    let s = core.settings();
    Ok(serde_json::json!({"wake": s.live.wake, "sound": s.sound}))
}

/// Live mode found the microphone that hears the user.
#[tauri::command]
async fn live_found_mic(
    window: tauri::WebviewWindow,
    core: C<'_>,
    mic: lumus_core::settings::Device,
) -> R<()> {
    from_live(&window)?;
    let mut s = core.settings();
    // A choice of the user stays.
    if !s.sound.auto || s.sound.mic.as_ref() == Some(&mic) {
        return Ok(());
    }
    s.sound.mic = Some(mic);
    say(core.set_settings(s).await)
}

/// Writes down what was said into the microphone. The recording is not kept.
#[tauri::command]
async fn hear(core: C<'_>, wav: String) -> R<String> {
    use base64::Engine as _;
    let b = base64::engine::general_purpose::STANDARD
        .decode(wav)
        .map_err(|e| e.to_string())?;
    say(core.hear(&b, &CancellationToken::new()).await)
}

#[tauri::command]
fn new_key(core: C<'_>) -> R<()> {
    say(core.new_key())
}

#[tauri::command]
fn download(core: C<'_>, ids: Vec<String>) -> R<()> {
    ids.iter().try_for_each(|i| say(core.enqueue_model(i)))
}

#[tauri::command]
fn download_engine(core: C<'_>, engine: Engine) {
    core.enqueue_engine(engine)
}

#[tauri::command]
fn download_action(core: C<'_>, id: String, action: String) -> R<()> {
    match action.as_str() {
        "pause" => core.pause_download(&id),
        "resume" => return say(core.resume_download(&id)),
        "cancel" => core.cancel_download(&id),
        _ => core.clear_finished(),
    }
    Ok(())
}

#[tauri::command]
async fn delete_model(core: C<'_>, id: String) -> R<()> {
    say(core.delete_model(&id).await)
}

#[tauri::command]
async fn unload(core: C<'_>) -> R<()> {
    core.stage.unload().await;
    core.emit(Event::Changed);
    Ok(())
}

#[tauri::command]
async fn hub_search(core: C<'_>, query: String) -> R<Vec<HubRepo>> {
    say(downloads::hub_search(&core.http, &query, &core.settings().hf_token).await)
}

#[tauri::command]
async fn hub_files(core: C<'_>, repo: String) -> R<Vec<HubFile>> {
    say(downloads::hub_files(&core.http, &repo, &core.settings().hf_token).await)
}

#[tauri::command]
async fn find_models(core: C<'_>) -> R<()> {
    say(core.inner().clone().find_models().await)
}

#[tauri::command]
fn add_from_hub(core: C<'_>, pick: HubPick) -> R<String> {
    say(core.add_from_hub(pick))
}

#[tauri::command]
fn add_file(core: C<'_>, path: PathBuf, role: Role) -> R<String> {
    say(core.add_file(path, role))
}

#[tauri::command]
async fn chats(core: C<'_>) -> R<Vec<ChatInfo>> {
    let c = core.inner().clone();
    blocking(move || Ok(store::list_chats(&c.paths))).await
}

#[tauri::command]
fn chat(core: C<'_>, id: String) -> R<Chat> {
    say(store::load_chat(&core.paths, &id))
}

#[tauri::command]
fn busy(core: C<'_>) -> Vec<String> {
    core.busy()
}

#[tauri::command]
async fn send(
    core: C<'_>,
    chat: Option<String>,
    text: String,
    files: Vec<PathBuf>,
    project: Option<PathBuf>,
    route: Option<Route>,
) -> R<Chat> {
    say(core.send(chat, text, files, project, route))
}

#[tauri::command]
async fn retry(
    core: C<'_>,
    chat: String,
    route: Option<Route>,
    model: Option<String>,
) -> R<Chat> {
    say(core.retry(&chat, route, model))
}

#[tauri::command]
async fn edit(core: C<'_>, chat: String, message: String, text: String) -> R<Chat> {
    say(core.edit(&chat, &message, &text))
}

#[tauri::command]
async fn fork(core: C<'_>, chat: String, message: String) -> R<Chat> {
    say(core.fork(&chat, &message))
}

#[tauri::command]
fn pin_chat(core: C<'_>, id: String, pinned: bool) -> R<()> {
    say(core.pin_chat(&id, pinned))
}

#[tauri::command]
async fn search_chats(core: C<'_>, ask: String) -> R<Vec<store::Found>> {
    let c = core.inner().clone();
    blocking(move || Ok(store::search_chats(&c.paths, &ask))).await
}

#[tauri::command]
fn export_chat(core: C<'_>, id: String, to: PathBuf) -> R<()> {
    let c = say(store::load_chat(&core.paths, &id))?;
    std::fs::write(to, store::as_markdown(&c)).map_err(|e| format!("Could not save the file: {e}"))
}

/// A picture from the clipboard, such as one from the Snipping Tool.
#[tauri::command]
async fn paste_image(core: C<'_>, data: String, ext: String) -> R<PathBuf> {
    use base64::Engine as _;
    let b = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| e.to_string())?;
    say(core.paste_image(&b, &ext))
}

static READING: Mutex<Option<CancellationToken>> = Mutex::new(None);

#[tauri::command]
async fn read_aloud(core: C<'_>, text: String) -> R<ImageInfo> {
    let t = CancellationToken::new();
    if let Some(old) = READING.lock().unwrap().replace(t.clone()) {
        old.cancel();
    }
    let r = core.read_aloud(&text, &t).await;
    if !t.is_cancelled() {
        *READING.lock().unwrap() = None;
    }
    say(r)
}

#[tauri::command]
fn stop_reading() {
    if let Some(t) = READING.lock().unwrap().take() {
        t.cancel();
    }
}

/// The user is writing, so the model may load and read the chat already.
#[tauri::command]
async fn get_ready(core: C<'_>, chat: Option<String>) -> R<()> {
    core.inner().get_ready(chat.as_deref()).await;
    Ok(())
}

#[tauri::command]
async fn tune(core: C<'_>, id: String) -> R<lumus_core::speed::Tuned> {
    say(core.tune(&id).await)
}

#[tauri::command]
fn stop_tuning(core: C<'_>) {
    core.stop_tuning()
}

#[tauri::command]
fn remember(core: C<'_>, text: String) -> R<()> {
    say(core.remember(&text).map(|_| ()))
}

/// An empty text takes the line out.
#[tauri::command]
fn edit_memory(core: C<'_>, id: String, text: Option<String>) -> R<()> {
    say(core.edit_memory(&id, text.as_deref()))
}

#[tauri::command]
fn clear_memory(core: C<'_>) -> R<()> {
    say(core.clear_memory())
}

#[tauri::command]
async fn join_service(core: C<'_>, id: String, key: Option<String>, url: Option<String>) -> R<()> {
    say(core.join_service(&id, key, url).await)
}

#[tauri::command]
async fn leave_service(core: C<'_>, id: String) -> R<()> {
    say(core.leave_service(&id).await)
}

#[tauri::command]
async fn pick_service_model(core: C<'_>, id: String, model: String) -> R<()> {
    say(core.pick_service_model(&id, &model).await)
}

#[tauri::command]
fn new_phone_key(core: C<'_>) -> R<()> {
    say(core.new_phone_key())
}

#[tauri::command]
async fn answer_offer(core: C<'_>, chat: String, message: String, model: Option<String>) -> R<()> {
    say(core.answer_offer(&chat, &message, model))
}

#[tauri::command]
fn stop(core: C<'_>, chat: String) {
    core.stop(&chat)
}

#[tauri::command]
fn answer(core: C<'_>, id: String, decision: Decision) {
    core.answer(&id, decision)
}

#[tauri::command]
fn reply(core: C<'_>, id: String, answers: Vec<String>) {
    core.reply(&id, answers)
}

#[tauri::command]
fn rename_chat(core: C<'_>, id: String, title: String) -> R<()> {
    say(core.rename_chat(&id, &title))
}

#[tauri::command]
fn delete_chat(core: C<'_>, id: String) -> R<()> {
    core.stop(&id);
    say(store::delete_chat(&core.paths, &id))
}

#[tauri::command]
fn set_project(core: C<'_>, id: String, path: Option<PathBuf>) -> R<()> {
    say(core.set_project(&id, path))
}

#[tauri::command]
fn undo(core: C<'_>, chat: String, message: String) -> R<usize> {
    say(core.undo(&chat, &message))
}

#[derive(Serialize)]
struct Entry {
    path: String,
    size: u64,
}

#[tauri::command]
async fn project_files(path: PathBuf) -> R<Vec<Entry>> {
    blocking(move || {
        let root = tools::root(&path)?;
        Ok(tools::walk(&root, &root)
            .filter(|e| e.file_type().is_file())
            .take(3000)
            .map(|e| Entry {
                path: tools::rel(&root, e.path()),
                size: e.metadata().map(|m| m.len()).unwrap_or(0),
            })
            .collect())
    })
    .await
}

#[tauri::command]
async fn read_file(project: PathBuf, path: String) -> R<String> {
    blocking(move || tools::read(&tools::root(&project)?, &path, 1)).await
}

#[tauri::command]
async fn preview(core: C<'_>, project: PathBuf) -> R<String> {
    say(core.preview(project).await)
}

#[tauri::command]
async fn draw(core: C<'_>, request: ImageRequest) -> R<ImageInfo> {
    let t = CancellationToken::new();
    {
        let mut d = DRAWING.lock().unwrap();
        if d.is_some() {
            return Err("Something is already being made. Wait for it or stop it first.".into());
        }
        *d = Some(t.clone());
    }
    let r = core.inner().clone().draw(request, None, &t).await;
    *DRAWING.lock().unwrap() = None;
    say(r)
}

#[tauri::command]
fn make_sound(core: C<'_>, kind: String) -> R<ImageInfo> {
    say(core.make_sound(&kind, None))
}

#[tauri::command]
fn stop_drawing() {
    if let Some(t) = DRAWING.lock().unwrap().as_ref() {
        t.cancel();
    }
}

#[tauri::command]
async fn image_list(core: C<'_>) -> R<Vec<ImageInfo>> {
    let c = core.inner().clone();
    blocking(move || Ok(images::list(&c.paths))).await
}

#[tauri::command]
fn delete_image(core: C<'_>, path: PathBuf) -> R<()> {
    say(images::delete(&core.paths, &path))
}

#[tauri::command]
fn save_image(core: C<'_>, path: PathBuf, to: PathBuf) -> R<()> {
    let from = say(images::own(&core.paths, &path))?;
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("Could not save the file: {e}"))
}

#[tauri::command]
async fn show_browser(core: C<'_>) -> R<()> {
    say(core.show_browser().await)
}

#[tauri::command]
async fn remote_connect(core: C<'_>, link: String) -> R<()> {
    say(core.connect_remote(&link).await.map(|_| ()))
}

#[tauri::command]
async fn remote_stop(core: C<'_>) -> R<()> {
    say(core.stop_remote().await)
}

/// The link of the notebook, if that is what was copied last. Anything else stays unread.
#[tauri::command]
async fn remote_copied() -> R<Option<String>> {
    blocking(|| {
        let t = arboard::Clipboard::new().and_then(|mut c| c.get_text());
        Ok(t.ok().filter(|t| lumus_core::remote::parse(t).is_ok()))
    })
    .await
}

/// Comes to the front again once the link from the notebook arrived.
#[tauri::command]
fn come_back(window: tauri::WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.set_focus();
    let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
}

#[tauri::command]
fn remote_disconnect(core: C<'_>) -> R<()> {
    say(core.disconnect_remote())
}

#[tauri::command]
async fn claude_status() -> R<ClaudeStatus> {
    blocking(|| Ok(claude::status())).await
}

#[tauri::command]
async fn claude_tools(add: bool) -> R<()> {
    blocking(move || {
        if add {
            claude::add_tools()?;
            claude::test_tools().map(|_| ())
        } else {
            claude::remove_tools()
        }
    })
    .await
}

#[tauri::command]
fn claude_install() -> R<()> {
    say(claude::install())
}

#[tauri::command]
fn claude_launch(core: C<'_>, folder: PathBuf) -> R<()> {
    say(core.pick(Role::Code).map(|_| ()))?;
    say(claude::launch(&core.claude_settings(), &folder))
}

#[tauri::command]
fn claude_command(core: C<'_>) -> String {
    claude::command_text(
        &core.claude_settings(),
        if cfg!(windows) { "powershell" } else { "sh" },
    )
}

#[tauri::command]
async fn check_update(core: C<'_>) -> R<Option<Update>> {
    say(update::check(&core.http).await)
}

#[tauri::command]
async fn install_update(app: AppHandle, core: C<'_>) -> R<()> {
    let c = core.inner().clone();
    let exe = say(
        update::download(&core.http, &core.paths, &mut |done, total| {
            c.emit(Event::Updating { done, total })
        })
        .await,
    )?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--update");
    // Installing now, so not again on the way out.
    core.staged_update.lock().take();
    lumus_core::proc::spawn_detached(&mut cmd)
        .map_err(|e| format!("The update could not be started: {e}"))?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
async fn connect(app: AppHandle, core: C<'_>, id: String, token: Option<String>) -> R<()> {
    let show = move |url: &str| {
        if let Err(e) = app.opener().open_url(url, None::<&str>) {
            tracing::error!("the sign-in page could not be opened: {e}");
        }
    };
    say(core.connect(&id, token, show).await)
}

#[tauri::command]
async fn disconnect(core: C<'_>, id: String) -> R<()> {
    say(core.disconnect(&id).await)
}

#[tauri::command]
async fn add_connector(core: C<'_>, name: String, kind: Kind) -> R<String> {
    say(core.add_connector(&name, kind).await)
}

#[tauri::command]
async fn remove_connector(core: C<'_>, id: String) -> R<()> {
    say(core.remove_connector(&id).await)
}

/// Web links only, and only ones a person could have clicked.
#[tauri::command]
fn open_link(app: AppHandle, url: String) -> R<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web links can be opened.".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Opens a folder, or shows a file in its folder. Never runs a file.
#[tauri::command]
fn show_path(app: AppHandle, path: PathBuf) -> R<()> {
    let p: &Path = &path;
    if p.is_dir() {
        return app
            .opener()
            .open_path(p.to_string_lossy(), None::<&str>)
            .map_err(|e| e.to_string());
    }
    if !p.exists() {
        return Err("It is no longer there.".into());
    }
    app.opener()
        .reveal_item_in_dir(p)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn recent_log(core: C<'_>) -> String {
    let mut f: Vec<PathBuf> = std::fs::read_dir(core.paths.logs())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    f.sort();
    let t = f
        .last()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    tools::shorten(&t, 60_000)
}

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        overview,
        set_settings,
        live_open,
        live_close,
        live_heard,
        live_answer,
        live_ready,
        live_found_mic,
        crate::live::live_gone,
        crate::live::live_point,
        new_key,
        hear,
        download,
        download_engine,
        download_action,
        delete_model,
        unload,
        hub_search,
        hub_files,
        find_models,
        add_from_hub,
        add_file,
        chats,
        chat,
        busy,
        send,
        retry,
        edit,
        fork,
        pin_chat,
        search_chats,
        export_chat,
        paste_image,
        read_aloud,
        stop_reading,
        get_ready,
        tune,
        stop_tuning,
        remember,
        edit_memory,
        clear_memory,
        join_service,
        leave_service,
        pick_service_model,
        new_phone_key,
        answer_offer,
        stop,
        reply,
        answer,
        rename_chat,
        delete_chat,
        set_project,
        undo,
        project_files,
        read_file,
        preview,
        draw,
        stop_drawing,
        make_sound,
        image_list,
        delete_image,
        save_image,
        connect,
        disconnect,
        add_connector,
        remove_connector,
        show_browser,
        remote_connect,
        remote_copied,
        come_back,
        remote_disconnect,
        remote_stop,
        claude_status,
        claude_tools,
        claude_install,
        claude_launch,
        claude_command,
        check_update,
        install_update,
        open_link,
        show_path,
        recent_log
    ]
}

pub fn fatal(msg: &str) {
    #[cfg(windows)]
    {
        let ps = format!("Add-Type -AssemblyName PresentationFramework;[void][Windows.MessageBox]::Show('{}','Lumus')", msg.replace('\'', "''"));
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-Command", &ps]);
        lumus_core::proc::hide_window_std(&mut c);
        let _ = c.status();
    }
    eprintln!("{msg}");
}
