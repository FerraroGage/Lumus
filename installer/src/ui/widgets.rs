use super::theme::*;
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    pos2, vec2, Align2, Color32, CursorIcon, Id, Rect, Response, Role, Sense, Shape, Stroke,
    StrokeKind, Ui, WidgetInfo,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
}

fn focus_ring(ui: &Ui, response: &Response, rect: Rect) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(3.0),
            RADIUS + 2,
            Stroke::new(2.0, INK),
            StrokeKind::Outside,
        );
    }
}

pub fn button(ui: &mut Ui, rect: Rect, label: &str, kind: Kind) -> Response {
    let response = ui.interact(rect, Id::unique(("button", label)), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let down = response.is_pointer_button_down_on();
    let (fill, border) = match kind {
        Kind::Primary if down => (CLAY_DOWN, Color32::TRANSPARENT),
        Kind::Primary if response.hovered() => (CLAY_HOVER, Color32::TRANSPARENT),
        Kind::Primary => (CLAY, Color32::TRANSPARENT),
        Kind::Secondary if response.hovered() => (SUNK, INK),
        Kind::Secondary => (CARD, LINE_STRONG),
    };
    ui.painter().rect(
        rect,
        RADIUS,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let size = match kind {
        Kind::Primary => 18.0,
        Kind::Secondary if rect.height() < 36.0 => 14.0,
        Kind::Secondary => 16.0,
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font(Face::Semibold, size),
        match kind {
            Kind::Primary => ON_CLAY,
            Kind::Secondary => INK,
        },
    );
    focus_ring(ui, &response, rect);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn link(ui: &mut Ui, x: f32, y: f32, label: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font(Face::Medium, 16.0), MUTED);
    let rect = Rect::from_min_size(pos2(x, y), galley.size());
    let response = ui.interact(
        rect.expand(4.0),
        Id::unique(("link", label)),
        Sense::click(),
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, label));
    let colour = if response.hovered() { INK } else { MUTED };
    ui.painter()
        .galley_with_override_text_color(rect.min, galley, colour);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() + 1.0,
        Stroke::new(1.0, colour),
    );
    focus_ring(ui, &response, rect.expand(2.0));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn checkbox(ui: &mut Ui, x: f32, y: f32, checked: &mut bool, label: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font(Face::Regular, 16.0), INK);
    let size = vec2(28.0 + galley.size().x, 22.0);
    let rect = Rect::from_min_size(pos2(x, y), size);
    let mut response = ui.interact(rect, Id::unique(("check", label)), Sense::click());
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *checked, label));

    let tick = Rect::from_min_size(pos2(x, y + 2.0), vec2(18.0, 18.0));
    let fill = if *checked { CLAY } else { CARD };
    let border = if *checked || response.hovered() {
        CLAY
    } else {
        LINE_STRONG
    };
    ui.painter()
        .rect(tick, 4, fill, Stroke::new(1.5, border), StrokeKind::Inside);
    if *checked {
        let p = |dx: f32, dy: f32| tick.min + vec2(dx, dy);
        ui.painter().add(Shape::line(
            vec![p(4.0, 9.5), p(7.5, 13.0), p(14.0, 5.5)],
            Stroke::new(2.2, ON_CLAY),
        ));
    }
    let text_y = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(pos2(x + 28.0, text_y), galley, INK);
    focus_ring(ui, &response, rect);
    response.on_hover_cursor(CursorIcon::PointingHand);
}

/// Wrapped text. Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn text(
    ui: &Ui,
    x: f32,
    y: f32,
    width: f32,
    face: Face,
    size: f32,
    colour: Color32,
    value: &str,
) -> f32 {
    let mut job = LayoutJob::simple(value.into(), font(face, size), colour, width);
    job.wrap.break_anywhere = false;
    let galley = ui.painter().layout_job(job);
    let height = galley.size().y;
    ui.painter().galley(pos2(x, y), galley, colour);
    height
}

/// One line, cut off with an ellipsis. Hover shows the whole value.
pub fn one_line(ui: &mut Ui, x: f32, y: f32, width: f32, size: f32, colour: Color32, value: &str) {
    let mut job = LayoutJob {
        wrap: TextWrapping {
            max_width: width,
            max_rows: 1,
            break_anywhere: true,
            ..Default::default()
        },
        ..Default::default()
    };
    job.append(
        value,
        0.0,
        TextFormat::simple(font(Face::Regular, size), colour),
    );
    let galley = ui.painter().layout_job(job);
    let rect = Rect::from_min_size(pos2(x, y), galley.size());
    let elided = galley.elided;
    ui.painter().galley(rect.min, galley, colour);
    if elided {
        ui.interact(rect, Id::unique(("line", value)), Sense::hover())
            .on_hover_text(value);
    }
}
