//! The timeline: the video's waveform, cues, sounds as blocks on rows, In / Out, the playhead.
//! The rows are made as sounds overlap, or there are as many as chosen with each group on its own
//! (the Rows menu, `App::rows_menu`).
//! Click or drag to scrub, drag a sound to move it, drag its edge to trim, Ctrl+click or a
//! Ctrl+drag box to select several, Shift+drag to mark a range, scroll to zoom, middle-drag,
//! Alt+drag or Shift+scroll to pan, double-click to see everything.

use eframe::egui::{self, pos2, vec2, Align, Color32, CursorIcon, Mesh, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke};

use crate::app::App;
use crate::model::*;
use crate::theme::{self, rgb, TEAL};

pub const CUE_ZONE: f32 = 82.0;
pub const LANE: f32 = 26.0;
pub const TICKS: f32 = 14.0;

#[derive(Clone, Copy, PartialEq)]
enum ClipPart {
    Body,
    Start,
    End,
}

enum Drag {
    Pan { x0: f32, view0: [f64; 2] },
    Scrub,
    /// Shift+drag: an In–Out range from the frame boundary where it began.
    Range { anchor: i64 },
    /// An In or Out bracket being dragged.
    MarkEdge { is_in: bool },
    Clip { id: String, part: ClipPart, grab_s: f64, from: (f64, f64, f64), moved: bool, group: Option<Vec<(String, i64)>> },
    Box { a: Pos2, b: Pos2, base: Vec<String> },
}

pub struct TimelineState {
    drag: Option<Drag>,
    /// Where each sound was drawn, for clicking and dragging.
    boxes: Vec<(String, Rect)>,
    /// Where the timeline was drawn last.
    pub rect: Rect,
}

impl Default for TimelineState {
    fn default() -> Self {
        TimelineState { drag: None, boxes: Vec::new(), rect: Rect::NOTHING }
    }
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
            "Each group's sounds are on the row chosen here. Sounds that overlap on a row share its height.".to_string()
        };
        ui.with_layout(egui::Layout::top_down(Align::Min), |ui| ui.add(egui::Label::new(theme::dim(about).size(12.0)).wrap()));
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
        let mut chosen = None;
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
            match color {
                Some(c) => ui.painter().circle_filled(dot.center(), 4.5, c),
                None => ui.painter().circle_stroke(dot.center(), 4.0, Stroke::new(1.0, theme::FAINT)),
            };
            let w = (ui.available_width() - picker_w - ui.spacing().item_spacing.x).max(40.0);
            let text = RichText::new(if name.trim().is_empty() { "Group" } else { name.as_str() }).size(13.0).color(if gi.is_some() { theme::TEXT } else { theme::DIM });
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

    fn compute_boxes(&mut self, rect: Rect) {
        let (places, _) = self.p.clip_places();
        let mut boxes = Vec::with_capacity(self.p.clips.len());
        for c in &self.p.clips {
            let x0 = self.tl_x(rect, c.start_ms / 1000.0);
            let x1 = self.tl_x(rect, c.end_ms() / 1000.0);
            if x1 < rect.left() || x0 > rect.right() {
                continue;
            }
            // Sounds overlapping on a row share its height, a strip each with a pixel between.
            let at = places.get(&c.id).copied().unwrap_or(Place { row: 0, strip: 0, strips: 1 });
            let h = (LANE - 4.0 - (at.strips - 1) as f32) / at.strips as f32;
            let y = rect.top() + CUE_ZONE + at.row as f32 * LANE + 2.0 + at.strip as f32 * (h + 1.0);
            let w = (x1 - x0).max(4.0);
            boxes.push((c.id.clone(), Rect::from_min_size(pos2(x0, y), vec2(w, h))));
        }
        self.tl.boxes = boxes;
    }

    pub fn timeline(&mut self, ui: &mut egui::Ui) {
        let (_, count) = self.p.clip_places();
        let height = CUE_ZONE + count as f32 * LANE + TICKS;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        ui.painter().rect_filled(rect, 10.0, theme::SURFACE);
        ui.painter().rect_stroke(rect, 10.0, Stroke::new(1.0, theme::BORDER), egui::StrokeKind::Inside);
        self.tl.rect = rect;
        if !self.has_video() || self.p.duration() <= 0.0 {
            return;
        }
        self.compute_boxes(rect);
        self.timeline_input(ui, rect, &resp);
        self.compute_boxes(rect);
        self.timeline_draw(ui, rect);
    }

    fn timeline_input(&mut self, ui: &mut egui::Ui, rect: Rect, resp: &egui::Response) {
        let ctx = ui.ctx().clone();
        let (pos, pressed_primary, pressed_middle, down, released, mods, wheel) = ctx.input(|i| {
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
                i.pointer.any_down(),
                i.pointer.any_released(),
                i.modifiers,
                wheel,
            )
        });
        let over = pos.is_some_and(|p| rect.contains(p)) && resp.hovered();

        // Pressing: decide what this drag will do.
        if over && self.tl.drag.is_none() && (pressed_primary || pressed_middle) {
            let p = pos.unwrap();
            if pressed_middle || mods.alt {
                self.tl.drag = Some(Drag::Pan { x0: p.x, view0: self.p.view });
            } else {
                self.pause();
                let ctrl = mods.ctrl || mods.command;
                if mods.shift {
                    // Shift+drag marks an In / Out range on frame boundaries (a plain Shift+click leaves it alone).
                    self.tl.drag = Some(Drag::Range { anchor: (self.tl_time(rect, p.x) * self.p.fps).round() as i64 });
                } else if let Some(is_in) = self.mark_edge_at(rect, p.x) {
                    self.tl.drag = Some(Drag::MarkEdge { is_in });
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
                    self.tl.drag = Some(Drag::Box { a: p, b: p, base: self.p.selected_clips() });
                } else {
                    let dur = self.p.duration();
                    let [v0, v1] = self.p.view;
                    let near = if p.y - rect.top() > CUE_ZONE {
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
                Some(Drag::Pan { x0, view0 }) => {
                    let span = view0[1] - view0[0];
                    self.pan_to(view0[0] - ((p.x - x0) / rect.width()) as f64 * span, span);
                    self.tl.drag = Some(Drag::Pan { x0, view0 });
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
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
                Some(Drag::Box { a, base, .. }) => {
                    let b = p;
                    let r = Rect::from_two_pos(a, b);
                    let mut ids = base.clone();
                    for (id, bx) in &self.tl.boxes {
                        if bx.intersects(r) && !ids.contains(id) {
                            ids.push(id.clone());
                        }
                    }
                    self.p.select_clips(&ids);
                    self.tl.drag = Some(Drag::Box { a, b, base });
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
                Some(Drag::Range { .. }) | Some(Drag::MarkEdge { .. }) => {}
                _ => {}
            }
        }

        // Hovering: show where an edge can be grabbed to trim.
        if self.tl.drag.is_none() && over {
            let p = pos.unwrap();
            if self.mark_edge_at(rect, p.x).is_some() || self.clip_at(p).is_some_and(|h| h.1 != ClipPart::Body) {
                ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
        }

        // Scroll to zoom; Shift+scroll or a sideways swipe pans.
        if over {
            for (unit, delta, m) in wheel {
                let k = match unit {
                    egui::MouseWheelUnit::Point => 1.0,
                    egui::MouseWheelUnit::Line => 40.0,
                    egui::MouseWheelUnit::Page => rect.width(),
                };
                let (dx, dy) = (-delta.x * k, -delta.y * k);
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
        if resp.double_clicked() && self.tl.drag.is_none() {
            self.p.view = [0.0, 1.0];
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

        // Bands: the cue zone (with the video's waveform), the rows of sounds, the ruler.
        let lanes = ((h - CUE_ZONE - TICKS) / LANE).round() as usize;
        for l in 0..lanes {
            if l % 2 == 1 {
                let y = top + CUE_ZONE + l as f32 * LANE;
                mesh.add_colored_rect(Rect::from_min_max(pos2(rect.left() + 1.0, y), pos2(rect.right() - 1.0, y + LANE)), Color32::from_white_alpha(4));
            }
        }
        // Rows chosen by hand say whose they are, under the sounds: the row's number and its groups.
        if self.p.rows > 0 {
            let font = egui::FontId::proportional(10.5);
            for row in 0..self.p.rows {
                let mut names: Vec<&str> = self.p.groups.iter().filter(|g| g.row.min(self.p.rows - 1) == row).map(|g| g.name.as_str()).collect();
                if self.p.row_of("") == row && self.p.clips.iter().any(|c| self.p.group(&c.group).is_none()) {
                    names.push("no group");
                }
                let text = format!("{}  {}", row + 1, names.join(", "));
                let at = pos2(rect.left() + 7.0, top + CUE_ZONE + (row as f32 + 0.5) * LANE);
                painter.with_clip_rect(Rect::from_min_max(rect.min, pos2(rect.left() + (w * 0.5).min(360.0), rect.bottom()))).text(at, egui::Align2::LEFT_CENTER, text, font.clone(), theme::alpha(theme::FAINT, 0.75));
            }
        }
        mesh.add_colored_rect(Rect::from_min_max(pos2(rect.left() + 1.0, top + CUE_ZONE), pos2(rect.right() - 1.0, top + CUE_ZONE + 1.0)), theme::BORDER);
        mesh.add_colored_rect(Rect::from_min_max(pos2(rect.left() + 1.0, top + h - TICKS), pos2(rect.right() - 1.0, top + h - TICKS + 1.0)), theme::BORDER);

        // The video's own sound: impacts are easy to spot.
        if let Some(peaks) = &self.video_peaks {
            let n = peaks.len();
            let mid = top + CUE_ZONE * 0.58;
            let color = Color32::from_rgb(0x34, 0x3a, 0x46);
            for px in 0..w as usize {
                let b0 = ((v0 + (px as f64 / w as f64) * (v1 - v0)) * n as f64) as usize;
                let b1 = (((v0 + ((px + 1) as f64 / w as f64) * (v1 - v0)) * n as f64) as usize).max(b0 + 1);
                let m = peaks[b0.min(n)..b1.min(n)].iter().fold(0f32, |m, &v| m.max(v));
                let a = m * CUE_ZONE * 0.38;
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
            let Some(c) = self.p.clip(id) else { continue };
            let g = self.p.group(&c.group);
            let alpha = if self.p.is_muted(c) { 0.35 } else { 1.0 };
            let base = g.map(|g| rgb(g.color)).unwrap_or(Color32::from_rgb(0x7b, 0x84, 0x94));
            painter.rect_filled(*b, 5.0, base.gamma_multiply(alpha));
            painter.rect_filled(Rect::from_min_size(b.min + vec2(3.0, 0.0), vec2((b.width() - 6.0).max(0.0), 1.0)), 0.0, Color32::from_white_alpha((70.0 * alpha) as u8));
            let mut m2 = Mesh::default();
            let dark = Color32::from_black_alpha((115.0 * alpha) as u8);
            let bh = b.height();
            let scale = (c.gain().min(1.0) as f32) * (bh / 2.0 - 2.0); // turned down: the waveform shrinks with it
            // Only the kept part of the file's waveform, stretched over the block.
            let d = c.duration_ms();
            let (from, span) = if d > 0.0 { (c.trim_in_ms / d, c.kept_ms() / d) } else { (0.0, 1.0) };
            let np = c.sound.peaks.len();
            let x_start = b.left().max(rect.left() - 2.0);
            let mut px = ((x_start - b.left()) / 2.0).floor() * 2.0;
            while px < b.width() && b.left() + px <= rect.right() {
                let idx = (((from + (px as f64 / b.width() as f64) * span) * np as f64) as usize).min(np - 1);
                let a = c.sound.peaks[idx] * scale;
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
            if b.width() > 30.0 && bh >= 10.0 {
                painter.with_clip_rect(b.intersect(rect)).text(pos2(b.left() + 5.0, b.center().y), egui::Align2::LEFT_CENTER, &c.name, name_font(bh), Color32::from_rgb(0x0b, 0x0c, 0x0e));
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

        if let Some(Drag::Box { a, b, .. }) = &self.tl.drag {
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
