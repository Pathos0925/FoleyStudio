//! The sound palette: a long recording (a library file, a session of takes) shown as a
//! spectrogram. Drag over it to pick a part and place that part at the frame on screen; or mark
//! In and Out on the timeline first, and the pick gets exactly that length: slide it along the
//! recording to find the right bit, then place it to fill the range. A placed part is cut into
//! a WAV of its own, so the long file is never copied into the session or the Blender export.
//!
//! The palette has a playhead of its own, apart from the video's: Play runs the recording from
//! it (and it stays where it is paused), and sliding it with the right mouse button plays what
//! it passes, to find a sound by ear.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align, Color32, CursorIcon, Layout, PointerButton, Rect, RichText, Sense, Shape, Stroke, TextureHandle, TextureOptions};

use crate::app::{App, Job};
use crate::audio::decode::WavInfo;
use crate::audio::{AudioData, PlayClip};
use crate::model::*;
use crate::spectrogram::{self, Spec, ROWS};
use crate::store::{PaletteSaved, ShelfSaved, UsedPart};
use crate::theme::{self, AMBER, DIM, RED, TEAL};

pub const MIN_PICK_S: f64 = 0.005;
/// Height of the spectrogram, unless dragged otherwise, and the least it can be.
pub const SPEC_H: f32 = 150.0;
pub const SPEC_H_MIN: f32 = 70.0;
const SPEC_TICKS: f32 = 16.0;
const USED_STRIP: f32 = 8.0;
const USED_MAX: usize = 500;
const USED_FILES: usize = 40;
const BOOST_DB: (f64, f64) = (-12.0, 24.0);
/// Only the few palette sounds shown last stay decoded in memory.
const KEEP_DECODED: usize = 3;

pub struct ShelfEntry {
    pub key: String,
    pub file_name: String,
    pub name: String,
    pub path: PathBuf,
    pub boost: f64,
    pub sel: Option<[f64; 2]>,
    pub cursor: f64,
    pub view: [f64; 2],
    audio: Option<Arc<AudioData>>,
    info: Option<WavInfo>,
    spec: Option<Arc<Spec>>,
    at: u64,
}

pub struct Preview {
    pub with_video: bool,
    /// The recording playing on from the palette's playhead, which moves with it (not a pick being heard).
    pub follow: bool,
    from: f64,
    to: f64,
    in_s: f64,
}

pub struct Loading {
    pub key: String,
    token: u64,
    done: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    pub stage: &'static str,
}

enum SpecDrag {
    Pan { x0: f32, view0: [f64; 2] },
    New { anchor: f64, x0: f32, moved: bool },
    Move { grab: f64, x0: f32, moved: bool },
    Edge { is_in: bool, from0: [f64; 2], marks: Option<(i64, i64)>, x0: f32, moved: bool },
    /// The playhead slid by hand, heard as it goes. `at`: where it was last heard.
    Scrub { at: f64 },
}

pub enum PaletteJob {
    Loaded { token: u64, key: String, result: Result<(Arc<AudioData>, Option<WavInfo>, Arc<Spec>), String> },
}

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    pub shelf: Vec<ShelfEntry>,
    /// The sound showing.
    pub key: String,
    pub name: String,
    pub file_name: String,
    pub audio: Option<Arc<AudioData>>,
    pub info: Option<WavInfo>,
    pub spec: Option<Arc<Spec>>,
    pub view: [f64; 2],
    pub sel: Option<[f64; 2]>,
    /// The palette's playhead, in seconds of the recording.
    pub cursor: f64,
    pub boost: f64,
    pub preview: Option<Preview>,
    pub loading: Option<Loading>,
    load_token: u64,
    clock: u64,
    tex: Option<TextureHandle>,
    tex_key: (u64, u64, usize, String),
    drag: Option<SpecDrag>,
    pub rect: Option<Rect>,
    peak_cache: Option<(String, [f64; 2], f32)>,
    current_saved: String,
}

impl Palette {
    pub fn empty() -> Palette {
        Palette { view: [0.0, 1.0], ..Default::default() }
    }
    pub fn from_saved(s: &PaletteSaved) -> Palette {
        let shelf = s
            .list
            .iter()
            .filter(|e| !e.key.is_empty())
            .map(|e| ShelfEntry {
                key: e.key.clone(),
                file_name: e.file_name.clone(),
                name: stem(&e.file_name),
                path: e.path.clone(),
                boost: clamp_to(BOOST_DB, e.boost),
                sel: e.sel.filter(|s| s[0] >= 0.0 && s[1] > s[0]),
                cursor: e.cursor.max(0.0),
                view: if e.view[0] >= 0.0 && e.view[1] <= 1.0 && e.view[1] > e.view[0] { e.view } else { [0.0, 1.0] },
                audio: None,
                info: None,
                spec: None,
                at: 0,
            })
            .collect();
        Palette { open: s.open, shelf, view: [0.0, 1.0], current_saved: s.current.clone(), ..Default::default() }
    }
    /// Remembers which palette sounds are loaded, the one showing, and each one's pick, view and boost.
    pub fn save_into(&self, s: &mut PaletteSaved) {
        s.open = self.open;
        s.current = self.key.clone();
        s.list = self
            .shelf
            .iter()
            .map(|e| {
                let live = e.key == self.key;
                ShelfSaved {
                    key: e.key.clone(),
                    file_name: e.file_name.clone(),
                    path: e.path.clone(),
                    boost: if live { self.boost } else { e.boost },
                    sel: if live { self.sel } else { e.sel },
                    cursor: if live { self.cursor } else { e.cursor },
                    view: if live { self.view } else { e.view },
                }
            })
            .collect();
    }
    pub fn preview_with_video(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.with_video)
    }
    /// The recording is playing on from the palette's playhead.
    pub fn playing(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.follow)
    }
    /// The playhead is being slid by hand.
    pub fn scrubbing(&self) -> bool {
        matches!(self.drag, Some(SpecDrag::Scrub { .. }))
    }
    fn duration(&self) -> f64 {
        self.audio.as_ref().map_or(0.0, |a| a.duration_s())
    }
    fn boost_gain(&self) -> f64 {
        10f64.powf(self.boost / 20.0)
    }
    /// Keeps what the palette shows now (pick, view, boost and the decoded audio) with its entry.
    fn stash(&mut self) {
        let (boost, sel, cursor, view) = (self.boost, self.sel, self.cursor, self.view);
        let (audio, info, spec) = (self.audio.clone(), self.info, self.spec.clone());
        if let Some(e) = self.shelf.iter_mut().find(|e| e.key == self.key) {
            e.boost = boost;
            e.sel = sel;
            e.cursor = cursor;
            e.view = view;
            if spec.is_some() {
                e.audio = audio;
                e.info = info;
                e.spec = spec;
            }
        }
    }
    fn drop_decoded(&mut self) {
        let mut decoded: Vec<usize> = (0..self.shelf.len()).filter(|&i| self.shelf[i].spec.is_some() && self.shelf[i].key != self.key).collect();
        decoded.sort_by_key(|&i| std::cmp::Reverse(self.shelf[i].at));
        for &i in decoded.iter().skip(KEEP_DECODED - 1) {
            let e = &mut self.shelf[i];
            e.audio = None;
            e.info = None;
            e.spec = None;
        }
    }
    fn clear_current(&mut self) {
        self.key.clear();
        self.name.clear();
        self.file_name.clear();
        self.audio = None;
        self.info = None;
        self.spec = None;
        self.sel = None;
        self.cursor = 0.0;
        self.view = [0.0, 1.0];
        self.boost = 0.0;
        self.tex_key.3.clear();
    }
    fn x_of(&self, rect: Rect, t: f64) -> f32 {
        let d = self.duration().max(1e-9);
        rect.left() + (((t / d - self.view[0]) / (self.view[1] - self.view[0])) * rect.width() as f64) as f32
    }
    fn time_at(&self, rect: Rect, x: f32) -> f64 {
        let f = (((x - rect.left()) / rect.width()) as f64).clamp(0.0, 1.0);
        (self.view[0] + f * (self.view[1] - self.view[0])) * self.duration()
    }
    /// Which part of the pick is under `x`: its start edge, end edge, or the middle.
    fn hit(&self, rect: Rect, x: f32) -> Option<i8> {
        let s = self.sel?;
        let (a, b) = (self.x_of(rect, s[0]), self.x_of(rect, s[1]));
        if x < a - 4.0 || x > b + 4.0 {
            return None;
        }
        let zone = ((b - a) / 3.0).clamp(3.0, 7.0);
        Some(if x <= a + zone { -1 } else if x >= b - zone { 1 } else { 0 })
    }
    fn move_sel_to(&mut self, from: f64, len: f64) {
        let from = from.max(0.0).min(self.duration() - len).max(0.0);
        self.sel = Some([from, from + len]);
    }
}

impl App {
    // -------------------------------------------------------------- showing and loading

    pub fn show_palette(&mut self, on: bool) {
        if !on {
            self.stop_preview();
        }
        self.palette.open = on;
        self.settings_changed();
        if on && self.palette.key.is_empty() {
            self.restore_palette();
        }
    }
    /// The palette sounds from last time come back (read again from where they are on disk).
    pub fn restore_palette(&mut self) {
        let key = if self.palette.shelf.iter().any(|e| e.key == self.palette.current_saved) {
            self.palette.current_saved.clone()
        } else {
            self.palette.shelf.last().map(|e| e.key.clone()).unwrap_or_default()
        };
        if !key.is_empty() {
            self.show_palette_sound(&key);
        }
    }
    /// Adds sound files to the palette (one already there is just shown) and shows the last.
    pub fn load_palette_sounds(&mut self, paths: Vec<PathBuf>) {
        let mut last = None;
        for path in paths {
            let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let key = format!("{file_name}:{size}");
            if !self.palette.shelf.iter().any(|e| e.key == key) {
                self.palette.shelf.push(ShelfEntry {
                    key: key.clone(),
                    name: stem(&file_name),
                    file_name,
                    path,
                    boost: 0.0,
                    sel: None,
                    cursor: 0.0,
                    view: [0.0, 1.0],
                    audio: None,
                    info: None,
                    spec: None,
                    at: 0,
                });
            }
            last = Some(key);
        }
        if let Some(k) = last {
            if !self.palette.open {
                self.palette.open = true;
            }
            self.show_palette_sound(&k);
        }
        self.settings_changed();
    }
    /// Shows a palette sound, decoding it (and drawing its spectrogram) if needed.
    pub fn show_palette_sound(&mut self, key: &str) {
        let pal = &mut self.palette;
        if pal.key == key && (pal.spec.is_some() || pal.loading.as_ref().is_some_and(|l| l.key == key)) {
            if !pal.open {
                self.show_palette(true);
            }
            return;
        }
        pal.stash();
        if let Some(l) = pal.loading.take() {
            l.cancel.store(true, Ordering::Relaxed);
        }
        self.stop_preview();
        let pal = &mut self.palette;
        pal.clock += 1;
        let clock = pal.clock;
        let Some(e) = pal.shelf.iter_mut().find(|e| e.key == key) else { return };
        e.at = clock;
        pal.key = e.key.clone();
        pal.name = e.name.clone();
        pal.file_name = e.file_name.clone();
        pal.boost = e.boost;
        pal.sel = e.sel;
        pal.cursor = e.cursor;
        pal.view = e.view;
        pal.audio = e.audio.clone();
        pal.info = e.info;
        pal.spec = e.spec.clone();
        pal.tex_key.3.clear();
        pal.open = true;
        let path = e.path.clone();
        self.settings_changed();
        if self.palette.spec.is_some() {
            self.fit_sel_to_mark(false);
            return;
        }
        let pal = &mut self.palette;
        pal.load_token += 1;
        let token = pal.load_token;
        let (done, total, cancel) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        pal.loading = Some(Loading { key: key.to_string(), token, done: done.clone(), total: total.clone(), cancel: cancel.clone(), stage: "Reading…" });
        let key = key.to_string();
        self.spawn("Drawing the spectrogram", move || {
            let result = (|| {
                let bytes = std::fs::read(&path).map_err(|_| "missing".to_string())?;
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let audio = crate::audio::decode::decode(&bytes, &name)?;
                let info = crate::audio::decode::wav_info(&bytes);
                drop(bytes);
                let len = audio.frames();
                let hop = ((audio.rate as f64 / 200.0).round() as usize).max(len.div_ceil(60000)).max(1);
                total.store(len.div_ceil(hop).max(1), Ordering::Relaxed);
                let spec = spectrogram::compute(&audio, &done, &cancel).ok_or_else(|| "cancelled".to_string())?;
                Ok((Arc::new(audio), info, Arc::new(spec)))
            })();
            Job::Palette(PaletteJob::Loaded { token, key, result })
        });
    }

    pub fn on_palette_job(&mut self, job: PaletteJob) {
        match job {
            PaletteJob::Loaded { token, key, result } => {
                if self.palette.loading.as_ref().is_none_or(|l| l.token != token) {
                    return; // a newer load started, or this one was cancelled
                }
                self.palette.loading = None;
                match result {
                    Ok((audio, info, spec)) => {
                        let pal = &mut self.palette;
                        let d = audio.duration_s();
                        // A saved pick or cursor past the end (should not happen for the same file) is dropped.
                        if pal.sel.is_some_and(|s| s[1] > d) {
                            pal.sel = None;
                        }
                        if pal.cursor > d {
                            pal.cursor = 0.0;
                        }
                        pal.audio = Some(audio.clone());
                        pal.info = info;
                        pal.spec = Some(spec.clone());
                        pal.tex_key.3.clear();
                        if let Some(e) = pal.shelf.iter_mut().find(|e| e.key == key) {
                            e.audio = Some(audio);
                            e.info = info;
                            e.spec = Some(spec);
                        }
                        pal.drop_decoded();
                        self.fit_sel_to_mark(false);
                    }
                    Err(e) => {
                        let file = self.palette.file_name.clone();
                        self.palette.shelf.retain(|x| x.key != key);
                        self.palette.clear_current();
                        self.settings_changed();
                        if e == "missing" {
                            self.say(format!("“{file}” is no longer where it was, so it was taken off the palette. Load the file again."), true);
                        } else if e != "cancelled" {
                            self.say(format!("Could not read “{file}” as sound."), true);
                        }
                    }
                }
            }
        }
    }

    /// Takes a sound off the palette (the file itself stays where it is); if it was showing, the next one is shown.
    fn remove_palette_sound(&mut self, key: &str) {
        let Some(i) = self.palette.shelf.iter().position(|e| e.key == key) else { return };
        self.palette.shelf.remove(i);
        if self.palette.key == key {
            if let Some(l) = self.palette.loading.take() {
                l.cancel.store(true, Ordering::Relaxed);
            }
            self.stop_preview();
            self.palette.clear_current();
            if let Some(next) = self.palette.shelf.get(i.min(self.palette.shelf.len().saturating_sub(1))).map(|e| e.key.clone()) {
                self.show_palette_sound(&next);
            }
        }
        self.settings_changed();
    }

    // -------------------------------------------------------------- pick, boost, used parts

    /// With In and Out set, the pick takes their length, keeping its `anchor_end` where it is
    /// (a new pick starts at the cursor).
    pub fn fit_sel_to_mark(&mut self, anchor_end: bool) {
        if self.palette.audio.is_none() || !self.p.mark_done() {
            return;
        }
        let dur = self.palette.duration();
        let want = self.p.mark_len_s();
        let len = want.min(dur);
        if want > dur + 1e-3 {
            self.say(format!("The In–Out range is longer than “{}”, so the whole sound is picked.", self.palette.name), false);
        }
        let pal = &mut self.palette;
        let from = match pal.sel {
            None => pal.cursor,
            Some(s) if anchor_end => s[1] - len,
            Some(s) => s[0],
        };
        pal.move_sel_to(from, len);
        // Keep the pick in view.
        let s = pal.sel.unwrap();
        let [v0, v1] = pal.view;
        let span = v1 - v0;
        let (f0, f1) = (s[0] / dur, s[1] / dur);
        if f1 - f0 > span {
            pal.view = [0.0, 1.0];
        } else if f0 < v0 || f1 > v1 {
            let st = ((f0 + f1) / 2.0 - span / 2.0).clamp(0.0, 1.0 - span);
            pal.view = [st, st + span];
        }
    }
    /// Loudest sample of the pick (or of the whole recording without one).
    fn pick_peak(&mut self) -> f32 {
        let pal = &mut self.palette;
        let Some(a) = pal.audio.clone() else { return 0.0 };
        let range = match pal.sel {
            Some(s) => s,
            None => [0.0, a.duration_s()],
        };
        if let Some((k, r, p)) = &pal.peak_cache {
            if *k == pal.key && *r == range {
                return *p;
            }
        }
        let peak = a.peak_between(range[0], range[1]);
        pal.peak_cache = Some((pal.key.clone(), range, peak));
        peak
    }
    fn set_boost(&mut self, db: f64) {
        self.palette.boost = clamp_to(BOOST_DB, db);
        self.engine.set_preview_gain(self.palette.boost_gain() as f32);
        if let Some(p) = &self.palette.preview {
            if p.with_video {
                let clip = self.preview_clip(p.from, p.to, p.in_s);
                self.engine.set_preview_clip(clip);
            }
        }
        self.settings_changed();
    }
    fn used_parts(&self) -> &[UsedPart] {
        self.settings.used.get(&self.palette.key).map_or(&[], |v| v.as_slice())
    }
    fn remember_used(&mut self, from: f64, to: f64, file: String) {
        let list = self.settings.used.entry(self.palette.key.clone()).or_default();
        list.push(UsedPart { from: (from * 1000.0).round() / 1000.0, to: (to * 1000.0).round() / 1000.0, file, at: now_iso() });
        let extra = list.len().saturating_sub(USED_MAX);
        list.drain(..extra);
        // Only the most recently used recordings are kept.
        if self.settings.used.len() > USED_FILES {
            let mut keys: Vec<(String, String)> = self.settings.used.iter().map(|(k, v)| (v.iter().map(|u| u.at.clone()).max().unwrap_or_default(), k.clone())).collect();
            keys.sort();
            for (_, k) in keys.iter().take(keys.len() - USED_FILES) {
                self.settings.used.remove(k);
            }
        }
        self.settings_changed();
    }
    fn forget_used(&mut self) {
        if self.used_parts().is_empty() {
            return;
        }
        if !self.confirm(&format!("Forget which parts of “{}” have been used? Sounds already placed stay where they are.", self.palette.name)) {
            return;
        }
        self.settings.used.remove(&self.palette.key);
        self.settings_changed();
    }
    /// Used parts overlapping `from`..`to`: (count, on this video's timeline now).
    fn used_in(&self, from: f64, to: f64) -> (usize, usize) {
        let placed: HashSet<&str> = self.p.clips.iter().map(|c| c.sound.file_name.as_str()).collect();
        let mut n = (0, 0);
        for u in self.used_parts() {
            if u.from < to && u.to > from {
                n.0 += 1;
                if placed.contains(u.file.as_str()) {
                    n.1 += 1;
                }
            }
        }
        n
    }

    // -------------------------------------------------------------- previewing

    fn preview_clip(&self, from: f64, to: f64, in_s: f64) -> Option<PlayClip> {
        Some(PlayClip { audio: self.palette.audio.clone()?, start_s: in_s, head_s: from, kept_s: to - from, pitch: 1.0, gain: self.palette.boost_gain() as f32, fade_in_s: 0.0, fade_out_s: 0.0, line: None })
    }
    pub fn stop_preview(&mut self) {
        let Some(p) = self.palette.preview.take() else { return };
        if p.follow {
            // Paused: the playhead stays where the sound got to.
            if let Some(t) = self.engine.preview_position() {
                self.palette.cursor = t;
            }
            self.settings_changed();
        }
        self.engine.stop_preview();
        self.engine.set_preview_clip(None);
        if p.with_video && self.playing {
            self.pause();
        }
    }
    /// Plays the recording on its own from the palette's playhead, or pauses it there. The
    /// video is left alone: this is the palette's own transport.
    pub fn toggle_palette_play(&mut self) {
        if self.palette.preview.is_some() {
            self.stop_preview();
            return;
        }
        let Some(audio) = self.palette.audio.clone() else { return };
        let dur = audio.duration_s();
        // At the end, Play starts over.
        let from = if self.palette.cursor >= dur - 0.01 { 0.0 } else { self.palette.cursor.max(0.0) };
        self.palette.cursor = from;
        self.engine.preview(audio, from, dur, self.palette.boost_gain() as f32);
        self.palette.preview = Some(Preview { with_video: false, follow: true, from, to: dur, in_s: 0.0 });
    }
    /// The pick on its own, or (with In and Out set) over the video playing that range. Without
    /// a pick: the recording from the palette's playhead.
    pub fn toggle_preview(&mut self) {
        if self.palette.preview.is_some() {
            self.stop_preview();
            return;
        }
        let Some(audio) = self.palette.audio.clone() else { return };
        let Some(sel) = self.palette.sel else {
            self.toggle_palette_play();
            return;
        };
        let (from, to) = (sel[0], sel[1]);
        if to - from < MIN_PICK_S {
            return;
        }
        if self.p.mark_done() && self.has_video() {
            let m = self.p.mark.unwrap();
            let (in_s, out_s) = (m.in_ms.unwrap() / 1000.0, m.out_ms.unwrap() / 1000.0);
            self.pause();
            let clip = self.preview_clip(from, to, in_s);
            self.engine.set_preview_clip(clip);
            self.play_from(in_s + 1e-4, out_s);
            self.palette.preview = Some(Preview { with_video: true, follow: false, from, to, in_s });
        } else {
            self.engine.preview(audio, from, to, self.palette.boost_gain() as f32);
            self.palette.preview = Some(Preview { with_video: false, follow: false, from, to, in_s: 0.0 });
        }
    }
    /// Where a pick being previewed has got to (the palette's own playback moves its playhead instead).
    fn preview_time(&self) -> Option<f64> {
        let p = self.palette.preview.as_ref().filter(|p| !p.follow)?;
        if p.with_video {
            Some(p.to.min(p.from + (self.cur_t - p.in_s).max(0.0)))
        } else {
            self.engine.preview_position()
        }
    }
    /// Moves the playhead with the palette's own playback, and notices a preview that has ended by itself.
    pub fn palette_tick(&mut self) {
        let Some(p) = &self.palette.preview else { return };
        if p.with_video {
            return;
        }
        let (follow, end) = (p.follow, p.to);
        match self.engine.preview_position() {
            Some(t) if follow => {
                let pal = &mut self.palette;
                pal.cursor = t;
                // Zoomed in, the view turns the page when the playhead runs off it.
                let f = t / pal.duration().max(1e-9);
                let [v0, v1] = pal.view;
                if f > v1 || f < v0 {
                    let span = v1 - v0;
                    let start = (f - span * 0.05).clamp(0.0, 1.0 - span);
                    pal.view = [start, start + span];
                }
            }
            Some(_) => {}
            None => {
                if follow {
                    self.palette.cursor = end;
                    self.settings_changed();
                }
                self.palette.preview = None;
            }
        }
    }

    /// Cuts the pick into a WAV of its own and places it at In (or the frame on screen), in the highlighted group.
    pub fn place_from_palette(&mut self) {
        if !self.has_video() {
            self.say("Open the video first, then place sounds.", true);
            return;
        }
        let (Some(audio), Some(sel)) = (self.palette.audio.clone(), self.palette.sel) else {
            self.say("Drag over the spectrogram to pick a part first.", true);
            return;
        };
        if sel[1] - sel[0] < MIN_PICK_S {
            self.say("Drag over the spectrogram to pick a part first.", true);
            return;
        }
        self.stop_preview();
        let dur = audio.duration_s();
        let len = sel[1] - sel[0];
        let fill = self.p.mark_done();
        let at = if fill { self.p.mark.unwrap().in_ms.unwrap() } else { self.now_ms() };
        // A cut inside the recording would click: with Auto fade on, it fades there (in the file itself).
        let fade = if self.settings.auto_fade_on { (self.settings.auto_fade_ms / 1000.0).min(len / 2.0) } else { 0.0 };
        let bits = if self.palette.info.is_some_and(|i| i.bit_depth <= 16) { 16 } else { 24 };
        let clipped = self.pick_peak() as f64 * self.palette.boost_gain() > 1.006; // over 0 dB (+0.05 dB of slack)
        let (wav, _) = crate::wav::wav_of(&audio, sel[0], len, bits, if sel[0] > 5e-4 { fade } else { 0.0 }, if sel[1] < dur - 5e-4 { fade } else { 0.0 }, self.palette.boost_gain());
        let (from_ms, to_ms) = ((sel[0] * 1000.0).round(), (sel[1] * 1000.0).round());
        let base = { let s = stem(&self.palette.file_name); if s.is_empty() { "palette".to_string() } else { s } };
        let file = format!("{base}_{from_ms}-{to_ms}.wav");
        match Sound::decode(Arc::new(wav), &file) {
            Ok(sound) => {
                self.pause();
                let mut c = Clip::new(sound, at);
                c.name = format!("{} {}", self.palette.name, fmt_ms(from_ms));
                let boosted = if self.palette.boost != 0.0 { format!(", boosted {} dB", signed(self.palette.boost)) } else { String::new() };
                c.notes = format!("From {}, {} to {}{boosted}", self.palette.file_name, fmt_ms(from_ms), fmt_ms(to_ms));
                self.remember_used(sel[0], sel[1], file);
                let name = c.name.clone();
                c.group = self.group_for_new(&name);
                // In and Out go first, so that placing and clearing them is one step to undo.
                if fill {
                    self.p.mark = None;
                    self.mark_changed(false);
                }
                self.place_clip(c);
                if clipped {
                    self.say(format!("Placed “{name}” at {}, but it clips at {} dB of boost. Remove it (Del), turn the boost down or press fit, and place it again.", fmt_ms(at), signed(self.palette.boost)), true);
                } else {
                    self.say(format!("Placed “{name}” at {}.", fmt_ms(at)), false);
                }
            }
            Err(_) => self.say("Could not cut that part of the sound.", true),
        }
    }

    // -------------------------------------------------------------- the panel

    pub fn palette_panel(&mut self, ui: &mut egui::Ui) {
        // (The spectrogram sits at the bottom, inside 8 / 6 px margins: the UI test relies on it.)
        let frame = egui::Frame::new().fill(theme::SURFACE).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(10).inner_margin(egui::Margin::symmetric(8, 6));
        let r = frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            self.palette_header(ui);
            self.palette_bar(ui);
            self.spectro(ui);
        });
        let panel = r.response.rect;
        self.palette.rect = Some(panel);
        // The grip over it: a taller or lower spectrogram (the picture gets what is left).
        let (asked, reset) = crate::ui_timeline::resize_grip(ui, "palette", panel, "Drag to make the palette taller or lower. Double-click: its usual height.");
        let mut want = asked.map(|h| (h - (panel.height() - self.spec_h)).round().min(self.spec_h_max).max(SPEC_H_MIN));
        if reset {
            want = Some(SPEC_H);
        }
        if let Some(h) = want.filter(|h| *h != self.settings.spec_h) {
            self.settings.spec_h = h;
            self.settings_changed();
        }
    }

    /// Title, a tab per loaded recording, adding more, and closing.
    fn palette_header(&mut self, ui: &mut egui::Ui) {
        let style = ui.style().clone();
        let mut show = None;
        let mut remove = None;
        ui.horizontal(|ui| {
            ui.label(theme::icon(theme::I_SPECTRUM, 13.0).color(TEAL));
            ui.label(theme::caps("Palette"));
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            for (i, e) in self.palette.shelf.iter().enumerate() {
                let on = e.key == self.palette.key;
                let fill = if on { theme::alpha(TEAL, 0.13) } else { theme::RAISED };
                let stroke = if on { theme::alpha(TEAL, 0.6) } else { theme::BORDER };
                egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(99).inner_margin(egui::Margin { left: 4, right: 2, top: 1, bottom: 1 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let mut job = egui::text::LayoutJob::default();
                    if i < 9 {
                        theme::kbd(&format!("Alt {}", i + 1)).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                        RichText::new(" ").append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                    }
                    let name: String = if e.name.chars().count() > 24 { e.name.chars().take(23).chain(['…']).collect() } else { e.name.clone() };
                    RichText::new(name).size(13.0).color(if on { TEAL } else { theme::TEXT }).append_to(&mut job, &style, egui::FontSelection::Default, Align::Center);
                    let tip = format!("Show “{}” in the palette{}", e.file_name, if i < 9 { format!(" (Alt+{})", i + 1) } else { String::new() });
                    if ui.add(egui::Button::new(job).frame(false)).on_hover_text(tip).clicked() {
                        show = Some(e.key.clone());
                    }
                    if ui.add(egui::Button::new(theme::icon(theme::I_CLOSE, 8.0).color(theme::FAINT)).frame(false)).on_hover_text("Take off the palette (the file itself stays where it is)").clicked() {
                        remove = Some(e.key.clone());
                    }
                });
            }
            let load = egui::Button::new(theme::icon_text(theme::I_ADD, "Load sound…", DIM, &style)).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(99);
            if ui.add(load).on_hover_text("Add long sound files to pick parts from (or drop them on this panel). Each one gets a tab; switch with the tabs or Alt+1–9.").clicked() {
                self.open_dialog("palette");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(theme::icon_button(theme::I_CLOSE, false, TEAL)).on_hover_text("Hide the palette").clicked() {
                    self.show_palette(false);
                }
            });
        });
        if let Some(k) = show {
            self.show_palette_sound(&k);
        }
        if let Some(k) = remove {
            self.remove_palette_sound(&k);
        }
    }

    /// The pick (and whether it was used before), its level, and what to do with it.
    fn palette_bar(&mut self, ui: &mut egui::Ui) {
        let fill = self.p.mark_done();
        let has_audio = self.palette.audio.is_some();
        let sel = self.palette.sel;
        let peak = self.pick_peak();
        let style = ui.style().clone();
        let roomy = ui.available_width() >= 900.0;
        ui.horizontal(|ui| {
            // The palette's own transport: the recording alone, from its playhead.
            let playing = self.palette.playing();
            let tip = "Play the recording on its own from the palette's playhead, or pause it there (Shift+Space). The video stays where it is.\nSlide the playhead with the right mouse button (or along the ruler under the spectrogram) to hear what it passes.";
            if ui.add_enabled(has_audio, theme::icon_button(if playing { theme::I_PAUSE } else { theme::I_PLAY }, playing, TEAL)).on_hover_text(tip).clicked() {
                self.toggle_palette_play();
            }
            if has_audio && roomy {
                let live = playing || self.palette.scrubbing();
                ui.label(theme::mono(fmt_ms(self.palette.cursor * 1000.0)).color(if live { TEAL } else { DIM }).size(12.0)).on_hover_text("Where the palette's playhead is in the recording");
                ui.add_space(2.0);
                ui.separator();
                ui.add_space(2.0);
            }
            let sel_text = match (sel, &self.palette.audio) {
                (Some(s), _) => format!("{} – {} · {:.2} s", fmt_ms(s[0] * 1000.0), fmt_ms(s[1] * 1000.0), s[1] - s[0]),
                (None, Some(a)) => format!("{} long · drag over it to pick a part", fmt_ms(a.duration_s() * 1000.0)),
                _ => String::new(),
            };
            ui.label(theme::mono(sel_text).color(DIM).size(12.0));
            // Warn when the pick reuses a part already used.
            if let (Some(s), true) = (sel, self.palette.spec.is_some()) {
                let (count, now) = self.used_in(s[0], s[1]);
                if count > 0 {
                    let text = if now > 0 { format!("on the timeline{}", if count > 1 { format!(" · used {count}×") } else { String::new() }) } else { format!("used {count}× before") };
                    let (fg, bg) = if now > 0 { (Color32::from_rgb(0x1a, 0x13, 0x00), AMBER) } else { (AMBER, theme::alpha(AMBER, 0.12)) };
                    ui.label(RichText::new(format!(" {text} ")).size(12.0).color(fg).background_color(bg))
                        .on_hover_text("Part of this pick has been used before (the amber strip along the top: bright is on this video's timeline now)");
                }
            }
            if self.palette.spec.is_some() && !self.used_parts().is_empty() && ui.add(theme::ghost("forget used", false, TEAL)).on_hover_text("Forget which parts of this recording have been used (clears the amber strip)").clicked() {
                self.forget_used();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let place_label = if fill { "Fill In–Out" } else { "Place at frame" };
                let tip = if fill {
                    format!("Place the pick at In ({}), in the highlighted group (Enter)", fmt_ms(self.p.mark.and_then(|m| m.in_ms).unwrap_or(0.0)))
                } else {
                    "Place the pick at the frame on screen, in the highlighted group (Enter). Mark In and Out on the timeline to pick a part of exactly that length.".to_string()
                };
                let can_place = self.has_video() && has_audio && sel.is_some_and(|s| s[1] - s[0] >= MIN_PICK_S);
                if ui.add_enabled(can_place, theme::primary_icon(theme::I_ADD, place_label, &style)).on_hover_text(tip).clicked() {
                    self.place_from_palette();
                }
                let (ic, prev) = if self.palette.preview.as_ref().is_some_and(|p| !p.follow) {
                    (theme::I_STOP, "Stop")
                } else if fill && sel.is_some() && self.has_video() {
                    (theme::I_PLAY, "Preview with video")
                } else {
                    (theme::I_PLAY, "Preview")
                };
                let tip = if sel.is_some() { "Hear the picked part (P)" } else { "Hear the picked part (P). Drag over the spectrogram to pick one; without a pick, P plays the recording from the playhead." };
                if ui.add_enabled(has_audio && sel.is_some(), theme::tool(ic, prev, &style)).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                    self.toggle_preview();
                }
                ui.add_space(6.0);
                if ui.add_enabled(peak > 0.0, theme::ghost("fit", false, TEAL)).on_hover_text("As loud as the pick can go without clipping").clicked() {
                    // The most boost (in half-dB steps) that keeps the peak at -0.1 dB or below.
                    self.set_boost(((-20.0 * (peak as f64).log10() - 0.1) * 2.0).floor() / 2.0);
                }
                if peak > 0.0 {
                    let peak_db = 20.0 * (peak as f64).log10() + self.palette.boost;
                    let clips = peak_db > 0.05;
                    let tip = if clips { "With this boost the pick goes over 0 dB and will clip in the placed part: turn it down, or press fit" } else { "Loudest point of the pick with the boost, in dB below full scale" };
                    ui.label(theme::mono(format!("peak {}", signed(peak_db))).size(12.0).color(if clips { RED } else { theme::FAINT })).on_hover_text(tip);
                }
                let b = self.palette.boost;
                if ui.add(egui::Button::new(theme::mono(format!("{} dB", signed(b))).size(12.0).color(if b != 0.0 { TEAL } else { DIM })).frame(false).min_size(egui::vec2(66.0, 0.0))).on_hover_text("Back to the recording's own level").clicked() {
                    self.set_boost(0.0);
                }
                let mut boost = self.palette.boost;
                ui.spacing_mut().slider_width = 120.0;
                ui.spacing_mut().interact_size.y = 18.0; // a slimmer handle
                if ui.add(egui::Slider::new(&mut boost, BOOST_DB.0..=BOOST_DB.1).step_by(0.5).show_value(false)).on_hover_text("Volume boost for the pick: heard in Preview and written into the part placed on the timeline").changed() {
                    self.set_boost(boost);
                }
                ui.label(theme::dim("Boost").size(12.5));
            });
        });
    }

    fn spectro(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), self.spec_h), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 8.0, Color32::from_rgb(0x05, 0x05, 0x07));
        let sh = rect.height() - SPEC_TICKS;
        let srect = Rect::from_min_size(rect.min, vec2(rect.width(), sh));
        let Some(spec) = self.palette.spec.clone() else {
            let text = match &mut self.palette.loading {
                Some(l) => {
                    let total = l.total.load(Ordering::Relaxed);
                    if total > 0 {
                        l.stage = "Drawing the spectrogram…";
                        format!("Drawing the spectrogram… {}%", (l.done.load(Ordering::Relaxed) * 100 / total).min(99))
                    } else {
                        l.stage.to_string()
                    }
                }
                None => "Click here or drop a long sound file on this panel to load it.".to_string(),
            };
            painter.text(srect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), DIM);
            if self.palette.loading.is_none() {
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    self.open_dialog("palette");
                }
            }
            return;
        };
        let ruler = Rect::from_min_max(pos2(rect.left(), srect.bottom()), rect.max);
        self.spectro_input(ui, srect, ruler, &resp);
        let dur = self.palette.duration();
        let pal = &mut self.palette;

        // The visible part as an image, one device pixel per column, rebuilt only when the view changes.
        let ppp = ui.ctx().pixels_per_point();
        let pw = ((rect.width() * ppp).round() as usize).max(1);
        let key = (pal.view[0].to_bits(), pal.view[1].to_bits(), pw, pal.key.clone());
        if pal.tex.is_none() || pal.tex_key != key {
            thread_local!(static LUT: [[u8; 3]; 256] = spectrogram::lut());
            let rgba = LUT.with(|lut| spectrogram::render(&spec, dur, pal.view, pw, lut));
            let image = egui::ColorImage::from_rgba_unmultiplied([pw, ROWS], &rgba);
            match &mut pal.tex {
                Some(t) => t.set(image, TextureOptions::LINEAR),
                None => pal.tex = Some(ui.ctx().load_texture("spectrogram", image, TextureOptions::LINEAR)),
            }
            pal.tex_key = key;
        }
        if let Some(t) = &pal.tex {
            painter.image(t.id(), srect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        let small = egui::FontId::monospace(10.0);
        for f in [100.0, 1000.0, 10000.0] {
            if f <= spec.low || f >= spec.top {
                continue;
            }
            let y = srect.top() + sh * (1.0 - ((f / spec.low).ln() / (spec.top / spec.low).ln()) as f32);
            painter.rect_filled(Rect::from_min_size(pos2(rect.left(), y), vec2(5.0, 1.0)), 0.0, Color32::from_white_alpha(153));
            painter.text(pos2(rect.left() + 7.0, y), egui::Align2::LEFT_CENTER, if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") }, small.clone(), Color32::from_white_alpha(153));
        }
        let [v0, v1] = pal.view;
        let visible = (v1 - v0) * dur;
        let step = [0.01, 0.05, 0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 300.0, 600.0].into_iter().find(|s| visible / s <= 12.0).unwrap_or(1800.0);
        let mut i = (v0 * dur / step).ceil() as i64;
        loop {
            let t = i as f64 * step;
            if t > v1 * dur {
                break;
            }
            let x = pal.x_of(rect, t);
            painter.rect_filled(Rect::from_min_size(pos2(x, srect.bottom()), vec2(1.0, 5.0)), 0.0, theme::TICK);
            let label = if step < 0.1 { format!("{t:.2}") } else if step < 1.0 { format!("{t:.1}") } else { let s = fmt_ms(t * 1000.0); s[..s.len() - 4].to_string() };
            painter.text(pos2(x + 3.0, rect.bottom() - 2.0), egui::Align2::LEFT_BOTTOM, label, egui::FontId::monospace(11.0), theme::TICK);
            i += 1;
        }
        if let Some(s) = pal.sel {
            let (a, b) = (pal.x_of(rect, s[0]), pal.x_of(rect, s[1]));
            painter.rect_filled(Rect::from_min_max(srect.min, pos2(a.max(srect.left()), srect.bottom())), 0.0, Color32::from_black_alpha(140));
            painter.rect_filled(Rect::from_min_max(pos2(b.min(srect.right()), srect.top()), srect.max), 0.0, Color32::from_black_alpha(140));
            let pick = Rect::from_min_max(pos2(a, srect.top() + 1.0), pos2(b.max(a + 1.0), srect.bottom() - 1.0));
            painter.rect_filled(pick, 0.0, Color32::from_rgba_unmultiplied(61, 214, 195, 31));
            painter.rect_stroke(pick, 0.0, Stroke::new(2.0, TEAL), egui::StrokeKind::Middle);
            // Grips: an edge can be dragged (with In and Out set, that end of the range moves too).
            let mid = srect.center().y;
            painter.rect_filled(Rect::from_min_size(pos2(a - 2.0, mid - 10.0), vec2(4.0, 20.0)), 0.0, TEAL);
            painter.rect_filled(Rect::from_min_size(pos2(b - 2.0, mid - 10.0), vec2(4.0, 20.0)), 0.0, TEAL);
        }
        // Used parts, along the top: dim if used before, bright if on this video's timeline now.
        let used = self.used_parts().to_vec();
        if !used.is_empty() {
            let placed: HashSet<&str> = self.p.clips.iter().map(|c| c.sound.file_name.as_str()).collect();
            painter.rect_filled(Rect::from_min_size(srect.min, vec2(rect.width(), USED_STRIP)), 0.0, Color32::from_rgba_unmultiplied(16, 17, 20, 217));
            for now in [false, true] {
                for u in used.iter().filter(|u| placed.contains(u.file.as_str()) == now) {
                    let (a, b) = (self.palette.x_of(rect, u.from), self.palette.x_of(rect, u.to));
                    if b >= rect.left() && a <= rect.right() {
                        let color = if now { AMBER } else { Color32::from_rgba_unmultiplied(245, 165, 36, 102) };
                        painter.rect_filled(Rect::from_min_size(pos2(a, srect.top() + 1.0), vec2((b - a).max(2.0), USED_STRIP - 2.0)), 0.0, color);
                    }
                }
            }
        }
        // A pick being previewed: where it has got to.
        if let Some(t) = self.preview_time() {
            let x = self.palette.x_of(rect, t);
            painter.rect_filled(Rect::from_min_size(pos2(x - 0.5, srect.top()), vec2(1.0, sh)), 0.0, TEAL);
        }
        // The palette's playhead: a line over the spectrogram with its handle on the ruler below.
        let pal = &self.palette;
        let x = pal.x_of(rect, pal.cursor);
        if x >= rect.left() - 1.0 && x <= rect.right() + 1.0 {
            let (y0, y1) = (srect.bottom(), rect.bottom() - 1.0);
            painter.rect_filled(Rect::from_min_size(pos2(x - 1.0, srect.top()), vec2(2.0, sh)), 0.0, Color32::WHITE);
            painter.add(Shape::convex_polygon(vec![pos2(x, y0 - 1.0), pos2(x + 6.0, y0 + 6.0), pos2(x + 6.0, y1), pos2(x - 6.0, y1), pos2(x - 6.0, y0 + 6.0)], Color32::WHITE, Stroke::NONE));
            // While it moves, it says where it is.
            if pal.playing() || pal.scrubbing() {
                let g = painter.layout_no_wrap(fmt_ms(pal.cursor * 1000.0), egui::FontId::monospace(11.0), theme::TEXT);
                let r = Rect::from_min_size(pos2(x + 6.0, srect.top() + USED_STRIP + 4.0), g.size() + vec2(10.0, 4.0));
                let r = if r.right() > rect.right() - 2.0 { r.translate(vec2(-(r.width() + 12.0), 0.0)) } else { r };
                painter.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(20, 22, 27, 230));
                painter.galley(r.min + vec2(5.0, 2.0), g, theme::TEXT);
            }
        }
    }

    /// Spectrogram: drag to pick (or, with In and Out set, to slide the pick), drag the pick's
    /// edges to resize it, click to put the playhead there, scroll to zoom, pan like the timeline.
    /// The right button anywhere (or any button on the `ruler` under it) slides the playhead,
    /// and what it passes is heard.
    fn spectro_input(&mut self, ui: &mut egui::Ui, rect: Rect, ruler: Rect, resp: &egui::Response) {
        let ctx = ui.ctx().clone();
        let (pos, pressed, pressed_mid, pressed_right, down, released, mods, wheel) = ctx.input(|i| {
            let wheel: Vec<(egui::MouseWheelUnit, egui::Vec2, egui::Modifiers)> =
                i.events.iter().filter_map(|e| if let egui::Event::MouseWheel { unit, delta, modifiers, .. } = e { Some((*unit, *delta, *modifiers)) } else { None }).collect();
            let p = &i.pointer;
            (p.latest_pos(), p.button_pressed(PointerButton::Primary), p.button_pressed(PointerButton::Middle), p.button_pressed(PointerButton::Secondary), p.any_down(), p.any_released(), i.modifiers, wheel)
        });
        let over = resp.hovered() && pos.is_some_and(|p| rect.contains(p));
        let on_ruler = resp.hovered() && pos.is_some_and(|p| ruler.contains(p));
        let fps = self.p.fps;
        if self.palette.drag.is_none() && ((pressed_right && (over || on_ruler)) || (pressed && on_ruler)) {
            self.stop_preview(); // the playhead is in the hand now
            self.palette.drag = Some(SpecDrag::Scrub { at: f64::NAN });
        }
        if over && self.palette.drag.is_none() && (pressed || pressed_mid) {
            let p = pos.unwrap();
            let pal = &mut self.palette;
            if pressed_mid || mods.alt {
                pal.drag = Some(SpecDrag::Pan { x0: p.x, view0: pal.view });
            } else {
                let t = pal.time_at(rect, p.x);
                pal.drag = Some(match pal.hit(rect, p.x) {
                    Some(0) => SpecDrag::Move { grab: t - pal.sel.unwrap()[0], x0: p.x, moved: false },
                    Some(side) => {
                        let marks = self.p.mark_done().then(|| {
                            let m = self.p.mark.unwrap();
                            (self.p.frame_of_ms(m.in_ms.unwrap()), self.p.frame_of_ms(m.out_ms.unwrap()))
                        });
                        SpecDrag::Edge { is_in: side < 0, from0: pal.sel.unwrap(), marks, x0: p.x, moved: false }
                    }
                    None if self.p.mark_done() && pal.sel.is_some() => {
                        // The pick keeps its length: it jumps to the pointer and follows it.
                        let s = pal.sel.unwrap();
                        let grab = (s[1] - s[0]) / 2.0;
                        pal.move_sel_to(t - grab, s[1] - s[0]);
                        SpecDrag::Move { grab, x0: p.x, moved: true }
                    }
                    None => SpecDrag::New { anchor: t, x0: p.x, moved: false },
                });
                if self.palette.preview.as_ref().is_some_and(|p| !p.with_video) {
                    self.stop_preview();
                }
            }
        }
        if let (Some(p), true) = (pos, down) {
            let t = self.palette.time_at(rect, p.x);
            let dur = self.palette.duration();
            match self.palette.drag.take() {
                Some(SpecDrag::Pan { x0, view0 }) => {
                    let span = view0[1] - view0[0];
                    let s = (view0[0] - ((p.x - x0) / rect.width()) as f64 * span).clamp(0.0, 1.0 - span);
                    self.palette.view = [s, s + span];
                    self.palette.drag = Some(SpecDrag::Pan { x0, view0 });
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                }
                Some(SpecDrag::New { anchor, x0, mut moved }) => {
                    moved |= (p.x - x0).abs() >= 3.0;
                    if moved {
                        self.palette.sel = Some([anchor.min(t), anchor.max(t)]);
                    }
                    self.palette.drag = Some(SpecDrag::New { anchor, x0, moved });
                }
                Some(SpecDrag::Move { grab, x0, mut moved }) => {
                    moved |= (p.x - x0).abs() >= 3.0;
                    if moved {
                        let s = self.palette.sel.unwrap();
                        self.palette.move_sel_to(t - grab, s[1] - s[0]);
                    }
                    self.palette.drag = Some(SpecDrag::Move { grab, x0, moved });
                }
                Some(SpecDrag::Edge { is_in, from0, marks, x0, mut moved }) => {
                    moved |= (p.x - x0).abs() >= 3.0;
                    if moved {
                        match (marks, self.p.mark_done()) {
                            // With In and Out set, an edge moves in whole frames and takes that end of the range with it.
                            (Some((in0, out0)), true) => {
                                if is_in {
                                    self.set_mark_edge(true, in0 + ((t - from0[0]) * fps).round() as i64);
                                } else {
                                    self.set_mark_edge(false, out0 + ((t - from0[1]) * fps).round() as i64);
                                }
                            }
                            _ => {
                                let s = self.palette.sel.get_or_insert(from0);
                                if is_in {
                                    s[0] = t.min(s[1] - MIN_PICK_S).max(0.0);
                                } else {
                                    s[1] = t.max(s[0] + MIN_PICK_S).min(dur);
                                }
                            }
                        }
                    }
                    ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
                    self.palette.drag = Some(SpecDrag::Edge { is_in, from0, marks, x0, moved });
                }
                Some(SpecDrag::Scrub { at }) => {
                    // The playhead goes where the hand is; a move is heard (and so is the press).
                    if t != at {
                        self.palette.cursor = t;
                        if let Some(audio) = self.palette.audio.clone() {
                            self.engine.scrub(audio, t, self.palette.boost_gain() as f32);
                        }
                    }
                    ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
                    self.palette.drag = Some(SpecDrag::Scrub { at: t });
                }
                None => {}
            }
        }
        if released && !down {
            if let Some(d) = self.palette.drag.take() {
                match d {
                    SpecDrag::New { anchor, moved, .. } => {
                        if !moved {
                            self.palette.sel = None;
                            self.palette.cursor = anchor;
                        } else if self.palette.sel.is_some_and(|s| s[1] - s[0] < MIN_PICK_S) {
                            self.palette.sel = None;
                        }
                    }
                    SpecDrag::Scrub { .. } => self.engine.end_scrub(),
                    _ => {}
                }
                self.settings_changed();
            }
        }
        if on_ruler && self.palette.drag.is_none() {
            ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if over && self.palette.drag.is_none() {
            let p = pos.unwrap();
            let pal = &self.palette;
            let icon = match pal.hit(rect, p.x) {
                Some(-1) | Some(1) => CursorIcon::ResizeHorizontal,
                Some(_) => CursorIcon::Grab,
                None if self.p.mark_done() => CursorIcon::Grab,
                None => CursorIcon::Crosshair,
            };
            ctx.set_cursor_icon(icon);
            // Over the used-parts strip, the tooltip says how often the part under the pointer was used.
            if p.y - rect.top() < USED_STRIP + 2.0 && !self.used_parts().is_empty() {
                let t = pal.time_at(rect, p.x);
                let (count, now) = self.used_in(t, t + 1e-6);
                if count > 0 {
                    let text = format!("Used {count}×{}", if now > 0 { format!(", {now} on this video's timeline now") } else { " before".into() });
                    egui::Tooltip::always_open(ctx.clone(), ui.layer_id(), resp.id.with("used"), egui::PopupAnchor::Pointer).show(|ui| ui.label(text));
                }
            }
        }
        if over {
            let dur = self.palette.duration();
            for (unit, delta, m) in wheel {
                let k = match unit {
                    egui::MouseWheelUnit::Point => 1.0,
                    egui::MouseWheelUnit::Line => 40.0,
                    egui::MouseWheelUnit::Page => rect.width(),
                };
                let (dx, dy) = (-delta.x * k, -delta.y * k);
                let pal = &mut self.palette;
                let [v0, v1] = pal.view;
                let span = v1 - v0;
                let side = if m.shift { if dx != 0.0 { dx } else { dy } } else if dx.abs() > dy.abs() { dx } else { 0.0 };
                let (start, next) = if side != 0.0 {
                    (v0 + side.signum() as f64 * ((side.abs() / rect.width()) as f64).min(0.25) * span, span)
                } else if dy != 0.0 {
                    let at = v0 + ((pos.unwrap().x - rect.left()) / rect.width()) as f64 * span;
                    let next = (span * if dy > 0.0 { 1.25 } else { 0.8 }).clamp(0.05 / dur.max(0.05), 1.0);
                    (at - (at - v0) / span * next, next)
                } else {
                    continue;
                };
                let start = start.clamp(0.0, 1.0 - next);
                pal.view = [start, start + next];
                self.settings_changed();
            }
        }
    }
}
