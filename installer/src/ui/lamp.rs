//! The pendant lamp from brand/icon.svg, hung from the top of the side panel.

use super::theme::{LAMP_AMBER, LAMP_CREAM};
use eframe::egui::{pos2, Color32, Painter, Pos2, Shape, Stroke, Vec2};
use std::f32::consts::{PI, TAU};

const RAYS: [[f32; 4]; 3] = [
    [256.0, 424.0, 256.0, 462.0],
    [166.0, 398.0, 140.0, 428.0],
    [346.0, 398.0, 372.0, 428.0],
];

/// `bar` is where the middle of the shade's rim lands, `scale` is points per
/// unit of the 512 unit artwork. The cord runs up to the top of the window.
pub fn paint(painter: &Painter, bar: Pos2, scale: f32) {
    let at = |x: f32, y: f32| pos2(bar.x + (x - 256.0) * scale, bar.y + (y - 304.0) * scale);
    let line = |a: Pos2, b: Pos2, width: f32, colour: Color32| {
        painter.line_segment([a, b], Stroke::new(width * scale, colour));
    };
    // One outline with round ends, so no seam shows where a cap would join.
    let round_line = |a: Pos2, b: Pos2, width: f32, colour: Color32| {
        let dir = (b - a).angle();
        let cap = |centre: Pos2, from: f32| {
            (0..=12).map(move |i| {
                centre + Vec2::angled(from + PI * i as f32 / 12.0) * (width * scale / 2.0)
            })
        };
        let points = cap(b, dir - PI / 2.0)
            .chain(cap(a, dir + PI / 2.0))
            .collect();
        painter.add(Shape::convex_polygon(points, colour, Stroke::NONE));
    };
    // Angles run clockwise on screen, which is the order egui expects.
    let half_disc = |cy: f32, r: f32, from: f32, to: f32, colour: Color32| {
        let points = (0..=48)
            .map(|i| {
                let a = from + (to - from) * i as f32 / 48.0;
                at(256.0 + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        painter.add(Shape::convex_polygon(points, colour, Stroke::NONE));
    };

    line(pos2(bar.x, 0.0), at(256.0, 176.0), 26.0, LAMP_CREAM);
    half_disc(298.0, 132.0, PI, TAU, LAMP_CREAM);
    round_line(at(104.0, 304.0), at(408.0, 304.0), 28.0, LAMP_CREAM);
    half_disc(334.0, 60.0, 0.0, PI, LAMP_AMBER);
    for [x1, y1, x2, y2] in RAYS {
        round_line(at(x1, y1), at(x2, y2), 24.0, LAMP_AMBER);
    }
}
