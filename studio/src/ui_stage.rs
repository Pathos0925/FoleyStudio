//! The window's layout around the timeline: the header toolbar, the picture, the transport
//! bar, the Recent bar, the status bar and the keyboard shortcuts window.

use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, UiBuilder};

use crate::app::App;
use crate::model::*;
use crate::theme::{self, *};

impl App {
    // -------------------------------------------------------------- header

    pub fn header(&mut self, ui: &mut egui::Ui) {
        let compact = ui.available_width() < 1280.0;
        let style = ui.style().clone();
        ui.horizontal(|ui| {
            // The mark: the app's icon.
            let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
            match &self.logo {
                Some(tex) => {
                    ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    ui.painter().rect_filled(r, 8.0, TEAL);
                }
            }
            ui.label(RichText::new("FoleyStudio").font(theme::strong_font(15.5)));
            ui.add_space(6.0);
            self.video_chip(ui);
            self.blender_chip(ui);
            if self.blender_connected() && self.has_video() {
                let sending = self.live.busy;
                let b = egui::Button::new(theme::icon(I_EXPORT, 13.0).color(if sending { TEAL } else { DIM })).fill(RAISED).stroke(Stroke::new(1.0, BORDER)).min_size(vec2(30.0, 28.0));
                let tip = if sending { "Sending the speakers to Blender…" } else { "Send the speakers to Blender now (they are also sent by themselves after each change)" };
                if ui.add_enabled(!sending, b).on_hover_text(tip).clicked() {
                    self.push_live();
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let has = self.has_video();
                let n = self.p.clips.len();
                let label = if n > 0 { format!("Save for Blender · {n}") } else { "Save for Blender".into() };
                if ui.add_enabled(has, theme::primary_icon(I_EXPORT, &label, &style)).on_hover_text("A .foleyrec.zip of the sounds placed here, for File > Import > FoleyRec in Blender").clicked() {
                    self.save_project();
                }
                let tool = |ui: &mut egui::Ui, i: Icon, text: &str, enabled: bool, tip: &str| -> bool {
                    let b = if compact { egui::Button::new(theme::icon(i, 14.0)).fill(RAISED).stroke(Stroke::new(1.0, BORDER)).min_size(vec2(32.0, 28.0)) } else { theme::tool(i, text, &style) };
                    let tip = if compact { format!("{text}\n{tip}") } else { tip.to_string() };
                    ui.add_enabled(enabled, b).on_hover_text(tip).clicked()
                };
                let cues = self.p.cue_count();
                let label = if cues > 0 { format!("Save cues · {cues}") } else { "Save cues".into() };
                if tool(ui, I_FLAG, &label, has, "Cue file for the phone app (Import cues…)") {
                    self.save_cues();
                }
                if tool(ui, I_SAVE, "Save session", has, "Everything here (cues, sounds and their settings) in one file, to pick up later with Load… (Ctrl+S)") {
                    self.save_session();
                }
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                let on = self.palette.open;
                let pal = egui::Button::new(theme::icon_text(I_SPECTRUM, if compact { "" } else { "Palette" }, if on { TEAL } else { TEXT }, &style))
                    .fill(if on { theme::alpha(TEAL, 0.13) } else { RAISED })
                    .stroke(Stroke::new(1.0, if on { theme::alpha(TEAL, 0.6) } else { BORDER }));
                if ui.add(pal).on_hover_text("Sound palette: load a long recording, see it as a spectrogram and place parts of it on the timeline").clicked() {
                    self.show_palette(!on);
                }
                if tool(ui, I_OPEN, "Load…", true, "Load a session (.foleysession.zip), a cue file (.json), or a FoleyRec export (.zip) from the phone or saved here before") {
                    self.open_dialog("load");
                }
                if tool(ui, I_VIDEO, "Open video…", true, "Open the video to work on (or drop it on the window)") {
                    self.open_dialog("video");
                }
                if tool(ui, I_NEW, "New", true, "Start over with an empty editor: no video, cues, sounds or palette sounds (the Recent list stays)") {
                    self.new_session();
                }
                if ui.add(theme::icon_button(I_KEYBOARD, self.show_shortcuts, TEAL)).on_hover_text("Keyboard shortcuts (?)").clicked() {
                    self.show_shortcuts = !self.show_shortcuts;
                }
            });
        });
    }

    /// The open video's name, with its frame rate and first frame number; click to change those.
    fn video_chip(&mut self, ui: &mut egui::Ui) {
        if let Some(name) = self.pending_video_name() {
            ui.spinner();
            ui.label(theme::dim(format!("Opening {name}…")));
            return;
        }
        let Some(v) = self.p.video.clone() else { return };
        let mut job = egui::text::LayoutJob::default();
        let style = ui.style().clone();
        theme::icon(I_VIDEO, 12.0).color(DIM).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        let name: String = if v.name.chars().count() > 34 { v.name.chars().take(33).chain(['…']).collect() } else { v.name.clone() };
        RichText::new(format!("  {name}   ")).color(TEXT).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        let fps = if self.p.fps.fract() == 0.0 { format!("{}", self.p.fps) } else { format!("{:.3}", self.p.fps) };
        let base = if self.p.frame_base != 0 { format!(" · from {}", self.p.frame_base) } else { String::new() };
        RichText::new(format!("{fps} fps{base}  ")).color(DIM).size(12.5).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        theme::icon(I_DOWN, 9.0).color(FAINT).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        let r = ui.menu_button(job, |ui| {
            ui.set_min_width(260.0);
            ui.label(RichText::new(&v.name).font(theme::strong_font(14.0)));
            ui.label(theme::dim(format!("{} × {} · {}", v.width, v.height, fmt_ms(v.duration_s * 1000.0))).size(12.5));
            ui.separator();
            egui::Grid::new("video-settings").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Frame rate");
                let mut fps = self.p.fps;
                if ui.add(egui::DragValue::new(&mut fps).range(1.0..=480.0).speed(0.0).max_decimals(3).suffix(" fps")).changed() && fps != self.p.fps {
                    self.set_fps(fps);
                    self.changed();
                }
                ui.end_row();
                ui.label("First frame is").on_hover_text("The number of the video's first frame. Set it to match your render (Blender renders usually start at 1) and every frame number shown here is the Blender frame.");
                let mut base = self.p.frame_base;
                if ui.add(egui::DragValue::new(&mut base).speed(0.2)).changed() {
                    self.p.frame_base = base;
                    self.changed();
                }
                ui.end_row();
            });
            ui.add_space(2.0);
            ui.label(theme::dim("The frame rate is read from the file. “First frame is” makes every frame number match your render.").size(12.0));
        });
        r.response.on_hover_text("Frame rate and frame numbering");
    }

    /// The link to Blender: whether it is connected, and its settings.
    fn blender_chip(&mut self, ui: &mut egui::Ui) {
        let connected = self.blender_connected();
        let style = ui.style().clone();
        let mut job = egui::text::LayoutJob::default();
        let dot = if connected { TEAL } else if self.link_error.is_some() { RED } else { FAINT };
        RichText::new("● ").color(dot).size(11.0).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        RichText::new("Blender").color(if connected { TEXT } else { DIM }).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        let mode = if connected && self.settings.audio_in_blender { " · 3D" } else { "" };
        RichText::new(format!("{mode}  ")).color(TEAL).size(12.5).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        theme::icon(I_DOWN, 9.0).color(FAINT).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        let r = ui.menu_button(job, |ui| {
            ui.set_min_width(330.0);
            ui.set_max_width(360.0);
            if connected {
                let b = &self.blender;
                ui.label(RichText::new(b.file_label()).font(theme::strong_font(14.0)));
                let kind = if b.scrub_copy {
                    format!("SoundScrub scrub copy of {}", std::path::Path::new(&b.original).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                } else {
                    "Original file".to_string()
                };
                ui.label(theme::dim(format!("{kind} · scene “{}” · {} fps · frames {}–{}", b.scene, b.fps, b.frame_start, b.frame_end)).size(12.0));
                ui.label(theme::dim(format!("{} to attach to · {} in Blender", plural(b.targets.len(), "bone or object"), plural(b.speakers.len(), "speaker"))).size(12.0));
            } else if let Some(e) = &self.link_error {
                ui.label(RichText::new(format!("Cannot listen for Blender: {e}")).color(RED).size(12.5));
            } else {
                ui.label(RichText::new("Waiting for Blender").font(theme::strong_font(14.0)));
                ui.add(egui::Label::new(theme::dim(format!(
                    "In Blender: the FoleyRec tab of the 3D view's sidebar (N) › Sound Scrub › FoleyStudio › Connect. FoleyStudio listens on port {}.",
                    self.link.as_ref().map_or(self.settings.link_port, |l| l.port)
                )).size(12.5)).wrap());
            }
            ui.separator();
            ui.label(theme::caps("Sound plays in"));
            let here = theme::segmented(ui, self.settings.audio_in_blender, &[(false, "FoleyStudio", "FoleyStudio plays the sound; Blender is muted and follows the frame"), (true, "Blender, in 3D", "Blender plays FoleyStudio's speakers with its 3D sound (distance from the camera); FoleyStudio is silent and Play runs Blender's playback")]);
            if here != self.settings.audio_in_blender {
                self.set_audio_in_blender(here);
            }
            ui.add_space(4.0);
            let live = self.settings.live_speakers || self.settings.audio_in_blender;
            ui.add_enabled_ui(!self.settings.audio_in_blender, |ui| {
                if ui.add(theme::chip("Keep speakers in Blender up to date", live)).on_hover_text("Each sound (or mix) here is a speaker in Blender, attached to the bone or object it follows, and changes as you edit here. The sounds themselves are never changed: what Blender plays is rendered from them.").clicked() {
                    self.settings.live_speakers = !self.settings.live_speakers;
                    self.settings_changed();
                    if self.settings.live_speakers {
                        self.schedule_live(0);
                    }
                }
            });
            if let Some((n, _)) = &self.blender.applied {
                ui.label(theme::dim(format!("{} from FoleyStudio in Blender", plural(*n, "speaker"))).size(12.0));
            }
            ui.separator();
            egui::Grid::new("link-frames").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Video starts at frame").on_hover_text("The Blender frame showing the video's first frame (the same as “First frame is”)");
                let mut base = self.p.frame_base;
                if ui.add(egui::DragValue::new(&mut base).speed(0.2)).changed() {
                    self.p.frame_base = base;
                    self.synced_frame = -1;
                    self.changed();
                }
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(connected && self.has_video(), theme::tool(I_EXPORT, "Send now", &style)).on_hover_text("Send the speakers to Blender now").clicked() {
                    self.push_live();
                }
                if ui.add_enabled(connected, egui::Button::new("Remove from Blender")).on_hover_text("Delete FoleyStudio's speakers in Blender (Blender's own speakers stay) and stop keeping them up to date").clicked() {
                    self.clear_blender_speakers();
                }
                if ui.add_enabled(!self.live.sent.is_empty(), egui::Button::new("Clean up files")).on_hover_text("Delete sound files written for Blender this session that no speaker in Blender uses any more").clicked() {
                    let n = self.clean_live_files();
                    self.say(format!("Removed {}.", plural(n, "unused file")), false);
                }
                if connected && ui.add(egui::Button::new("Disconnect")).clicked() {
                    if let Some(l) = &self.link {
                        l.disconnect();
                    }
                }
            });
        });
        let tip = if connected {
            format!("Linked with Blender: {}{}", self.blender.file_label(), if self.settings.audio_in_blender { "\nSound plays in Blender, in 3D" } else { "" })
        } else {
            "Link with Blender (FoleyRec tab › Sound Scrub › FoleyStudio › Connect)".to_string()
        };
        r.response.on_hover_text(tip);
    }

    // -------------------------------------------------------------- the picture

    pub fn viewer(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 12.0, Color32::from_rgb(0x05, 0x05, 0x07));
        if let (Some(tex), true) = (self.video_texture(), self.has_video()) {
            let [w, h] = self.video_size();
            let (vw, vh) = self.p.video.as_ref().map(|v| (v.width as f32, v.height as f32)).filter(|(a, b)| *a > 0.0 && *b > 0.0).unwrap_or((w as f32, h as f32));
            let scale = (rect.width() / vw).min(rect.height() / vh);
            let r = Rect::from_center_size(rect.center(), vec2(vw * scale, vh * scale));
            painter.image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            if resp.clicked() {
                self.toggle_play();
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            // While playing slower than real time, say so in the corner.
            if self.playing && self.speed != 1.0 {
                let text = if self.speed == 0.5 { "½ speed" } else { "¼ speed" };
                let pos = rect.left_top() + vec2(14.0, 14.0);
                let g = painter.layout_no_wrap(text.into(), FontId::proportional(12.5), TEXT);
                painter.rect_filled(Rect::from_min_size(pos, g.size() + vec2(16.0, 8.0)), 99.0, Color32::from_black_alpha(160));
                painter.galley(pos + vec2(8.0, 4.0), g, TEXT);
            }
        } else if self.pending_video_name().is_some() {
            painter.text(rect.center(), Align2::CENTER_CENTER, "Opening…", FontId::proportional(15.0), DIM);
        } else if !self.has_video() {
            self.empty_state(ui, rect);
        }
        if self.files_hovering {
            painter.rect_filled(rect.shrink(6.0), 10.0, theme::alpha(TEAL, 0.07));
            painter.rect_stroke(rect.shrink(6.0), 10.0, Stroke::new(2.0, TEAL), egui::StrokeKind::Inside);
            painter.text(rect.center(), Align2::CENTER_CENTER, "Drop to open", theme::strong_font(18.0), TEAL);
        }
        self.toast(ui, rect);
    }

    /// No video yet: what to do first.
    fn empty_state(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let waiting = self.pending_session_video();
        let area = Rect::from_center_size(rect.center(), vec2(440.0_f32.min(rect.width() - 20.0), 230.0_f32.min(rect.height())));
        ui.scope_builder(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Center)), |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 32.0, RAISED);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, I_VIDEO.0, theme::icon_font(26.0), TEAL);
            ui.add_space(10.0);
            let title = match &waiting {
                Some(name) => format!("Now open {name}"),
                None => "Drop a video to start".to_string(),
            };
            ui.label(RichText::new(title).font(theme::strong_font(19.0)));
            ui.add_space(2.0);
            ui.label(theme::dim("Mark the moments that need a sound, and place sound files on the timeline. Files stay where they are; nothing is uploaded.").size(13.5));
            ui.add_space(12.0);
            let style = ui.style().clone();
            ui.horizontal(|ui| {
                // Centre the two buttons.
                let w = 300.0;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                if ui.add(theme::primary_icon(I_VIDEO, "Open video…", &style)).clicked() {
                    self.open_dialog("video");
                }
                if ui.add(theme::tool(I_OPEN, "Load session…", &style)).clicked() {
                    self.open_dialog("load");
                }
            });
        });
    }

    /// The message in the corner of the picture. Errors stay until dismissed or replaced; info fades.
    fn toast(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some(n) = &self.notice else { return };
        let (accent, ic) = if n.error { (RED, I_WARN) } else { (TEAL, I_INFO) };
        let age = n.at.elapsed().as_secs_f32();
        let fade_in = (age / 0.15).min(1.0);
        let left = 5.0 - age;
        let opacity = if n.error { fade_in } else { fade_in * (left / 0.4).clamp(0.0, 1.0) };
        if !n.error && left <= 0.0 {
            self.notice = None;
            return;
        }
        let text = notice_text(&n.text);
        let width = (rect.width() - 28.0).min(470.0);
        let area = Rect::from_min_size(pos2(rect.right() - 14.0 - width, rect.top() + 14.0), vec2(width, rect.height() - 28.0));
        let mut dismiss = false;
        ui.scope_builder(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)), |ui| {
            ui.set_opacity(opacity);
            let frame = egui::Frame::new()
                .fill(Color32::from_rgb(0x1b, 0x1e, 0x24))
                .stroke(Stroke::new(1.0, theme::alpha(accent, 0.55)))
                .corner_radius(10)
                .inner_margin(egui::Margin { left: 14, right: 8, top: 10, bottom: 10 })
                .shadow(egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(120) });
            frame.show(ui, |ui| {
                ui.set_width(width - 22.0);
                ui.horizontal_top(|ui| {
                    ui.label(theme::icon(ic, 15.0).color(accent));
                    ui.add(egui::Label::new(RichText::new(text).color(TEXT).size(13.5)).wrap());
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if ui.add(egui::Button::new(theme::icon(I_CLOSE, 10.0).color(DIM)).frame(false)).on_hover_text("Dismiss").clicked() {
                            dismiss = true;
                        }
                    });
                });
            });
        });
        if dismiss {
            self.notice = None;
        } else if !n.error {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        } else if fade_in < 1.0 {
            ui.ctx().request_repaint();
        }
    }

    // -------------------------------------------------------------- transport

    pub fn transport_bar(&mut self, ui: &mut egui::Ui) {
        let has = self.has_video();
        let style = ui.style().clone();
        let frame = egui::Frame::new().fill(SURFACE).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 6));
        frame.show(ui, |ui| {
            let full = ui.available_rect_before_wrap();
            let row = Rect::from_min_size(full.min, vec2(full.width(), 44.0));
            ui.allocate_rect(row, Sense::hover());

            // Left: where we are.
            ui.scope_builder(UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)), |ui| {
                let f = self.cur_frame();
                ui.label(RichText::new(fmt_ms(self.p.ms_of_frame(f))).font(FontId::monospace(22.0)).color(if has { TEXT } else { FAINT }));
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(theme::mono(format!("frame {}", self.p.shown(f))).color(DIM).size(12.0));
                    let total = if has { format!("of {}", fmt_ms(self.p.duration() * 1000.0)) } else { String::new() };
                    ui.label(theme::mono(total).color(FAINT).size(11.5));
                });
            });

            // Centre: the transport.
            let cluster = 232.0;
            let center = Rect::from_center_size(pos2(row.center().x - 60.0, row.center().y), vec2(cluster, row.height()));
            ui.scope_builder(UiBuilder::new().max_rect(center).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui.add_enabled_ui(has, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let step = |ui: &mut egui::Ui, i: Icon, label: &str, tip: &str| {
                        let mut job = egui::text::LayoutJob::default();
                        theme::icon(i, 11.0).color(DIM).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        RichText::new(label).size(11.5).color(DIM).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        ui.add(egui::Button::new(job).frame(false).min_size(vec2(38.0, 30.0))).on_hover_text(tip).clicked()
                    };
                    if step(ui, I_PREV, " 1s", "Back one second (Shift+←)") {
                        self.step_ms_by(-1000.0);
                    }
                    if step(ui, I_LEFT, " 1f", "Back one frame (←)") {
                        self.step_frames(-1);
                    }
                    // The play button: a teal disc.
                    let (r, resp) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::click());
                    let hovered = resp.hovered() && has;
                    let fill = if !has { RAISED } else if hovered { Color32::from_rgb(0x5c, 0xe3, 0xd2) } else { TEAL };
                    ui.painter().circle_filled(r.center(), 20.0, fill);
                    let ic = if self.playing { I_PAUSE } else { I_PLAY };
                    let nudge = if self.playing { 0.0 } else { 1.5 };
                    ui.painter().text(r.center() + vec2(nudge, 0.0), Align2::CENTER_CENTER, ic.0, theme::icon_font(16.0), if has { TEAL_INK } else { FAINT });
                    let tip = format!("Play / pause (Space)\nSound out: {}", self.engine.device_info());
                    if resp.on_hover_text(tip).clicked() {
                        self.toggle_play();
                    }
                    if step(ui, I_RIGHT, "1f ", "Forward one frame (→)") {
                        self.step_frames(1);
                    }
                    if step(ui, I_NEXT, "1s ", "Forward one second (Shift+→)") {
                        self.step_ms_by(1000.0);
                    }
                });
            });

            // Right: speed, In / Out, and adding.
            ui.scope_builder(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)), |ui| {
                if ui.add_enabled(has, theme::primary_icon(I_FLAG, "Cue", &style)).on_hover_text("Add a cue here to the highlighted group (M)").clicked() {
                    self.add_cue_here();
                }
                if ui.add_enabled(has, theme::tool(I_ADD, "Sound", &style)).on_hover_text("Place sound files at this frame, in the highlighted group (A)").clicked() {
                    self.open_dialog("sounds");
                }
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                ui.add_enabled_ui(has, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if let Some(m) = self.p.mark {
                        let len = if self.p.mark_done() { format!("{:.2} s", self.p.mark_len_s()) } else if m.in_ms.is_some() { "In set".into() } else { "Out set".into() };
                        let mut job = egui::text::LayoutJob::default();
                        RichText::new(format!("{len}  ")).color(TEAL).size(12.5).monospace().append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        theme::icon(I_CLOSE, 8.0).color(TEAL).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        let part = |label: &str, ms: Option<f64>| format!("{label} {}", ms.map(fmt_ms).unwrap_or_else(|| "–".into()));
                        let tip = format!("{} · {}\nClear In and Out (Esc)", part("In", m.in_ms), part("Out", m.out_ms));
                        let b = egui::Button::new(job).fill(theme::alpha(TEAL, 0.12)).stroke(Stroke::new(1.0, theme::alpha(TEAL, 0.5))).corner_radius(99);
                        if ui.add(b).on_hover_text(tip).clicked() {
                            self.clear_mark();
                        }
                    }
                    let out_on = self.p.mark.is_some_and(|m| m.out_ms.is_some());
                    if ui.add(theme::chip("Out", out_on)).on_hover_text("Mark Out at the end of this frame (O)").clicked() {
                        let ms = self.p.ms_of_frame(self.cur_frame() + 1);
                        self.p.set_mark(false, ms);
                        self.mark_changed(true);
                    }
                    let in_on = self.p.mark.is_some_and(|m| m.in_ms.is_some());
                    if ui.add(theme::chip("In", in_on)).on_hover_text("Mark In at this frame (I). Ctrl+Shift+drag on the timeline marks a range.").clicked() {
                        let ms = self.now_ms();
                        self.p.set_mark(true, ms);
                        self.mark_changed(false);
                    }
                });
                ui.add_space(4.0);
                let speed = theme::segmented(ui, self.speed, &[(1.0, "1×", "Full speed"), (0.5, "½", "Half speed"), (0.25, "¼", "Quarter speed")]);
                if speed != self.speed {
                    self.set_speed(speed);
                }
            });
        });
    }

    // -------------------------------------------------------------- Recent

    pub fn recent_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(theme::icon(I_HISTORY, 12.0).color(FAINT));
            ui.label(theme::caps("Recent"));
            let right_w = 456.0 + if self.p.rows > 0 { 92.0 } else { 70.0 };
            let avail = (ui.available_width() - right_w).max(80.0);
            let where_ = if self.settings.own_groups {
                " in a group of its own".to_string()
            } else {
                self.p.active_group().map(|g| format!(" in “{}”", g.name)).unwrap_or_default()
            };
            let mut place = None;
            let mut forget = None;
            egui::ScrollArea::horizontal().id_salt("recent").max_width(avail).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if self.settings.recent.is_empty() {
                        ui.label(RichText::new("Sound files you add show up here, to place again with a click.").color(FAINT).size(13.0));
                    }
                    for (i, r) in self.settings.recent.iter().enumerate() {
                        let resp = egui::Frame::new().fill(RAISED).stroke(Stroke::new(1.0, BORDER)).corner_radius(99).inner_margin(egui::Margin { left: 4, right: 2, top: 1, bottom: 1 }).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let mut text = egui::text::LayoutJob::default();
                            if i < 9 {
                                theme::kbd(&format!("⇧{}", i + 1)).append_to(&mut text, ui.style(), egui::FontSelection::Default, Align::Center);
                                RichText::new(" ").append_to(&mut text, ui.style(), egui::FontSelection::Default, Align::Center);
                            }
                            let name: String = if r.name.chars().count() > 22 { r.name.chars().take(21).chain(['…']).collect() } else { r.name.clone() };
                            RichText::new(name).size(13.0).append_to(&mut text, ui.style(), egui::FontSelection::Default, Align::Center);
                            let tip = format!("Place “{}” at this frame{where_}{}", r.name, if i < 9 { format!(" (Shift+{})", i + 1) } else { String::new() });
                            if ui.add(egui::Button::new(text).frame(false)).on_hover_text(tip).clicked() {
                                place = Some(i);
                            }
                            if ui.add(egui::Button::new(theme::icon(I_CLOSE, 8.0).color(FAINT)).frame(false)).on_hover_text("Take off this list").clicked() {
                                forget = Some(r.key.clone());
                            }
                        });
                        let _ = resp;
                    }
                });
            });
            if let Some(i) = place {
                self.place_recent(i);
            }
            if let Some(k) = forget {
                self.forget_recent(&k);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Undo and redo, at the end of the row, where they stay put (right to left: redo is added first).
                ui.spacing_mut().item_spacing.x = 0.0;
                let tip = "Redo: make the change last undone again (Ctrl+Y or Ctrl+Shift+Z)";
                if ui.add_enabled(self.history.can_redo(), theme::icon_button(I_REDO, false, TEAL)).on_hover_text(tip).on_disabled_hover_text("Nothing to redo (Ctrl+Y)").clicked() {
                    self.redo();
                }
                let tip = "Undo the last change to the cues, sounds, groups, rows or mix speakers (Ctrl+Z)";
                if ui.add_enabled(self.history.can_undo(), theme::icon_button(I_UNDO, false, TEAL)).on_hover_text(tip).on_disabled_hover_text("Nothing to undo (Ctrl+Z)").clicked() {
                    self.undo();
                }
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                if ui.add(theme::chip("Own groups", self.settings.own_groups)).on_hover_text("When on, each sound added (a file, a Recent sound or a palette pick) gets a new event group of its own, named after it, instead of going into the highlighted group").clicked() {
                    self.settings.own_groups = !self.settings.own_groups;
                    self.settings_changed();
                }
                let mut ms = self.settings.auto_fade_ms;
                if ui.add_enabled(self.settings.auto_fade_on, egui::DragValue::new(&mut ms).range(1.0..=1000.0).speed(0.5).max_decimals(0).suffix(" ms")).on_hover_text("Length of the fade Auto fade puts on a trimmed edge").changed() {
                    self.settings.auto_fade_ms = ms.round().clamp(1.0, 1000.0);
                    self.settings_changed();
                }
                if ui.add(theme::chip("Auto fade", self.settings.auto_fade_on)).on_hover_text("When on, trimming a sound by dragging its start or end edge also fades that end in or out, so the cut does not click").clicked() {
                    self.settings.auto_fade_on = !self.settings.auto_fade_on;
                    self.settings_changed();
                }
                let lines = self.tl.vol_mode;
                if ui.add(theme::chip("Volume lines", lines)).on_hover_text("Show each sound's volume line on the timeline, to shape its volume along its length: click the line to put a point on it, drag a point to set the volume there, double-click a point to take it away (V)").clicked() {
                    self.set_vol_mode(!lines);
                }
                self.rows_menu(ui);
            });
        });
    }

    // -------------------------------------------------------------- status bar

    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some((_, label)) = self.busy.first() {
                ui.add(egui::Spinner::new().size(12.0).color(TEAL));
                let more = if self.busy.len() > 1 { format!(" (+{})", self.busy.len() - 1) } else { String::new() };
                ui.label(RichText::new(format!("{label}…{more}")).size(12.0).color(DIM));
            } else if self.has_video() {
                let saved = if self.p.dirty { "Draft kept on this computer · not saved to a file yet" } else { "Saved" };
                ui.label(theme::icon(I_CHECK, 10.0).color(FAINT));
                ui.label(RichText::new(saved).size(12.0).color(FAINT));
            } else {
                ui.label(RichText::new("Ready").size(12.0).color(FAINT));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let ff = crate::ffmpeg::available();
                ui.label(RichText::new(if ff { "ffmpeg" } else { "ffmpeg missing" }).size(12.0).color(if ff { FAINT } else { RED }))
                    .on_hover_text(if ff { "Video is decoded with ffmpeg" } else { "Install ffmpeg (or put ffmpeg.exe and ffprobe.exe next to FoleyStudio.exe) to see video" });
                let mut job = egui::text::LayoutJob::default();
                theme::icon(I_VOLUME, 10.0).color(FAINT).append_to(&mut job, ui.style(), egui::FontSelection::Default, Align::Center);
                RichText::new(format!("  {}", self.engine.device_info())).size(12.0).color(FAINT).append_to(&mut job, ui.style(), egui::FontSelection::Default, Align::Center);
                ui.label(job);
                if self.has_video() {
                    ui.label(RichText::new(format!("{} · {}", plural(self.p.cue_count(), "cue"), plural(self.p.clips.len(), "sound"))).size(12.0).color(FAINT));
                }
            });
        });
    }

    // -------------------------------------------------------------- shortcuts

    pub fn shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let sections: [(&str, &[(&str, &str)]); 5] = [
            ("Playback", &[("Space", "Play / pause"), ("← →", "One frame back / forward"), ("Shift ← →", "One second back / forward"), ("[  ]", "Previous / next cue")]),
            ("Marking", &[("M", "Cue on this frame"), ("1 – 9", "Highlight an event group"), ("I  O", "Mark In / Out"), ("Esc", "Clear In and Out, or the selection")]),
            ("Sounds", &[("A", "Add sound files here"), ("Shift 1 – 9", "Place a Recent sound here"), ("Ctrl A", "Select every sound"), ("Ctrl C / X / V", "Copy, cut, paste at this frame"), ("S", "Cut the selected sounds in two at the playhead"), ("Shift Del", "Take In–Out out of the selected sounds"), ("V", "Volume lines on the timeline"), ("Del", "Remove the selected sounds or cue"), ("Ctrl Z / Y", "Undo / redo")]),
            ("Palette", &[("P", "Preview the pick"), ("Shift Space", "Play / pause the recording from the palette's playhead"), ("Right drag", "Slide the palette's playhead and hear it"), ("Enter", "Place the pick (or fill In–Out)"), ("Alt 1 – 9", "Switch palette sound")]),
            ("Mouse", &[("Click / drag", "Scrub the timeline (either button; the right one over sounds too)"), ("Drag a block", "Move a sound (whole frames)"), ("Drag an edge", "Trim a sound"), ("Click a volume line", "Put a point on it (drag: the volume there; double-click: take it away)"), ("Shift drag", "A box that selects the sounds it touches"), ("Ctrl click / drag", "Add sounds to the selection (a click also takes one out)"), ("Ctrl Shift drag", "Mark an In–Out range"), ("Wheel", "Zoom (Shift: pan)"), ("Ctrl wheel", "Scroll the rows up and down"), ("Alt wheel", "Taller / lower rows"), ("Middle / Alt drag", "Pan, and scroll the rows"), ("Double-click", "Show the whole video"), ("Drag a grip", "Size the timeline or the palette")]),
        ];
        let mut open = true;
        egui::Window::new(RichText::new("Keyboard shortcuts").font(theme::strong_font(16.0)))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.columns(2, |cols| {
                    for (i, (title, keys)) in sections.iter().enumerate() {
                        let ui = &mut cols[if i < 2 || i == 3 { 0 } else { 1 }];
                        ui.label(theme::caps(title));
                        egui::Grid::new(("keys", i)).num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
                            for (k, what) in keys.iter() {
                                ui.label(theme::kbd(k).size(12.0).color(TEXT));
                                ui.label(RichText::new(*what).size(13.0).color(DIM));
                                ui.end_row();
                            }
                        });
                        ui.add_space(10.0);
                    }
                });
                ui.label(RichText::new("Sound files can be dropped anywhere; on the palette they load into it.").size(12.5).color(FAINT));
            });
        if !open {
            self.show_shortcuts = false;
        }
    }
}

/// Notices are written with a little HTML (as in the web editor): shown as plain text.
pub fn notice_text(text: &str) -> String {
    text.replace("<br>", "\n").replace("<code>", "").replace("</code>", "").replace("<b>", "").replace("</b>", "")
}
