//! The timeline: the video's waveform, cues, sounds as blocks on rows, In / Out, the playhead.
//! The rows are made as sounds overlap, or there are as many as chosen with each group on its own
//! (the Rows menu, `App::rows_menu`).
//! Click or drag (with either button) to scrub, drag a sound to move it, drag its edge to trim,
//! Shift+drag a box to select several (Ctrl+drag on empty timeline adds to the selection,
//! Ctrl+click adds or takes out one), Ctrl+Shift+drag to mark a range, scroll to zoom,
//! middle-drag, Alt+drag or Shift+scroll to pan, double-click to see everything.
//!
//! With Volume lines on (the chip over the timeline, or V) every sound shows its volume line:
//! click the line to put a point on it, drag a point to set the volume there, double-click a
//! point to take it away. The rows are tall enough for that while it is on.
//!
//! Top to bottom it is a strip for the video's waveform and the cues, the rows of sounds, and
//! the ruler. The rows scroll up and down when they do not all fit (Ctrl+scroll, the bar at
//! their right, or a middle / Alt drag) and are as tall as asked (Alt+scroll, the Rows menu);
//! the line under the strip drags to size it, the grip over the timeline to size the whole.

use eframe::egui::{self, pos2, vec2, Align, Color32, CursorIcon, Mesh, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke};

use crate::app::App;
use crate::audio::{line_gain, line_height};
use crate::model::*;
use crate::theme::{self, rgb, TEAL};

/// Height of the strip over the rows with the video's waveform in it, and without one.
pub const CUE_ZONE: f32 = 82.0;
pub const CUE_ZONE_BARE: f32 = 40.0;
pub const CUE_ZONE_RANGE: (f32, f32) = (28.0, 260.0);
/// Height of a row of sounds, unless set otherwise, and what it can be set to.
pub const LANE: f32 = 26.0;
pub const LANE_RANGE: (f32, f32) = (16.0, 120.0);
pub const TICKS: f32 = 14.0;
/// Sounds overlapping on a row sit one over the other, a strip each. None is thinner than this
/// (or than about half a row, with taller rows): the row grows to hold them.
pub const MIN_STRIP: f32 = 14.0;
/// The least of the rows that shows, whatever the timeline's height.
const MIN_ROWS_SHOWN: f32 = 20.0;
/// Width of the bar that scrolls the rows, at their right.
const SCROLL_BAR: f32 = 9.0;
/// With Volume lines on, a row is at least this tall, so a point can be set to a decibel or so.
pub const VOL_LANE: f32 = 64.0;
/// How near the pointer has to be to a point of a volume line, and to the line, to take it.
const POINT_REACH: f32 = 7.0;
const LINE_REACH: f32 = 5.0;
/// A point dragged this near the sound's own volume (0 dB) is on it.
const UNITY_SNAP: f32 = 3.0;

/// Where a gain is on a block's volume line: the line's scale runs over the block's height, a
/// few pixels clear of its edges (so a point at silence or at the top can still be taken).
fn line_y(b: Rect, gain: f64) -> f32 {
    let (top, bottom) = (b.top() + 3.0, b.bottom() - 3.0);
    bottom - line_height(gain) as f32 * (bottom - top).max(1.0)
}
/// ...and the gain at a height on the block.
fn gain_at_y(b: Rect, y: f32) -> f64 {
    let (top, bottom) = (b.top() + 3.0, b.bottom() - 3.0);
    line_gain(((bottom - y) / (bottom - top).max(1.0)) as f64)
}
/// Where a file time is across a block (which shows the part of the file that plays), and back.
fn line_x(b: Rect, c: &Clip, file_ms: f64) -> f32 {
    b.left() + ((file_ms - c.trim_in_ms) / c.kept_ms().max(1e-9)) as f32 * b.width()
}
fn file_ms_at_x(b: Rect, c: &Clip, x: f32) -> f64 {
    c.trim_in_ms + ((x - b.left()) / b.width().max(1e-6)) as f64 * c.kept_ms()
}

/// What of a volume line is under the pointer.
enum LineHit {
    /// A point: the sound, and which of its points.
    Point(String, usize),
    /// The line between points: the sound, and the file time and gain a point put there has.
    Line(String, f64, f64),
}

#[derive(Clone, Copy, PartialEq)]
enum ClipPart {
    Body,
    Start,
    End,
}

enum Drag {
    Pan { at0: Pos2, view0: [f64; 2], scroll0: f32 },
    Scrub,
    /// The line between the strip of cues and the rows, to size the strip.
    CueEdge,
    /// The bar that scrolls the rows: where on its thumb it was taken.
    RowScroll { grab: f32 },
    /// Ctrl+Shift+drag: an In–Out range from the frame boundary where it began.
    Range { anchor: i64 },
    /// An In or Out bracket being dragged.
    MarkEdge { is_in: bool },
    Clip { id: String, part: ClipPart, grab_s: f64, from: (f64, f64, f64), moved: bool, group: Option<Vec<(String, i64)>> },
    /// A box over the sounds, from `a`: they are selected, with those in `base`. It is one only
    /// once the pointer has gone a little way (`live`): a click selects nothing.
    Box { a: Pos2, b: Pos2, base: Vec<String>, live: bool },
    /// A point of a sound's volume line: which one, how far from the pointer it was taken, and
    /// whether the line has changed (a point put on it by this press has changed it already).
    VolPoint { id: String, index: usize, off: egui::Vec2, moved: bool },
}

pub struct TimelineState {
    drag: Option<Drag>,
    /// Where each sound was drawn, for clicking and dragging (also the ones scrolled out of sight).
    boxes: Vec<(String, Rect)>,
    /// Where the timeline was drawn last.
    pub rect: Rect,
    /// The part of it the rows of sounds show in, and the height of the strip above them.
    pub rows_rect: Rect,
    pub cue_h: f32,
    /// Each row's top (from the first row's) and height, and the height of them all.
    pub row_tops: Vec<f32>,
    pub row_heights: Vec<f32>,
    pub rows_total: f32,
    /// How far the rows are scrolled down.
    pub scroll_y: f32,
    /// The height to draw the timeline at, and the most it could have (see `App::plan_stage`).
    pub height: f32,
    pub max_height: f32,
    /// The sound that was selected when last drawn: a new one is scrolled into sight.
    seen_selected: Option<String>,
    /// Volume lines are on: every sound shows its line, to put points on and drag them.
    pub vol_mode: bool,
}

impl Default for TimelineState {
    fn default() -> Self {
        TimelineState {
            drag: None,
            boxes: Vec::new(),
            rect: Rect::NOTHING,
            rows_rect: Rect::NOTHING,
            cue_h: CUE_ZONE,
            row_tops: Vec::new(),
            row_heights: Vec::new(),
            rows_total: 0.0,
            scroll_y: 0.0,
            height: 0.0,
            max_height: f32::INFINITY,
            seen_selected: None,
            vol_mode: false,
        }
    }
}

/// A grip in the gap over a panel, to drag its top edge. Returns the height the drag asks for
/// (the panel's bottom stays where it is), and whether it was double-clicked (to size itself).
/// Start and end the drag with the same panel: the height is counted from where it began.
pub fn resize_grip(ui: &mut egui::Ui, salt: &str, panel: Rect, tip: &str) -> (Option<f32>, bool) {
    let grip = Rect::from_min_max(pos2(panel.left(), panel.top() - 9.0), pos2(panel.right(), panel.top()));
    let id = ui.id().with(("grip", salt));
    let resp = ui.interact(grip, id, Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged();
    if active {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
    }
    let bar = Rect::from_center_size(grip.center(), vec2(44.0, 3.0));
    ui.painter().rect_filled(bar, 2.0, if active { TEAL } else { theme::BORDER_HI });
    // The height it had when the button went down, plus how far the pointer has gone up since
    // (not measured from where the panel is now: it is still settling while it is dragged).
    let mut height = None;
    if let Some(p) = ui.ctx().pointer_latest_pos() {
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
            ui.data_mut(|d| d.insert_temp(id, (panel.height(), from.y)));
        }
        if resp.dragged() {
            if let Some((h0, y0)) = ui.data(|d| d.get_temp::<(f32, f32)>(id)) {
                height = Some(h0 + (y0 - p.y));
            }
        }
    }
    let reset = resp.double_clicked();
    resp.on_hover_text(tip);
    (height, reset)
}

/// A strip of numbered buttons, one per row, the current one lit. Returns the row clicked, if
/// it is another one.
pub fn row_buttons(ui: &mut egui::Ui, rows: usize, current: usize) -> Option<usize> {
    let current = current.min(rows.saturating_sub(1));
    let mut chosen = None;
    egui::Frame::new().fill(theme::RAISED).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(7).inner_margin(2).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding = vec2(2.0, 1.0);
        ui.horizontal(|ui| {
            for row in 0..rows {
                let on = row == current;
                let b = egui::Button::new(RichText::new((row + 1).to_string()).size(12.0).color(if on { TEAL } else { theme::DIM }))
                    .fill(if on { theme::alpha(TEAL, 0.16) } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(5)
                    .min_size(vec2(20.0, 20.0));
                if ui.add(b).on_hover_text(format!("Row {}", row + 1)).clicked() && !on {
                    chosen = Some(row);
                }
            }
        });
    });
    chosen
}

impl App {
    /// The Rows button (in the bar above the timeline) and its menu: how many rows of sounds
    /// the timeline has, and which group is on which.
    pub fn rows_menu(&mut self, ui: &mut egui::Ui) {
        let rows = self.p.rows;
        let style = ui.style().clone();
        let mut job = egui::text::LayoutJob::default();
        let text = if rows == 0 { "Rows  ".to_string() } else { format!("Rows · {rows}  ") };
        RichText::new(text).color(if rows > 0 { TEAL } else { theme::DIM }).size(13.0).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        theme::icon(theme::I_DOWN, 9.0).color(theme::FAINT).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        let (fill, stroke) = if rows > 0 { (theme::alpha(TEAL, 0.13), theme::alpha(TEAL, 0.6)) } else { (theme::RAISED, theme::BORDER) };
        let button = egui::Button::new(job).fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(99);
        let resp = ui.add(button);
        // Opens upwards, clear of the timeline, and stays open while rows are chosen for one
        // group after another.
        egui::Popup::menu(&resp).align(egui::RectAlign::TOP_START).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.rows_panel(ui));
        resp.on_hover_text("Timeline rows: how many there are, and which group's sounds are on which");
    }

    fn rows_panel(&mut self, ui: &mut egui::Ui) {
        let rows = self.p.rows;
        // Room for a group's name beside its row buttons, however many rows there are.
        let picker_w = rows as f32 * 22.0 + 4.0;
        let width = (picker_w + 170.0).max(330.0);
        ui.set_min_width(width);
        ui.set_max_width(width);
        ui.label(theme::caps("Timeline rows"));
        ui.horizontal(|ui| {
            let by_hand = theme::segmented(
                ui,
                rows > 0,
                &[
                    (false, "Automatic", "As many rows as it takes: each sound goes on the first row with room for it"),
                    (true, "Set by hand", "A number of rows you choose, each group's sounds on the row you give it"),
                ],
            );
            if by_hand != (rows > 0) {
                // To begin with a row per group, as they are listed.
                self.p.set_rows(if by_hand { self.p.groups.len().max(1) } else { 0 });
                self.edited();
            }
            if rows > 0 {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(6.0);
                let step = |ui: &mut egui::Ui, text: &str, enabled: bool, tip: &str| ui.add_enabled(enabled, egui::Button::new(RichText::new(text).size(14.0)).frame(true).fill(theme::RAISED).stroke(Stroke::new(1.0, theme::BORDER)).min_size(vec2(26.0, 24.0))).on_hover_text(tip).clicked();
                let mut n = rows;
                if step(ui, "−", rows > 1, "One row fewer (its groups move up to the last row left)") {
                    n -= 1;
                }
                ui.add_sized([58.0, 24.0], egui::Label::new(theme::mono(plural(rows, "row")).size(12.5).color(theme::TEXT)));
                if step(ui, "+", rows < MAX_ROWS, "One row more") {
                    n += 1;
                }
                if n != rows {
                    self.p.set_rows(n);
                    self.edited();
                }
            }
        });
        let rows = self.p.rows;
        let about = if rows == 0 {
            format!("Each sound goes on the first row with room for it, so overlapping sounds stay apart (up to {MAX_LANES} rows).")
        } else {
            "Each group's sounds are on the row chosen here. Where sounds overlap, they sit one over the other and the row grows to hold them.".to_string()
        };
        ui.with_layout(egui::Layout::top_down(Align::Min), |ui| ui.add(egui::Label::new(theme::dim(about).size(12.0)).wrap()));
        // How tall a row is, and the timeline as a whole.
        ui.horizontal(|ui| {
            ui.label(RichText::new("Row height").size(12.5).color(theme::DIM));
            let mut h = self.row_h();
            ui.spacing_mut().slider_width = (ui.available_width() - 150.0).max(60.0);
            ui.spacing_mut().interact_size.y = 18.0;
            if ui.add(egui::Slider::new(&mut h, LANE_RANGE.0..=LANE_RANGE.1).step_by(1.0).show_value(false)).on_hover_text("How tall each row of sounds is (Alt+scroll over the timeline does the same)").changed() {
                self.set_row_h(h);
            }
            let own = self.row_h() == LANE;
            if ui.add(egui::Button::new(theme::mono(format!("{:.0} px", self.row_h())).size(12.0).color(if own { theme::DIM } else { TEAL })).frame(false)).on_hover_text("Back to the usual height").clicked() {
                self.set_row_h(LANE);
            }
        });
        let grow = self.settings.grow_rows;
        let tip = if grow {
            "On: a row where sounds overlap grows, so each of them keeps a height you can read; such rows are taller than the others. Click for rows that are all the same height, with overlapping sounds sharing it."
        } else {
            "Off: every row is the same height, and sounds that overlap on a row share it. Click to let such a row grow instead."
        };
        if ui.add(theme::chip("Rows grow where sounds overlap", grow)).on_hover_text(tip).clicked() {
            self.settings.grow_rows = !grow;
            self.settings_changed();
        }
        if self.settings.timeline_h.is_some() || self.settings.cue_h.is_some() {
            let b = egui::Button::new(RichText::new("Size the timeline to its rows").size(12.5)).frame(true).fill(theme::RAISED).stroke(Stroke::new(1.0, theme::BORDER));
            if ui.add(b).on_hover_text("Forget the heights dragged for the timeline and for the strip of cues over the rows: both size themselves again").clicked() {
                self.settings.timeline_h = None;
                self.settings.cue_h = None;
                self.settings_changed();
            }
        }
        let tips = "Ctrl+scroll moves the rows up and down, Alt+scroll makes them taller or lower. Drag the grip over the timeline to size it, and the line under the cues to size their strip.";
        ui.with_layout(egui::Layout::top_down(Align::Min), |ui| ui.add(egui::Label::new(RichText::new(tips).size(11.5).color(theme::FAINT)).wrap()));
        if rows == 0 {
            return;
        }
        ui.separator();
        // One line per group, and one for the sounds in no group (`None`). A long list scrolls
        // (at a height said outright: the menu sizes itself around what is in it).
        let lines: Vec<Option<usize>> = (0..self.p.groups.len()).map(Some).chain([None]).collect();
        if lines.len() > 9 {
            egui::ScrollArea::vertical().max_height(340.0).min_scrolled_height(340.0).show(ui, |ui| {
                for gi in lines {
                    self.rows_line(ui, gi, picker_w);
                }
            });
        } else {
            for gi in lines {
                self.rows_line(ui, gi, picker_w);
            }
        }
    }

    /// A line of the Rows menu: a group (or, `None`, the sounds in no group) and its row.
    fn rows_line(&mut self, ui: &mut egui::Ui, gi: Option<usize>, picker_w: f32) {
        let rows = self.p.rows;
        let (name, color, row) = match gi {
            Some(i) => (self.p.groups[i].name.clone(), Some(rgb(self.p.groups[i].color)), self.p.groups[i].row),
            None => ("Sounds in no group".to_string(), None, self.p.loose_row),
        };
        // A hidden group is not on the timeline (its row is left out when it has no other).
        let hidden = gi.is_some_and(|i| self.p.groups[i].hidden);
        let name = if hidden { format!("{} (hidden)", if name.trim().is_empty() { "Group" } else { name.trim() }) } else { name };
        let mut chosen = None;
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
            match color {
                Some(c) => ui.painter().circle_filled(dot.center(), 4.5, c),
                None => ui.painter().circle_stroke(dot.center(), 4.0, Stroke::new(1.0, theme::FAINT)),
            };
            let w = (ui.available_width() - picker_w - ui.spacing().item_spacing.x).max(40.0);
            let text = RichText::new(if name.trim().is_empty() { "Group" } else { name.as_str() }).size(13.0).color(if gi.is_some() && !hidden { theme::TEXT } else { theme::DIM });
            ui.allocate_ui_with_layout(vec2(w, 20.0), egui::Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(w);
                ui.add(egui::Label::new(text).truncate());
            });
            chosen = row_buttons(ui, rows, row);
        });
        if let Some(r) = chosen {
            match gi {
                Some(i) => self.p.groups[i].row = r,
                None => self.p.loose_row = r,
            }
            self.edited();
        }
    }

    /// Screen x of a video time on the timeline as last drawn (for tests).
    #[cfg(test)]
    pub fn timeline_x(&self, seconds: f64) -> f32 {
        self.tl_x(self.tl.rect, seconds)
    }
    /// The row drawn at screen height `y` (for tests).
    #[cfg(test)]
    pub fn row_at(&self, y: f32) -> Option<usize> {
        let at = y - self.tl.rows_rect.top() + self.tl.scroll_y;
        self.tl.row_tops.iter().zip(&self.tl.row_heights).position(|(top, h)| at >= *top && at < top + h)
    }
    #[cfg(test)]
    pub fn clip_rect(&self, id: &str) -> Option<Rect> {
        self.tl.boxes.iter().find(|b| b.0 == id).map(|b| b.1)
    }
    fn tl_x(&self, rect: Rect, seconds: f64) -> f32 {
        let [v0, v1] = self.p.view;
        let dur = self.p.duration().max(1e-9);
        rect.left() + (((seconds / dur - v0) / (v1 - v0)) * rect.width() as f64) as f32
    }
    fn tl_time(&self, rect: Rect, x: f32) -> f64 {
        let [v0, v1] = self.p.view;
        let f = (((x - rect.left()) / rect.width()) as f64).clamp(0.0, 1.0);
        (v0 + f * (v1 - v0)) * self.p.duration()
    }
    /// The sound under a point and which part of it: its start edge, end edge or body.
    fn clip_at(&self, p: Pos2) -> Option<(String, ClipPart)> {
        if p.y < self.tl.rows_rect.top() || p.y > self.tl.rows_rect.bottom() {
            return None; // scrolled out of sight, under the strip of cues or the ruler
        }
        for (id, b) in self.tl.boxes.iter().rev() {
            if p.y < b.top() || p.y > b.bottom() || p.x < b.left() - 3.0 || p.x > b.right() + 3.0 {
                continue;
            }
            let zone = 7f32.min(b.width() / 3.0);
            let part = if p.x <= b.left() + zone {
                ClipPart::Start
            } else if p.x >= b.right() - zone {
                ClipPart::End
            } else {
                ClipPart::Body
            };
            return Some((id.clone(), part));
        }
        None
    }
    /// The screen position of point `k` of a sound's volume line, on its block (for tests).
    #[cfg(test)]
    pub fn line_point_pos(&self, id: &str, k: usize) -> Option<Pos2> {
        let (c, b) = (self.p.clip(id)?, self.clip_rect(id)?);
        let pt = c.vol_line.get(k)?;
        Some(pos2(line_x(b, c, pt.ms), line_y(b, pt.gain)))
    }
    /// Where on a sound's block its volume line is at file time `file_ms` (for tests).
    #[cfg(test)]
    pub fn line_pos_at(&self, id: &str, file_ms: f64) -> Option<Pos2> {
        let (c, b) = (self.p.clip(id)?, self.clip_rect(id)?);
        Some(pos2(line_x(b, c, file_ms), line_y(b, c.line_gain_at(file_ms))))
    }
    /// With Volume lines on: the point of a volume line under `p`, or the line itself there.
    /// Not the ends of a block, which trim it.
    fn line_at(&self, p: Pos2) -> Option<LineHit> {
        if !self.tl.vol_mode || p.y < self.tl.rows_rect.top() || p.y > self.tl.rows_rect.bottom() {
            return None;
        }
        for (id, b) in self.tl.boxes.iter().rev() {
            if !b.expand(POINT_REACH).contains(p) {
                continue;
            }
            let Some(c) = self.p.clip(id) else { continue };
            // (Only the points in the part that plays: the others are not on the block.)
            let (from, to) = (c.trim_in_ms - 0.5, c.duration_ms() - c.trim_out_ms + 0.5);
            let nearest = c
                .vol_line
                .iter()
                .enumerate()
                .filter(|(_, pt)| pt.ms >= from && pt.ms <= to)
                .map(|(k, pt)| (k, (pos2(line_x(*b, c, pt.ms), line_y(*b, pt.gain)) - p).length()))
                .filter(|x| x.1 <= POINT_REACH)
                .min_by(|x, y| x.1.total_cmp(&y.1));
            if let Some((k, _)) = nearest {
                return Some(LineHit::Point(id.clone(), k));
            }
            if !b.contains(p) {
                continue;
            }
            let zone = 7f32.min(b.width() / 3.0);
            if p.x <= b.left() + zone || p.x >= b.right() - zone {
                return None;
            }
            let file_ms = file_ms_at_x(*b, c, p.x);
            let gain = c.line_gain_at(file_ms);
            return ((line_y(*b, gain) - p.y).abs() <= LINE_REACH).then(|| LineHit::Line(id.clone(), file_ms, gain));
        }
        None
    }
    /// Volume lines on or off (the chip over the timeline, V).
    pub fn set_vol_mode(&mut self, on: bool) {
        self.tl.vol_mode = on;
        if on && !self.p.clips.is_empty() && !self.p.clips.iter().any(|c| c.has_line()) {
            self.say("Volume lines: click a sound's line to put a point on it, drag the point to set the volume there, double-click it to take it away.", false);
        }
    }
    /// The In or Out bracket within a few pixels of `x` (the nearer one).
    fn mark_edge_at(&self, rect: Rect, x: f32) -> Option<bool> {
        let m = self.p.mark?;
        let d = |ms: Option<f64>| ms.map_or(f32::INFINITY, |ms| (self.tl_x(rect, ms / 1000.0) - x).abs());
        let (din, dout) = (d(m.in_ms), d(m.out_ms));
        if din.min(dout) > 5.0 {
            return None;
        }
        Some(din <= dout)
    }
    /// Whether a point is on the line between the strip of cues and the rows (which drags).
    fn on_cue_edge(&self, p: Pos2) -> bool {
        let y = self.tl.rows_rect.top();
        p.y >= y - 4.0 && p.y <= y + 1.0
    }
    /// A point on the bar that scrolls the rows: how far down its thumb (its middle, beside the thumb).
    fn scroll_bar_at(&self, p: Pos2) -> Option<f32> {
        let thumb = self.scroll_thumb()?;
        let rows = self.tl.rows_rect;
        if p.x < rows.right() - SCROLL_BAR || p.y < rows.top() || p.y > rows.bottom() {
            return None;
        }
        Some(if p.y >= thumb.top() && p.y <= thumb.bottom() { p.y - thumb.top() } else { thumb.height() / 2.0 })
    }
    fn pan_to(&mut self, start: f64, span: f64) {
        let start = start.clamp(0.0, 1.0 - span);
        self.p.view = [start, start + span];
    }
    /// Keeps the playhead in view while playing zoomed in.
    pub fn keep_playhead_in_view(&mut self) {
        let dur = self.p.duration();
        if dur <= 0.0 {
            return;
        }
        let f = self.cur_t / dur;
        let [v0, v1] = self.p.view;
        let span = v1 - v0;
        if f < v0 || f > v1 {
            self.pan_to(f - span * 0.1, span);
        }
    }

    /// Height of the strip over the rows: as set, or tall enough for the video's waveform if it has one.
    pub fn cue_zone_h(&self) -> f32 {
        let own = if self.video_peaks.as_ref().is_some_and(|p| !p.is_empty()) { CUE_ZONE } else { CUE_ZONE_BARE };
        self.settings.cue_h.unwrap_or(own).clamp(CUE_ZONE_RANGE.0, CUE_ZONE_RANGE.1)
    }
    /// Height of a row of sounds.
    pub fn row_h(&self) -> f32 {
        self.settings.row_h.clamp(LANE_RANGE.0, LANE_RANGE.1)
    }
    pub fn set_row_h(&mut self, h: f32) {
        let h = h.round().clamp(LANE_RANGE.0, LANE_RANGE.1);
        if h != self.settings.row_h {
            self.settings.row_h = h;
            self.settings_changed();
        }
    }
    /// Where each sound goes, and each row's height. A row of sounds overlapping there is as
    /// tall as its strips need (see `MIN_STRIP`), unless rows are kept the same height. A row
    /// whose groups are all hidden has no height: it is left out.
    fn rows_layout(&self) -> (std::collections::HashMap<String, Place>, Vec<f32>) {
        let (places, count) = self.p.clip_places();
        let mut strips = vec![1usize; count];
        if self.settings.grow_rows {
            for at in places.values() {
                strips[at.row] = strips[at.row].max(at.strips);
            }
        }
        // (With Volume lines on, tall enough to set a point by hand.)
        let lane = if self.tl.vol_mode { self.row_h().max(VOL_LANE) } else { self.row_h() };
        let strip = MIN_STRIP.max(((lane - 4.0) * 0.55).round());
        let by_hand = self.p.rows > 0;
        let heights = strips.into_iter().enumerate().map(|(row, k)| if by_hand && self.p.row_hidden(row) { 0.0 } else { lane.max(k as f32 * (strip + 1.0) + 3.0) }).collect();
        (places, heights)
    }
    /// The timeline's height with every row showing.
    pub fn timeline_full_h(&self) -> f32 {
        self.cue_zone_h() + self.rows_layout().1.iter().sum::<f32>() + TICKS
    }
    /// The least the timeline can be: its strip, the ruler and a little of the rows (if there are any).
    pub fn timeline_min_h(&self) -> f32 {
        (self.cue_zone_h() + TICKS + MIN_ROWS_SHOWN).min(self.timeline_full_h())
    }
    /// How far the rows can be scrolled down.
    fn max_scroll(&self) -> f32 {
        (self.tl.rows_total - self.tl.rows_rect.height()).max(0.0)
    }
    fn scroll_rows_to(&mut self, y: f32) {
        self.tl.scroll_y = y.clamp(0.0, self.max_scroll());
    }
    /// The thumb of the bar that scrolls the rows (when they do not all fit).
    fn scroll_thumb(&self) -> Option<Rect> {
        let (rows, total) = (self.tl.rows_rect, self.tl.rows_total);
        if total <= rows.height() + 0.5 {
            return None;
        }
        let h = (rows.height() * rows.height() / total).max(18.0).min(rows.height());
        let y = rows.top() + (rows.height() - h) * (self.tl.scroll_y / self.max_scroll());
        Some(Rect::from_min_size(pos2(rows.right() - SCROLL_BAR + 2.0, y), vec2(SCROLL_BAR - 4.0, h)))
    }

    fn compute_boxes(&mut self, rect: Rect) {
        let (places, heights) = self.rows_layout();
        let mut tops = Vec::with_capacity(heights.len());
        let mut total = 0.0;
        for h in &heights {
            tops.push(total);
            total += h;
        }
        self.tl.rows_total = total;
        self.tl.scroll_y = self.tl.scroll_y.clamp(0.0, self.max_scroll());
        let first = self.tl.rows_rect.top() - self.tl.scroll_y;
        let mut boxes = Vec::with_capacity(self.p.clips.len());
        for c in &self.p.clips {
            let x0 = self.tl_x(rect, c.start_ms / 1000.0);
            let x1 = self.tl_x(rect, c.end_ms() / 1000.0);
            if x1 < rect.left() || x0 > rect.right() {
                continue;
            }
            // (The sounds of a hidden group have no place: they are not drawn.)
            let Some(at) = places.get(&c.id).copied() else { continue };
            // Sounds overlapping on a row share its height, a strip each with a pixel between.
            let row_h = heights.get(at.row).copied().unwrap_or(LANE);
            let h = (row_h - 4.0 - (at.strips - 1) as f32) / at.strips as f32;
            let y = first + tops.get(at.row).copied().unwrap_or(0.0) + 2.0 + at.strip as f32 * (h + 1.0);
            let w = (x1 - x0).max(4.0);
            boxes.push((c.id.clone(), Rect::from_min_size(pos2(x0, y), vec2(w, h))));
        }
        self.tl.boxes = boxes;
        self.tl.row_tops = tops;
        self.tl.row_heights = heights;
    }

    pub fn timeline(&mut self, ui: &mut egui::Ui) {
        // (Its height is planned with the rest of the stage; on its own, every row shows.)
        let height = if self.tl.height > 0.0 { self.tl.height } else { self.timeline_full_h() };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        ui.painter().rect_filled(rect, 10.0, theme::SURFACE);
        ui.painter().rect_stroke(rect, 10.0, Stroke::new(1.0, theme::BORDER), egui::StrokeKind::Inside);
        self.tl.rect = rect;
        self.tl.cue_h = self.cue_zone_h().min((rect.height() - TICKS).max(0.0));
        self.tl.rows_rect = Rect::from_min_max(pos2(rect.left(), rect.top() + self.tl.cue_h), pos2(rect.right(), (rect.bottom() - TICKS).max(rect.top() + self.tl.cue_h)));
        // The grip over it: taller or lower (the picture gets what is left); a double-click fits the rows again.
        let (asked, fit) = resize_grip(ui, "timeline", rect, "Drag to make the timeline taller or lower. Double-click: as tall as its rows.");
        if let Some(h) = asked {
            let h = h.round().min(self.tl.max_height).max(self.timeline_min_h());
            if self.settings.timeline_h != Some(h) {
                self.settings.timeline_h = Some(h);
                self.settings_changed();
            }
        }
        if fit && self.settings.timeline_h.is_some() {
            self.settings.timeline_h = None;
            self.settings_changed();
        }
        if !self.has_video() || self.p.duration() <= 0.0 {
            return;
        }
        self.compute_boxes(rect);
        self.timeline_input(ui, rect, &resp);
        self.compute_boxes(rect);
        self.show_selected_row();
        self.timeline_draw(ui, rect);
    }

    /// A sound just selected (in the Sounds list, say) is scrolled into sight.
    fn show_selected_row(&mut self) {
        let now = self.p.selected_clip.clone();
        if now == self.tl.seen_selected {
            return;
        }
        self.tl.seen_selected = now.clone();
        let (Some(id), true) = (now, self.tl.drag.is_none()) else { return };
        let Some(b) = self.tl.boxes.iter().find(|b| b.0 == id).map(|b| b.1) else { return };
        let rows = self.tl.rows_rect;
        if b.top() < rows.top() {
            self.scroll_rows_to(self.tl.scroll_y - (rows.top() - b.top()) - 2.0);
        } else if b.bottom() > rows.bottom() {
            self.scroll_rows_to(self.tl.scroll_y + (b.bottom() - rows.bottom()) + 2.0);
        } else {
            return;
        }
        self.compute_boxes(self.tl.rect);
    }

    fn timeline_input(&mut self, ui: &mut egui::Ui, rect: Rect, resp: &egui::Response) {
        let ctx = ui.ctx().clone();
        let (pos, pressed_primary, pressed_middle, pressed_secondary, down, released, mods, wheel) = ctx.input(|i| {
            let wheel: Vec<(egui::MouseWheelUnit, egui::Vec2, egui::Modifiers)> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { unit, delta, modifiers, .. } => Some((*unit, *delta, *modifiers)),
                    _ => None,
                })
                .collect();
            (
                i.pointer.latest_pos(),
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.button_pressed(PointerButton::Middle),
                i.pointer.button_pressed(PointerButton::Secondary),
                i.pointer.any_down(),
                i.pointer.any_released(),
                i.modifiers,
                wheel,
            )
        });
        let over = pos.is_some_and(|p| rect.contains(p)) && resp.hovered();

        // Pressing: decide what this drag will do.
        if over && self.tl.drag.is_none() && (pressed_primary || pressed_middle || pressed_secondary) {
            let p = pos.unwrap();
            if pressed_middle || (mods.alt && !pressed_secondary) {
                self.tl.drag = Some(Drag::Pan { at0: p, view0: self.p.view, scroll0: self.tl.scroll_y });
            } else if pressed_secondary {
                // The right button scrubs, wherever it goes down (over a sound too).
                self.pause();
                self.tl.drag = Some(Drag::Scrub);
                let f = self.p.frame_of(self.tl_time(rect, p.x));
                self.seek_frame(f);
            } else if self.on_cue_edge(p) {
                self.tl.drag = Some(Drag::CueEdge);
            } else if let Some(grab) = self.scroll_bar_at(p) {
                self.tl.drag = Some(Drag::RowScroll { grab });
            } else {
                self.pause();
                let ctrl = mods.ctrl || mods.command;
                if mods.shift && ctrl {
                    // Ctrl+Shift+drag marks an In / Out range on frame boundaries (a click leaves it alone).
                    self.tl.drag = Some(Drag::Range { anchor: (self.tl_time(rect, p.x) * self.p.fps).round() as i64 });
                } else if mods.shift {
                    // Shift+drag, wherever it begins (on a sound too): a box that selects every sound it touches.
                    self.tl.drag = Some(Drag::Box { a: p, b: p, base: Vec::new(), live: false });
                } else if let Some(is_in) = self.mark_edge_at(rect, p.x) {
                    self.tl.drag = Some(Drag::MarkEdge { is_in });
                } else if let Some(hit) = self.line_at(p).filter(|_| !ctrl) {
                    // A point of a volume line, or the line itself: a point is put there, and dragged.
                    let (id, index, fresh) = match hit {
                        LineHit::Point(id, k) => (id, k, false),
                        LineHit::Line(id, file_ms, gain) => {
                            let k = self.p.clip_index(&id).map_or(0, |i| self.p.clips[i].add_point(file_ms, gain));
                            (id, k, true)
                        }
                    };
                    let at = self.p.clip(&id).zip(self.tl.boxes.iter().find(|b| b.0 == id)).and_then(|(c, b)| c.vol_line.get(index).map(|pt| pos2(line_x(b.1, c, pt.ms), line_y(b.1, pt.gain))));
                    self.p.select_clips(std::slice::from_ref(&id));
                    self.tl.drag = Some(Drag::VolPoint { id, index, off: at.map_or(egui::Vec2::ZERO, |q| q - p), moved: fresh });
                } else if let Some((id, part)) = self.clip_at(p) {
                    if ctrl {
                        self.p.toggle_clip(&id);
                    } else {
                        let c = self.p.clip(&id).unwrap();
                        let sel = self.p.selected_clips();
                        // Grabbing the body of one of several selected sounds moves them all.
                        let group = (part == ClipPart::Body && self.p.is_selected(c) && sel.len() > 1)
                            .then(|| sel.iter().filter_map(|x| self.p.clip(x)).map(|x| (x.id.clone(), self.p.frame_of_ms(x.start_ms))).collect::<Vec<_>>());
                        let from = (c.start_ms, c.trim_in_ms, c.trim_out_ms);
                        let grab_s = self.tl_time(rect, p.x) - c.start_ms / 1000.0;
                        if group.is_some() {
                            self.p.selected_clip = Some(id.clone());
                        } else {
                            self.p.select_clips(std::slice::from_ref(&id));
                        }
                        self.p.selected_cue = None;
                        self.tl.drag = Some(Drag::Clip { id, part, grab_s, from, moved: false, group });
                    }
                } else if ctrl {
                    // Ctrl+drag on empty timeline: a box that adds every sound it touches to the selection.
                    self.tl.drag = Some(Drag::Box { a: p, b: p, base: self.p.selected_clips(), live: false });
                } else {
                    let dur = self.p.duration();
                    let [v0, v1] = self.p.view;
                    let near = if p.y - rect.top() > self.tl.cue_h {
                        None
                    } else {
                        self.p
                            .all_cues()
                            .into_iter()
                            .map(|(gi, ci, t)| {
                                let x = rect.left() + (((t as f64 / 1000.0 / dur - v0) / (v1 - v0)) * rect.width() as f64) as f32;
                                (gi, ci, (x - p.x).abs())
                            })
                            .filter(|x| x.2 <= 6.0)
                            .min_by(|a, b| a.2.total_cmp(&b.2))
                    };
                    if let Some((gi, ci, _)) = near {
                        self.go_to_cue(gi, ci);
                    } else {
                        self.tl.drag = Some(Drag::Scrub);
                        let f = self.p.frame_of(self.tl_time(rect, p.x));
                        self.seek_frame(f);
                    }
                }
            }
        }

        // Dragging.
        if let (Some(p), true) = (pos, down) {
            let fps = self.p.fps;
            match self.tl.drag.take() {
                Some(Drag::Pan { at0, view0, scroll0 }) => {
                    // Along the video, and up and down the rows.
                    let span = view0[1] - view0[0];
                    self.pan_to(view0[0] - ((p.x - at0.x) / rect.width()) as f64 * span, span);
                    self.scroll_rows_to(scroll0 - (p.y - at0.y));
                    self.tl.drag = Some(Drag::Pan { at0, view0, scroll0 });
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                }
                Some(Drag::CueEdge) => {
                    // The strip is as tall as dragged, leaving some of the rows in sight.
                    let most = (self.tl.max_height.min(if self.settings.timeline_h.is_some() { rect.height() } else { f32::INFINITY }) - TICKS - MIN_ROWS_SHOWN).max(CUE_ZONE_RANGE.0);
                    let h = (p.y - rect.top()).round().clamp(CUE_ZONE_RANGE.0, CUE_ZONE_RANGE.1.min(most));
                    if (h - self.cue_zone_h()).abs() >= 1.0 {
                        self.settings.cue_h = Some(h);
                        self.settings_changed();
                    }
                    self.tl.drag = Some(Drag::CueEdge);
                    ctx.set_cursor_icon(CursorIcon::ResizeVertical);
                }
                Some(Drag::RowScroll { grab }) => {
                    if let Some(thumb) = self.scroll_thumb() {
                        let rows = self.tl.rows_rect;
                        let track = (rows.height() - thumb.height()).max(1.0);
                        self.scroll_rows_to((p.y - grab - rows.top()) / track * self.max_scroll());
                    }
                    self.tl.drag = Some(Drag::RowScroll { grab });
                }
                Some(Drag::Scrub) => {
                    let f = self.p.frame_of(self.tl_time(rect, p.x));
                    if f != self.cur_frame() {
                        self.seek_frame(f);
                    }
                    self.tl.drag = Some(Drag::Scrub);
                }
                Some(Drag::Range { anchor }) => {
                    let f = ((self.tl_time(rect, p.x) * fps).round() as i64).min(self.p.last_frame() + 1);
                    if f != anchor {
                        let m = Mark { in_ms: Some(self.p.ms_of_frame(anchor.min(f))), out_ms: Some(self.p.ms_of_frame(anchor.max(f))) };
                        if self.p.mark != Some(m) {
                            self.p.mark = Some(m);
                            self.mark_changed(false);
                        }
                    }
                    self.tl.drag = Some(Drag::Range { anchor });
                }
                Some(Drag::MarkEdge { is_in }) => {
                    let f = (self.tl_time(rect, p.x) * fps).round() as i64;
                    self.set_mark_edge(is_in, f);
                    self.tl.drag = Some(Drag::MarkEdge { is_in });
                    ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
                }
                Some(Drag::Clip { id, part, grab_s, from, mut moved, group }) => {
                    // The video stays on the frame it was on: moving or trimming a sound never moves the playhead.
                    if let Some(i) = self.p.clip_index(&id) {
                        let before = { let c = &self.p.clips[i]; (c.start_ms, c.trim_in_ms, c.trim_out_ms) };
                        let edge = (self.tl_time(rect, p.x) * fps).round() as i64; // nearest frame boundary
                        let body_frame = self.p.frame_of((self.tl_time(rect, p.x) - grab_s).max(0.0) + 0.5 / fps);
                        match part {
                            ClipPart::Start => self.p.trim_start_to(i, from, edge),
                            ClipPart::End => self.p.trim_end_to(i, edge),
                            ClipPart::Body => match &group {
                                Some(g) => {
                                    // All selected sounds shift by the same number of frames, none past either end of the video.
                                    let want = body_frame - self.p.frame_of_ms(from.0);
                                    let lo = g.iter().map(|x| x.1).min().unwrap_or(0);
                                    let hi = g.iter().map(|x| x.1).max().unwrap_or(0);
                                    let shift = want.min(self.p.last_frame() - hi).max(-lo);
                                    for (gid, frame) in g {
                                        if let Some(j) = self.p.clip_index(gid) {
                                            self.p.clips[j].start_ms = self.p.ms_of_frame(frame + shift);
                                        }
                                    }
                                }
                                None => self.p.move_clip_to(i, body_frame),
                            },
                        }
                        if part != ClipPart::Body {
                            self.fade_edge(i, part == ClipPart::Start);
                            ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
                        }
                        let c = &self.p.clips[i];
                        if (c.start_ms, c.trim_in_ms, c.trim_out_ms) != before {
                            moved = true;
                            self.sync_clips();
                        }
                    }
                    self.tl.drag = Some(Drag::Clip { id, part, grab_s, from, moved, group });
                }
                Some(Drag::VolPoint { id, index, off, mut moved }) => {
                    // Along the sound (between its neighbours) and up and down: the volume there.
                    let block = self.tl.boxes.iter().find(|b| b.0 == id).map(|b| b.1);
                    if let (Some(i), Some(b)) = (self.p.clip_index(&id), block) {
                        let q = p + off;
                        let c = &self.p.clips[i];
                        let before = c.vol_line.get(index).copied();
                        let file_ms = file_ms_at_x(b, c, q.x);
                        let gain = if (q.y - line_y(b, 1.0)).abs() <= UNITY_SNAP { 1.0 } else { gain_at_y(b, q.y) };
                        self.p.clips[i].move_point(index, file_ms, gain);
                        if self.p.clips[i].vol_line.get(index).copied() != before {
                            moved = true;
                            self.sync_clips();
                        }
                    }
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                    self.tl.drag = Some(Drag::VolPoint { id, index, off, moved });
                }
                Some(Drag::Box { a, base, live, .. }) => {
                    let b = p;
                    let live = live || (b - a).length() >= 4.0;
                    if live {
                        // (Only what shows: not the sounds scrolled out of sight.)
                        let r = Rect::from_two_pos(a, b).intersect(self.tl.rows_rect);
                        let mut ids = base.clone();
                        for (id, bx) in &self.tl.boxes {
                            if r.is_positive() && bx.intersects(r) && !ids.contains(id) {
                                ids.push(id.clone());
                            }
                        }
                        self.p.select_clips(&ids);
                        if !ids.is_empty() {
                            self.p.selected_cue = None;
                        }
                    }
                    self.tl.drag = Some(Drag::Box { a, b, base, live });
                }
                None => {}
            }
        }

        // Letting go.
        if released && !down {
            match self.tl.drag.take() {
                Some(Drag::Clip { id, moved, group, .. }) => {
                    if moved {
                        self.changed();
                    } else if group.is_some() {
                        // A click (no drag) on one of several selects just that one.
                        self.p.select_clips(&[id]);
                    }
                }
                Some(Drag::VolPoint { moved: true, .. }) => self.changed(),
                _ => {}
            }
        }

        // Hovering: show where an edge can be grabbed to trim.
        if self.tl.drag.is_none() && over {
            let p = pos.unwrap();
            if self.on_cue_edge(p) {
                ctx.set_cursor_icon(CursorIcon::ResizeVertical);
            } else if self.scroll_bar_at(p).is_some() {
            } else if let Some(hit) = self.line_at(p).filter(|_| self.mark_edge_at(rect, p.x).is_none()) {
                ctx.set_cursor_icon(if matches!(hit, LineHit::Point(..)) { CursorIcon::Grab } else { CursorIcon::Crosshair });
            } else if self.mark_edge_at(rect, p.x).is_some() || self.clip_at(p).is_some_and(|h| h.1 != ClipPart::Body) {
                ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
        }

        // Scroll to zoom; Shift+scroll or a sideways swipe pans. Ctrl+scroll moves the rows up
        // and down; Alt+scroll makes them taller or lower.
        if over {
            for (unit, delta, m) in wheel {
                let k = match unit {
                    egui::MouseWheelUnit::Point => 1.0,
                    egui::MouseWheelUnit::Line => 40.0,
                    egui::MouseWheelUnit::Page => rect.width(),
                };
                let (dx, dy) = (-delta.x * k, -delta.y * k);
                if m.ctrl || m.command {
                    self.scroll_rows_to(self.tl.scroll_y + dy);
                    continue;
                }
                if m.alt {
                    if dy != 0.0 {
                        // The row under the pointer stays under it.
                        let old = self.row_h();
                        self.set_row_h(if dy < 0.0 { (old * 1.15).max(old + 1.0) } else { (old / 1.15).min(old - 1.0) });
                        let at = pos.unwrap().y - self.tl.rows_rect.top();
                        self.tl.scroll_y = ((self.tl.scroll_y + at) * self.row_h() / old - at).max(0.0);
                    }
                    continue;
                }
                let [v0, v1] = self.p.view;
                let span = v1 - v0;
                let side = if m.shift { if dx != 0.0 { dx } else { dy } } else if dx.abs() > dy.abs() { dx } else { 0.0 };
                if side != 0.0 {
                    self.pan_to(v0 + side.signum() as f64 * ((side.abs() / rect.width()) as f64).min(0.25) * span, span);
                    continue;
                }
                if dy == 0.0 {
                    continue;
                }
                let at = v0 + ((pos.unwrap().x - rect.left()) / rect.width()) as f64 * span;
                let next = (span * if dy > 0.0 { 1.25 } else { 0.8 }).clamp(0.5 / self.p.duration().max(1.0), 1.0);
                let start = (at - (at - v0) / span * next).clamp(0.0, 1.0 - next);
                self.p.view = [start, start + next];
            }
        }
        // (A double-click soon after another click counts as a triple one: for a point, all the same.)
        let on_point = if resp.double_clicked() || resp.triple_clicked() { pos.and_then(|p| self.line_at(p)) } else { None };
        if let (Some(LineHit::Point(id, k)), true) = (&on_point, self.tl.drag.is_none()) {
            // A point of a volume line: taken away.
            if let Some(i) = self.p.clip_index(id) {
                self.p.clips[i].vol_line.remove(*k);
                self.changed();
            }
        } else if resp.double_clicked() && self.tl.drag.is_none() && on_point.is_none() {
            if pos.is_some_and(|p| self.on_cue_edge(p)) {
                // The line under the strip of cues: back to its own height.
                self.settings.cue_h = None;
                self.settings_changed();
            } else {
                self.p.view = [0.0, 1.0];
            }
        }
    }

    fn timeline_draw(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        let dur = self.p.duration();
        let [v0, v1] = self.p.view;
        let w = rect.width();
        let h = rect.height();
        let top = rect.top();
        let mut mesh = Mesh::default();

        // Bands: the strip of cues (with the video's waveform), the rows of sounds, the ruler.
        // The rows scroll: they, and the sounds on them, are drawn only inside their part.
        let cue = self.tl.cue_h;
        let rows_rect = self.tl.rows_rect;
        let rows_painter = painter.with_clip_rect(rows_rect);
        let first = rows_rect.top() - self.tl.scroll_y;
        let mut bands = Mesh::default();
        // (Every other row that shows is shaded: a row left out has no height.)
        for (nth, (y, rh)) in self.tl.row_tops.iter().zip(&self.tl.row_heights).filter(|r| *r.1 > 0.0).enumerate() {
            if nth % 2 == 1 {
                bands.add_colored_rect(Rect::from_min_max(pos2(rect.left() + 1.0, first + y), pos2(rect.right() - 1.0, first + y + rh)), Color32::from_white_alpha(4));
            }
        }
        rows_painter.add(Shape::mesh(bands));
        // Rows chosen by hand say whose they are, under the sounds: the row's number and its groups.
        if self.p.rows > 0 {
            let font = egui::FontId::proportional(10.5);
            let labels = painter.with_clip_rect(Rect::from_min_max(rows_rect.min, pos2(rect.left() + (w * 0.5).min(360.0), rows_rect.bottom())));
            for (row, (y, rh)) in self.tl.row_tops.iter().zip(&self.tl.row_heights).enumerate() {
                if *rh <= 0.0 {
                    continue;
                }
                let mut names: Vec<&str> = self.p.groups.iter().filter(|g| !g.hidden && g.row.min(self.p.rows - 1) == row).map(|g| g.name.as_str()).collect();
                if self.p.row_of("") == row && self.p.clips.iter().any(|c| self.p.group(&c.group).is_none()) {
                    names.push("no group");
                }
                let text = format!("{}  {}", row + 1, names.join(", "));
                labels.text(pos2(rect.left() + 7.0, first + y + rh / 2.0), egui::Align2::LEFT_CENTER, text, font.clone(), theme::alpha(theme::FAINT, 0.75));
            }
        }
        mesh.add_colored_rect(Rect::from_min_max(pos2(rect.left() + 1.0, top + cue), pos2(rect.right() - 1.0, top + cue + 1.0)), theme::BORDER);
        mesh.add_colored_rect(Rect::from_min_max(pos2(rect.left() + 1.0, top + h - TICKS), pos2(rect.right() - 1.0, top + h - TICKS + 1.0)), theme::BORDER);

        // The video's own sound: impacts are easy to spot.
        if let Some(peaks) = &self.video_peaks {
            let n = peaks.len();
            let mid = top + cue * 0.58;
            let color = Color32::from_rgb(0x34, 0x3a, 0x46);
            for px in 0..w as usize {
                let b0 = ((v0 + (px as f64 / w as f64) * (v1 - v0)) * n as f64) as usize;
                let b1 = (((v0 + ((px + 1) as f64 / w as f64) * (v1 - v0)) * n as f64) as usize).max(b0 + 1);
                let m = peaks[b0.min(n)..b1.min(n)].iter().fold(0f32, |m, &v| m.max(v));
                let a = m * cue * 0.38;
                let x = rect.left() + px as f32;
                mesh.add_colored_rect(Rect::from_min_max(pos2(x, mid - a), pos2(x + 1.0, mid - a + (a * 2.0).max(1.0))), color);
            }
        }

        // In / Out: the range shaded here, its brackets drawn over the sounds further down.
        let m = self.p.mark;
        let mark_a = m.and_then(|m| m.in_ms).map(|ms| self.tl_x(rect, ms / 1000.0));
        let mark_b = m.and_then(|m| m.out_ms).map(|ms| self.tl_x(rect, ms / 1000.0));
        if let (Some(a), Some(b)) = (mark_a, mark_b) {
            mesh.add_colored_rect(Rect::from_min_max(pos2(a, top), pos2(b, top + h - TICKS)), Color32::from_rgba_unmultiplied(61, 214, 195, 41));
        }

        // Second ticks, thinned out so labels never collide.
        let visible = (v1 - v0) * dur;
        let step = [0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 300.0].into_iter().find(|s| visible / s <= 12.0).unwrap_or(600.0);
        let font = egui::FontId::monospace(10.5);
        let mut i = (v0 * dur / step).ceil() as i64;
        loop {
            let t = i as f64 * step;
            if t > v1 * dur {
                break;
            }
            let x = self.tl_x(rect, t);
            mesh.add_colored_rect(Rect::from_min_size(pos2(x, top + h - TICKS), vec2(1.0, 5.0)), theme::TICK);
            let label = if step < 1.0 { format!("{t:.1}") } else { let s = fmt_ms(t * 1000.0); s[..s.len() - 4].to_string() };
            painter.text(pos2(x + 4.0, top + h - TICKS + 1.5), egui::Align2::LEFT_TOP, label, font.clone(), theme::TICK);
            i += 1;
        }
        painter.add(Shape::mesh(std::mem::take(&mut mesh)));

        // Sounds: a block per file on the rows under the cue zone, in its group's colour.
        let name_font = |h: f32| egui::FontId::proportional((h - 1.0).min(11.0));
        for (id, b) in &self.tl.boxes {
            if b.bottom() < rows_rect.top() || b.top() > rows_rect.bottom() {
                continue; // scrolled out of sight
            }
            let Some(c) = self.p.clip(id) else { continue };
            let painter = &rows_painter;
            let g = self.p.group(&c.group);
            let alpha = if self.p.is_muted(c) { 0.35 } else { 1.0 };
            let base = g.map(|g| rgb(g.color)).unwrap_or(Color32::from_rgb(0x7b, 0x84, 0x94));
            painter.rect_filled(*b, 5.0, base.gamma_multiply(alpha));
            painter.rect_filled(Rect::from_min_size(b.min + vec2(3.0, 0.0), vec2((b.width() - 6.0).max(0.0), 1.0)), 0.0, Color32::from_white_alpha((70.0 * alpha) as u8));
            let mut m2 = Mesh::default();
            let dark = Color32::from_black_alpha((115.0 * alpha) as u8);
            let bh = b.height();
            // Turned down, the waveform shrinks with it: by its volume, and along its volume line.
            let (gain, half) = (c.gain(), bh / 2.0 - 2.0);
            let lined = c.has_line();
            // Only the kept part of the file's waveform, stretched over the block.
            let d = c.duration_ms();
            let (from, span) = if d > 0.0 { (c.trim_in_ms / d, c.kept_ms() / d) } else { (0.0, 1.0) };
            let np = c.sound.peaks.len();
            let x_start = b.left().max(rect.left() - 2.0);
            let mut px = ((x_start - b.left()) / 2.0).floor() * 2.0;
            while px < b.width() && b.left() + px <= rect.right() {
                let at = from + (px as f64 / b.width() as f64) * span; // how far into the file, 0..1
                let idx = ((at * np as f64) as usize).min(np - 1);
                let level = if lined { gain * c.line_gain_at(at * d) } else { gain };
                let a = c.sound.peaks[idx] * half * level.min(1.0) as f32;
                let x = b.left() + px;
                m2.add_colored_rect(Rect::from_min_max(pos2(x, b.center().y - a), pos2(x + 1.0, b.center().y - a + (a * 2.0).max(1.0))), dark);
                px += 2.0;
            }
            // A trimmed edge gets a bright bar, like a cut.
            let bright = Color32::from_white_alpha((191.0 * alpha) as u8);
            if c.trim_in_ms > 0.01 {
                m2.add_colored_rect(Rect::from_min_size(b.min, vec2(2.0, bh)), bright);
            }
            if c.trim_out_ms > 0.01 {
                m2.add_colored_rect(Rect::from_min_size(pos2(b.right() - 2.0, b.top()), vec2(2.0, bh)), bright);
            }
            painter.add(Shape::mesh(m2));
            // Fades: the corner above the ramp is shaded, with the ramp drawn as a line.
            let (fi, fo) = c.fades();
            let px_per_ms = b.width() / c.played_ms().max(1.0) as f32;
            for (edge, len) in [(b.left(), fi as f32 * px_per_ms), (b.right(), -(fo as f32) * px_per_ms)] {
                if len.abs() < 0.5 {
                    continue;
                }
                let tip = edge + len.signum() * len.abs().max(3.0); // always visible, even zoomed out
                painter.add(Shape::convex_polygon(vec![pos2(edge, b.top()), pos2(tip, b.top()), pos2(edge, b.bottom())], Color32::from_black_alpha(102), Stroke::NONE));
                painter.line_segment([pos2(edge, b.bottom()), pos2(tip, b.top())], Stroke::new(1.0, Color32::WHITE));
            }
            // The volume line: on every sound with Volume lines on (with its points, to drag);
            // otherwise only where one was drawn, faintly.
            let editing = self.tl.vol_mode;
            if (editing || lined) && b.width() >= 6.0 && bh >= 8.0 {
                let on_block = painter.with_clip_rect(b.intersect(rows_rect));
                let (f0, f1) = (c.trim_in_ms, d - c.trim_out_ms);
                let inside: Vec<(usize, Pos2)> = c.vol_line.iter().enumerate().filter(|(_, pt)| pt.ms >= f0 - 0.5 && pt.ms <= f1 + 0.5).map(|(k, pt)| (k, pos2(line_x(*b, c, pt.ms), line_y(*b, pt.gain)))).collect();
                let mut path = vec![pos2(b.left(), line_y(*b, c.line_gain_at(f0)))];
                path.extend(inside.iter().map(|x| x.1));
                path.push(pos2(b.right(), line_y(*b, c.line_gain_at(f1))));
                let strong = editing && (lined || self.p.is_selected(c));
                let (under, over) = if strong { (150, 255) } else if editing { (90, 170) } else { (70, 150) };
                on_block.add(Shape::line(path.clone(), Stroke::new(if editing { 3.5 } else { 2.5 }, Color32::from_black_alpha((under as f32 * alpha) as u8))));
                on_block.add(Shape::line(path, Stroke::new(if editing { 1.5 } else { 1.0 }, Color32::from_white_alpha((over as f32 * alpha) as u8))));
                if editing {
                    let held = match &self.tl.drag {
                        Some(Drag::VolPoint { id: held, index, .. }) if held == id => Some(*index),
                        _ => None,
                    };
                    for (k, q) in inside {
                        let on = held == Some(k);
                        on_block.circle_filled(q, if on { 5.0 } else { 4.0 }, Color32::from_black_alpha(170));
                        on_block.circle_filled(q, if on { 4.0 } else { 3.0 }, if on { TEAL } else { Color32::WHITE });
                    }
                }
            }
            if b.width() > 30.0 && bh >= 10.0 {
                // On a tall block the name sits at the top, clear of the waveform's middle (at the
                // bottom with Volume lines on: the line of a sound at its own volume is near the top).
                let y = if bh <= 38.0 { b.center().y } else if editing { b.bottom() - 9.0 } else { b.top() + 9.0 };
                painter.with_clip_rect(b.intersect(rows_rect)).text(pos2(b.left() + 5.0, y), egui::Align2::LEFT_CENTER, &c.name, name_font(bh), Color32::from_rgb(0x0b, 0x0c, 0x0e));
            }
            if self.p.is_selected(c) {
                painter.rect_stroke(b.expand(1.0), 6.0, Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Inside);
            } else {
                painter.rect_stroke(*b, 5.0, Stroke::new(1.0, Color32::from_black_alpha(90)), egui::StrokeKind::Inside);
            }
        }

        // Cues: a line through the sound rows too, to line sounds up with cues, and a flag on top.
        let mut cue_mesh = Mesh::default();
        for g in &self.p.groups {
            let active = self.p.active.as_deref() == Some(g.id.as_str());
            let color = rgb(g.color).gamma_multiply(if active { 1.0 } else { 0.45 });
            for (ci, c) in g.cues.iter().enumerate() {
                let cx = self.tl_x(rect, c.time_ms as f64 / 1000.0);
                if cx < rect.left() - 8.0 || cx > rect.right() + 8.0 {
                    continue;
                }
                let sel = self.p.selected_cue.as_ref().is_some_and(|(gid, i)| gid == &g.id && *i == ci);
                let lw = if sel { 3.0 } else { 2.0 };
                cue_mesh.add_colored_rect(Rect::from_min_size(pos2(cx - lw / 2.0, top), vec2(lw, h - TICKS)), color);
                let base = cue_mesh.vertices.len() as u32;
                for p in [pos2(cx, top), pos2(cx + 9.0, top), pos2(cx + 9.0, top + 7.0), pos2(cx, top + 12.0)] {
                    cue_mesh.colored_vertex(p, color);
                }
                cue_mesh.add_triangle(base, base + 1, base + 2);
                cue_mesh.add_triangle(base, base + 2, base + 3);
            }
        }
        let bottom = top + h - TICKS;
        if let Some(a) = mark_a {
            for r in [Rect::from_min_size(pos2(a - 1.0, top), vec2(2.0, h - TICKS)), Rect::from_min_size(pos2(a, top), vec2(7.0, 2.0)), Rect::from_min_size(pos2(a, bottom - 2.0), vec2(7.0, 2.0))] {
                cue_mesh.add_colored_rect(r, TEAL);
            }
        }
        if let Some(b) = mark_b {
            for r in [Rect::from_min_size(pos2(b - 1.0, top), vec2(2.0, h - TICKS)), Rect::from_min_size(pos2(b - 7.0, top), vec2(7.0, 2.0)), Rect::from_min_size(pos2(b - 7.0, bottom - 2.0), vec2(7.0, 2.0))] {
                cue_mesh.add_colored_rect(r, TEAL);
            }
        }
        painter.add(Shape::mesh(cue_mesh));

        // The bar that scrolls the rows, when they do not all fit.
        if let Some(thumb) = self.scroll_thumb() {
            let on = matches!(self.tl.drag, Some(Drag::RowScroll { .. })) || (self.tl.drag.is_none() && ui.ctx().pointer_hover_pos().is_some_and(|p| self.scroll_bar_at(p).is_some()));
            painter.rect_filled(Rect::from_min_max(pos2(rows_rect.right() - SCROLL_BAR, rows_rect.top() + 1.0), rows_rect.max), 0.0, Color32::from_black_alpha(70));
            painter.rect_filled(thumb, 3.0, if on { theme::DIM } else { theme::BORDER_HI });
        }

        if let Some(Drag::Box { a, b, live: true, .. }) = &self.tl.drag {
            let r = Rect::from_two_pos(*a, *b);
            painter.rect_filled(r, 0.0, Color32::from_white_alpha(20));
            painter.add(Shape::dashed_line(&[r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()], Stroke::new(1.0, Color32::from_white_alpha(180)), 4.0, 3.0));
        }

        let pill = |text: String, at: Pos2, color: Color32, fill: Color32| {
            let g = painter.layout_no_wrap(text, egui::FontId::monospace(11.0), color);
            let r = Rect::from_min_size(at, g.size() + vec2(10.0, 4.0));
            let r = r.translate(vec2((rect.right() - 2.0 - r.right()).min(0.0), 0.0));
            painter.rect_filled(r, 4.0, fill);
            painter.galley(r.min + vec2(5.0, 2.0), g, color);
        };
        if let (Some(a), Some(b), true) = (mark_a, mark_b, self.p.mark_done()) {
            pill(format!("{:.2} s", self.p.mark_len_s()), pos2(a + 4.0, top + 16.0), Color32::from_rgb(0x00, 0x23, 0x1f), TEAL);
            let _ = b;
        }

        // The volume at the point of a volume line that is held, or under the pointer.
        let point = match &self.tl.drag {
            Some(Drag::VolPoint { id, index, .. }) => Some((id.clone(), *index)),
            None => match ui.ctx().pointer_hover_pos().and_then(|p| self.line_at(p)) {
                Some(LineHit::Point(id, k)) => Some((id, k)),
                _ => None,
            },
            _ => None,
        };
        if let Some((id, k)) = point {
            let found = self.p.clip(&id).zip(self.tl.boxes.iter().find(|b| b.0 == id)).and_then(|(c, b)| c.vol_line.get(k).map(|pt| (pt.label(), pos2(line_x(b.1, c, pt.ms), line_y(b.1, pt.gain)))));
            if let Some((label, q)) = found {
                let y = if q.y - 24.0 >= rows_rect.top() { q.y - 24.0 } else { q.y + 10.0 };
                pill(label, pos2(q.x + 8.0, y), Color32::from_rgb(0x00, 0x23, 0x1f), TEAL);
            }
        }

        // Where the pointer is, while hovering.
        if self.tl.drag.is_none() {
            if let Some(p) = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p)) {
                let t = self.tl_time(rect, p.x);
                let f = self.p.frame_of(t).min(self.p.last_frame());
                painter.rect_filled(Rect::from_min_size(pos2(p.x - 0.5, top), vec2(1.0, h - TICKS)), 0.0, Color32::from_white_alpha(45));
                pill(format!("{} · f{}", fmt_ms(self.p.ms_of_frame(f)), self.p.shown(f)), pos2(p.x + 6.0, top + h - TICKS - 20.0), theme::TEXT, Color32::from_rgba_unmultiplied(20, 22, 27, 230));
            }
        }

        // The playhead: a line with a handle at the top.
        let px = self.tl_x(rect, self.cur_t);
        painter.rect_filled(Rect::from_min_size(pos2(px - 1.0, top), vec2(2.0, h - TICKS + 4.0)), 0.0, Color32::WHITE);
        painter.add(Shape::convex_polygon(
            vec![pos2(px - 6.0, top), pos2(px + 6.0, top), pos2(px + 6.0, top + 6.0), pos2(px, top + 12.0), pos2(px - 6.0, top + 6.0)],
            Color32::WHITE,
            Stroke::NONE,
        ));
    }
}
