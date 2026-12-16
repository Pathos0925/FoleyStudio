//! The side panel: event groups (with the highlighted group's cues) and the Sounds list. Each
//! sound is one compact row; the selected one opens an inspector with all its settings.

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke};

use crate::app::App;
use crate::model::*;
use crate::theme::{self, *};

/// What a click in the panel asks for, done after drawing (the lists are borrowed while drawn).
enum Act {
    Activate(usize),
    DeleteGroup(usize),
    GoCue(usize, usize),
    MoveCue(usize, usize, i64),
    RemoveCue(usize, usize),
    AddCue,
    GoClip(String),
    Select(String),
    Toggle(String),
    Nudge(String, i64),
    Here(String),
    Untrim(String),
    /// Cut the sound in two at the playhead; take In–Out out of it.
    Split(String),
    CutRange(String),
    /// Volume lines on the timeline, on or off; a sound's line taken away.
    VolMode(bool),
    ClearLine(String),
    RemoveClip(String),
    NewGroupFor(String),
    NewBusFor(usize),
    AddBus,
    DeleteBus(String),
    ToggleLink,
    /// A group was hidden or shown again.
    Hid(usize),
    Changed,
    Edited,
}

const NEW_GROUP: &str = "+new";
const ROW_H: f32 = 34.0;
const NEW_BUS: &str = "+newbus";

/// Picks what a speaker follows in Blender: a bone or an object from the connected Blender, or
/// nothing. `inherit` names what "nothing chosen" means here (a group's choice), if anything.
/// Returns whether the choice changed.
pub fn attach_picker(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, current: &mut Option<Attach>, inherit: Option<String>, targets: &[Attach], connected: bool) -> bool {
    let id = ui.make_persistent_id(("attach", salt));
    let none_label = match &inherit {
        Some(i) => format!("On its group's empty (follows {i})"),
        None => "Nothing (in front of the camera)".to_string(),
    };
    let shown = current.as_ref().map(|a| a.label()).unwrap_or_else(|| match &inherit {
        Some(i) => format!("Group's empty ({i})"),
        None => "Nothing".into(),
    });
    let mut changed = false;
    let width = (ui.available_width() - 8.0).max(80.0);
    egui::ComboBox::from_id_salt(id).width(width).height(320.0).selected_text(RichText::new(shown).color(if current.is_some() { TEXT } else { DIM })).show_ui(ui, |ui| {
        ui.set_min_width(width);
        let mut filter: String = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        let r = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Search bones and objects").desired_width(f32::INFINITY));
        if !r.has_focus() && filter.is_empty() {
            r.request_focus();
        }
        ui.data_mut(|d| d.insert_temp(id, filter.clone()));
        if ui.selectable_label(current.is_none(), none_label).clicked() {
            *current = None;
            changed = true;
        }
        if !connected && targets.is_empty() {
            ui.label(RichText::new("Connect Blender (FoleyRec tab › Sound Scrub › FoleyStudio) to choose a bone or object.").size(12.0).color(FAINT));
        }
        let f = filter.to_lowercase();
        let mut shown_n = 0;
        let mut last_object = String::new();
        for t in targets.iter().filter(|t| f.is_empty() || t.label().to_lowercase().contains(&f)) {
            shown_n += 1;
            if shown_n > 300 {
                ui.label(RichText::new("More… type to narrow it down").size(12.0).color(FAINT));
                break;
            }
            if !t.bone.is_empty() && t.object != last_object {
                ui.label(theme::caps(&t.object));
                last_object = t.object.clone();
            }
            let label = if t.bone.is_empty() { format!("◆ {}", t.object) } else { format!("    {}", t.bone) };
            if ui.selectable_label(current.as_ref() == Some(t), label).clicked() {
                *current = Some(t.clone());
                changed = true;
            }
        }
        if let Some(c) = current.as_ref().filter(|c| !targets.contains(c)) {
            ui.label(RichText::new(format!("{} is not in this Blender scene", c.label())).size(12.0).color(AMBER));
        }
    });
    changed
}

/// A section heading: caps title, a count, and a + button on the right. Returns whether + was clicked.
fn section(ui: &mut egui::Ui, title: &str, count: Option<String>, add_tip: &str, enabled: bool) -> bool {
    section_with(ui, title, count, add_tip, enabled, |_| {})
}

/// `section`, with more beside the + button: `more` lays it out from the right, in the room left.
fn section_with(ui: &mut egui::Ui, title: &str, count: Option<String>, add_tip: &str, enabled: bool, more: impl FnOnce(&mut egui::Ui)) -> bool {
    let mut add = false;
    ui.horizontal(|ui| {
        ui.label(theme::caps(title));
        if let Some(c) = count {
            ui.label(RichText::new(c).size(11.5).color(FAINT));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            add = ui.add_enabled(enabled, theme::icon_button(I_ADD, false, TEAL)).on_hover_text(add_tip).clicked();
            more(ui);
        });
    });
    add
}

/// A small icon button that turns red on hover (for deleting).
fn delete_button(ui: &mut egui::Ui, tip: &str) -> bool {
    let r = ui.add(egui::Button::new(theme::icon(I_DELETE, 12.0).color(FAINT)).frame(false).min_size(vec2(24.0, 24.0)));
    if r.hovered() {
        ui.painter().text(r.rect.center(), Align2::CENTER_CENTER, I_DELETE.0, theme::icon_font(12.0), RED);
    }
    r.on_hover_text(tip).clicked()
}

impl App {
    pub fn side_panel(&mut self, ui: &mut egui::Ui) {
        let mut acts: Vec<Act> = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
            let width = ui.available_width();
            ui.set_width(width);
            ui.set_max_width(width);
            let origin = ui.min_rect().top();
            egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 12 }).show(ui, |ui| {
                let has = self.has_video();
                if section(ui, "Event groups", has.then(|| self.p.groups.len().to_string()), "Add an event group", has) {
                    self.p.add_group(None);
                    self.changed();
                }
                if !has {
                    ui.label(RichText::new("Open a video to start.").color(FAINT));
                } else if self.p.groups.is_empty() {
                    ui.label(RichText::new("No groups. Add one to start marking.").color(FAINT));
                }
                ui.spacing_mut().item_spacing.y = 6.0;
                for gi in 0..self.p.groups.len() {
                    self.group_card(ui, gi, &mut acts);
                }
                ui.add_space(14.0);
                self.bus_section(ui, &mut acts);
                ui.add_space(14.0);
                let many = self.p.selected_clips().len();
                // Sounds of hidden groups are left out (as on the timeline), unless selected (so the inspector still opens).
                let listed = |p: &Project, c: &Clip| !p.group(&c.group).is_some_and(|g| g.hidden) || p.is_selected(c);
                let hidden = self.p.clips.iter().filter(|c| !listed(&self.p, c)).count();
                let count = has.then(|| {
                    let mut t = self.p.clips.len().to_string();
                    if many > 1 {
                        t += &format!(" · {many} selected");
                    }
                    if hidden > 0 {
                        t += &format!(" · {hidden} hidden");
                    }
                    t
                });
                if section_with(ui, "Sounds", count, "Add sound files at this frame (A)", has, |ui| self.mix_menu(ui)) {
                    self.open_dialog("sounds");
                }
                if has && self.p.clips.is_empty() {
                    ui.add(egui::Label::new(RichText::new("No sounds yet. Park on a frame and press A, drop sound files on the window, or place a part from the palette.").color(FAINT)).wrap());
                }
                if hidden > 0 && hidden == self.p.clips.len() {
                    ui.add(egui::Label::new(RichText::new("Every sound is in a hidden group. Click a group's eye button to show its sounds again.").color(FAINT)).wrap());
                }
                let mut order: Vec<usize> = (0..self.p.clips.len()).filter(|&i| listed(&self.p, &self.p.clips[i])).collect();
                order.sort_by(|&a, &b| self.p.clips[a].start_ms.total_cmp(&self.p.clips[b].start_ms));
                ui.spacing_mut().item_spacing.y = 4.0;
                let spacing = ui.spacing().item_spacing.y;
                for i in order {
                    let id = self.p.clips[i].id.clone();
                    let open = self.p.selected_clip.as_deref() == Some(id.as_str());
                    let h = if open { self.clip_heights.get(&id).copied().unwrap_or(260.0) } else { ROW_H };
                    let y = ui.cursor().top() - origin;
                    // Only the rows in view are built; the rest just take their room.
                    if y + h < viewport.top() - 300.0 || y > viewport.bottom() + 300.0 {
                        ui.add_space(h + spacing);
                        continue;
                    }
                    let top = ui.cursor().top();
                    self.clip_row(ui, i, open, &mut acts);
                    if open {
                        self.clip_heights.insert(id, ui.cursor().top() - top - spacing);
                    }
                }
                if self.blender_connected() {
                    ui.add_space(14.0);
                    self.blender_section(ui);
                }
            });
        });
        self.apply_acts(acts);
    }

    /// “Mix to WAV”, beside the Sounds heading: everything that plays, in one sound file for any
    /// other program. (Not in the header: that is full at the window's first size.)
    fn mix_menu(&mut self, ui: &mut egui::Ui) {
        let style = ui.style().clone();
        let mixing = self.mixing();
        // Its name is left off where the heading leaves no room for it.
        let named = ui.available_width() >= 136.0;
        let mut job = egui::text::LayoutJob::default();
        theme::icon(I_MIX, 12.0).color(DIM).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        RichText::new(if named { "  Mix to WAV  " } else { "  " }).color(DIM).size(13.0).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        theme::icon(I_DOWN, 9.0).color(FAINT).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
        let button = egui::Button::new(job).fill(RAISED).stroke(Stroke::new(1.0, BORDER)).corner_radius(99);
        let resp = ui.add_enabled(self.has_video() && !mixing, button);
        // Stays open while the choices are made; “Save WAV…” closes it.
        egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_END).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_min_width(330.0);
            ui.set_max_width(330.0);
            ui.label(RichText::new("Mix to WAV").font(theme::strong_font(14.0)));
            ui.add(egui::Label::new(theme::dim("Every sound that plays, mixed into one WAV file exactly as you hear it here. The file starts where the video starts, so it lines up with it in any other program. Muted sounds are left out.").size(12.5)).wrap());
            ui.separator();
            ui.label(theme::caps("Format"));
            let bits = theme::segmented(
                ui,
                if matches!(self.settings.mix_bits, 16 | 32) { self.settings.mix_bits } else { 24 },
                &[
                    (16, "16-bit", "The smallest file, and one anything plays. Sounds that add up past full scale are clipped there."),
                    (24, "24-bit", "For editing programs. Sounds that add up past full scale are clipped there."),
                    (32, "32-bit float", "Nothing is clipped, however loud the sounds add up. Editing programs read it; some players do not."),
                ],
            );
            if bits != self.settings.mix_bits {
                self.settings.mix_bits = bits;
                self.settings_changed();
            }
            ui.add_space(4.0);
            let has_sound = self.video_audio.is_some();
            let with = self.settings.mix_video_sound && has_sound;
            let tip = if has_sound { "Put the video's own sound into the mix too, as you hear it under the sounds here" } else { "This video has no sound of its own" };
            if ui.add_enabled(has_sound, theme::chip("With the video's own sound", with)).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                self.settings.mix_video_sound = !with;
                self.settings_changed();
            }
            ui.add_space(6.0);
            if ui.add(theme::primary_icon(I_SAVE, "Save WAV…", &style)).clicked() {
                ui.close();
                self.save_mix();
            }
        });
        let tip = if mixing { "Writing the mix…" } else { "Mix to WAV: one sound file of every sound placed here, mixed as you hear it" };
        resp.on_hover_text(tip).on_disabled_hover_text(tip);
    }

    /// Mix speakers: groups routed to one are mixed (here, nothing is changed) onto one speaker.
    fn bus_section(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let has = self.has_video();
        if section(ui, "Mix speakers", has.then(|| self.p.buses.len().to_string()), "Add a mix speaker: groups routed to it play as one sound on one speaker in Blender", has) {
            acts.push(Act::AddBus);
        }
        if has && self.p.buses.is_empty() {
            ui.add(egui::Label::new(RichText::new("Mix several groups onto one speaker in Blender, without changing the sounds: add one here, then choose it as a group's Speaker.").size(12.5).color(FAINT)).wrap());
        }
        let targets = self.blender.targets.clone();
        let connected = self.blender_connected();
        for bi in 0..self.p.buses.len() {
            let members: Vec<String> = self.p.groups.iter().filter(|g| g.bus == self.p.buses[bi].id).map(|g| g.name.clone()).collect();
            let sounds = self.p.clips.iter().filter(|c| self.p.group(&c.group).is_some_and(|g| g.bus == self.p.buses[bi].id)).count();
            let b = &mut self.p.buses[bi];
            egui::Frame::new().fill(SURFACE).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(egui::Margin { left: 10, right: 6, top: 5, bottom: 6 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(theme::icon(I_MIX, 12.0).color(TEAL));
                    if ui.add(egui::TextEdit::singleline(&mut b.name).desired_width((ui.available_width() - 70.0).max(60.0)).font(theme::strong_font(14.0)).text_color(if b.muted { FAINT } else { TEXT }).frame(egui::Frame::NONE)).changed() {
                        acts.push(Act::Changed);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if delete_button(ui, "Remove this mix speaker (its groups go back to a speaker per sound)") {
                            acts.push(Act::DeleteBus(b.id.clone()));
                        }
                        if ui.add(theme::icon_button(if b.muted { I_MUTE } else { I_VOLUME }, b.muted, RED)).on_hover_text("Mute the whole mix: not heard here, and muted in Blender").clicked() {
                            b.muted = !b.muted;
                            acts.push(Act::Changed);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.add_sized([58.0, 20.0], egui::Label::new(RichText::new("Follows").size(12.5).color(DIM)).halign(Align::Min));
                    if attach_picker(ui, ("bus", &b.id), &mut b.attach, None, &targets, connected) {
                        acts.push(Act::Changed);
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_sized([58.0, 20.0], egui::Label::new(RichText::new("Level").size(12.5).color(DIM)).halign(Align::Min));
                    ui.spacing_mut().slider_width = (ui.available_width() - 80.0).max(40.0);
                    ui.spacing_mut().interact_size.y = 18.0;
                    if ui.add(egui::Slider::new(&mut b.gain_db, GAIN_DB.0..=GAIN_DB.1).step_by(0.5).show_value(false)).on_hover_text("Level of the whole mix, in dB: heard here and written into the mix").changed() {
                        b.gain_db = clamp_to(GAIN_DB, b.gain_db);
                        acts.push(Act::Changed);
                    }
                    if ui.add(egui::Button::new(theme::mono(format!("{} dB", signed(b.gain_db))).color(if b.gain_db != 0.0 { TEAL } else { DIM }).size(12.0)).frame(false).min_size(vec2(70.0, 0.0))).on_hover_text("Back to ±0 dB").clicked() {
                        b.gain_db = 0.0;
                        acts.push(Act::Changed);
                    }
                });
                let text = if members.is_empty() { "No groups yet: choose this speaker in a group's Speaker list.".to_string() } else { format!("{} · {}", members.join(", "), plural(sounds, "sound")) };
                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(FAINT)).wrap());
            });
        }
    }

    /// The speakers Blender has (read-only): what each follows, and where it starts.
    fn blender_section(&mut self, ui: &mut egui::Ui) {
        let n = self.blender.speakers.len();
        ui.horizontal(|ui| {
            ui.label(theme::caps("In Blender"));
            ui.label(RichText::new(n.to_string()).size(11.5).color(FAINT));
        });
        if n == 0 {
            ui.label(RichText::new("No speakers in the Blender scene yet.").size(12.5).color(FAINT));
        }
        for sp in self.blender.speakers.iter().take(300) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let fg = if sp.muted { FAINT } else { TEXT };
                ui.label(theme::icon(if sp.muted { I_MUTE } else { I_VOLUME }, 11.0).color(if sp.managed { TEAL } else { FAINT }))
                    .on_hover_text(if sp.managed { "Made by FoleyStudio: kept up to date from here" } else { "Blender's own speaker" });
                ui.label(RichText::new(&sp.name).size(13.0).color(fg));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(theme::mono(format!("f{}", sp.frame.round())).size(11.5).color(FAINT));
                    let follows = sp.parent.as_ref().map(|a| a.label()).unwrap_or_else(|| "—".into());
                    ui.add(egui::Label::new(RichText::new(follows).size(12.0).color(DIM)).truncate());
                });
            });
        }
    }

    fn group_card(&mut self, ui: &mut egui::Ui, gi: usize, acts: &mut Vec<Act>) {
        let active = self.p.active.as_deref() == Some(self.p.groups[gi].id.as_str());
        let sounds = self.p.clips.iter().filter(|c| c.group == self.p.groups[gi].id).count();
        let now = self.now_ms();
        let fps = self.p.fps;
        let base = self.p.frame_base;
        let sel = self.p.selected_cue.clone();
        let style = ui.style().clone();
        let buses: Vec<(String, String)> = self.p.buses.iter().map(|b| (b.id.clone(), b.name.clone())).collect();
        let targets = self.blender.targets.clone();
        let connected = self.blender_connected();
        let rows = self.p.rows;
        let frame = egui::Frame::new()
            .fill(if active { SURFACE } else { theme::alpha(SURFACE, 0.6) })
            .stroke(Stroke::new(1.0, if active { theme::alpha(TEAL, 0.7) } else { BORDER }))
            .corner_radius(10)
            .inner_margin(egui::Margin { left: 8, right: 6, top: 5, bottom: 5 });
        // The card senses clicks *under* its contents, so its buttons keep theirs.
        let resp = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
            frame.show(ui, |ui| {
                let g = &mut self.p.groups[gi];
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size = vec2(20.0, 20.0);
                    if ui.color_edit_button_srgb(&mut g.color).on_hover_text("Group colour").changed() {
                        acts.push(Act::Changed);
                    }
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut g.name)
                            .desired_width((ui.available_width() - 178.0).max(60.0))
                            .font(theme::strong_font(14.0))
                            .text_color(if g.muted { FAINT } else { TEXT })
                            .frame(egui::Frame::NONE),
                    );
                    if r.changed() {
                        acts.push(Act::Edited);
                    }
                    if r.gained_focus() && !active {
                        acts.push(Act::Activate(gi));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if delete_button(ui, "Delete this group") {
                            acts.push(Act::DeleteGroup(gi));
                        }
                        let tip = if g.muted { "Muted: none of this group's sounds are heard here, and they are muted in Blender. Click to hear them again." } else { "Mute the whole group: its sounds are not heard here, and are muted in Blender" };
                        if ui.add(theme::icon_button(if g.muted { I_MUTE } else { I_VOLUME }, g.muted, RED)).on_hover_text(tip).clicked() {
                            g.muted = !g.muted;
                            acts.push(Act::Changed);
                        }
                        let tip = if g.hidden {
                            "Hidden: this group's sounds are off the timeline and out of the Sounds list (they still play and go to Blender). Click to show them again."
                        } else {
                            "Hide this group's sounds: off the timeline (its row too, if no other group is on it) and out of the Sounds list. They still play and go to Blender."
                        };
                        if ui.add(theme::icon_button(I_HIDE, g.hidden, AMBER)).on_hover_text(tip).clicked() {
                            g.hidden = !g.hidden;
                            acts.push(Act::Hid(gi));
                        }
                        let tip = if g.mixdown { "Mixed down: Save for Blender writes this group's sounds as one WAV on one speaker. Click to export them separately again." } else { "Mix down: Save for Blender writes this group's sounds as one WAV on one speaker (sessions keep them separate)" };
                        if ui.add(theme::icon_button(I_MIX, g.mixdown, TEAL)).on_hover_text(tip).clicked() {
                            g.mixdown = !g.mixdown;
                            acts.push(Act::Changed);
                        }
                        ui.add_space(6.0);
                        let mut job = egui::text::LayoutJob::default();
                        let mut count = g.cues.len().to_string();
                        if sounds > 0 {
                            count += &format!(" · {sounds}♪");
                        }
                        theme::icon(I_FLAG, 10.0).color(FAINT).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        RichText::new(format!(" {count}")).size(12.0).color(DIM).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        if gi < 9 {
                            RichText::new("  ").append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                            theme::kbd(&format!("{}", gi + 1)).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        }
                        ui.label(job).on_hover_text(format!("{}, {}{}", plural(g.cues.len(), "cue"), plural(sounds, "sound"), if gi < 9 { format!(" · press {} to highlight", gi + 1) } else { String::new() }));
                    });
                });
                if !active {
                    return;
                }
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.add_sized([58.0, 20.0], egui::Label::new(RichText::new("Speaker").size(12.5).color(DIM)).halign(Align::Min))
                        .on_hover_text("How this group's sounds reach Blender: a speaker each, or mixed onto one speaker (here, or a mix speaker shared with other groups)");
                    let current = if let Some(b) = buses.iter().find(|b| b.0 == g.bus) {
                        format!("Mix speaker: {}", b.1)
                    } else if g.mixdown {
                        "One speaker, mixed".to_string()
                    } else {
                        "A speaker per sound".to_string()
                    };
                    let mut choice = if !g.bus.is_empty() && buses.iter().any(|b| b.0 == g.bus) { g.bus.clone() } else if g.mixdown { "=mix".to_string() } else { String::new() };
                    let before = choice.clone();
                    egui::ComboBox::from_id_salt(("route", &g.id)).width((ui.available_width() - 8.0).max(80.0)).selected_text(current).show_ui(ui, |ui| {
                        ui.selectable_value(&mut choice, String::new(), "A speaker per sound");
                        ui.selectable_value(&mut choice, "=mix".to_string(), "One speaker, this group mixed");
                        if !buses.is_empty() {
                            ui.separator();
                        }
                        for (bid, name) in &buses {
                            ui.selectable_value(&mut choice, bid.clone(), format!("Mix speaker: {name}"));
                        }
                        ui.separator();
                        ui.selectable_value(&mut choice, NEW_BUS.to_string(), "New mix speaker…");
                    });
                    if choice != before {
                        match choice.as_str() {
                            "" => {
                                g.bus.clear();
                                g.mixdown = false;
                                acts.push(Act::Changed);
                            }
                            "=mix" => {
                                g.bus.clear();
                                g.mixdown = true;
                                acts.push(Act::Changed);
                            }
                            NEW_BUS => acts.push(Act::NewBusFor(gi)),
                            _ => {
                                g.bus = choice;
                                acts.push(Act::Changed);
                            }
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_sized([58.0, 20.0], egui::Label::new(RichText::new("Follows").size(12.5).color(DIM)).halign(Align::Min))
                        .on_hover_text("In Blender the group has an empty, its speakers under it: the empty follows this bone or object. You can also fix the empty to something or constrain it in Blender: FoleyStudio leaves it alone unless you change this. (A sound can follow something of its own.)");
                    if attach_picker(ui, ("group", &g.id), &mut g.attach, None, &targets, connected) {
                        acts.push(Act::Changed);
                    }
                });
                // The timeline's rows are set by hand (the Rows menu over the timeline): this group's.
                if rows > 0 {
                    ui.horizontal(|ui| {
                        ui.add_sized([58.0, 20.0], egui::Label::new(RichText::new("Row").size(12.5).color(DIM)).halign(Align::Min))
                            .on_hover_text("The timeline row this group's sounds are on. The Rows menu over the timeline sets how many rows there are.");
                        if let Some(r) = crate::ui_timeline::row_buttons(ui, rows, g.row) {
                            g.row = r;
                            acts.push(Act::Edited);
                        }
                    });
                }
                if g.cues.is_empty() {
                    ui.label(RichText::new("No cues yet. Park the video on the moment and press M.").size(12.5).color(FAINT));
                }
                let color = theme::rgb(g.color);
                for ci in 0..g.cues.len() {
                    let is_sel = sel.as_ref().is_some_and(|(id, i)| id == &g.id && *i == ci);
                    let fill = if is_sel { RAISED } else { Color32::TRANSPARENT };
                    egui::Frame::new().fill(fill).corner_radius(6).inner_margin(egui::Margin::symmetric(4, 1)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let c = &mut g.cues[ci];
                            let f = ((c.time_ms as f64) * fps / 1000.0 - 1e-6).ceil().max(0.0) as i64 + base;
                            let mut job = egui::text::LayoutJob::default();
                            theme::icon(I_FLAG, 10.0).color(color).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                            theme::mono(format!(" {}", fmt_ms(c.time_ms as f64))).size(12.5).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                            theme::mono(format!(" f{f}")).color(FAINT).size(11.0).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                            if ui.add(egui::Button::new(job).frame(false)).on_hover_text("Go to this cue").clicked() {
                                acts.push(Act::GoCue(gi, ci));
                            }
                            let w = (ui.available_width() - 82.0).max(40.0);
                            if ui.add(egui::TextEdit::singleline(&mut c.label).hint_text("label").desired_width(w)).changed() {
                                acts.push(Act::Edited);
                            }
                            ui.spacing_mut().item_spacing.x = 0.0;
                            if ui.add(egui::Button::new(theme::icon(I_LEFT, 10.0).color(DIM)).frame(false).min_size(vec2(22.0, 22.0))).on_hover_text("One frame earlier").clicked() {
                                acts.push(Act::MoveCue(gi, ci, -1));
                            }
                            if ui.add(egui::Button::new(theme::icon(I_RIGHT, 10.0).color(DIM)).frame(false).min_size(vec2(22.0, 22.0))).on_hover_text("One frame later").clicked() {
                                acts.push(Act::MoveCue(gi, ci, 1));
                            }
                            if delete_button(ui, "Remove this cue") {
                                acts.push(Act::RemoveCue(gi, ci));
                            }
                        });
                    });
                }
                let add = egui::Button::new(theme::icon_text(I_ADD, &format!("Cue at {}", fmt_ms(now)), DIM, &style)).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0, BORDER));
                if ui.add_sized([ui.available_width(), 26.0], add).on_hover_text("Add a cue at the frame on screen (M)").clicked() {
                    acts.push(Act::AddCue);
                }
            });
        });
        if !active && resp.response.clicked() {
            acts.push(Act::Activate(gi));
        }
    }

    /// One sound: a compact row, and its inspector when it is the selected one.
    fn clip_row(&mut self, ui: &mut egui::Ui, i: usize, open: bool, acts: &mut Vec<Act>) {
        let selected = self.p.is_selected(&self.p.clips[i]);
        let muted = self.p.is_muted(&self.p.clips[i]);
        let group_muted = self.p.group(&self.p.clips[i].group).is_some_and(|g| g.muted);
        let color = self.p.group(&self.p.clips[i].group).map(|g| theme::rgb(g.color)).unwrap_or(FAINT);
        let shown_frame = self.p.shown(self.p.frame_of_ms(self.p.clips[i].start_ms));
        let groups: Vec<(String, String)> = self.p.groups.iter().map(|g| (g.id.clone(), g.name.clone())).collect();
        let id = self.p.clips[i].id.clone();
        let style = ui.style().clone();
        let targets = self.blender.targets.clone();
        let connected = self.blender_connected();
        let group_attach = self.p.group(&self.p.clips[i].group).map(|g| g.attach.as_ref().map(|a| a.label()).unwrap_or_else(|| "nothing".into()));
        let linked = self.settings.link_pitch_speed;
        // What the cutting buttons would do now: the playhead is inside it; In–Out is over part of it.
        let (now, vol_mode) = (self.now_ms(), self.tl.vol_mode);
        let (starts, ends) = (self.p.clips[i].start_ms, self.p.clips[i].end_ms());
        let can_split = now >= starts + 1.0 && now <= ends - 1.0;
        let over_range = matches!(self.p.mark, Some(Mark { in_ms: Some(a), out_ms: Some(b) }) if b > a && b > starts + 0.5 && a < ends - 0.5);
        let in_mix = self.p.group(&self.p.clips[i].group).and_then(|g| self.p.bus(&g.bus).map(|b| b.name.clone()).or_else(|| g.mixdown.then(|| format!("{} mix", g.name))));
        let frame = egui::Frame::new()
            .fill(if open { SURFACE } else if selected { theme::alpha(TEAL, 0.07) } else { Color32::TRANSPARENT })
            .stroke(Stroke::new(1.0, if open || selected { theme::alpha(TEAL, 0.6) } else { BORDER }))
            .corner_radius(8)
            .inner_margin(egui::Margin { left: 12, right: 4, top: 3, bottom: if open { 8 } else { 3 } });
        // The card senses clicks *under* its contents, so its buttons keep theirs.
        let resp = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
            frame.show(ui, |ui| {
                let c = &mut self.p.clips[i];
                // The row.
                ui.horizontal(|ui| {
                    ui.set_min_height(ROW_H - 8.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ui.add(egui::Button::new(theme::mono(fmt_ms(c.start_ms)).size(12.5).color(if muted { FAINT } else { DIM })).frame(false)).on_hover_text("Go to where this sound starts").clicked() {
                        acts.push(Act::GoClip(id.clone()));
                    }
                    let w = (ui.available_width() - 110.0).max(50.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(w).frame(egui::Frame::NONE).text_color(if muted { FAINT } else { TEXT }));
                    if r.changed() {
                        acts.push(Act::Edited);
                    }
                    if r.clicked() && !open {
                        acts.push(Act::Select(id.clone()));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if delete_button(ui, "Remove this sound (Del)") {
                            acts.push(Act::RemoveClip(id.clone()));
                        }
                        let tip = format!("Mute: not heard here, and muted in Blender{}", if !c.muted && group_muted { " (its group is muted now)" } else { "" });
                        if ui.add(theme::icon_button(if c.muted { I_MUTE } else { I_VOLUME }, c.muted, RED)).on_hover_text(tip).clicked() {
                            c.muted = !c.muted;
                            acts.push(Act::Changed);
                        }
                        ui.add_space(4.0);
                        ui.label(theme::mono(format!("{:.1}s", c.played_ms() / 1000.0)).color(FAINT).size(11.5));
                    });
                });
                if !open {
                    return;
                }
                // The inspector.
                ui.add_space(4.0);
                let label_w = 58.0;
                let field = |ui: &mut egui::Ui, text: &str| {
                    ui.add_sized([label_w, 20.0], egui::Label::new(RichText::new(text).size(12.5).color(DIM)).halign(Align::Min));
                };
                ui.horizontal(|ui| {
                    field(ui, "Start");
                    let mut f = shown_frame;
                    if ui.add(egui::DragValue::new(&mut f).speed(0.1).prefix("frame ")).on_hover_text("The frame this sound starts on. Type a number to move it there.").changed() {
                        acts.push(Act::Nudge(id.clone(), f - shown_frame));
                    }
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if ui.add(egui::Button::new(theme::icon(I_LEFT, 10.0)).min_size(vec2(26.0, 24.0))).on_hover_text("One frame earlier").clicked() {
                        acts.push(Act::Nudge(id.clone(), -1));
                    }
                    if ui.add(egui::Button::new(theme::icon(I_RIGHT, 10.0)).min_size(vec2(26.0, 24.0))).on_hover_text("One frame later").clicked() {
                        acts.push(Act::Nudge(id.clone(), 1));
                    }
                    ui.add_space(4.0);
                    if ui.add(egui::Button::new(theme::icon_text(I_TARGET, "Here", TEXT, &style))).on_hover_text("Start this sound on the frame showing now").clicked() {
                        acts.push(Act::Here(id.clone()));
                    }
                });
                // Volume, pitch and speed: heard straight away.
                let value_button = |ui: &mut egui::Ui, text: String, on: bool, tip: &str| {
                    ui.add(egui::Button::new(theme::mono(text).color(if on { TEAL } else { DIM }).size(12.0)).frame(false).min_size(vec2(70.0, 0.0))).on_hover_text(tip).clicked()
                };
                let slim = |ui: &mut egui::Ui, room: f32| {
                    ui.spacing_mut().slider_width = (ui.available_width() - room).max(40.0);
                    ui.spacing_mut().interact_size.y = 18.0; // a slimmer handle
                };
                ui.horizontal(|ui| {
                    field(ui, "Volume");
                    slim(ui, 80.0);
                    if ui.add(egui::Slider::new(&mut c.gain_db, GAIN_DB.0..=GAIN_DB.1).step_by(0.5).show_value(false)).on_hover_text("Volume of this sound, in dB. Heard here and set on the speaker or strip in Blender.").changed() {
                        c.gain_db = clamp_to(GAIN_DB, c.gain_db);
                        acts.push(Act::Changed);
                    }
                    if value_button(ui, format!("{} dB", signed(c.gain_db)), c.gain_db != 0.0, "Back to the volume it was recorded at") {
                        c.gain_db = 0.0;
                        acts.push(Act::Changed);
                    }
                });
                ui.horizontal(|ui| {
                    field(ui, "Pitch");
                    slim(ui, 112.0);
                    let tip = if linked {
                        "Pitch of this sound, in semitones. Linked to the speed, like tape: higher is also shorter."
                    } else {
                        "Pitch of this sound, in semitones. Not linked: the length stays as the speed sets it."
                    };
                    let mut st = c.pitch_st;
                    if ui.add(egui::Slider::new(&mut st, PITCH_ST.0..=PITCH_ST.1).step_by(0.1).show_value(false)).on_hover_text(tip).changed() {
                        c.set_pitch(st, linked);
                        acts.push(Act::Changed);
                    }
                    if value_button(ui, format!("{} st", signed(c.pitch_st)), c.pitch_st != 0.0, if linked { "Back to the pitch it was recorded at (and its speed with it)" } else { "Back to the pitch it was recorded at" }) {
                        c.set_pitch(0.0, linked);
                        acts.push(Act::Changed);
                    }
                    let link_tip = if linked {
                        "Pitch and speed are linked, like tape: changing one changes the other. Click to set them apart, to change the pitch without the length or the length without the pitch."
                    } else {
                        "Pitch and speed are apart: the sound is time-stretched to keep each as set. Click to link them like tape."
                    };
                    if ui.add(theme::icon_button(I_LINK, linked, TEAL)).on_hover_text(link_tip).clicked() {
                        acts.push(Act::ToggleLink);
                    }
                });
                ui.horizontal(|ui| {
                    field(ui, "Speed");
                    slim(ui, 112.0);
                    let tip = format!(
                        "How fast this sound plays: {} on the timeline. {}",
                        if c.speed > 1.0 { "shorter" } else if c.speed < 1.0 { "longer" } else { "its own length" },
                        if linked { "Linked to the pitch, like tape: faster is also higher." } else { "Not linked: the pitch stays as set (the sound is time-stretched)." }
                    );
                    let mut sp = c.speed;
                    if ui.add(egui::Slider::new(&mut sp, SPEED.0..=SPEED.1).logarithmic(true).show_value(false)).on_hover_text(tip).changed() {
                        c.set_speed(sp, linked);
                        acts.push(Act::Changed);
                    }
                    let pct = c.speed * 100.0;
                    let text = if (pct - pct.round()).abs() < 0.05 { format!("{:.0} %", pct) } else { format!("{:.1} %", pct) };
                    if value_button(ui, text, (c.speed - 1.0).abs() > 1e-9, if linked { "Back to its own speed (and its pitch with it)" } else { "Back to its own speed and length" }) {
                        c.set_speed(1.0, linked);
                        acts.push(Act::Changed);
                    }
                    if c.is_stretched() {
                        ui.label(RichText::new("≈").size(13.0).color(AMBER)).on_hover_text("Time-stretched: its pitch and speed are apart. Heard here, and written into the file for Blender.");
                    }
                });
                ui.horizontal(|ui| {
                    field(ui, "Fades");
                    let tip_in = "Fade in: the sound rises from silence over this many milliseconds at its start. Heard here, and written into the file for Blender.";
                    let tip_out = "Fade out: the sound falls to silence over this many milliseconds at its end. Heard here, and written into the file for Blender.";
                    if ui.add(egui::DragValue::new(&mut c.fade_in_ms).range(0.0..=FADE_MAX_MS).speed(1.0).max_decimals(0).prefix("in ").suffix(" ms")).on_hover_text(tip_in).changed() {
                        c.fade_in_ms = clean_fade(c.fade_in_ms);
                        acts.push(Act::Changed);
                    }
                    if ui.add(egui::DragValue::new(&mut c.fade_out_ms).range(0.0..=FADE_MAX_MS).speed(1.0).max_decimals(0).prefix("out ").suffix(" ms")).on_hover_text(tip_out).changed() {
                        c.fade_out_ms = clean_fade(c.fade_out_ms);
                        acts.push(Act::Changed);
                    }
                    let (fi, fo) = c.fades();
                    if fi < c.fade_in_ms || fo < c.fade_out_ms {
                        ui.label(RichText::new("capped").size(12.0).color(AMBER)).on_hover_text(format!("Each fade is at most half the sound, so only {} / {} ms are used", fi.round(), fo.round()));
                    } else if c.has_fades() && ui.add(theme::ghost("clear", false, TEAL)).on_hover_text("Remove the fades").clicked() {
                        c.fade_in_ms = 0.0;
                        c.fade_out_ms = 0.0;
                        acts.push(Act::Changed);
                    }
                });
                ui.horizontal(|ui| {
                    field(ui, "Vol. line");
                    let n = c.vol_line.len();
                    let text = if n == 0 { "level".to_string() } else { plural(n, "point") };
                    ui.label(theme::mono(text).size(12.0).color(if n > 0 { TEAL } else { DIM })).on_hover_text("The volume line shapes this sound's volume along its length, on top of Volume: points on the sound's block on the timeline, the volume going from one to the next. Heard here, and written into the file for Blender.");
                    let tip = if vol_mode {
                        "Volume lines are showing on the timeline: click a sound's line to put a point on it, drag a point to set the volume there, double-click a point to take it away. Click to put the lines away (V)."
                    } else {
                        "Show the volume lines on the timeline, to put points on this sound's line and drag them (V)"
                    };
                    if ui.add(theme::ghost("Edit", vol_mode, TEAL)).on_hover_text(tip).clicked() {
                        acts.push(Act::VolMode(!vol_mode));
                    }
                    if n > 0 && ui.add(theme::ghost("clear", false, TEAL)).on_hover_text("Take every point off: the sound's volume all through").clicked() {
                        acts.push(Act::ClearLine(id.clone()));
                    }
                });
                ui.horizontal(|ui| {
                    field(ui, "Cut");
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let tip = "Cut this sound in two at the frame showing now (S). Each piece is then a sound of its own, to move, trim or remove; nothing is cut from the file, so an edge can be dragged back out.";
                    if ui.add_enabled(can_split, egui::Button::new(RichText::new("Split here").size(13.0))).on_hover_text(tip).on_disabled_hover_text("Park the playhead inside this sound, where the cut should be (S)").clicked() {
                        acts.push(Act::Split(id.clone()));
                    }
                    let tip = "Take the part between In and Out out of this sound (Shift+Del). What is left stays where it is.";
                    if ui.add_enabled(over_range, egui::Button::new(RichText::new("Remove In–Out").size(13.0))).on_hover_text(tip).on_disabled_hover_text("Mark In and Out over the part of this sound to take out (I and O, or Ctrl+Shift+drag on the timeline), then press this (Shift+Del)").clicked() {
                        acts.push(Act::CutRange(id.clone()));
                    }
                });
                if c.is_trimmed() {
                    ui.horizontal(|ui| {
                        field(ui, "Trim");
                        ui.label(theme::mono(format!("−{:.0} / −{:.0} ms", c.trim_in_ms, c.trim_out_ms)).size(12.0).color(DIM)).on_hover_text("Cut from the file's head and tail (drag a block's edge on the timeline to trim)");
                        if ui.add(egui::Button::new(theme::icon_text(I_UNDO, "Untrim", TEXT, &style))).on_hover_text("Play the whole file again. Fades set by hand stay.").clicked() {
                            acts.push(Act::Untrim(id.clone()));
                        }
                    });
                }
                ui.horizontal(|ui| {
                    field(ui, "Follows");
                    if let Some(mix) = &in_mix {
                        ui.label(RichText::new(format!("In the mix “{mix}”")).size(12.5).color(DIM)).on_hover_text("This sound plays on its group's mix speaker in Blender, which follows what that speaker follows");
                    } else if attach_picker(ui, ("clip", &id), &mut c.attach, group_attach.clone(), &targets, connected) {
                        acts.push(Act::Changed);
                    }
                });
                ui.horizontal(|ui| {
                    field(ui, "Group");
                    let current = groups.iter().find(|g| g.0 == c.group).map(|g| g.1.clone()).unwrap_or_else(|| "No group".into());
                    let mut choice = c.group.clone();
                    egui::ComboBox::from_id_salt(("group", &id)).width((ui.available_width() - 8.0).max(80.0)).selected_text(current).show_ui(ui, |ui| {
                        ui.selectable_value(&mut choice, String::new(), "No group");
                        for (gid, name) in &groups {
                            ui.selectable_value(&mut choice, gid.clone(), name);
                        }
                        ui.separator();
                        ui.selectable_value(&mut choice, NEW_GROUP.to_string(), "New group of its own…");
                    });
                    if choice != c.group {
                        if choice == NEW_GROUP {
                            acts.push(Act::NewGroupFor(id.clone()));
                        } else {
                            c.group = choice;
                            acts.push(Act::Changed);
                        }
                    }
                });
                if !c.notes.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&c.notes).size(12.0).color(FAINT)).wrap());
                }
            });
        });
        // The group's colour along the left edge.
        let r = resp.response.rect;
        let bar = Rect::from_min_max(pos2(r.left() + 4.0, r.top() + 7.0), pos2(r.left() + 7.0, r.top() + ROW_H - 7.0));
        ui.painter().rect_filled(bar, 2.0, if muted { theme::alpha(color, 0.4) } else { color });
        // A click on the row itself (not one of its controls): select it; Ctrl+click adds or removes it.
        let click = &resp.response;
        if click.hovered() && !open && !selected {
            ui.painter().rect_filled(r, 8.0, Color32::from_white_alpha(5));
        }
        if click.clicked() {
            if ui.input(|i| i.modifiers.ctrl || i.modifiers.command) {
                acts.push(Act::Toggle(id));
            } else if !(selected && self.p.selected_clips().len() == 1) {
                acts.push(Act::Select(id));
            }
        }
    }

    fn apply_acts(&mut self, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Activate(gi) => {
                    if let Some(g) = self.p.groups.get(gi) {
                        self.p.active = Some(g.id.clone());
                        self.p.selected_cue = None;
                    }
                }
                Act::DeleteGroup(gi) => self.delete_group(gi),
                Act::GoCue(gi, ci) => self.go_to_cue(gi, ci),
                Act::MoveCue(gi, ci, n) => self.move_cue(gi, ci, n),
                Act::RemoveCue(gi, ci) => self.remove_cue(gi, ci),
                Act::AddCue => self.add_cue_here(),
                Act::GoClip(id) => {
                    self.p.select_clips(std::slice::from_ref(&id));
                    self.pause();
                    if let Some(c) = self.p.clip(&id) {
                        let ms = c.start_ms;
                        self.seek_ms(ms);
                    }
                }
                Act::Select(id) => {
                    if self.p.clip(&id).is_some() {
                        self.p.select_clips(&[id]);
                    }
                }
                Act::Toggle(id) => self.p.toggle_clip(&id),
                Act::Nudge(id, n) => {
                    if let Some(i) = self.p.clip_index(&id) {
                        let f = self.p.frame_of_ms(self.p.clips[i].start_ms) + n;
                        self.p.move_clip_to(i, f);
                        self.p.select_clips(&[id]);
                        self.changed();
                    }
                }
                Act::Here(id) => {
                    if let Some(i) = self.p.clip_index(&id) {
                        let f = self.cur_frame();
                        self.p.move_clip_to(i, f);
                        self.p.select_clips(&[id]);
                        self.changed();
                    }
                }
                Act::Untrim(id) => {
                    if let Some(i) = self.p.clip_index(&id) {
                        self.p.select_clips(&[id]);
                        self.untrim(i);
                    }
                }
                Act::Split(id) => self.split_clips(&[id]),
                Act::CutRange(id) => self.cut_range_out_of(&[id]),
                Act::VolMode(on) => self.set_vol_mode(on),
                Act::ClearLine(id) => {
                    if let Some(i) = self.p.clip_index(&id) {
                        self.p.clips[i].vol_line.clear();
                        self.changed();
                    }
                }
                Act::RemoveClip(id) => self.remove_clips(&[id]),
                Act::NewGroupFor(id) => {
                    if let Some(i) = self.p.clip_index(&id) {
                        let name = self.p.clips[i].name.clone();
                        let gid = self.p.add_group(Some(&name));
                        self.p.clips[i].group = gid;
                        self.changed();
                    }
                }
                Act::NewBusFor(gi) => {
                    if let Some(name) = self.p.groups.get(gi).map(|g| g.name.clone()) {
                        let attach = self.p.groups[gi].attach.clone();
                        let id = self.p.add_bus(Some(&name));
                        if let Some(b) = self.p.buses.iter_mut().find(|b| b.id == id) {
                            b.attach = attach;
                        }
                        self.p.groups[gi].bus = id;
                        self.changed();
                    }
                }
                Act::AddBus => {
                    self.p.add_bus(None);
                    self.changed();
                }
                Act::DeleteBus(id) => {
                    self.p.remove_bus(&id);
                    self.changed();
                }
                Act::ToggleLink => {
                    self.settings.link_pitch_speed = !self.settings.link_pitch_speed;
                    self.settings_changed();
                }
                Act::Hid(gi) => {
                    // Out of sight, out of the selection: nothing is deleted or moved unseen.
                    if let Some(g) = self.p.groups.get(gi).filter(|g| g.hidden) {
                        let left: Vec<String> = self.p.selected_clips().into_iter().filter(|id| self.p.clip(id).is_some_and(|c| c.group != g.id)).collect();
                        if left.len() != self.p.selected_clips().len() {
                            self.p.select_clips(&left);
                        }
                    }
                    self.edited();
                }
                Act::Changed => self.changed(),
                Act::Edited => self.edited(),
            }
        }
    }
}
