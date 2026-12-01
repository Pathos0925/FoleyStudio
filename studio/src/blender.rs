//! Working with Blender over the live link (see link.rs): following each other's frame, playing
//! the sound here or in Blender (3D, from speakers), and keeping FoleyStudio's speakers in
//! Blender up to date.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::app::{App, Job};
use crate::formats::Snapshot;
use crate::link::{Link, LinkEvent};
use crate::live;
use crate::model::*;

/// A speaker Blender has.
#[derive(Clone, Debug)]
pub struct BlenderSpeaker {
    pub name: String,
    pub parent: Option<Attach>,
    pub sound: String,
    pub frame: f64,
    /// Made by FoleyStudio (kept up to date from here).
    pub managed: bool,
    pub muted: bool,
}

/// What we know about the Blender at the other end.
#[derive(Default)]
pub struct BlenderState {
    pub connected: bool,
    pub file: String,
    /// For a SoundScrub scrub copy: the original file.
    pub original: String,
    pub scrub_copy: bool,
    pub scene: String,
    pub fps: f64,
    pub frame_start: i64,
    pub frame_end: i64,
    pub frame: i64,
    pub playing: bool,
    /// What speakers can follow: bones (of rigs, or the scrub copy's bone empties) and objects.
    pub targets: Vec<Attach>,
    pub speakers: Vec<BlenderSpeaker>,
    /// After the last `speakers` message: how many speakers it has from us, and any warnings.
    pub applied: Option<(usize, Vec<String>)>,
}

impl BlenderState {
    pub fn file_label(&self) -> String {
        let name = |p: &str| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "unsaved file".into());
        if self.file.is_empty() { "unsaved file".into() } else { name(&self.file) }
    }
}

pub struct LiveState {
    pub due: Option<Instant>,
    pub busy: bool,
    pub token: u64,
    /// Files sent to Blender this session (for "Clean up").
    pub sent: std::collections::HashSet<PathBuf>,
}

impl Default for LiveState {
    fn default() -> Self {
        LiveState { due: None, busy: false, token: 0, sent: Default::default() }
    }
}

fn attach_list(v: &Value) -> Vec<Attach> {
    v.as_array().map(|a| a.iter().filter_map(live::attach_from).collect()).unwrap_or_default()
}

impl App {
    pub fn start_link(&mut self) {
        let ctx = self.ctx.clone();
        match Link::start(self.settings.link_port, Arc::new(move || ctx.request_repaint())) {
            Ok(l) => {
                self.link = Some(l);
                self.link_error = None;
            }
            Err(e) => {
                self.link = None;
                self.link_error = Some(e);
            }
        }
    }

    pub fn blender_connected(&self) -> bool {
        self.blender.connected && self.link.as_ref().is_some_and(|l| l.is_connected())
    }
    /// Sound plays in Blender, from its speakers, rather than here.
    pub fn audio_in_blender(&self) -> bool {
        self.settings.audio_in_blender && self.blender_connected()
    }
    fn send(&self, msg: Value) {
        if let Some(l) = &self.link {
            l.send(&msg);
        }
    }

    // -------------------------------------------------------------- frames

    /// Blender's frame for one of the video's frames (by time, so frame rates may differ).
    pub fn to_blender_frame(&self, f: i64) -> i64 {
        let bf = self.blender.fps;
        if bf > 0.0 && (bf - self.p.fps).abs() > 1e-6 {
            self.p.frame_base + (f as f64 * bf / self.p.fps).round() as i64
        } else {
            self.p.frame_base + f
        }
    }
    pub fn from_blender_frame(&self, bf: i64) -> i64 {
        let fps = self.blender.fps;
        let f = if fps > 0.0 && (fps - self.p.fps).abs() > 1e-6 {
            ((bf - self.p.frame_base) as f64 * self.p.fps / fps).round() as i64
        } else {
            bf - self.p.frame_base
        };
        self.p.clamp_frame(f)
    }

    // -------------------------------------------------------------- audio: here or in Blender

    /// What the engine plays: nothing while Blender plays the sound.
    pub fn apply_engine_audio(&mut self) {
        // While Blender plays the sound the engine is silent, except during a playback of our
        // own (a palette preview with video): then it plays everything, so the pick is heard with
        // what is already placed.
        let silent = self.audio_in_blender() && !self.local_play;
        self.engine_silent = silent;
        if silent {
            self.engine.set_clips(Arc::new(Vec::new()));
            self.engine.set_video_audio(None);
        } else {
            self.engine.set_clips(Arc::new(self.p.play_clips()));
            self.engine.set_video_audio(self.video_audio.clone());
        }
    }

    /// Starts or ends a playback of our own. While Blender normally plays the sound, it is muted
    /// for the time (it follows the picture, and its audio scrubbing would play over ours).
    pub fn set_local_play(&mut self, on: bool) {
        if self.local_play == on {
            return;
        }
        self.local_play = on;
        if self.audio_in_blender() {
            self.send(json!({ "type": "audio", "in_blender": !on }));
        }
        self.apply_engine_audio();
    }

    pub fn set_audio_in_blender(&mut self, on: bool) {
        if self.settings.audio_in_blender == on {
            return;
        }
        if self.playing {
            self.pause();
        }
        self.settings.audio_in_blender = on;
        self.settings_changed();
        self.send(json!({ "type": "audio", "in_blender": on }));
        self.apply_engine_audio();
        if on {
            self.schedule_live(0);
        }
    }

    /// Play / pause while Blender plays the sound: Blender's transport, and we follow its frame.
    pub fn blender_toggle_play(&mut self) {
        // Our own state decides (Blender's arrives with its frames and updates it).
        self.set_local_play(false);
        if self.playing {
            self.send(json!({ "type": "pause" }));
            self.playing = false;
        } else {
            let f = self.to_blender_frame(self.cur_frame());
            self.send(json!({ "type": "frame", "frame": f }));
            self.send(json!({ "type": "play" }));
            self.playing = true;
        }
    }

    // -------------------------------------------------------------- speakers in Blender

    pub fn live_wanted(&self) -> bool {
        self.blender_connected() && self.has_video() && (self.settings.live_speakers || self.settings.audio_in_blender)
    }
    pub fn schedule_live(&mut self, ms: u64) {
        if self.live_wanted() {
            let at = Instant::now() + Duration::from_millis(ms);
            self.live.due = Some(self.live.due.map_or(at, |d| d.min(at)));
        }
    }
    fn live_folder(&self) -> PathBuf {
        let blend = if self.blender.scrub_copy && !self.blender.original.is_empty() { &self.blender.original } else { &self.blender.file };
        let project = if self.p.project_name.is_empty() { self.p.video.as_ref().map(|v| stem(&v.name)).unwrap_or_default() } else { self.p.project_name.clone() };
        live::folder_for(Some(blend), &project, self.store.root())
    }
    /// Renders what changed and sends Blender the speakers it should have.
    pub fn push_live(&mut self) {
        let Some(snap) = Snapshot::of(&self.p) else { return };
        self.live.due = None;
        self.live.busy = true;
        self.live.token += 1;
        let token = self.live.token;
        let dir = self.live_folder();
        self.spawn("Sending speakers to Blender", move || {
            let (msg, files, errors) = live::speakers_message(&snap, &dir);
            Job::LiveReady { token, msg, files, errors }
        });
    }
    pub fn on_live_ready(&mut self, token: u64, msg: Value, files: Vec<PathBuf>, errors: Vec<String>) {
        self.live.busy = false;
        if token != self.live.token {
            return;
        }
        if !errors.is_empty() {
            self.say(format!("Could not write sounds for Blender: {}", errors.join("; ")), true);
        }
        if self.blender_connected() {
            self.send(msg);
            self.live.sent.extend(files);
        }
    }
    /// Removes FoleyStudio's speakers from Blender (its own speakers stay).
    pub fn clear_blender_speakers(&mut self) {
        self.settings.live_speakers = false;
        self.settings.audio_in_blender = false;
        self.settings_changed();
        self.send(json!({ "type": "audio", "in_blender": false }));
        self.send(json!({ "type": "clear" }));
        self.apply_engine_audio();
    }
    /// Deletes files written for Blender this session that no speaker there uses any more.
    pub fn clean_live_files(&mut self) -> usize {
        let used: std::collections::HashSet<String> = self.blender.speakers.iter().map(|s| s.sound.to_lowercase()).collect();
        let mut n = 0;
        for p in self.live.sent.clone() {
            let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !used.contains(&name) && std::fs::remove_file(&p).is_ok() {
                self.live.sent.remove(&p);
                n += 1;
            }
        }
        n
    }

    // -------------------------------------------------------------- each frame

    pub fn link_tick(&mut self) {
        let events = self.link.as_ref().map(|l| l.poll()).unwrap_or_default();
        for ev in events {
            match ev {
                LinkEvent::Connected => {
                    self.blender = BlenderState { connected: true, ..Default::default() };
                    let project = self.p.project_name.clone();
                    let video = self.p.video.as_ref().map(|v| v.name.clone()).unwrap_or_default();
                    self.send(json!({ "type": "hello", "app": "foleystudio", "version": env!("CARGO_PKG_VERSION"), "project": project, "video": video, "fps": self.p.fps }));
                }
                LinkEvent::Disconnected => {
                    let was = self.audio_in_blender();
                    self.blender = BlenderState::default();
                    if was && !self.local_play {
                        self.playing = false;
                    }
                    self.apply_engine_audio();
                }
                LinkEvent::Message(v) => self.on_blender_message(v),
            }
        }
        if !self.blender_connected() || !self.has_video() {
            return;
        }
        // Our frame changed (a scrub, a step, our own playback): Blender follows.
        let f = self.cur_frame();
        if f != self.synced_frame {
            self.synced_frame = f;
            let bf = self.to_blender_frame(f);
            if bf != self.blender.frame {
                self.blender.frame = bf;
                self.send(json!({ "type": "frame", "frame": bf }));
            }
        }
        if self.live.due.is_some_and(|d| Instant::now() >= d) && !self.live.busy {
            self.push_live();
        }
    }

    fn on_blender_message(&mut self, v: Value) {
        match v["type"].as_str().unwrap_or("") {
            "hello" => {
                let b = &mut self.blender;
                b.connected = true;
                b.file = v["file"].as_str().unwrap_or("").to_string();
                b.original = v["original"].as_str().unwrap_or("").to_string();
                b.scrub_copy = v["scrub_copy"].as_bool().unwrap_or(false);
                b.scene = v["scene"].as_str().unwrap_or("").to_string();
                b.fps = v["fps"].as_f64().unwrap_or(0.0);
                b.frame_start = v["frame_start"].as_i64().unwrap_or(1);
                b.frame_end = v["frame_end"].as_i64().unwrap_or(250);
                b.frame = i64::MIN;
                self.synced_frame = -1; // send ours
                self.send(json!({ "type": "audio", "in_blender": self.settings.audio_in_blender }));
                self.apply_engine_audio();
                self.schedule_live(0);
                let b = &self.blender;
                let what = if b.file.is_empty() { " (an unsaved file)".to_string() } else if b.scrub_copy { format!(": {} (scrub copy)", b.file_label()) } else { format!(": {}", b.file_label()) };
                self.say(format!("Blender connected{what}."), false);
            }
            "scene" => {
                self.blender.targets = attach_list(&v["targets"]);
                self.blender.speakers = v["speakers"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|s| BlenderSpeaker {
                                name: s["name"].as_str().unwrap_or("").to_string(),
                                parent: live::attach_from(&s["parent"]),
                                sound: s["sound"].as_str().unwrap_or("").to_string(),
                                frame: s["frame"].as_f64().unwrap_or(0.0),
                                managed: s["managed"].as_bool().unwrap_or(false),
                                muted: s["muted"].as_bool().unwrap_or(false),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(fps) = v["fps"].as_f64().filter(|f| *f > 0.0) {
                    self.blender.fps = fps;
                }
            }
            "frame" => {
                let bf = v["frame"].as_i64().unwrap_or(0);
                let playing = v["playing"].as_bool().unwrap_or(false);
                self.blender.frame = bf;
                self.blender.playing = playing;
                // While we play the sound here, our clock leads and Blender follows. Just after
                // connecting, our frame goes first (FoleyStudio's position is the one kept).
                let we_lead = (self.playing && (self.local_play || !self.audio_in_blender())) || self.synced_frame < 0;
                if self.has_video() && !we_lead {
                    let f = self.from_blender_frame(bf);
                    if f != self.cur_frame() {
                        self.cur_t = ((f as f64 + 0.5) / self.p.fps).min(self.p.duration());
                        if !self.audio_in_blender() {
                            self.engine.seek(self.cur_t);
                        }
                    }
                    self.synced_frame = self.cur_frame();
                }
                if self.audio_in_blender() && !self.local_play {
                    self.playing = playing;
                }
            }
            "applied" => {
                let n = v["speakers"].as_u64().unwrap_or(0) as usize;
                let warnings: Vec<String> = v["warnings"].as_array().map(|a| a.iter().filter_map(|w| w.as_str().map(String::from)).collect()).unwrap_or_default();
                if !warnings.is_empty() {
                    self.say(format!("Blender: {}", warnings.join("; ")), true);
                }
                self.blender.applied = Some((n, warnings));
            }
            _ => {}
        }
    }
}
