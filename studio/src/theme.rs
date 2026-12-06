//! Colours, fonts, icons and widget styles.
//!
//! A neutral dark theme with one accent (the FoleyRec teal), Segoe UI for text, Cascadia Mono
//! for time codes, and Windows' own icon font (Segoe Fluent Icons, or Segoe MDL2 Assets on
//! Windows 10) for icons. Without the icon font, icons fall back to plain symbols.

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke};

// ------------------------------------------------------------------ colours

/// Window background.
pub const BG: Color32 = Color32::from_rgb(0x0d, 0x0e, 0x11);
/// Panels and cards.
pub const SURFACE: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
/// Raised controls: buttons, fields, chips.
pub const RAISED: Color32 = Color32::from_rgb(0x1f, 0x22, 0x29);
pub const RAISED_HI: Color32 = Color32::from_rgb(0x29, 0x2d, 0x36);
pub const BORDER: Color32 = Color32::from_rgb(0x27, 0x2b, 0x33);
pub const BORDER_HI: Color32 = Color32::from_rgb(0x3b, 0x41, 0x4d);
pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xed, 0xf0);
pub const DIM: Color32 = Color32::from_rgb(0x9b, 0xa1, 0xac);
pub const FAINT: Color32 = Color32::from_rgb(0x67, 0x6d, 0x79);
pub const TEAL: Color32 = Color32::from_rgb(0x3d, 0xd6, 0xc3);
pub const TEAL_INK: Color32 = Color32::from_rgb(0x00, 0x23, 0x1f);
pub const RED: Color32 = Color32::from_rgb(0xef, 0x56, 0x5b);
pub const AMBER: Color32 = Color32::from_rgb(0xF5, 0xA5, 0x24);
pub const TICK: Color32 = Color32::from_rgb(0x5d, 0x63, 0x70);

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// `c` at `alpha` (0..1) opacity.
pub fn alpha(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0) as u8)
}

// ------------------------------------------------------------------ icons

/// Icons: a Segoe icon-font codepoint and a plain fallback for systems without it.
#[derive(Clone, Copy)]
pub struct Icon(pub char, pub &'static str);

pub const I_PLAY: Icon = Icon('\u{E768}', "▶");
pub const I_PAUSE: Icon = Icon('\u{E769}', "⏸");
pub const I_STOP: Icon = Icon('\u{E71A}', "■");
pub const I_PREV: Icon = Icon('\u{E892}', "⏮");
pub const I_NEXT: Icon = Icon('\u{E893}', "⏭");
pub const I_LEFT: Icon = Icon('\u{E76B}', "‹");
pub const I_RIGHT: Icon = Icon('\u{E76C}', "›");
pub const I_DOWN: Icon = Icon('\u{E70D}', "⌄");
pub const I_ADD: Icon = Icon('\u{E710}', "+");
pub const I_CLOSE: Icon = Icon('\u{E711}', "✕");
pub const I_DELETE: Icon = Icon('\u{E74D}', "✕");
pub const I_SAVE: Icon = Icon('\u{E74E}', "💾");
pub const I_OPEN: Icon = Icon('\u{E838}', "📂");
pub const I_NEW: Icon = Icon('\u{E7C3}', "🗋");
pub const I_VIDEO: Icon = Icon('\u{E714}', "🎞");
pub const I_AUDIO: Icon = Icon('\u{E8D6}', "♪");
pub const I_VOLUME: Icon = Icon('\u{E767}', "🔊");
pub const I_MUTE: Icon = Icon('\u{E74F}', "🔇");
pub const I_KEYBOARD: Icon = Icon('\u{E765}', "⌨");
pub const I_INFO: Icon = Icon('\u{E946}', "ℹ");
pub const I_WARN: Icon = Icon('\u{E7BA}', "⚠");
pub const I_CHECK: Icon = Icon('\u{E73E}', "✓");
pub const I_FLAG: Icon = Icon('\u{E7C1}', "⚑");
pub const I_EXPORT: Icon = Icon('\u{EDE1}', "⇪");
pub const I_HISTORY: Icon = Icon('\u{E81C}', "⟲");
pub const I_MIX: Icon = Icon('\u{E9E9}', "≋");
pub const I_TARGET: Icon = Icon('\u{E81D}', "⌖");
pub const I_LINK: Icon = Icon('\u{E71B}', "🔗");
pub const I_HIDE: Icon = Icon('\u{ED1A}', "◌");
pub const I_UNDO: Icon = Icon('\u{E7A7}', "↶");
pub const I_REDO: Icon = Icon('\u{E7A6}', "↷");
pub const I_SPECTRUM: Icon = Icon('\u{E9D9}', "▥");

static HAVE_ICONS: AtomicBool = AtomicBool::new(false);

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// An icon as text, at `size` points.
pub fn icon(i: Icon, size: f32) -> RichText {
    if HAVE_ICONS.load(Ordering::Relaxed) {
        RichText::new(i.0.to_string()).font(icon_font(size))
    } else {
        RichText::new(i.1).size(size)
    }
}

/// An icon followed by a label, as one piece of text for a button.
pub fn icon_text(i: Icon, label: &str, color: Color32, style: &egui::Style) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    icon(i, 13.0).color(color).append_to(&mut job, style, egui::FontSelection::Default, egui::Align::Center);
    RichText::new(format!("  {label}")).color(color).append_to(&mut job, style, egui::FontSelection::Default, egui::Align::Center);
    job
}

// ------------------------------------------------------------------ fonts and style

/// Segoe UI (regular and semibold), Cascadia Mono, and the icon font when Windows has them;
/// egui's own fonts stay as fallbacks for anything else.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::path::Path::new(r"C:\Windows\Fonts");
    let read = |file: &str| std::fs::read(dir.join(file)).ok();
    let front = |fonts: &mut FontDefinitions, name: &str, bytes: Vec<u8>, family: FontFamily| {
        fonts.font_data.insert(name.to_string(), FontData::from_owned(bytes).into());
        fonts.families.entry(family).or_default().insert(0, name.to_string());
    };
    if let Some(b) = read("seguisym.ttf") {
        front(&mut fonts, "symbols", b.clone(), FontFamily::Proportional);
        front(&mut fonts, "symbols-mono", b, FontFamily::Monospace);
    }
    if let Some(b) = read("segoeui.ttf") {
        front(&mut fonts, "segoe", b, FontFamily::Proportional);
    }
    if let Some(b) = read("seguisb.ttf").or_else(|| read("segoeuib.ttf")) {
        fonts.font_data.insert("segoe-semibold".into(), FontData::from_owned(b).into());
        let mut list = vec!["segoe-semibold".to_string()];
        list.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        fonts.families.insert(FontFamily::Name("strong".into()), list);
    }
    if let Some(b) = read("CascadiaMono.ttf").or_else(|| read("consola.ttf")) {
        front(&mut fonts, "mono", b, FontFamily::Monospace);
    }
    let mut icons = Vec::new();
    if let Some(b) = read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")) {
        fonts.font_data.insert("icons".into(), FontData::from_owned(b).into());
        icons.push("icons".to_string());
        HAVE_ICONS.store(true, Ordering::Relaxed);
    }
    icons.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name("icons".into()), icons);
    fonts.families.entry(FontFamily::Name("strong".into())).or_insert_with(|| vec!["Ubuntu-Light".into()]);
    ctx.set_fonts(fonts);
}

pub fn strong_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn install_style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = SURFACE;
        v.extreme_bg_color = Color32::from_rgb(0x0a, 0x0b, 0x0e);
        v.faint_bg_color = SURFACE;
        v.code_bg_color = RAISED;
        v.override_text_color = Some(TEXT);
        v.hyperlink_color = TEAL;
        v.selection.bg_fill = alpha(TEAL, 0.30);
        v.selection.stroke = Stroke::new(1.5, TEAL);
        v.window_stroke = Stroke::new(1.0, BORDER_HI);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(150) };
        v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(140) };
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        v.striped = false;
        let r = CornerRadius::same(8);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.bg_fill = SURFACE;
        v.widgets.inactive.weak_bg_fill = RAISED;
        v.widgets.inactive.bg_fill = RAISED_HI;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.weak_bg_fill = RAISED_HI;
        v.widgets.hovered.bg_fill = Color32::from_rgb(0x34, 0x39, 0x44);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_HI);
        v.widgets.hovered.fg_stroke = Stroke::new(1.5, TEXT);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(0x30, 0x35, 0x3f);
        v.widgets.active.bg_fill = TEAL;
        v.widgets.active.bg_stroke = Stroke::new(1.0, TEAL);
        v.widgets.active.fg_stroke = Stroke::new(1.5, TEXT);
        v.widgets.open.weak_bg_fill = RAISED_HI;
        v.widgets.open.bg_stroke = Stroke::new(1.0, BORDER_HI);
        style.spacing.button_padding = egui::vec2(11.0, 5.0);
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.slider_width = 150.0;
        style.spacing.slider_rail_height = 4.0;
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.window_margin = egui::Margin::same(16);
        style.spacing.combo_height = 300.0;
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
        style.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(13.0));
        style.text_styles.insert(egui::TextStyle::Heading, strong_font(18.0));
        style.interaction.tooltip_delay = 0.35;
        style.animation_time = 0.12;
    });
}

// ------------------------------------------------------------------ widgets

/// A teal call-to-action button with an icon.
pub fn primary_icon(i: Icon, text: &str, style: &egui::Style) -> egui::Button<'static> {
    let mut job = egui::text::LayoutJob::default();
    icon(i, 13.0).color(TEAL_INK).append_to(&mut job, style, egui::FontSelection::Default, egui::Align::Center);
    RichText::new(format!("  {text}")).color(TEAL_INK).font(strong_font(14.0)).append_to(&mut job, style, egui::FontSelection::Default, egui::Align::Center);
    egui::Button::new(job).fill(TEAL).stroke(Stroke::NONE)
}

/// A toolbar button: icon and label on a quiet background.
pub fn tool(i: Icon, text: &str, style: &egui::Style) -> egui::Button<'static> {
    egui::Button::new(icon_text(i, text, TEXT, style)).fill(RAISED).stroke(Stroke::new(1.0, BORDER))
}

/// A square icon-only button; `on` shows it pressed in `on_color` (a mute, a mix...).
pub fn icon_button(i: Icon, on: bool, on_color: Color32) -> egui::Button<'static> {
    let (fg, fill, stroke) = if on { (on_color, alpha(on_color, 0.14), Stroke::new(1.0, alpha(on_color, 0.55))) } else { (DIM, Color32::TRANSPARENT, Stroke::NONE) };
    egui::Button::new(icon(i, 13.0).color(fg)).fill(fill).stroke(stroke).min_size(egui::vec2(28.0, 26.0))
}

/// A borderless small text button; `on` draws it highlighted in `on_color`.
pub fn ghost(text: impl Into<String>, on: bool, on_color: Color32) -> egui::Button<'static> {
    let text = text.into();
    if on {
        egui::Button::new(RichText::new(text).color(on_color)).fill(alpha(on_color, 0.14)).stroke(Stroke::new(1.0, alpha(on_color, 0.55)))
    } else {
        egui::Button::new(RichText::new(text).color(DIM)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
    }
}

/// A rounded toggle chip ("Auto fade", "Own groups").
pub fn chip(text: &str, on: bool) -> egui::Button<'static> {
    let (fg, fill, stroke) = if on { (TEAL, alpha(TEAL, 0.13), alpha(TEAL, 0.6)) } else { (DIM, RAISED, BORDER) };
    egui::Button::new(RichText::new(text.to_string()).color(fg).size(13.0)).fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(99)
}

/// A segmented control: one button per choice, the chosen one filled. Returns the new choice.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, current: T, choices: &[(T, &str, &str)]) -> T {
    let mut chosen = current;
    egui::Frame::new().fill(RAISED).stroke(Stroke::new(1.0, BORDER)).corner_radius(8).inner_margin(2).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            for &(value, label, tip) in choices {
                let on = value == current;
                let b = egui::Button::new(RichText::new(label).size(13.0).color(if on { TEXT } else { DIM }))
                    .fill(if on { RAISED_HI } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(6)
                    .min_size(egui::vec2(34.0, 22.0));
                if ui.add(b).on_hover_text(tip).clicked() {
                    chosen = value;
                }
            }
        });
    });
    chosen
}

/// The small uppercase heading used for sections ("EVENT GROUPS", "RECENT").
pub fn caps(text: &str) -> RichText {
    RichText::new(text.to_uppercase()).color(FAINT).size(11.5).font(strong_font(11.5)).extra_letter_spacing(0.8)
}

pub fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).monospace()
}

pub fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(DIM)
}

/// A key-cap: `1`, `Shift 1`.
pub fn kbd(text: &str) -> RichText {
    RichText::new(format!(" {text} ")).monospace().size(11.0).background_color(RAISED_HI).color(DIM)
}

