use eframe::egui::{Color32, FontData, FontDefinitions, FontFamily, FontId};
use std::sync::Arc;

pub const PAPER: Color32 = Color32::from_rgb(0xfa, 0xf7, 0xf0);
pub const CARD: Color32 = Color32::from_rgb(0xff, 0xfd, 0xf8);
pub const SUNK: Color32 = Color32::from_rgb(0xef, 0xe8, 0xd9);
pub const LINE_STRONG: Color32 = Color32::from_rgb(0xb9, 0xab, 0x93);
pub const INK: Color32 = Color32::from_rgb(0x2b, 0x24, 0x1c);
pub const MUTED: Color32 = Color32::from_rgb(0x6b, 0x5f, 0x50);
pub const CLAY: Color32 = Color32::from_rgb(0xa9, 0x4e, 0x2c);
pub const CLAY_HOVER: Color32 = Color32::from_rgb(0x91, 0x3f, 0x21);
pub const CLAY_DOWN: Color32 = Color32::from_rgb(0x7c, 0x35, 0x1b);
pub const ON_CLAY: Color32 = Color32::from_rgb(0xff, 0xfa, 0xf2);
pub const LAMP_CREAM: Color32 = Color32::from_rgb(0xfb, 0xf5, 0xea);
pub const LAMP_AMBER: Color32 = Color32::from_rgb(0xf6, 0xbd, 0x55);
pub const RED: Color32 = Color32::from_rgb(0xa3, 0x2f, 0x24);
pub const RADIUS: u8 = 8;
#[derive(Clone, Copy)]
pub enum Face {
    Regular,
    Medium,
    Semibold,
    Display,
}

pub fn font(face: Face, size: f32) -> FontId {
    let family = match face {
        Face::Regular => FontFamily::Proportional,
        Face::Medium => FontFamily::Name("medium".into()),
        Face::Semibold => FontFamily::Name("semibold".into()),
        Face::Display => FontFamily::Name("display".into()),
    };
    FontId::new(size, family)
}

pub fn fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::empty();
    let mut add = |name: &str, data: FontData| {
        defs.font_data.insert(name.into(), Arc::new(data));
    };
    add(
        "regular",
        FontData::from_static(include_bytes!("../../assets/fonts/HankenGrotesk-400.ttf")),
    );
    add(
        "medium",
        FontData::from_static(include_bytes!("../../assets/fonts/HankenGrotesk-500.ttf")),
    );
    add(
        "semibold",
        FontData::from_static(include_bytes!("../../assets/fonts/HankenGrotesk-600.ttf")),
    );
    add(
        "display",
        FontData::from_static(include_bytes!("../../assets/fonts/LuminaireSerif-600.ttf")),
    );

    // Folder names can use scripts that these fonts do not cover.
    let mut fallback = Vec::new();
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        for file in ["segoeui.ttf", "msyh.ttc", "malgun.ttf", "YuGothM.ttc"] {
            if let Ok(bytes) = std::fs::read(std::path::Path::new(&root).join("Fonts").join(file)) {
                add(file, FontData::from_owned(bytes));
                fallback.push(file.to_string());
            }
        }
    }

    for (family, name) in [
        (FontFamily::Proportional, "regular"),
        (FontFamily::Monospace, "regular"),
        (FontFamily::Name("medium".into()), "medium"),
        (FontFamily::Name("semibold".into()), "semibold"),
        (FontFamily::Name("display".into()), "display"),
    ] {
        let mut list = vec![name.to_string()];
        list.extend(fallback.iter().cloned());
        defs.families.insert(family, list);
    }
    defs
}
