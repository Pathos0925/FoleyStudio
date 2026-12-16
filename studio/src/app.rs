//! The app: state, background jobs, transport, files, and the layout of the window.
//!
//! Everything slow (probing and decoding video, decoding sounds, reading zips, drawing the
//! spectrogram, building exports) runs on other threads and comes back as a `Job`, so the
//! window never stops responding.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui::{self, pos2, Key, Modifiers, Rect, Sense, Stroke, TextureHandle, TextureOptions};
use serde_json::Value;

use crate::audio::engine::Engine;
use crate::audio::{AudioData, PlayClip};
use crate::formats::{self, Opened, Snapshot};
use crate::history::{History, Merge};
use crate::model::*;
use crate::palette::Palette;
use crate::store::{RecentEntry, Settings, Store};
use crate::theme;
use crate::ui_timeline::TimelineState;
use crate::video::{self, VideoInfo, VideoPlayer};

pub const RECENT_MAX: usize = 12;
/// What the status bar says while “Mix to WAV” is writing its file.
const MIXING: &str = "Mixing to WAV";

/// Results of work done on other threads.
pub enum Job {
    Probed { token: u64, path: PathBuf, name: String, size: u64, result: Result<VideoInfo, String> },
    VideoAudio { token: u64, audio: Option<Arc<AudioData>>, peaks: Vec<f32> },
    DraftClips { token: u64, clips: Vec<Clip>, lost: usize },
    Sounds { token: u64, start_ms: f64, results: Vec<(String, Result<Arc<Sound>, String>)> },
    RecentSound { token: u64, key: String, name: String, start_ms: f64, result: Result<Arc<Sound>, String> },
    ZipRead { result: Result<Opened, String> },
    Takes { token: u64, session: bool, manifest: Value, clips: Vec<Clip>, missing: Vec<String> },
    Saved { message: Result<String, String> },
    Mixed { text: String, error: bool },
    Palette(crate::palette::PaletteJob),
    LiveReady { token: u64, msg: Value, files: Vec<PathBuf>, errors: Vec<String> },
}

pub struct Notice {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

/// What `Sounds` jobs etc. were started for: a job from before another video was opened is dropped.
pub struct App {
    pub p: Project,
    pub store: Store,
    pub settings: Settings,
    pub engine: Engine,
    pub ctx: egui::Context,
    pub video: Option<VideoPlayer>,
    video_tex: Option<TextureHandle>,
    tex_frame: i64,
    video_size: [usize; 2],
    pub video_peaks: Option<Vec<f32>>,
    pending_video: Option<String>,
    /// Current video time in seconds.
    pub cur_t: f64,
    pub playing: bool,
    pub speed: f64,
    pub open_token: u64,
    tx: Sender<(u64, Job)>,
    rx: Receiver<(u64, Job)>,
    /// Work running in the background, for the status bar: (job id, what it is doing).
    pub busy: Vec<(u64, &'static str)>,
    job_id: u64,
    /// The shortcuts window is open.
    pub show_shortcuts: bool,
    /// The app's icon, drawn as the logo in the header.
    pub logo: Option<TextureHandle>,
    /// The live link to Blender, and what we know about the Blender at the other end.
    pub link: Option<crate::link::Link>,
    pub link_error: Option<String>,
    pub blender: crate::blender::BlenderState,
    pub live: crate::blender::LiveState,
    /// The video's own sound (kept here to give it back to the engine after Blender played the sound).
    pub video_audio: Option<Arc<AudioData>>,
    /// Our frame Blender was last told about (or told us).
    pub synced_frame: i64,
    /// The playback running now is this app's own (its audio clock moves the picture): always
    /// while the sound plays here, and for a palette preview with video while Blender plays it.
    pub local_play: bool,
    /// The engine plays nothing of the project now (Blender plays the sound).
    pub engine_silent: bool,
    pub notice: Option<Notice>,
    pub tl: TimelineState,
    pub clipboard: Vec<Clip>,
    /// Undo and redo: the project's earlier states.
    pub history: History,
    /// Counts presses of a mouse button: changes made during one press are one step to undo.
    press_serial: u64,
    pending_session: Option<Opened>,
    /// An export read while its video was still opening: added once the video is open.
    pending_export: Option<Opened>,
    pub recent_cache: HashMap<String, Arc<Sound>>,
    pub palette: Palette,
    draft_due: Option<Instant>,
    settings_due: Option<Instant>,
    stored_blobs: HashSet<String>,
    pub clip_heights: HashMap<String, f32>,
    shown_decoder_error: bool,
    pub files_hovering: bool,
    quit_confirmed: bool,
    /// The spectrogram's height as drawn, and the most it could have (see `plan_stage`).
    pub spec_h: f32,
    pub spec_h_max: f32,
    /// What was under the picture when last drawn: (all of it, the timeline, the spectrogram).
    stage_drawn: Option<(f32, f32, f32)>,
    /// Where the header ended when last drawn.
    header_bottom: f32,
}

/// Width of the side panel, unless dragged otherwise, and what it can be dragged to.
pub const SIDE_W: f32 = 384.0;
const SIDE_W_RANGE: (f32, f32) = (320.0, 760.0);
/// The least width the picture and the timeline keep beside the side panel.
const MIN_STAGE_W: f32 = 620.0;
/// The least of the picture that is kept when the timeline and the palette are made taller.
const MIN_VIEWER: f32 = 130.0;

impl App {
    pub fn new(cc: &eframe::CreationContext, files: Vec<PathBuf>) -> App {
        theme::install_fonts(&cc.egui_ctx);
        theme::install_style(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let repaint_ctx = ctx.clone();
        let engine = Engine::start(Arc::new(move || repaint_ctx.request_repaint()));
        let store = Store::open();
        let settings = store.load_settings();
        store.collect_garbage(&settings);
        let (tx, rx) = unbounded();
        let palette = Palette::from_saved(&settings.palette);
        let mut app = App {
            p: Project::default(),
            speed: if [0.25, 0.5, 1.0].contains(&settings.speed) { settings.speed } else { 1.0 },
            store,
            settings,
            engine,
            ctx,
            video: None,
            video_tex: None,
            tex_frame: -1,
            video_size: [0, 0],
            video_peaks: None,
            pending_video: None,
            cur_t: 0.0,
            playing: false,
            open_token: 0,
            tx,
            rx,
            busy: Vec::new(),
            job_id: 0,
            show_shortcuts: false,
            logo: None,
            link: None,
            link_error: None,
            blender: Default::default(),
            live: Default::default(),
            video_audio: None,
            synced_frame: -1,
            local_play: false,
            engine_silent: false,
            notice: None,
            tl: TimelineState::default(),
            clipboard: Vec::new(),
            history: History::default(),
            press_serial: 0,
            pending_session: None,
            pending_export: None,
            recent_cache: HashMap::new(),
            palette,
            draft_due: None,
            settings_due: None,
            stored_blobs: HashSet::new(),
            clip_heights: HashMap::new(),
            shown_decoder_error: false,
            files_hovering: false,
            quit_confirmed: false,
            spec_h: crate::palette::SPEC_H,
            spec_h_max: f32::INFINITY,
            stage_drawn: None,
            header_bottom: 0.0,
        };
        if !crate::ffmpeg::available() {
            app.say("FoleyStudio needs ffmpeg and ffprobe to show video. Install ffmpeg (for example <code>winget install Gyan.FFmpeg</code>) or put ffmpeg.exe and ffprobe.exe next to FoleyStudio.exe. Sounds, cues and the palette work without it.", true);
        }
        app.start_link();
        if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
            let image = egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
            // Mipmaps, so the 256 px picture stays smooth at the header's 28 px.
            let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
            app.logo = Some(app.ctx.load_texture("logo", image, options));
        }
        if app.palette.open {
            app.restore_palette();
        }
        if !files.is_empty() {
            app.take_files(files);
        }
        app
    }

    /// Runs `work` on another thread; its `Job` is handled on the UI thread when it is done.
    pub fn spawn(&mut self, label: &'static str, work: impl FnOnce() -> Job + Send + 'static) {
        self.job_id += 1;
        let id = self.job_id;
        self.busy.push((id, label));
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((id, work()));
            ctx.request_repaint();
        });
    }

    /// A short message over the bottom of the picture. Errors stay until the next one; info fades.
    pub fn say(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice { text: text.into(), error, at: Instant::now() });
    }

    pub fn confirm(&self, text: &str) -> bool {
        rfd::MessageDialog::new()
            .set_title("FoleyStudio")
            .set_description(text)
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            == rfd::MessageDialogResult::Ok
    }

    // -------------------------------------------------------------- time and transport

    pub fn has_video(&self) -> bool {
        self.p.video.is_some()
    }
    pub fn cur_frame(&self) -> i64 {
        self.p.frame_of(self.cur_t).min(self.p.last_frame())
    }
    /// The start of the frame on screen, in whole ms (what a cue placed now stores).
    pub fn now_ms(&self) -> f64 {
        self.p.ms_of_frame(self.cur_frame())
    }
    pub fn seek_frame(&mut self, f: i64) {
        if !self.has_video() {
            return;
        }
        let f = self.p.clamp_frame(f);
        // Aim at the middle of the frame so rounding can never land on a neighbour.
        self.cur_t = ((f as f64 + 0.5) / self.p.fps).min(self.p.duration());
        self.engine.seek(self.cur_t);
    }
    pub fn seek_ms(&mut self, ms: f64) {
        self.seek_frame(self.p.frame_of_ms(ms));
    }
    pub fn step_frames(&mut self, n: i64) {
        self.pause();
        self.seek_frame(self.cur_frame() + n);
    }
    pub fn step_ms_by(&mut self, ms: f64) {
        self.pause();
        let f = self.p.frame_of((self.cur_t + ms / 1000.0).max(0.0));
        self.seek_frame(f);
    }
    /// Stops playback and parks exactly on a frame, so the number shown is the picture shown.
    pub fn pause(&mut self) {
        if self.palette.preview_with_video() {
            self.stop_preview();
        }
        if !self.playing {
            return;
        }
        if self.audio_in_blender() && !self.local_play {
            self.blender_toggle_play();
            return;
        }
        self.engine.pause();
        self.playing = false;
        self.set_local_play(false);
        self.cur_t = self.engine.position();
        let f = self.cur_frame();
        self.seek_frame(f);
    }
    pub fn play_from(&mut self, at_s: f64, stop_at_s: f64) {
        self.cur_t = at_s;
        self.set_local_play(true);
        self.engine.play(at_s, self.speed, stop_at_s);
        self.playing = true;
    }
    pub fn toggle_play(&mut self) {
        if !self.has_video() {
            return;
        }
        if self.audio_in_blender() {
            // A preview playing here stops first; otherwise Play is Blender's.
            if self.playing && self.local_play {
                self.pause();
                return;
            }
            if self.palette.preview.is_some() {
                self.stop_preview();
            }
            self.blender_toggle_play();
            return;
        }
        if self.playing {
            self.pause();
        } else {
            if self.palette.preview.is_some() {
                self.stop_preview();
            }
            let dur = self.p.duration();
            let at = if self.cur_t >= dur - 1e-3 { 0.0 } else { self.cur_t };
            self.play_from(at, dur);
        }
    }
    pub fn set_speed(&mut self, s: f64) {
        self.speed = s;
        self.engine.set_rate(s);
        self.settings.speed = s;
        self.settings_changed();
    }
    pub fn set_fps(&mut self, fps: f64) {
        if !(1.0..=480.0).contains(&fps) || fps == self.p.fps {
            return;
        }
        self.p.fps = fps;
        if let Some(v) = &self.video {
            v.set_fps(fps);
        }
        self.tex_frame = -1;
    }

    // -------------------------------------------------------------- changes and persistence

    /// Something in the project changed: it can be undone, the draft is saved shortly and
    /// playback hears it at once.
    pub fn changed(&mut self) {
        self.note_change();
        self.touch();
    }
    /// Text edits: undoable and stored, without the work of rebuilding what plays.
    pub fn edited(&mut self) {
        self.note_change();
        self.p.dirty = true;
        self.draft_due = Some(Instant::now() + Duration::from_millis(400));
    }
    /// The project is not what it was (a change, or one taken back).
    fn touch(&mut self) {
        self.p.dirty = true;
        self.draft_due = Some(Instant::now() + Duration::from_millis(400));
        self.sync_clips();
        self.schedule_live(350);
    }
    /// Keeps the state before this change to go back to. A slider being dragged or a name being
    /// typed says "changed" many times: all of one mouse press, or of one text field, is one step.
    fn note_change(&mut self) {
        let merge = if self.ctx.input(|i| i.pointer.any_down()) {
            Some(Merge::Press(self.press_serial))
        } else if self.ctx.egui_wants_keyboard_input() {
            self.ctx.memory(|m| m.focused()).map(Merge::Typing)
        } else {
            None
        };
        self.history.commit(&self.p, merge);
    }
    pub fn undo(&mut self) {
        self.travel(false);
    }
    pub fn redo(&mut self) {
        self.travel(true);
    }
    fn travel(&mut self, redo: bool) {
        // Not in the middle of a drag: what it has done so far is not a step yet.
        if self.ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        if self.palette.preview_with_video() {
            self.stop_preview();
        }
        let (fps, mark) = (self.p.fps, self.p.mark);
        let what = if redo { self.history.redo(&mut self.p) } else { self.history.undo(&mut self.p) };
        let Some(what) = what else {
            self.say(if redo { "Nothing to redo." } else { "Nothing to undo." }, false);
            return;
        };
        if self.p.fps != fps {
            if let Some(v) = &self.video {
                v.set_fps(self.p.fps);
            }
            self.tex_frame = -1;
        }
        if self.p.mark != mark {
            self.mark_changed(false);
        }
        self.touch();
        self.say(format!("{} {what}.", if redo { "Redid" } else { "Undid" }), false);
    }
    pub fn sync_clips(&mut self) {
        self.apply_engine_audio();
    }
    pub fn settings_changed(&mut self) {
        self.settings_due = Some(Instant::now() + Duration::from_millis(300));
    }
    fn persist(&mut self, now: bool) {
        let due = |t: Option<Instant>| t.is_some_and(|t| now || Instant::now() >= t);
        if due(self.draft_due) {
            self.draft_due = None;
            self.save_draft();
        }
        if due(self.settings_due) {
            self.settings_due = None;
            self.palette.save_into(&mut self.settings.palette);
            self.store.save_settings(&self.settings);
        }
    }
    fn save_draft(&mut self) {
        let Some(v) = &self.p.video else { return };
        for c in &self.p.clips {
            if self.stored_blobs.insert(c.sound.hash.clone()) {
                self.store.put_blob(&c.sound.hash, c.sound.bytes.clone());
            }
        }
        self.store.save_draft(&v.name, v.size, &formats::draft_json(&self.p));
    }

    // -------------------------------------------------------------- groups and cues

    pub fn add_cue_here(&mut self) {
        if !self.has_video() {
            return;
        }
        let gid = match self.p.active_group() {
            Some(g) => g.id.clone(),
            None => self.p.add_group(None),
        };
        let time = self.now_ms() as i64;
        let g = self.p.group_mut(&gid).unwrap();
        let index = match g.cues.iter().position(|c| c.time_ms == time) {
            Some(i) => i,
            None => {
                g.cues.push(Cue { time_ms: time, label: String::new() });
                g.cues.sort_by_key(|c| c.time_ms);
                g.cues.iter().position(|c| c.time_ms == time).unwrap()
            }
        };
        self.p.selected_cue = Some((gid, index));
        self.p.selected_clip = None;
        self.changed();
    }
    pub fn move_cue(&mut self, gi: usize, ci: usize, frames: i64) {
        let f = self.p.clamp_frame(self.p.frame_of_ms(self.p.groups[gi].cues[ci].time_ms as f64) + frames);
        let ms = self.p.ms_of_frame(f) as i64;
        let g = &mut self.p.groups[gi];
        g.cues[ci].time_ms = ms;
        let label = g.cues[ci].label.clone();
        g.cues.sort_by_key(|c| c.time_ms);
        let index = g.cues.iter().position(|c| c.time_ms == ms && c.label == label).unwrap_or(0);
        self.p.selected_cue = Some((g.id.clone(), index));
        self.pause();
        self.seek_frame(f);
        self.changed();
    }
    pub fn remove_cue(&mut self, gi: usize, ci: usize) {
        if let Some(g) = self.p.groups.get_mut(gi) {
            if ci < g.cues.len() {
                g.cues.remove(ci);
            }
        }
        self.p.selected_cue = None;
        self.changed();
    }
    pub fn jump_cue(&mut self, dir: i32) {
        let now = self.now_ms() as i64;
        let cues = self.p.all_cues();
        let hit = if dir > 0 { cues.iter().find(|x| x.2 > now) } else { cues.iter().rev().find(|x| x.2 < now) };
        let Some(&(gi, ci, t)) = hit else { return };
        let gid = self.p.groups[gi].id.clone();
        self.p.active = Some(gid.clone());
        self.p.selected_cue = Some((gid, ci));
        self.p.selected_clip = None;
        self.pause();
        self.seek_ms(t as f64);
    }
    pub fn go_to_cue(&mut self, gi: usize, ci: usize) {
        let gid = self.p.groups[gi].id.clone();
        let t = self.p.groups[gi].cues[ci].time_ms;
        self.p.active = Some(gid.clone());
        self.p.selected_cue = Some((gid, ci));
        self.p.selected_clip = None;
        self.pause();
        self.seek_ms(t as f64);
    }
    pub fn delete_group(&mut self, gi: usize) {
        let g = &self.p.groups[gi];
        let sounds = self.p.clips.iter().filter(|c| c.group == g.id).count();
        let mut what = Vec::new();
        if !g.cues.is_empty() {
            what.push(format!("its {}", plural(g.cues.len(), "cue")));
        }
        if sounds > 0 {
            what.push(format!("leave its {} without a group", plural(sounds, "sound")));
        }
        if !what.is_empty() {
            let text = format!("Delete “{}”? This will {}{}.", g.name, if g.cues.is_empty() { "" } else { "delete " }, what.join(" and "));
            if !self.confirm(&text) {
                return;
            }
        }
        let id = self.p.groups.remove(gi).id;
        for c in &mut self.p.clips {
            if c.group == id {
                c.group.clear();
            }
        }
        if self.p.active.as_deref() == Some(id.as_str()) {
            self.p.active = self.p.groups.first().map(|g| g.id.clone());
        }
        self.p.selected_cue = None;
        self.changed();
    }

    // -------------------------------------------------------------- sounds

    /// The group a sound being added goes to: a new one named after it (Own groups), or the highlighted one.
    pub fn group_for_new(&mut self, name: &str) -> String {
        if self.settings.own_groups {
            return self.p.add_group(Some(name));
        }
        self.p.active_group().map(|g| g.id.clone()).unwrap_or_default()
    }
    /// Puts a ready clip on the timeline and selects it. A hidden group it goes to shows
    /// again, so that the sound is there to see.
    pub fn place_clip(&mut self, c: Clip) {
        if let Some(g) = self.p.group_mut(&c.group).filter(|g| g.hidden) {
            g.hidden = false;
        }
        self.p.selected_clip = Some(c.id.clone());
        self.p.picked.clear();
        self.p.selected_cue = None;
        self.p.clips.push(c);
        self.changed();
    }
    /// Places sound files at `at_ms` (default: the frame on screen), in the highlighted group.
    pub fn add_sounds(&mut self, paths: Vec<PathBuf>, at_ms: Option<f64>) {
        if !self.has_video() {
            self.say("Open the video first, then add sounds.", true);
            return;
        }
        let start_ms = at_ms.unwrap_or_else(|| self.now_ms());
        let token = self.open_token;
        self.spawn("Reading sounds", move || {
            let results = paths
                .into_iter()
                .map(|path| {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let sound = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| Sound::decode(Arc::new(b), &name));
                    (name, sound)
                })
                .collect();
            Job::Sounds { token, start_ms, results }
        });
    }
    fn recent_key(sound: &Sound) -> String {
        format!("{}:{}", sound.file_name, sound.bytes.len())
    }
    /// Adds a newly added sound file to the front of the Recent list (or leaves it where it is).
    pub fn remember_recent(&mut self, sound: &Arc<Sound>) {
        let key = Self::recent_key(sound);
        self.recent_cache.insert(key.clone(), sound.clone());
        if self.settings.recent.iter().any(|r| r.key == key) {
            return;
        }
        if self.stored_blobs.insert(sound.hash.clone()) {
            self.store.put_blob(&sound.hash, sound.bytes.clone());
        }
        self.settings.recent.insert(0, RecentEntry { key, name: stem(&sound.file_name), file_name: sound.file_name.clone(), blob: sound.hash.clone() });
        for old in self.settings.recent.split_off(RECENT_MAX.min(self.settings.recent.len())) {
            self.recent_cache.remove(&old.key);
        }
        self.settings_changed();
    }
    pub fn forget_recent(&mut self, key: &str) {
        self.settings.recent.retain(|r| r.key != key);
        self.recent_cache.remove(key);
        self.settings_changed();
    }
    /// Places a listed sound at the frame on screen, in the highlighted group, at its own volume and pitch.
    pub fn place_recent(&mut self, i: usize) {
        let Some(r) = self.settings.recent.get(i).cloned() else { return };
        if !self.has_video() {
            return;
        }
        self.pause();
        let start_ms = self.now_ms();
        if let Some(sound) = self.recent_cache.get(&r.key).cloned() {
            self.place_recent_sound(&r.name, sound, start_ms);
            return;
        }
        let read = self.store.blob_reader();
        let token = self.open_token;
        self.spawn("Reading the sound", move || {
            let result = read(&r.blob).ok_or_else(|| "not kept".to_string()).and_then(|b| Sound::decode(Arc::new(b), &r.file_name));
            Job::RecentSound { token, key: r.key, name: r.name, start_ms, result }
        });
    }
    fn place_recent_sound(&mut self, name: &str, sound: Arc<Sound>, start_ms: f64) {
        let mut c = Clip::new(sound, start_ms);
        c.name = name.to_string();
        c.group = self.group_for_new(name);
        self.place_clip(c);
    }
    pub fn remove_clips(&mut self, ids: &[String]) {
        self.p.remove_clips(ids);
        self.changed();
    }
    /// With Auto fade on: a cut end fades over at least the Auto fade length, and an edge dragged
    /// back to the file's own start or end loses the fade Auto fade gave it.
    pub fn fade_edge(&mut self, i: usize, start_edge: bool) {
        if !self.settings.auto_fade_on {
            return;
        }
        let ms = self.settings.auto_fade_ms;
        let c = &mut self.p.clips[i];
        let (cut, fade) = if start_edge { (c.trim_in_ms > 0.01, &mut c.fade_in_ms) } else { (c.trim_out_ms > 0.01, &mut c.fade_out_ms) };
        if cut {
            *fade = fade.max(ms);
        } else if *fade == ms {
            *fade = 0.0;
        }
    }
    /// Back to the whole file, with the audio where it was (so the start moves back by the head trimmed).
    pub fn untrim(&mut self, i: usize) {
        let head = self.p.clips[i].trim_in_ms / self.p.clips[i].speed;
        let start = self.p.ms_of_frame(((self.p.clips[i].start_ms - head).max(0.0) * self.p.fps / 1000.0).round() as i64);
        let auto = self.settings.auto_fade_ms;
        let c = &mut self.p.clips[i];
        c.start_ms = start;
        c.set_trim(0.0, 0.0);
        // Fades Auto fade put on the cut go with it; fades set by hand stay.
        if c.fade_in_ms == auto {
            c.fade_in_ms = 0.0;
        }
        if c.fade_out_ms == auto {
            c.fade_out_ms = 0.0;
        }
        self.changed();
    }

    // -------------------------------------------------------------- cutting

    /// Cuts the selected sounds in two at the frame on screen (those it is inside of). The
    /// pieces after the cut are the selection then, so the next cut or Delete is theirs.
    pub fn split_here(&mut self) {
        if !self.has_video() {
            return;
        }
        let ids = self.p.selected_clips();
        if ids.is_empty() {
            self.say("Select a sound first: S cuts the selected sounds in two at the playhead.", false);
            return;
        }
        self.split_clips(&ids);
    }
    /// Cuts each of `ids` in two at the frame on screen.
    pub fn split_clips(&mut self, ids: &[String]) {
        let at = self.now_ms();
        let mut later = Vec::new();
        for id in ids {
            let Some(i) = self.p.clip_index(id) else { continue };
            if let Some(new) = self.p.split_clip(i, at) {
                // With Auto fade on, neither side of the cut clicks.
                self.fade_edge(i, false);
                self.fade_edge(i + 1, true);
                later.push(new);
            }
        }
        if later.is_empty() {
            self.say(format!("The playhead is not inside {}: park it where the cut should be.", if ids.len() == 1 { "that sound" } else { "the selected sounds" }), false);
            return;
        }
        self.p.select_clips(&later);
        self.changed();
    }
    /// Takes what is between In and Out out of the selected sounds; the rest of each stays where
    /// it is.
    pub fn cut_out_range(&mut self) {
        if !self.has_video() {
            return;
        }
        let ids = self.p.selected_clips();
        if ids.is_empty() {
            self.say("Select a sound first: Shift+Del takes the part between In and Out out of the selected sounds.", false);
            return;
        }
        self.cut_range_out_of(&ids);
    }
    pub fn cut_range_out_of(&mut self, ids: &[String]) {
        let Some(Mark { in_ms: Some(a), out_ms: Some(b) }) = self.p.mark.filter(|_| self.p.mark_done()) else {
            self.say("Mark In and Out first (I and O, or Ctrl+Shift+drag on the timeline): the part of the sound between them is taken out.", false);
            return;
        };
        let was = self.p.clips.len();
        let mut touched = false;
        let mut keep: Vec<String> = Vec::new();
        for id in ids {
            let Some(c) = self.p.clip(id) else { continue };
            let before = (c.start_ms, c.trim_in_ms, c.trim_out_ms);
            let edges = self.p.cut_range(id, a, b);
            for (edge_id, start_edge) in &edges {
                if let Some(i) = self.p.clip_index(edge_id) {
                    self.fade_edge(i, *start_edge);
                }
                if !keep.contains(edge_id) {
                    keep.push(edge_id.clone());
                }
            }
            match self.p.clip(id) {
                Some(c) => {
                    touched |= (c.start_ms, c.trim_in_ms, c.trim_out_ms) != before;
                    if !keep.contains(id) {
                        keep.push(id.clone());
                    }
                }
                None => touched = true,
            }
        }
        if !touched && self.p.clips.len() == was {
            self.say(format!("In–Out is not over {}.", if ids.len() == 1 { "that sound" } else { "the selected sounds" }), false);
            return;
        }
        // What is left of them stays selected.
        self.p.select_clips(&keep);
        self.changed();
    }

    // -------------------------------------------------------------- copy and paste

    fn take_selected(&mut self) -> Vec<String> {
        let ids = self.p.selected_clips();
        if !ids.is_empty() {
            self.clipboard = ids.iter().filter_map(|id| self.p.clip(id)).cloned().collect();
            let names: Vec<&str> = self.clipboard.iter().map(|c| c.name.as_str()).collect();
            self.ctx.copy_text(names.join("\n"));
        }
        ids
    }
    fn taken_text(n: usize, first: &str) -> String {
        if n == 1 { format!("“{first}”") } else { format!("{n} sounds") }
    }
    fn paste_hint(n: usize) -> String {
        format!("Park on a frame and press Ctrl+V to place {} there{}.", if n == 1 { "it" } else { "them" }, if n > 1 { ", spaced as they were" } else { "" })
    }
    pub fn copy(&mut self, cut: bool) {
        if !self.has_video() {
            return;
        }
        let ids = self.take_selected();
        if ids.is_empty() {
            return;
        }
        let first = self.clipboard[0].name.clone();
        if cut {
            self.remove_clips(&ids);
        }
        let verb = if cut { "Cut" } else { "Copied" };
        self.say(format!("{verb} {}. {}", Self::taken_text(ids.len(), &first), Self::paste_hint(ids.len())), false);
    }
    pub fn paste(&mut self) {
        if !self.has_video() || self.clipboard.is_empty() {
            return;
        }
        self.pause();
        let first = self.clipboard.iter().map(|c| self.p.frame_of_ms(c.start_ms)).min().unwrap_or(0);
        let at = self.cur_frame();
        let made: Vec<Clip> = self
            .clipboard
            .iter()
            .map(|src| {
                let mut c = src.duplicate();
                c.start_ms = self.p.ms_of_frame((at + self.p.frame_of_ms(src.start_ms) - first).min(self.p.last_frame()));
                if self.p.group(&c.group).is_none() {
                    c.group.clear();
                }
                c
            })
            .collect();
        let ids: Vec<String> = made.iter().map(|c| c.id.clone()).collect();
        let n = made.len();
        self.p.clips.extend(made);
        self.p.select_clips(&ids);
        self.changed();
        if n > 1 {
            self.say(format!("Pasted {n} sounds from {}.", fmt_ms(self.p.ms_of_frame(at))), false);
        }
    }

    // -------------------------------------------------------------- file dialogs
    // Each open and save dialog starts in the folder it was last used in, apart from the others.

    fn dialog(&self, kind: &str) -> rfd::FileDialog {
        let (desc, exts): (&str, &[&str]) = match kind {
            "video" => ("Video", &VIDEO_EXTS),
            "load" => ("FoleyRec session, export or cue file", &["zip", "json"]),
            "sounds" | "palette" => ("Sound files", &AUDIO_EXTS),
            "cues" => ("FoleyRec cue file", &["json"]),
            "mix" => ("WAV file", &["wav"]),
            _ => ("FoleyRec zip", &["zip"]),
        };
        let mut d = rfd::FileDialog::new().add_filter(desc, exts);
        if let Some(dir) = self.settings.dialog_dirs.get(kind).filter(|d| d.is_dir()) {
            d = d.set_directory(dir);
        } else if let Some(dir) = self.p.video.as_ref().and_then(|v| v.path.parent()) {
            d = d.set_directory(dir);
        }
        d
    }
    fn remember_dir(&mut self, kind: &str, file: &Path) {
        if let Some(dir) = file.parent() {
            self.settings.dialog_dirs.insert(kind.to_string(), dir.to_path_buf());
            self.settings_changed();
        }
    }
    pub fn pick_files(&mut self, kind: &str) -> Vec<PathBuf> {
        let d = self.dialog(kind);
        let files = if matches!(kind, "sounds" | "palette") { d.pick_files().unwrap_or_default() } else { d.pick_file().into_iter().collect() };
        if let Some(f) = files.first() {
            self.remember_dir(kind, f);
        }
        files
    }
    pub fn save_path(&mut self, kind: &str, name: &str) -> Option<PathBuf> {
        let path = self.dialog(kind).set_file_name(name).save_file()?;
        self.remember_dir(kind, &path);
        Some(path)
    }
    pub fn open_dialog(&mut self, kind: &str) {
        let files = self.pick_files(kind);
        if files.is_empty() {
            return;
        }
        match kind {
            "palette" => self.load_palette_sounds(files),
            _ => self.take_files(files),
        }
    }

    // -------------------------------------------------------------- opening files

    /// Routes any file the user gives us - picked or dropped - to the right place.
    pub fn take_files(&mut self, files: Vec<PathBuf>) {
        let mut sounds = Vec::new();
        for path in files {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let lower = name.to_lowercase();
            if lower.ends_with(".zip") {
                self.spawn("Reading the zip", move || Job::ZipRead { result: std::fs::read(&path).map_err(|e| e.to_string()).and_then(formats::read_foley_zip) });
            } else if lower.ends_with(".json") {
                if !self.has_video() {
                    self.say("Open the video first, then load the cue file.", true);
                    continue;
                }
                if self.p.cue_count() > 0 && !self.confirm("Replace the cues you have here with the ones in that file?") {
                    continue;
                }
                let loaded = std::fs::read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| "That is not a FoleyRec cue file.".to_string()))
                    .and_then(|v| formats::load_cue_file(&mut self.p, &v));
                match loaded {
                    Ok(fps) => {
                        if let Some(f) = fps {
                            self.set_fps(f);
                        }
                        self.changed();
                    }
                    Err(e) => self.say(e, true),
                }
            } else if is_audio_name(&name) {
                sounds.push(path);
            } else if is_video_name(&name) {
                if self.p.dirty && self.p.has_work() && !self.confirm("Open another video? What you placed stays saved as a draft for the current video.") {
                    continue;
                }
                self.open_video(path);
            } else {
                self.say(format!("Don't know what to do with {name}."), true);
            }
        }
        if !sounds.is_empty() {
            self.add_sounds(sounds, None);
        }
    }

    pub fn open_video(&mut self, path: PathBuf) {
        self.open_token += 1;
        let token = self.open_token;
        self.persist(true);
        self.stop_preview();
        self.engine.pause();
        self.engine.set_video_audio(None);
        self.video_audio = None;
        self.playing = false;
        self.video = None;
        self.video_tex = None;
        self.tex_frame = -1;
        self.video_peaks = None;
        self.cur_t = 0.0;
        self.shown_decoder_error = false;
        self.p = Project::default();
        self.history.reset(&self.p);
        self.sync_clips();
        self.notice = None;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.pending_video = Some(name.clone());
        self.pending_export = None;
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.spawn("Opening the video", move || {
            let result = video::probe(&path);
            Job::Probed { token, path, name, size, result }
        });
    }

    fn on_probed(&mut self, path: PathBuf, name: String, size: u64, info: VideoInfo) {
        self.pending_video = None;
        self.p.video = Some(VideoFile { path: path.clone(), name: name.clone(), size, duration_s: info.duration_s, width: info.width, height: info.height });
        self.p.project_name = stem(&name);
        let mut session = false;
        if let Some(waiting) = self.pending_session.take() {
            // A session opened before any video was waiting for this one: it takes the place of the draft.
            let wanted = waiting.session.as_ref().and_then(|s| s["video"]["file_name"].as_str()).unwrap_or("").to_string();
            if wanted.is_empty() || wanted == name || self.confirm(&format!("The session you loaded was saved for “{wanted}”. Open it on “{name}” anyway?")) {
                self.apply_session(waiting);
                session = true;
            }
        }
        if !session && !self.restore_draft() {
            self.p.fps = info.fps.unwrap_or(24.0);
            self.p.add_group(Some("Events"));
        }
        if self.p.project_id.is_empty() {
            self.p.project_id = new_id(12);
        }
        let ctx = self.ctx.clone();
        self.video = Some(VideoPlayer::open(&path, &info, self.p.fps, Arc::new(move || ctx.request_repaint())));
        self.seek_frame(0);
        self.p.dirty = false;
        self.sync_clips();
        self.history.reset(&self.p); // undo goes back to the video as opened, no further
        if let Some(export) = self.pending_export.take() {
            self.load_project_zip(export);
        }
        if info.has_audio {
            let token = self.open_token;
            self.spawn("Reading the video's sound", move || {
                let audio = video::extract_audio(&path).ok().flatten().map(Arc::new);
                let peaks = audio.as_ref().map(|a| a.peaks(4000)).unwrap_or_default();
                Job::VideoAudio { token, audio, peaks }
            });
        }
    }

    /// Brings back this video's draft. False if there is none (or it is empty).
    fn restore_draft(&mut self) -> bool {
        let Some(v) = &self.p.video else { return false };
        let Some(d) = self.store.load_draft(&v.name, v.size) else { return false };
        let Ok(fps) = formats::load_cue_file(&mut self.p, &d) else { return false };
        if let Some(f) = fps {
            self.p.fps = f;
        }
        let e = &d["editor"];
        self.p.project_id = e["project_id"].as_str().unwrap_or("").to_string();
        if let Some(n) = e["project_name"].as_str().filter(|s| !s.is_empty()) {
            self.p.project_name = n.to_string();
        }
        self.p.frame_base = e["frame_base"].as_i64().unwrap_or(0);
        formats::apply_flags(&mut self.p.groups, e);
        formats::apply_speakers(&e["speakers"], &mut self.p.buses, &mut self.p.groups);
        formats::apply_rows(&e["rows"], &mut self.p);
        if let Some(a) = e["active_group"].as_str().filter(|a| self.p.group(a).is_some()) {
            self.p.active = Some(a.to_string());
        }
        if let Some(view) = formats::valid_view(&e["view"]) {
            self.p.view = view;
        }
        let metas = e["clips"].as_array().map_or(0, |a| a.len());
        if metas > 0 {
            let read = self.store.blob_reader();
            let token = self.open_token;
            self.spawn("Restoring the draft", move || {
                let (clips, lost) = formats::draft_clips(&d, &read);
                Job::DraftClips { token, clips, lost }
            });
        }
        !self.p.groups.is_empty() || metas > 0
    }

    /// Opens a session; with no video open yet, keeps it until one is opened.
    fn open_session(&mut self, opened: Opened) {
        let wanted = opened.session.as_ref().map(|s| s["video"].clone()).unwrap_or(Value::Null);
        let wanted_name = wanted["file_name"].as_str().unwrap_or("").to_string();
        let Some(v) = &self.p.video else {
            self.say(
                if wanted_name.is_empty() { "Session loaded. Open its video to continue.".to_string() } else { format!("Session loaded. Open its video (<b>{wanted_name}</b>) to continue.") },
                false,
            );
            self.pending_session = Some(opened);
            return;
        };
        let same = wanted_name == v.name && wanted["size"].as_u64().is_none_or(|s| s == 0 || s == v.size);
        if !same && !self.confirm(&format!("This session was saved for “{}”. Open it on “{}” anyway?", if wanted_name.is_empty() { "another video" } else { &wanted_name }, v.name)) {
            return;
        }
        if same && self.p.has_work() && self.p.dirty && !self.confirm("Replace what is here with the saved session?") {
            return;
        }
        self.apply_session(opened);
    }

    /// Replaces everything here with exactly what the session holds (its sounds arrive when decoded).
    fn apply_session(&mut self, opened: Opened) {
        self.pause();
        self.p.clips.clear();
        self.p.selected_cue = None;
        self.p.selected_clip = None;
        self.p.picked.clear();
        let m = &opened.manifest;
        let s = opened.session.clone().unwrap_or(Value::Null);
        self.p.groups = formats::read_groups(&m["cue_groups"]);
        if let Some(f) = m["video"]["fps"].as_f64().filter(|f| *f > 0.0) {
            self.set_fps(f);
        }
        self.p.project_id = m["id"].as_str().filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| new_id(12));
        if let Some(n) = m["name"].as_str() {
            self.p.project_name = n.to_string();
        }
        self.p.frame_base = s["frame_base"].as_i64().unwrap_or(0);
        formats::apply_flags(&mut self.p.groups, &s);
        formats::apply_speakers(&s["speakers"], &mut self.p.buses, &mut self.p.groups);
        formats::apply_rows(&s["rows"], &mut self.p);
        self.p.active = s["active_group"].as_str().filter(|a| self.p.group(a).is_some()).map(String::from).or_else(|| self.p.groups.first().map(|g| g.id.clone()));
        if let Some(view) = formats::valid_view(&s["view"]) {
            self.p.view = view;
        }
        self.sync_clips();
        self.history.reset(&self.p);
        self.load_takes(opened, true);
    }

    /// Adds an export's groups and sounds to what is here (a sound already here is replaced).
    fn load_project_zip(&mut self, opened: Opened) {
        for g in formats::read_groups(&opened.manifest["cue_groups"]) {
            if self.p.group(&g.id).is_none() {
                self.p.groups.push(g);
            }
        }
        if self.p.active_group().is_none() {
            self.p.active = self.p.groups.first().map(|g| g.id.clone());
        }
        // Keep the export's identity when starting from it, so Blender updates the same speakers.
        if self.p.clips.is_empty() {
            if let Some(id) = opened.manifest["id"].as_str().filter(|s| !s.is_empty()) {
                self.p.project_id = id.to_string();
                if let Some(n) = opened.manifest["name"].as_str() {
                    self.p.project_name = n.to_string();
                }
            }
        }
        self.changed();
        self.load_takes(opened, false);
    }

    fn load_takes(&mut self, opened: Opened, session: bool) {
        let token = self.open_token;
        let manifest = opened.manifest.clone();
        self.say("Reading the sounds…", false);
        self.spawn("Reading the sounds", move || {
            let (clips, missing) = formats::load_takes(&opened);
            Job::Takes { token, session, manifest, clips, missing }
        });
    }

    // -------------------------------------------------------------- saving

    pub fn save_cues(&mut self) {
        let Some(v) = self.p.video.clone() else { return };
        let Some(path) = self.save_path("cues", &format!("{}.foleycues.json", stem(&v.name))) else { return };
        let bytes = serde_json::to_vec_pretty(&formats::cue_file(&self.p)).unwrap_or_default();
        match std::fs::write(&path, bytes) {
            Ok(()) => {
                self.p.dirty = false;
                self.say(format!("Saved {}.", path.file_name().unwrap_or_default().to_string_lossy()), false);
            }
            Err(e) => self.say(format!("Could not save “{}”: {e}", path.display()), true),
        }
    }

    pub fn save_project(&mut self) {
        let Some(v) = self.p.video.clone() else { return };
        if self.p.clips.is_empty() {
            self.say("Place at least one sound first. (Cues on their own are saved with “Save cues”.)", true);
            return;
        }
        let Some(path) = self.save_path("blender", &format!("{}.foleyrec.zip", stem(&v.name))) else { return };
        let Some(snap) = Snapshot::of(&self.p) else { return };
        let frame_base = self.p.frame_base;
        self.p.dirty = false;
        self.say("Saving…", false);
        self.spawn("Saving for Blender", move || {
            let built = formats::build_zip(&snap, false);
            let message = std::fs::write(&path, &built.zip).map_err(|e| format!("Could not save “{}”: {e}", path.display())).map(|_| {
                let n = snap.clips.len();
                let mixed: usize = built.mixes.iter().map(|m| m.1).sum();
                let speakers = n - mixed + built.mixes.len();
                let mix_text = if built.mixes.is_empty() {
                    String::new()
                } else {
                    let names: Vec<String> = built.mixes.iter().map(|m| format!("“{}”", m.0)).collect();
                    format!(" ({} mixed down: {} in all)", names.join(", "), plural(speakers, "speaker"))
                };
                // Only name a number if the user told us the render's numbering; otherwise Blender's default is right.
                let start = if frame_base != 0 { format!(" Set “Video Starts at Frame” to {frame_base}.") } else { String::new() };
                format!("Saved {}{mix_text}. In Blender: File > Import > FoleyRec.{start}", plural(n, "sound"))
            });
            Job::Saved { message }
        });
    }

    pub fn save_session(&mut self) {
        let Some(v) = self.p.video.clone() else { return };
        let Some(path) = self.save_path("session", &format!("{}.foleysession.zip", stem(&v.name))) else { return };
        let Some(snap) = Snapshot::of(&self.p) else { return };
        let cues = self.p.cue_count();
        self.p.dirty = false;
        self.say("Saving…", false);
        self.spawn("Saving the session", move || {
            let built = formats::build_zip(&snap, true);
            let message = std::fs::write(&path, &built.zip).map_err(|e| format!("Could not save “{}”: {e}", path.display())).map(|_| {
                format!(
                    "Session saved: {} and {}. Load it here later with “Load…” (Blender can import it too). The video itself is not in it.",
                    plural(cues, "cue"),
                    plural(snap.clips.len(), "sound")
                )
            });
            Job::Saved { message }
        });
    }

    /// Whether a mix is being written now.
    pub fn mixing(&self) -> bool {
        self.busy.iter().any(|b| b.1 == MIXING)
    }

    /// “Mix to WAV”: asks where to, and writes the mix there (see `mix_to`).
    pub fn save_mix(&mut self) {
        let Some(v) = self.p.video.clone() else { return };
        if let Err(why) = self.mix_clips() {
            self.say(why, true);
            return;
        }
        let Some(path) = self.save_path("mix", &format!("{}_mix.wav", stem(&v.name))) else { return };
        self.mix_to(path);
    }

    /// What goes into the mix: every sound that plays, as playback has it, and the video's own
    /// sound after them if that is asked for. Or why there is nothing to mix.
    fn mix_clips(&self) -> Result<(Vec<PlayClip>, Option<PlayClip>), &'static str> {
        let clips = self.p.play_clips();
        let video = self.video_audio.clone().filter(|_| self.settings.mix_video_sound).map(PlayClip::whole);
        if !clips.is_empty() || video.is_some() {
            Ok((clips, video))
        } else if self.p.clips.is_empty() {
            Err("Place at least one sound first: there is nothing to mix yet.")
        } else {
            Err("Every sound here is muted, so there is nothing to mix.")
        }
    }

    /// Writes everything that plays as one WAV file at `path`, exactly as it is heard here:
    /// timing, trims, fades, volume (lines and mix speakers too), pitch and speed. The file
    /// starts where the video starts, so it lines up with it in any other program, and runs to
    /// the video's end, or to the end of the last sound if that is later.
    pub fn mix_to(&mut self, path: PathBuf) {
        let (mut clips, video) = match self.mix_clips() {
            Ok(c) => c,
            Err(why) => return self.say(why, true),
        };
        let sounds = clips.len();
        let left_out = self.p.clips.iter().filter(|c| c.kept_ms() > 0.0).count() - sounds;
        let end_s = clips.iter().map(|c| c.end_s()).fold(self.p.duration(), f64::max);
        let with_video = video.is_some();
        clips.extend(video);
        let channels = clips.iter().map(|c| c.audio.channel_count()).max().unwrap_or(1).clamp(1, 2);
        let bits = if matches!(self.settings.mix_bits, 16 | 32) { self.settings.mix_bits } else { 24 };
        let rate = formats::MIX_RATE;
        let frames = ((end_s * rate as f64).ceil() as usize).max(1);
        self.say("Mixing…", false);
        self.spawn(MIXING, move || {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let written = std::fs::File::create(&path).and_then(|file| {
                let done = crate::wav::write_mix(&mut std::io::BufWriter::new(file), &clips, frames, rate, channels, bits);
                if done.is_err() {
                    let _ = std::fs::remove_file(&path); // half a mix is no use to anyone
                }
                done
            });
            let peak = match written {
                Ok(peak) => peak as f64,
                Err(e) => return Job::Mixed { text: format!("Could not save “{}”: {e}", path.display()), error: true },
            };
            let what = match (sounds, with_video) {
                (0, _) => "the video's sound".to_string(),
                (n, true) => format!("{} and the video's sound", plural(n, "sound")),
                (n, false) => plural(n, "sound"),
            };
            let format = if bits == 32 { "32-bit float".to_string() } else { format!("{bits}-bit") };
            let over = 20.0 * peak.log10();
            let loudest = if peak < 1e-6 { "silent".to_string() } else { format!("peak {} dB", signed((over * 10.0).round() / 10.0)) };
            let muted = if left_out > 0 { format!(" {} left out.", plural(left_out, "muted sound")) } else { String::new() };
            let clipped = peak > 1.0 && bits != 32;
            let clip_text = if clipped {
                format!(" At its loudest the mix is {over:.1} dB over full scale, and it was clipped there: turn the sounds down by that much, or mix to 32-bit float, which keeps it whole.")
            } else {
                String::new()
            };
            Job::Mixed {
                text: format!("Mixed {what} into {name}: {}, {}, {} kHz, {format}, {loudest}.{muted}{clip_text}", fmt_ms(frames as f64 * 1000.0 / rate as f64), if channels == 1 { "mono" } else { "stereo" }, rate / 1000),
                error: clipped,
            }
        });
    }

    /// Back to an empty editor: no video, cues, sounds or palette sounds. This video's draft goes
    /// too, so opening it again starts clean. Recent sounds and settings stay.
    pub fn new_session(&mut self) {
        if self.has_video() || !self.palette.shelf.is_empty() || self.pending_session.is_some() {
            let ask = if self.p.has_work() && self.p.dirty {
                "Start a new, empty session? The cues and sounds here have changes that are not saved in a session file, and they will be gone."
            } else {
                "Start a new, empty session?"
            };
            if !self.confirm(ask) {
                return;
            }
        }
        if let Some(v) = &self.p.video {
            self.store.remove_draft(&v.name, v.size);
        }
        self.draft_due = None;
        self.open_token += 1;
        self.stop_preview();
        self.engine.pause();
        self.engine.set_video_audio(None);
        self.video_audio = None;
        self.playing = false;
        self.video = None;
        self.video_tex = None;
        self.tex_frame = -1;
        self.video_peaks = None;
        self.cur_t = 0.0;
        self.pending_session = None;
        self.pending_export = None;
        self.pending_video = None;
        self.p = Project::default();
        self.history.reset(&self.p);
        self.sync_clips();
        self.palette = Palette::empty();
        self.settings_changed();
        self.notice = None;
    }

    // -------------------------------------------------------------- jobs

    fn process_jobs(&mut self) {
        while let Ok((id, job)) = self.rx.try_recv() {
            self.busy.retain(|b| b.0 != id);
            match job {
                Job::Probed { token, path, name, size, result } => {
                    if token != self.open_token {
                        continue;
                    }
                    match result {
                        Ok(info) => self.on_probed(path, name, size, info),
                        Err(e) => {
                            self.pending_video = None;
                            self.say(
                                format!("Could not open that video ({e}). If it is an unusual format, make a copy that plays anywhere - the timing stays identical:<br><code>ffmpeg -i \"{name}\" -c:v libx264 -crf 20 -c:a aac preview.mp4</code>"),
                                true,
                            );
                        }
                    }
                }
                Job::VideoAudio { token, audio, peaks } => {
                    if token == self.open_token {
                        self.video_audio = audio;
                        self.apply_engine_audio();
                        self.video_peaks = (!peaks.is_empty()).then_some(peaks);
                    }
                }
                Job::DraftClips { token, clips, lost } => {
                    if token != self.open_token {
                        continue;
                    }
                    for c in &clips {
                        self.stored_blobs.insert(c.sound.hash.clone());
                    }
                    let n = clips.len();
                    self.p.clips.extend(clips);
                    self.p.drop_dangling_groups();
                    // The draft as it was is where undo starts, also if something was done meanwhile.
                    self.history.absorb_clips(&self.p.clips[self.p.clips.len() - n..]);
                    self.sync_clips();
                    if lost > 0 {
                        self.say(format!("{} from last time could not be restored (the audio is no longer kept). Add {} again.", plural(lost, "sound"), if lost == 1 { "it" } else { "them" }), true);
                    }
                }
                Job::Sounds { token, start_ms, results } => {
                    if token != self.open_token {
                        continue;
                    }
                    let mut failed = Vec::new();
                    let mut last = None;
                    for (name, r) in results {
                        match r {
                            Ok(sound) => {
                                let mut c = Clip::new(sound.clone(), start_ms);
                                c.group = self.group_for_new(&c.name.clone());
                                last = Some(c.id.clone());
                                self.remember_recent(&sound);
                                self.p.clips.push(c);
                            }
                            Err(_) => failed.push(name),
                        }
                    }
                    if let Some(id) = last {
                        self.p.selected_clip = Some(id);
                        self.p.picked.clear();
                        self.p.selected_cue = None;
                        self.changed();
                    }
                    if !failed.is_empty() {
                        self.say(format!("Could not read as sound: {}", failed.join(", ")), true);
                    }
                }
                Job::RecentSound { token, key, name, start_ms, result } => match result {
                    Ok(sound) => {
                        self.recent_cache.insert(key, sound.clone());
                        if token == self.open_token {
                            self.place_recent_sound(&name, sound, start_ms);
                        }
                    }
                    Err(_) => {
                        self.forget_recent(&key);
                        self.say(format!("“{name}” is no longer kept, so it was taken off the list. Add the file again."), true);
                    }
                },
                Job::ZipRead { result } => match result {
                    Ok(opened) if opened.session.is_some() => self.open_session(opened),
                    Ok(opened) if !self.has_video() && self.pending_video.is_some() => self.pending_export = Some(opened),
                    Ok(_) if !self.has_video() => self.say("Open the video first, then load the export.", true),
                    Ok(opened) => self.load_project_zip(opened),
                    Err(e) => self.say(e, true),
                },
                Job::Takes { token, session, manifest, clips, missing } => {
                    if token != self.open_token {
                        continue;
                    }
                    let added = clips.len();
                    if session {
                        self.p.clips = clips;
                    } else {
                        for c in clips {
                            self.p.clips.retain(|x| x.id != c.id);
                            self.p.clips.push(c);
                        }
                    }
                    self.p.drop_dangling_groups();
                    self.changed();
                    let miss = if missing.is_empty() { String::new() } else { format!(" Could not read: {}.", missing.join(", ")) };
                    if session {
                        self.history.reset(&self.p);
                        self.p.dirty = false; // exactly what is in the file
                        self.say(format!("Session opened: {} and {}.{miss}", plural(self.p.cue_count(), "cue"), plural(added, "sound")), !missing.is_empty());
                    } else {
                        let other = (manifest["video"]["duration_ms"].as_f64().unwrap_or(0.0) - self.p.duration() * 1000.0).abs() > 500.0;
                        let note = if other { " It was made for a video of a different length." } else { "" };
                        self.say(format!("Loaded {}.{miss}{note}", plural(added, "sound")), !missing.is_empty());
                    }
                }
                Job::Saved { message } => match message {
                    Ok(m) => self.say(m, false),
                    Err(e) => {
                        self.p.dirty = true;
                        self.say(e, true)
                    }
                },
                Job::Mixed { text, error } => self.say(text, error),
                Job::Palette(job) => self.on_palette_job(job),
                Job::LiveReady { token, msg, files, errors } => self.on_live_ready(token, msg, files, errors),
            }
        }
    }

    // -------------------------------------------------------------- keyboard

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let mut presses: Vec<(Key, Key, Modifiers)> = Vec::new(); // (logical, physical, modifiers)
        let mut clip_events = Vec::new();
        ctx.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } => presses.push((*key, physical_key.unwrap_or(*key), *modifiers)),
                    egui::Event::Copy => clip_events.push(0),
                    egui::Event::Cut => clip_events.push(1),
                    egui::Event::Paste(_) => clip_events.push(2),
                    _ => {}
                }
            }
        });
        if !typing {
            for ev in clip_events {
                match ev {
                    0 => self.copy(false),
                    1 => self.copy(true),
                    _ => self.paste(),
                }
            }
        }
        // The editor's keys are taken out of the input, so a focused button does not also act on
        // Space or Enter, and the arrows do not move keyboard focus.
        if !typing && (self.has_video() || self.palette.open) {
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(e, egui::Event::Key { key: Key::Space | Key::Enter | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Escape, modifiers, .. } if !modifiers.ctrl && !modifiers.command && !modifiers.alt)
                })
            });
        }
        let digit = |k: Key| -> usize {
            match k {
                Key::Num1 => 1, Key::Num2 => 2, Key::Num3 => 3, Key::Num4 => 4, Key::Num5 => 5,
                Key::Num6 => 6, Key::Num7 => 7, Key::Num8 => 8, Key::Num9 => 9, _ => 0,
            }
        };
        for (key, phys, m) in presses {
            let ctrl = m.ctrl || m.command;
            if self.has_video() && ctrl && !m.alt && !m.shift && key == Key::S {
                self.save_session();
                continue;
            }
            if self.has_video() && ctrl && !m.alt && !m.shift && key == Key::A && !typing && !self.p.clips.is_empty() {
                // (Every sound in sight: not those of hidden groups.)
                let all: Vec<String> = self.p.clips.iter().filter(|c| self.p.shows(c)).map(|c| c.id.clone()).collect();
                self.p.select_clips(&all);
                continue;
            }
            if ctrl && !m.alt && !typing && matches!(key, Key::Z | Key::Y) {
                if key == Key::Y || m.shift {
                    self.redo();
                } else {
                    self.undo();
                }
                continue;
            }
            // The palette plays on its own, with or without a video.
            if key == Key::Space && m.shift && !ctrl && !m.alt && !typing && self.palette.open && self.palette.audio.is_some() {
                self.toggle_palette_play();
                continue;
            }
            if m.alt && !ctrl && !m.shift && digit(phys) > 0 {
                if let Some(key) = self.palette.shelf.get(digit(phys) - 1).map(|e| e.key.clone()) {
                    self.show_palette_sound(&key);
                }
                continue;
            }
            if !typing && !ctrl && !m.alt && (key == Key::F1 || key == Key::Questionmark || (key == Key::Slash && m.shift)) {
                self.show_shortcuts = !self.show_shortcuts;
                continue;
            }
            if !typing && key == Key::Escape && self.show_shortcuts {
                self.show_shortcuts = false;
                continue;
            }
            // The palette is there without a video too.
            if key == Key::P && !typing && !ctrl && !m.alt {
                self.toggle_preview();
                continue;
            }
            if typing || !self.has_video() || ctrl || m.alt {
                continue;
            }
            let d = digit(phys);
            match key {
                _ if m.shift && d > 0 => self.place_recent(d - 1),
                Key::Space => self.toggle_play(),
                Key::ArrowLeft if m.shift => self.step_ms_by(-1000.0),
                Key::ArrowLeft => self.step_frames(-1),
                Key::ArrowRight if m.shift => self.step_ms_by(1000.0),
                Key::ArrowRight => self.step_frames(1),
                Key::M => self.add_cue_here(),
                Key::S => self.split_here(),
                Key::V => self.set_vol_mode(!self.tl.vol_mode),
                Key::A => self.open_dialog("sounds"),
                Key::I => {
                    let ms = self.now_ms();
                    self.p.set_mark(true, ms);
                    self.mark_changed(false);
                }
                Key::O => {
                    let ms = self.p.ms_of_frame(self.cur_frame() + 1);
                    self.p.set_mark(false, ms);
                    self.mark_changed(true);
                }
                Key::Enter if self.palette.open => self.place_from_palette(),
                Key::Escape if self.p.mark.is_some() || self.palette.preview.is_some() => {
                    self.stop_preview();
                    self.clear_mark();
                }
                Key::Escape if self.p.selected_clip.is_some() => self.p.select_clips(&[]),
                Key::OpenBracket => self.jump_cue(-1),
                Key::CloseBracket => self.jump_cue(1),
                Key::Delete | Key::Backspace if m.shift => self.cut_out_range(),
                Key::Delete | Key::Backspace if !self.p.selected_clips().is_empty() => {
                    let ids = self.p.selected_clips();
                    self.remove_clips(&ids);
                }
                Key::Delete | Key::Backspace if self.p.selected_cue.is_some() => {
                    let (gid, ci) = self.p.selected_cue.clone().unwrap();
                    if let Some(gi) = self.p.group_index(&gid) {
                        self.remove_cue(gi, ci);
                    }
                }
                _ if d > 0 && d <= self.p.groups.len() => {
                    self.p.active = Some(self.p.groups[d - 1].id.clone());
                    self.p.selected_cue = None;
                }
                _ => {}
            }
        }
    }

    // -------------------------------------------------------------- In / Out

    /// `anchor_end`: which end of the palette's pick stays put when the range's length changes.
    pub fn mark_changed(&mut self, anchor_end: bool) {
        self.fit_sel_to_mark(anchor_end);
    }
    pub fn clear_mark(&mut self) {
        if self.p.mark.take().is_some() {
            self.mark_changed(false);
        }
    }
    /// Moves one edge of the In–Out range to frame boundary `frame`. The palette's pick grows or
    /// shrinks on that same side, so the range can only grow as far as the recording goes.
    pub fn set_mark_edge(&mut self, is_in: bool, frame: i64) {
        let Some(m) = self.p.mark else { return };
        let sel = if self.palette.audio.is_some() && self.p.mark_done() { self.palette.sel } else { None };
        let dur = self.palette.audio.as_ref().map_or(0.0, |a| a.duration_s());
        let fps = self.p.fps;
        let mut m2 = m;
        if is_in {
            let out_f = m.out_ms.map(|o| self.p.frame_of_ms(o)).unwrap_or(self.p.last_frame() + 1);
            let mut lo = 0;
            if let Some(s) = sel {
                lo = lo.max((out_f as f64 - s[1] * fps - 1e-6).ceil() as i64);
            }
            m2.in_ms = Some(self.p.ms_of_frame(frame.min(out_f - 1).max(lo)));
        } else {
            let in_f = m.in_ms.map(|i| self.p.frame_of_ms(i)).unwrap_or(0);
            let mut hi = self.p.last_frame() + 1;
            if let Some(s) = sel {
                hi = hi.min((in_f as f64 + (dur - s[0]) * fps + 1e-6).floor() as i64);
            }
            m2.out_ms = Some(self.p.ms_of_frame(frame.max(in_f + 1).min(hi)));
        }
        self.p.mark = Some(m2);
        self.mark_changed(is_in);
    }

    // -------------------------------------------------------------- drawing: video frame

    fn update_video_texture(&mut self, ctx: &egui::Context) {
        let Some(video) = &self.video else { return };
        let frame = self.cur_frame();
        video.request(frame, self.playing);
        let shown = match video.get(frame) {
            Some(f) => Some((frame, f)),
            None if self.playing => video.latest_at_or_before(frame, (self.p.fps * 2.0) as i64),
            None => None, // scrubbing: keep the last picture until this one lands
        };
        if let Some((n, f)) = shown {
            if n != self.tex_frame || self.video_tex.is_none() {
                let image = egui::ColorImage::from_rgba_premultiplied([f.width, f.height], &f.rgba);
                match &mut self.video_tex {
                    Some(t) => t.set(image, TextureOptions::LINEAR),
                    None => self.video_tex = Some(ctx.load_texture("video", image, TextureOptions::LINEAR)),
                }
                self.tex_frame = n;
                self.video_size = [f.width, f.height];
            }
        }
        if !self.shown_decoder_error {
            if let Some(e) = video.error() {
                self.shown_decoder_error = true;
                self.say(format!("ffmpeg could not decode the video: {e}"), true);
            }
        }
    }

    // -------------------------------------------------------------- for the layout

    pub fn pending_video_name(&self) -> Option<&str> {
        self.pending_video.as_deref()
    }
    pub fn video_texture(&self) -> Option<egui::TextureId> {
        self.video_tex.as_ref().map(|t| t.id())
    }
    pub fn video_size(&self) -> [usize; 2] {
        self.video_size
    }
    /// The video a session loaded before any video is waiting for.
    pub fn pending_session_video(&self) -> Option<String> {
        self.pending_session.as_ref().map(|o| o.session.as_ref().and_then(|s| s["video"]["file_name"].as_str()).unwrap_or("the video").to_string())
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let (hovering, dropped, pos) = ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone(), i.pointer.latest_pos()));
        self.files_hovering = hovering;
        let paths: Vec<PathBuf> = dropped.into_iter().map(|f| f.path().to_path_buf()).collect();
        if paths.is_empty() {
            return;
        }
        // Sounds dropped on the palette go into the palette, not onto the timeline.
        let sounds: Vec<PathBuf> = paths.iter().filter(|p| is_audio_name(&p.to_string_lossy())).cloned().collect();
        let on_palette = self.palette.open && pos.is_some_and(|p| self.palette.rect.is_some_and(|r| r.contains(p)));
        if !sounds.is_empty() && on_palette {
            self.load_palette_sounds(sounds);
        } else {
            self.take_files(paths);
        }
    }
}

impl App {
    /// Shares the height under the header between the picture, the timeline and the palette:
    /// the timeline and the spectrogram get what they ask for (the heights dragged, or their
    /// own), as long as some of the picture is left; `stage_h` is all there is.
    fn plan_stage(&mut self, stage_h: f32) {
        use crate::palette::SPEC_H_MIN;
        let (tl_on, spec_on) = (self.has_video(), self.palette.open);
        // The bars and gaps around the two, as they were drawn last.
        let around = match self.stage_drawn {
            Some((all, tl, spec)) => (all - tl - spec).max(0.0),
            None => 10.0 + (if tl_on { 130.0 } else { 0.0 }) + (if spec_on { 90.0 } else { 0.0 }),
        };
        let room = (stage_h - MIN_VIEWER - around).max(0.0);
        let spec_want = if spec_on { self.settings.spec_h.max(SPEC_H_MIN) } else { 0.0 };
        let mut tl_h = 0.0;
        // The most the spectrogram can have: what a timeline with a height of its own leaves it.
        let mut spec_most = room;
        if tl_on {
            let (full, least) = (self.timeline_full_h(), self.timeline_min_h());
            let most = (room - if spec_on { SPEC_H_MIN } else { 0.0 }).max(least);
            tl_h = match self.settings.timeline_h {
                Some(h) => h.min(most).max(least),
                // By itself it is as tall as its rows, up to most of the room, and gives way to
                // the palette (its rows scroll).
                None => full.min((room * 0.62).min(room - spec_want).max(least)),
            }
            .round();
            self.tl.max_height = most;
            spec_most = room - if self.settings.timeline_h.is_some() { tl_h } else { least };
        }
        self.tl.height = tl_h;
        self.spec_h_max = spec_most.max(SPEC_H_MIN);
        self.spec_h = self.settings.spec_h.min(self.spec_h_max).max(SPEC_H_MIN).round();
    }
}

impl App {
    /// The side panel's left edge: drag it to make the panel wider or narrower; a double-click
    /// gives it its usual width. (Done by hand rather than by egui's own resizable panels, which
    /// grow with their contents.)
    fn side_edge(&mut self, ui: &mut egui::Ui, whole: Rect, side_w: f32) {
        let x = whole.right() - side_w;
        let (top, bottom) = (self.tl_top_of_stage(whole), whole.bottom());
        let strip = Rect::from_min_max(pos2(x - 4.0, top), pos2(x + 4.0, bottom));
        let resp = ui.interact(strip, ui.id().with("side-edge"), Sense::click_and_drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter().rect_filled(Rect::from_min_max(pos2(x - 1.0, top), pos2(x + 1.0, bottom)), 0.0, theme::TEAL);
        }
        let mut want = None;
        if let (true, Some(p)) = (resp.dragged(), ui.ctx().pointer_latest_pos()) {
            want = Some((whole.right() - p.x).round().min(whole.width() - MIN_STAGE_W).clamp(SIDE_W_RANGE.0, SIDE_W_RANGE.1));
        }
        if resp.double_clicked() {
            want = Some(SIDE_W);
        }
        resp.on_hover_text("Drag to make the side panel wider or narrower. Double-click: its usual width.");
        if let Some(w) = want.filter(|w| *w != self.settings.side_w) {
            self.settings.side_w = w;
            self.settings_changed();
        }
    }
    /// Where the side panel begins, under the header.
    fn tl_top_of_stage(&self, whole: Rect) -> f32 {
        self.header_bottom.max(whole.top())
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.press_serial += 1;
        }
        self.process_jobs();
        self.link_tick();
        self.handle_drops(&ctx);
        // Playback: the audio clock drives the playhead.
        if self.playing && (self.local_play || !self.audio_in_blender()) {
            self.cur_t = self.engine.position();
            if !self.engine.is_playing() {
                self.playing = false;
                self.set_local_play(false);
                if self.palette.preview_with_video() {
                    self.stop_preview();
                }
            }
        }
        self.palette_tick();
        self.handle_keys(&ctx);
        if self.playing {
            self.keep_playhead_in_view();
        }
        self.update_video_texture(&ctx);

        let bar = |fill| egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, theme::BORDER));
        let header = egui::Panel::top("header").frame(bar(theme::BG).inner_margin(egui::Margin::symmetric(14, 9))).show(ui, |ui| self.header(ui));
        self.header_bottom = header.response.rect.bottom();
        egui::Panel::bottom("status").frame(bar(theme::BG).inner_margin(egui::Margin::symmetric(14, 4))).show(ui, |ui| self.status_bar(ui));
        // The side panel, as wide as its left edge was dragged (see `side_edge`), leaving room for the stage.
        let whole = ui.max_rect();
        let side_w = self.settings.side_w.min(whole.width() - MIN_STAGE_W).clamp(SIDE_W_RANGE.0, SIDE_W_RANGE.1).round();
        egui::Panel::right("aside")
            .exact_size(side_w)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::BG).stroke(Stroke::new(1.0, theme::BORDER)))
            .show(ui, |ui| self.side_panel(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::same(14))).show(ui, |ui| {
            self.plan_stage(ui.available_height());
            let under = egui::Panel::bottom("stage-bottom").resizable(false).frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin { top: 10, ..Default::default() })).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                // Without a video only the palette (if open) shares the stage with the empty state.
                if self.has_video() {
                    self.transport_bar(ui);
                    self.recent_bar(ui);
                    self.timeline(ui);
                }
                if self.palette.open {
                    self.palette_panel(ui);
                }
            });
            self.stage_drawn = Some((under.response.rect.height(), if self.has_video() { self.tl.height } else { 0.0 }, if self.palette.open { self.spec_h } else { 0.0 }));
            egui::CentralPanel::no_frame().show(ui, |ui| self.viewer(ui));
        });
        self.side_edge(ui, whole, side_w);
        self.shortcuts_window(&ctx);

        self.history.look(&self.p);
        self.persist(false);
        // Keep the window ticking only while something moves.
        if self.playing || self.palette.preview.is_some() || !self.busy.is_empty() || self.palette.loading.is_some() {
            ctx.request_repaint();
        } else if self.draft_due.is_some() || self.settings_due.is_some() || self.live.due.is_some() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }

        // Closing with work that is only in the draft: remind about the files other programs need.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_confirmed && self.p.dirty && self.p.has_work() {
            if self.confirm("Quit FoleyStudio? Your work is kept as a draft for this video, but it is not in a session or export file yet.") {
                self.quit_confirmed = true;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
    }

    fn on_exit(&mut self) {
        self.draft_due = self.draft_due.or(Some(Instant::now()));
        self.settings_due = Some(Instant::now());
        self.persist(true);
        // Give the writer thread a moment to finish.
        std::thread::sleep(Duration::from_millis(150));
    }
}
