mod lamp;
mod screens;
mod theme;
mod widgets;

use crate::install::{self, Plan, Progress, ShortcutChoice};
use crate::manifest::Manifest;
use crate::platform::{Native, System};
use crate::{uninstall, VERSION};
use eframe::egui;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

const SIZE: [f32; 2] = [720.0, 460.0];

#[derive(Clone)]
enum Job {
    Install(Plan),
    Remove(uninstall::Plan),
}

enum Msg {
    Progress(Progress),
    Installed,
    Removed(uninstall::Outcome),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Screen {
    Welcome,
    Progress,
    Done,
    Error(String),
    Uninstall,
    Removed { files_left: bool },
}

/// What the program needs to know once the window has closed.
#[derive(Default)]
struct Ending {
    ok: AtomicBool,
    uninstaller_left: Mutex<Option<PathBuf>>,
}

struct App {
    screen: Screen,
    plan: Plan,
    removal: uninstall::Plan,
    job: Option<Job>,
    rx: Option<Receiver<Msg>>,
    fraction: f32,
    step: String,
    can_cancel: bool,
    updating: bool,
    launch_when_done: bool,
    options_open: bool,
    folder: String,
    folder_error: Option<String>,
    desktop: bool,
    start_menu: bool,
    needs_bytes: u64,
    data_dir: PathBuf,
    data_size: Option<u64>,
    size_rx: Option<Receiver<u64>>,
    ending: Arc<Ending>,
    sample: bool,
}

impl App {
    fn new(screen: Screen, plan: Plan) -> Self {
        let system = Native;
        let installed = Manifest::load(&plan.dir);
        let ticked = |choice, link: fn(&Manifest) -> &Option<PathBuf>| {
            choice != ShortcutChoice::Keep
                && installed
                    .as_ref()
                    .is_none_or(|m| link(m).as_ref().is_some_and(|p| p.exists()))
        };
        let needs_bytes = crate::payload::Payload::open(crate::payload::EMBEDDED)
            .map(|p| p.total_size())
            .unwrap_or(0)
            + std::fs::metadata(&plan.setup_exe)
                .map(|m| m.len())
                .unwrap_or(0);
        App {
            screen,
            folder: plan.dir.display().to_string(),
            desktop: ticked(plan.desktop, |m| &m.desktop_shortcut),
            start_menu: ticked(plan.start_menu, |m| &m.start_menu_shortcut),
            updating: installed.is_some(),
            removal: uninstall::Plan {
                dir: plan.dir.clone(),
                delete_data: false,
            },
            plan,
            job: None,
            rx: None,
            fraction: 0.0,
            step: "Starting".into(),
            can_cancel: true,
            launch_when_done: false,
            options_open: false,
            folder_error: None,
            needs_bytes,
            data_dir: system.data_dir(),
            data_size: None,
            size_rx: None,
            ending: Arc::default(),
            sample: false,
        }
    }

    fn busy(&self) -> bool {
        self.screen == Screen::Progress
    }

    fn measure_data(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let (dir, ctx) = (self.data_dir.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(crate::size::dir_size(&dir));
            ctx.request_repaint();
        });
        self.size_rx = Some(rx);
    }

    /// Reads the options on the welcome screen into the plan and starts.
    fn start_from_welcome(&mut self, ctx: &egui::Context) {
        let dir = PathBuf::from(self.folder.trim());
        if let Err(e) = crate::paths::check_install_dir(&dir, &self.data_dir) {
            self.folder_error = Some(e.into());
            self.options_open = true;
            return;
        }
        // Unticked leaves things alone when --no-shortcuts was given.
        let choice = |on, before| match (on, before) {
            (true, _) => ShortcutChoice::Create,
            (false, ShortcutChoice::Keep) => ShortcutChoice::Keep,
            (false, _) => ShortcutChoice::Remove,
        };
        self.plan.dir = dir;
        self.plan.desktop = choice(self.desktop, self.plan.desktop);
        self.plan.start_menu = choice(self.start_menu, self.plan.start_menu);
        self.start(ctx, Job::Install(self.plan.clone()));
    }

    fn start(&mut self, ctx: &egui::Context, job: Job) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        self.job = Some(job.clone());
        self.rx = Some(rx);
        self.fraction = 0.0;
        self.step = "Starting".into();
        self.can_cancel = false;
        self.screen = Screen::Progress;
        std::thread::spawn(move || {
            let report = |p| {
                let _ = tx.send(Msg::Progress(p));
                ctx.request_repaint();
            };
            let done = match &job {
                Job::Install(plan) => {
                    install::install(&Native, crate::payload::EMBEDDED, plan, &report)
                        .map(|()| Msg::Installed)
                }
                Job::Remove(plan) => uninstall::uninstall(&Native, plan, &report).map(Msg::Removed),
            };
            let _ = tx.send(done.unwrap_or_else(|e| {
                crate::log::line(format!("failed: {e:#}"));
                Msg::Failed(e.to_string())
            }));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(size) = self.size_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.data_size = Some(size);
            self.size_rx = None;
        }
        let messages: Vec<Msg> = self.rx.iter().flat_map(|rx| rx.try_iter()).collect();
        for message in messages {
            match message {
                Msg::Progress(p) => {
                    self.fraction = p.fraction;
                    self.step = p.step;
                    self.can_cancel = p.can_cancel;
                }
                Msg::Installed => {
                    self.ending.ok.store(true, Ordering::SeqCst);
                    self.screen = Screen::Done;
                    if self.launch_when_done {
                        self.open_app(ctx);
                    }
                }
                Msg::Removed(out) => {
                    self.ending.ok.store(true, Ordering::SeqCst);
                    if let Ok(mut left) = self.ending.uninstaller_left.lock() {
                        *left = out.uninstaller_left;
                    }
                    self.screen = Screen::Removed {
                        files_left: out.files_left,
                    };
                }
                Msg::Failed(reason) => self.screen = Screen::Error(reason),
            }
        }
    }

    fn open_app(&mut self, ctx: &egui::Context) {
        match crate::launch(&self.plan.dir) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => {
                crate::log::line(format!("launch: {e}"));
                self.launch_when_done = false;
                self.job = None;
                self.screen = Screen::Error(
                    "Luminaire is installed but would not start. Try opening it from the Start menu."
                        .into(),
                );
            }
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        theme::PAPER.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if !self.sample {
            self.poll(ctx);
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing && self.busy() && !self.can_cancel {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        screens::show(self, ui, frame);
    }
}

fn run(app: App, start: Option<Job>) -> bool {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Luminaire Setup")
            .with_inner_size(SIZE)
            .with_min_inner_size(SIZE)
            .with_max_inner_size(SIZE)
            .with_resizable(false)
            .with_maximize_button(false)
            .with_decorations(false)
            // Empty data makes Windows use the icon built into the program.
            .with_icon(egui::IconData::default()),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    let result = eframe::run_native(
        "Luminaire Setup",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_fonts(theme::fonts());
            cc.egui_ctx.set_theme(egui::Theme::Light);
            cc.egui_ctx.all_styles_mut(screens::style);
            let mut app = app;
            if app.screen == Screen::Uninstall && !app.sample {
                app.measure_data(&cc.egui_ctx);
            }
            if let Some(job) = start {
                app.start(&cc.egui_ctx, job);
            }
            Ok(Box::new(app))
        }),
    );
    if let Err(e) = &result {
        crate::log::line(format!("window: {e}"));
        eprintln!("{e}");
    }
    result.is_ok()
}

fn exit_code(ok: bool) -> ExitCode {
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

pub fn run_install(plan: Plan, update: bool, launch_after: bool) -> ExitCode {
    let mut app = App::new(Screen::Welcome, plan);
    app.launch_when_done = launch_after;
    let start = update.then(|| Job::Install(app.plan.clone()));
    app.updating |= update;
    let ending = app.ending.clone();
    let shown = run(app, start);
    exit_code(shown && ending.ok.load(Ordering::SeqCst))
}

pub fn run_uninstall(plan: uninstall::Plan) -> (ExitCode, Option<PathBuf>) {
    let mut app = App::new(
        Screen::Uninstall,
        Plan {
            dir: plan.dir.clone(),
            desktop: ShortcutChoice::Keep,
            start_menu: ShortcutChoice::Keep,
            version: VERSION.into(),
            setup_exe: PathBuf::new(),
        },
    );
    app.removal = plan;
    let ending = app.ending.clone();
    let shown = run(app, None);
    let left = ending.uninstaller_left.lock().ok().and_then(|l| l.clone());
    (exit_code(shown && ending.ok.load(Ordering::SeqCst)), left)
}

#[cfg(debug_assertions)]
pub fn preview(name: &str) -> ExitCode {
    let dir = PathBuf::from(r"C:\Users\Alex\AppData\Local\Programs\Luminaire");
    let screen = match name {
        "welcome" | "options" => Screen::Welcome,
        "progress" => Screen::Progress,
        "done" => Screen::Done,
        "error" => Screen::Error(
            "Not enough disk space. Luminaire needs 164\u{a0}MB and this drive has 38\u{a0}MB free.".into(),
        ),
        "uninstall" => Screen::Uninstall,
        "removed" => Screen::Removed { files_left: false },
        other => {
            eprintln!("Unknown screen: {other}");
            return ExitCode::from(2);
        }
    };
    let mut app = App::new(
        screen,
        Plan {
            dir: dir.clone(),
            desktop: ShortcutChoice::Create,
            start_menu: ShortcutChoice::Create,
            version: VERSION.into(),
            setup_exe: PathBuf::new(),
        },
    );
    app.sample = true;
    app.options_open = name == "options";
    app.folder = dir.display().to_string();
    app.fraction = 0.62;
    app.step = "Copying files".into();
    app.can_cancel = false;
    app.needs_bytes = 48 * 1024 * 1024;
    app.data_dir = PathBuf::from(r"C:\Users\Alex\AppData\Local\Luminaire");
    app.data_size = Some(13_314_000_000);
    exit_code(run(app, None))
}
