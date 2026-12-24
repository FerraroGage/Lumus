use super::theme::*;
use super::widgets::{button, checkbox, link, one_line, text, Kind};
use super::{lamp, App, Job, Screen, SIZE};
use crate::size::human;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui,
    ViewportCommand,
};

const PANEL: f32 = 250.0;
/// Left edge and width of the content column.
const X: f32 = 290.0;
const W: f32 = 390.0;
const ACTIONS_Y: f32 = 346.0;

pub fn style(style: &mut egui::Style) {
    style.interaction.selectable_labels = false;
    let v = &mut style.visuals;
    v.override_text_color = Some(INK);
    v.selection.bg_fill = Color32::from_rgb(0xf1, 0xd5, 0xc4);
    v.selection.stroke = Stroke::new(1.0, INK);
    v.text_cursor.stroke = Stroke::new(1.5, INK);
    v.popup_shadow = egui::Shadow::NONE;
    v.window_shadow = egui::Shadow::NONE;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0, LINE_STRONG);
    v.menu_corner_radius = CornerRadius::same(RADIUS);
}

fn place(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

fn title(ui: &Ui, y: f32, size: f32, value: &str) {
    text(ui, X - 1.0, y, W + 20.0, Face::Display, size, INK, value);
}

pub fn show(app: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    let ctx = ui.ctx().clone();
    // Read before the widgets run, so a focused control keeps its own Enter.
    let nothing_focused = ctx.memory(|m| m.focused()).is_none();
    let enter = nothing_focused && ctx.input(|i| i.key_pressed(Key::Enter));
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    let may_close = !app.busy() || app.can_cancel;

    let whole = place(0.0, 0.0, SIZE[0], SIZE[1]);
    let drag = ui.interact(whole, Id::unique("drag"), Sense::DRAG);
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    ui.painter().rect_filled(whole, 0, PAPER);
    side_panel(ui);

    match app.screen.clone() {
        Screen::Welcome => welcome(app, ui, frame, enter),
        Screen::Progress => progress(app, ui),
        Screen::Done => done(app, ui, enter),
        Screen::Error(reason) => error(app, ui, &reason, enter),
        Screen::Uninstall => confirm_removal(app, ui, enter),
        Screen::Removed { files_left } => removed(app, ui, files_left, enter),
    }

    // Added last so Tab reaches the screen's own controls first.
    window_buttons(ui, may_close);
    if escape && may_close {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    ui.painter()
        .rect_stroke(whole, 0, Stroke::new(1.0, LINE_STRONG), StrokeKind::Inside);
}

fn side_panel(ui: &Ui) {
    let panel = place(0.0, 0.0, PANEL, SIZE[1]);
    ui.painter().rect_filled(panel, 0, CLAY);
    lamp::paint(ui.painter(), pos2(PANEL / 2.0, 222.0), 0.56);
}

fn window_buttons(ui: &mut Ui, may_close: bool) {
    let close = place(SIZE[0] - 44.0, 6.0, 38.0, 30.0);
    let minimise = close.translate(vec2(-40.0, 0.0));
    let mut buttons = vec![(if may_close { minimise } else { close }, false)];
    if may_close {
        buttons.push((close, true));
    }
    for (rect, is_close) in buttons {
        let label = if is_close { "Close window" } else { "Minimise" };
        let response = ui.interact(rect, Id::unique(label), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, RADIUS, SUNK);
        }
        if response.has_focus() {
            ui.painter()
                .rect_stroke(rect, RADIUS, Stroke::new(2.0, INK), StrokeKind::Inside);
        }
        let c = rect.center();
        let line = Stroke::new(1.4, INK);
        if is_close {
            ui.painter()
                .line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], line);
            ui.painter()
                .line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], line);
        } else {
            ui.painter()
                .line_segment([c + vec2(-5.5, 0.0), c + vec2(5.5, 0.0)], line);
        }
        if response.clicked() {
            ui.ctx().send_viewport_cmd(if is_close {
                ViewportCommand::Close
            } else {
                ViewportCommand::Minimized(true)
            });
        }
    }
}

fn welcome(app: &mut App, ui: &mut Ui, frame: &mut eframe::Frame, enter: bool) {
    let open = app.options_open;
    let top = if open { 42.0 } else { 88.0 };
    title(ui, top, if open { 44.0 } else { 58.0 }, "Luminaire");
    let tagline = if open { top + 66.0 } else { top + 92.0 };
    text(
        ui,
        X,
        tagline,
        W,
        Face::Regular,
        19.0,
        INK,
        "Run AI models on your own PC.",
    );

    let button_y = if open { ACTIONS_Y } else { 242.0 };
    let label = if app.updating { "Update" } else { "Install" };
    if button(ui, place(X, button_y, 180.0, 44.0), label, Kind::Primary).clicked() || enter {
        app.start_from_welcome(ui.ctx());
    }

    if open {
        options(app, ui, frame);
        if link(ui, X + 204.0, button_y + 12.0, "Hide options").clicked() {
            app.options_open = false;
        }
    } else if link(ui, X, button_y + 66.0, "Options").clicked() {
        app.options_open = true;
    }

    let version = format!("Version {}", crate::VERSION);
    text(
        ui,
        X,
        SIZE[1] - 36.0,
        W,
        Face::Regular,
        14.0,
        MUTED,
        &version,
    );
}

fn options(app: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    text(ui, X, 150.0, W, Face::Medium, 15.0, INK, "Install folder");

    let field = place(X, 176.0, W, 36.0);
    ui.painter().rect_filled(field, RADIUS, CARD);
    let edit = egui::TextEdit::singleline(&mut app.folder)
        .id(Id::unique("folder"))
        .frame(egui::Frame::NONE)
        .font(font(Face::Regular, 15.0))
        .margin(egui::Margin::ZERO)
        .desired_width(field.width() - 20.0);
    let response = ui.put(field.shrink2(vec2(10.0, 8.0)), edit);
    if response.changed() {
        app.folder_error = None;
    }
    let border = if response.has_focus() {
        Stroke::new(2.0, INK)
    } else {
        Stroke::new(1.0, LINE_STRONG)
    };
    ui.painter()
        .rect_stroke(field, RADIUS, border, StrokeKind::Inside);

    let browse = place(X + W - 80.0, 142.0, 80.0, 28.0);
    if button(ui, browse, "Browse", Kind::Secondary).clicked() {
        let picked = rfd::FileDialog::new()
            .set_parent(&*frame)
            .set_directory(&app.folder)
            .pick_folder();
        if let Some(picked) = picked {
            app.folder = crate::paths::folder_for_pick(&picked).display().to_string();
            app.folder_error = None;
        }
    }

    match &app.folder_error {
        Some(e) => text(ui, X, 220.0, W, Face::Medium, 14.0, RED, e),
        None => {
            let note = format!(
                "Needs {}. Models and chats are kept elsewhere.",
                human(app.needs_bytes)
            );
            text(ui, X, 220.0, W, Face::Regular, 14.0, MUTED, &note)
        }
    };

    checkbox(ui, X, 258.0, &mut app.desktop, "Desktop shortcut");
    checkbox(ui, X, 290.0, &mut app.start_menu, "Start menu shortcut");
}

fn progress(app: &mut App, ui: &mut Ui) {
    let heading = match app.job {
        Some(Job::Remove(_)) => "Removing",
        _ if app.updating => "Updating",
        _ => "Installing",
    };
    title(ui, 128.0, 42.0, heading);
    text(ui, X, 200.0, W, Face::Regular, 18.0, INK, &app.step);

    let track = place(X, 236.0, W, 8.0);
    ui.painter().rect_filled(track, RADIUS, SUNK);
    let done = app.fraction.clamp(0.0, 1.0);
    let fill = place(X, 236.0, (W * done).max(8.0), 8.0);
    ui.painter().rect_filled(fill, RADIUS, CLAY);
    let percent = format!("{}%", (done * 100.0).floor());
    ui.painter().text(
        pos2(X + W, 254.0),
        Align2::RIGHT_TOP,
        percent,
        font(Face::Medium, 15.0),
        MUTED,
    );
}

fn close(ui: &Ui) {
    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
}

fn done(app: &mut App, ui: &mut Ui, enter: bool) {
    title(
        ui,
        118.0,
        42.0,
        if app.updating { "Updated" } else { "Installed" },
    );
    text(
        ui,
        X,
        188.0,
        W,
        Face::Regular,
        19.0,
        INK,
        "Luminaire is ready to use.",
    );
    let open = place(X, 242.0, 190.0, 44.0);
    if button(ui, open, "Open Luminaire", Kind::Primary).clicked() || enter {
        if app.sample {
            return;
        }
        app.open_app(ui.ctx());
    }
    if button(
        ui,
        place(X + 204.0, 242.0, 100.0, 44.0),
        "Close",
        Kind::Secondary,
    )
    .clicked()
    {
        close(ui);
    }
}

fn error(app: &mut App, ui: &mut Ui, reason: &str, enter: bool) {
    let heading = match app.job {
        Some(Job::Remove(_)) => "Removal did not finish",
        _ => "Setup did not finish",
    };
    title(ui, 68.0, 36.0, heading);
    let height = egui::ScrollArea::vertical()
        .id_salt("reason")
        .max_height(130.0);
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(place(X, 138.0, W, 130.0)),
        |ui| {
            height.show(ui, |ui| {
                let body = egui::RichText::new(reason).font(font(Face::Regular, 18.0));
                ui.add(egui::Label::new(body).wrap().selectable(true));
            });
        },
    );

    text(
        ui,
        X,
        282.0,
        W,
        Face::Regular,
        14.0,
        MUTED,
        "Details are saved in",
    );
    let log = crate::log::path().display().to_string();
    let log = if app.sample {
        r"C:\Users\Alex\AppData\Local\Temp\luminaire-setup.log".into()
    } else {
        log
    };
    one_line(ui, X, 302.0, W, 14.0, MUTED, &log);

    let retry = app.job.is_some() || app.sample;
    if retry {
        let rect = place(X, ACTIONS_Y, 140.0, 44.0);
        if button(ui, rect, "Retry", Kind::Primary).clicked() || enter {
            if let Some(job) = app.job.clone() {
                app.start(ui.ctx(), job);
            }
        }
    }
    let x = if retry { X + 154.0 } else { X };
    if button(
        ui,
        place(x, ACTIONS_Y, 100.0, 44.0),
        "Close",
        Kind::Secondary,
    )
    .clicked()
    {
        close(ui);
    }
}

fn confirm_removal(app: &mut App, ui: &mut Ui, enter: bool) {
    title(ui, 50.0, 38.0, "Remove Luminaire");
    let used = text(
        ui,
        X,
        118.0,
        W,
        Face::Regular,
        17.0,
        INK,
        "This removes the app, its shortcuts and its entry in Windows settings.",
    );
    let folder = app.removal.dir.display().to_string();
    one_line(ui, X, 126.0 + used, W, 14.0, MUTED, &folder);

    checkbox(
        ui,
        X,
        224.0,
        &mut app.removal.delete_data,
        "Also delete my chats, creations and models",
    );
    let size = match app.data_size {
        Some(0) => "Nothing saved yet".into(),
        Some(n) => format!("{} in {}", human(n), app.data_dir.display()),
        None => "Checking size".into(),
    };
    one_line(ui, X + 28.0, 250.0, W - 28.0, 14.0, MUTED, &size);
    if app.removal.delete_data {
        text(
            ui,
            X + 28.0,
            272.0,
            W,
            Face::Medium,
            14.0,
            RED,
            "This cannot be undone.",
        );
    }

    let remove = place(X, ACTIONS_Y, 140.0, 44.0);
    let pressed = button(ui, remove, "Remove", Kind::Primary).clicked() || enter;
    if pressed && !app.sample {
        app.start(ui.ctx(), Job::Remove(app.removal.clone()));
    }
    if button(
        ui,
        place(X + 154.0, ACTIONS_Y, 100.0, 44.0),
        "Cancel",
        Kind::Secondary,
    )
    .clicked()
    {
        close(ui);
    }
}

fn removed(app: &mut App, ui: &mut Ui, files_left: bool, enter: bool) {
    title(ui, 100.0, 42.0, "Removed");
    let mut y = 172.0;
    y += text(
        ui,
        X,
        y,
        W,
        Face::Regular,
        18.0,
        INK,
        "Luminaire is no longer installed.",
    ) + 16.0;
    if files_left {
        let note = "The list of installed files was missing, so the files in this folder were left in place:";
        y += text(ui, X, y, W, Face::Regular, 15.0, INK, note) + 4.0;
        one_line(
            ui,
            X,
            y,
            W,
            14.0,
            MUTED,
            &app.removal.dir.display().to_string(),
        );
    } else if !app.removal.delete_data {
        let note = "Your chats, creations and models are still in:";
        y += text(ui, X, y, W, Face::Regular, 15.0, INK, note) + 4.0;
        one_line(
            ui,
            X,
            y,
            W,
            14.0,
            MUTED,
            &app.data_dir.display().to_string(),
        );
    }
    if button(ui, place(X, ACTIONS_Y, 120.0, 44.0), "Close", Kind::Primary).clicked() || enter {
        close(ui);
    }
}
