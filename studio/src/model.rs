//! The project being edited: event groups with their cues, sounds placed on the timeline, and
//! the arithmetic of time and frames. A port of the state of tools/cue_editor/index.html; the
//! rules (rounding, trims, fades, lanes) are the same, so files move freely between the two.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::audio::decode::{self, WavInfo};
use crate::audio::{line_gain, line_height, AudioData, PlayClip, VolumeLine, LINE_TOP_GAIN};

pub const GROUP_COLORS: [[u8; 3]; 8] = [
    [0xF5, 0xA5, 0x24],
    [0x3D, 0xD6, 0xC3],
    [0xE5, 0x48, 0x4D],
    [0x8B, 0x7C, 0xF6],
    [0x4C, 0xC3, 0x8A],
    [0xF7, 0x6B, 0x8A],
    [0x5E, 0xB0, 0xEF],
    [0xD9, 0xD9, 0xD9],
];
/// Volume is kept in dB and pitch in semitones (what the sliders show); the export stores the
/// plain factors Blender uses.
pub const GAIN_DB: (f64, f64) = (-40.0, 12.0);
pub const PITCH_ST: (f64, f64) = (-24.0, 24.0);
/// Speed factor of a sound (2 is twice as fast, half as long): the range two octaves of tape
/// speed cover, so a linked pitch and speed always fit each other.
pub const SPEED: (f64, f64) = (0.25, 4.0);
pub const FADE_MAX_MS: f64 = 60000.0;
pub const AUDIO_EXTS: [&str; 10] = ["wav", "flac", "mp3", "ogg", "oga", "opus", "m4a", "aac", "aif", "aiff"];
pub const VIDEO_EXTS: [&str; 6] = ["mp4", "m4v", "mov", "mkv", "webm", "avi"];

// ------------------------------------------------------------------ small helpers

/// `n` random characters from 0-9a-z.
pub fn new_id(n: usize) -> String {
    (0..n).map(|_| char::from_digit(fastrand::u32(0..36), 36).unwrap()).collect()
}
pub fn group_id() -> String {
    format!("g{}", new_id(6))
}
pub fn clip_id() -> String {
    format!("t{}", new_id(11))
}

/// `m:ss.mmm`
pub fn fmt_ms(ms: f64) -> String {
    let ms = ms.round().max(0.0) as i64;
    format!("{}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
}
/// `+1.5`, `−3.0`, `±0.0`
pub fn signed(v: f64) -> String {
    let sign = if v > 0.0 { "+" } else if v < 0.0 { "−" } else { "±" };
    format!("{sign}{:.1}", v.abs())
}
pub fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}
/// Clamped to the range and rounded to 0.1 (what a slider can show).
pub fn clamp_to((lo, hi): (f64, f64), v: f64) -> f64 {
    ((v * 10.0).round() / 10.0).clamp(lo, hi)
}
pub fn db_of(volume: f64) -> f64 {
    if volume > 0.0 { clamp_to(GAIN_DB, 20.0 * volume.log10()) } else { GAIN_DB.0 }
}
pub fn st_of(pitch: f64) -> f64 {
    if pitch > 0.0 { clamp_to(PITCH_ST, 12.0 * pitch.log2()) } else { 0.0 }
}
/// A speed factor kept in range, to 0.1 %.
pub fn clean_speed(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 { ((v * 1000.0).round() / 1000.0).clamp(SPEED.0, SPEED.1) } else { 1.0 }
}
/// The speed a pitch has on tape (what a speed linked to the pitch is). Not rounded, so it
/// matches the pitch exactly and nothing is stretched.
pub fn tape_speed(pitch_st: f64) -> f64 {
    2f64.powf(pitch_st / 12.0).clamp(SPEED.0, SPEED.1)
}
pub fn clean_fade(v: f64) -> f64 {
    if v.is_finite() { v.round().clamp(0.0, FADE_MAX_MS) } else { 0.0 }
}
pub fn color_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}
/// File name without its extension.
pub fn stem(file_name: &str) -> String {
    match file_name.rfind('.') {
        Some(i) if i > 0 => file_name[..i].to_string(),
        _ => file_name.to_string(),
    }
}
pub fn ext_lower(file_name: &str) -> String {
    file_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}
pub fn is_audio_name(name: &str) -> bool {
    AUDIO_EXTS.contains(&ext_lower(name).as_str())
}
pub fn is_video_name(name: &str) -> bool {
    VIDEO_EXTS.contains(&ext_lower(name).as_str())
}
pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
/// A content hash of a file's bytes, used to share stored copies of the same audio.
pub fn content_hash(bytes: &[u8]) -> String {
    // FNV-1a 64 over the bytes plus the length and a CRC: plenty to tell sound files apart.
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}{:08x}{:x}", crc32fast::hash(bytes), bytes.len())
}

// ------------------------------------------------------------------ Blender attachments and speakers

/// What a speaker in Blender follows: a bone of an armature, or an object (`bone` empty).
/// The same in the original file and in a SoundScrub scrub copy, where the bone is followed by
/// an empty made for it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Attach {
    pub object: String,
    pub bone: String,
}

impl Attach {
    pub fn label(&self) -> String {
        if self.bone.is_empty() { self.object.clone() } else { format!("{} › {}", self.object, self.bone) }
    }
}

/// A mix speaker: event groups routed to it are mixed into one sound on one speaker in Blender.
/// Non-destructive: the sounds stay as they are here; the mix is rendered again when they change.
#[derive(Clone, Debug, PartialEq)]
pub struct Bus {
    pub id: String,
    pub name: String,
    pub attach: Option<Attach>,
    pub muted: bool,
    /// Fader, in dB, on the whole mix.
    pub gain_db: f64,
}

pub fn bus_id() -> String {
    format!("b{}", new_id(6))
}

// ------------------------------------------------------------------ groups and cues

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub time_ms: i64,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub color: [u8; 3],
    pub cues: Vec<Cue>,
    /// "Save for Blender" writes the group's sounds as one WAV on one speaker.
    pub mixdown: bool,
    /// None of its sounds are heard, and they are muted in Blender.
    pub muted: bool,
    /// Its sounds are left out of the Sounds list and off the timeline (they still play and export).
    pub hidden: bool,
    /// What its sounds' speakers follow in Blender (a sound can choose its own).
    pub attach: Option<Attach>,
    /// The mix speaker its sounds go to (`""`: each sound is a speaker of its own).
    pub bus: String,
    /// The timeline row its sounds are on, counted from 0, when the rows are set by hand
    /// (`Project::rows`). Past the last row, it is on the last one.
    pub row: usize,
}

// ------------------------------------------------------------------ sounds

/// A sound file's bytes and decoded audio. Shared (never changed) by every clip placed from it,
/// so copies, pastes and Recent placements cost nothing.
pub struct Sound {
    pub file_name: String,
    /// The file as it was added: written as is into sessions and exports. Kept in memory, so
    /// changes on disk afterwards do not matter.
    pub bytes: Arc<Vec<u8>>,
    pub audio: Arc<AudioData>,
    /// For drawing on the timeline block.
    pub peaks: Vec<f32>,
    /// Whole milliseconds, like the web editor.
    pub duration_ms: f64,
    pub info: Option<WavInfo>,
    pub hash: String,
}

/// Two sounds are the same if they are the same file (which lets undo tell whether a sound changed).
impl PartialEq for Sound {
    fn eq(&self, other: &Sound) -> bool {
        self.hash == other.hash && self.file_name == other.file_name
    }
}
impl Eq for Sound {}

impl Sound {
    /// Decodes a sound file. Slow for long files: call off the UI thread.
    pub fn decode(bytes: Arc<Vec<u8>>, file_name: &str) -> Result<Arc<Sound>, String> {
        let audio = decode::decode(&bytes, file_name)?;
        if audio.frames() == 0 {
            return Err("no audio in it".into());
        }
        Ok(Arc::new(Sound {
            file_name: file_name.to_string(),
            info: decode::wav_info(&bytes),
            hash: content_hash(&bytes),
            peaks: audio.peaks(240),
            duration_ms: (audio.duration_s() * 1000.0).round(),
            audio: Arc::new(audio),
            bytes,
        }))
    }
}

/// A point of a sound's volume line: the volume the sound has there. Between two points the
/// volume goes from one to the other (in a straight line on a fader's scale, see
/// `audio::line_gain`); before the first and after the last it stays at theirs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolPoint {
    /// Where it is, in the file's own time (like the trims): it stays on the audio it was put
    /// on when the sound is moved, trimmed, cut in two or played at another speed.
    pub ms: f64,
    /// The gain there, on top of the sound's volume: 1 leaves it as it is, 0 is silence, up
    /// to `LINE_TOP_GAIN`.
    pub gain: f64,
}

impl VolPoint {
    /// In the file and in range: the time to a thousandth of a millisecond, the gain to 1e-4.
    pub fn clean(ms: f64, gain: f64, duration_ms: f64) -> VolPoint {
        let ms = if ms.is_finite() { ((ms * 1e3).round() / 1e3).clamp(0.0, duration_ms.max(0.0)) } else { 0.0 };
        let gain = if gain.is_finite() { ((gain * 1e4).round() / 1e4).clamp(0.0, LINE_TOP_GAIN) } else { 1.0 };
        VolPoint { ms, gain }
    }
    /// `−6.0 dB`, or `silent`.
    pub fn label(&self) -> String {
        if self.gain <= 1e-4 { "silent".into() } else { format!("{} dB", signed(20.0 * self.gain.log10())) }
    }
}

#[derive(Clone, PartialEq)]
pub struct Clip {
    pub id: String,
    pub name: String,
    pub sound: Arc<Sound>,
    /// Video time (ms) at which the played part begins. Whole milliseconds on a frame.
    pub start_ms: f64,
    pub group: String,
    /// The sound's own mute (its group can mute it too, see `Project::is_muted`).
    pub muted: bool,
    pub gain_db: f64,
    pub pitch_st: f64,
    /// How fast it plays (2: twice as fast, half as long). Equal to the pitch's tape speed, it
    /// plays like tape; otherwise the file is time-stretched so pitch and length are set apart.
    pub speed: f64,
    /// Trims are in the file's own time: how much of its head (in) and tail (out) is not played.
    pub trim_in_ms: f64,
    pub trim_out_ms: f64,
    /// Fades are in played (video) milliseconds.
    pub fade_in_ms: f64,
    pub fade_out_ms: f64,
    pub notes: String,
    pub created_at: Option<String>,
    /// What this sound's speaker follows in Blender; `None`: its group's choice.
    pub attach: Option<Attach>,
    /// Its volume line: points in time order, the volume going from one to the next. Empty: the
    /// sound's volume all through.
    pub vol_line: Vec<VolPoint>,
}

impl Clip {
    pub fn new(sound: Arc<Sound>, start_ms: f64) -> Clip {
        Clip {
            id: clip_id(),
            name: stem(&sound.file_name),
            sound,
            start_ms,
            group: String::new(),
            muted: false,
            gain_db: 0.0,
            pitch_st: 0.0,
            speed: 1.0,
            trim_in_ms: 0.0,
            trim_out_ms: 0.0,
            fade_in_ms: 0.0,
            fade_out_ms: 0.0,
            notes: String::new(),
            created_at: None,
            attach: None,
            vol_line: Vec::new(),
        }
    }
    /// A copy with a new id (same audio and settings).
    pub fn duplicate(&self) -> Clip {
        Clip { id: clip_id(), ..self.clone() }
    }
    pub fn duration_ms(&self) -> f64 {
        self.sound.duration_ms
    }
    pub fn gain(&self) -> f64 {
        10f64.powf(self.gain_db / 20.0)
    }
    /// The pitch as a frequency factor (2: an octave up).
    pub fn pitch_ratio(&self) -> f64 {
        2f64.powf(self.pitch_st / 12.0)
    }
    /// How many times longer the file is stretched before it is played at `pitch_ratio` like
    /// tape (1: not stretched, the pitch and speed are linked).
    pub fn stretch_factor(&self) -> f64 {
        let f = self.pitch_ratio() / self.speed.max(1e-9);
        if (f - 1.0).abs() < 1e-4 { 1.0 } else { f }
    }
    /// Sets the pitch; `linked`, the speed goes with it like tape.
    pub fn set_pitch(&mut self, st: f64, linked: bool) {
        self.pitch_st = clamp_to(PITCH_ST, st);
        if linked {
            self.speed = tape_speed(self.pitch_st);
        }
    }
    /// Sets the speed; `linked`, the pitch goes with it like tape (to the nearest 0.1
    /// semitone, which the speed then follows, so the two stay exactly linked).
    pub fn set_speed(&mut self, speed: f64, linked: bool) {
        self.speed = clean_speed(speed);
        if linked {
            self.set_pitch(12.0 * self.speed.log2(), true);
        }
    }
    pub fn is_stretched(&self) -> bool {
        self.stretch_factor() != 1.0
    }
    /// The audio that plays and how: the file, or its stretched copy (made here if needed:
    /// slow the first time for a long file).
    pub fn playback(&self) -> Playback {
        let k = self.stretch_factor();
        let audio = if k == 1.0 { self.sound.audio.clone() } else { crate::audio::stretch::stretched(&self.sound.hash, &self.sound.audio, k) };
        // The volume line goes with the audio: in the stretched copy's time, if that plays.
        let line = self.has_line().then(|| Arc::new(VolumeLine { points: self.vol_line.iter().map(|p| (p.ms * k / 1000.0, line_height(p.gain) as f32)).collect() }));
        Playback { audio, head_s: self.trim_in_ms * k / 1000.0, kept_s: self.kept_ms() * k / 1000.0, rate: self.pitch_ratio(), line }
    }

    // -------------------------------------------------------------- the volume line

    pub fn has_line(&self) -> bool {
        !self.vol_line.is_empty()
    }
    /// The file time (ms) playing at video time `video_ms`.
    pub fn file_ms_at(&self, video_ms: f64) -> f64 {
        self.trim_in_ms + (video_ms - self.start_ms) * self.speed
    }
    /// The volume line's gain at a file time (1 without a line).
    pub fn line_gain_at(&self, file_ms: f64) -> f64 {
        let v = &self.vol_line;
        let i = v.partition_point(|p| p.ms <= file_ms);
        match (i.checked_sub(1).map(|k| v[k]), v.get(i)) {
            (None, None) => 1.0,
            (Some(p), None) | (None, Some(&p)) => p.gain,
            (Some(a), Some(&b)) => {
                let (ha, hb) = (line_height(a.gain), line_height(b.gain));
                line_gain(ha + (hb - ha) * (file_ms - a.ms) / (b.ms - a.ms))
            }
        }
    }
    /// Sets the whole line: its points in the file, in range and in time order.
    pub fn set_line(&mut self, points: impl IntoIterator<Item = (f64, f64)>) {
        let d = self.duration_ms();
        self.vol_line = points.into_iter().map(|(ms, gain)| VolPoint::clean(ms, gain, d)).collect();
        self.vol_line.sort_by(|a, b| a.ms.total_cmp(&b.ms));
    }
    /// Adds a point, and returns its place in the line.
    pub fn add_point(&mut self, file_ms: f64, gain: f64) -> usize {
        let p = VolPoint::clean(file_ms, gain, self.duration_ms());
        let i = self.vol_line.partition_point(|q| q.ms <= p.ms);
        self.vol_line.insert(i, p);
        i
    }
    /// Moves point `i`: it stays between its neighbours (a millisecond clear of them) and in
    /// the part of the file that plays.
    pub fn move_point(&mut self, i: usize, file_ms: f64, gain: f64) {
        if i >= self.vol_line.len() {
            return;
        }
        let d = self.duration_ms();
        let before = if i > 0 { self.vol_line[i - 1].ms + 1.0 } else { 0.0 };
        let after = self.vol_line.get(i + 1).map_or(d, |p| p.ms - 1.0);
        let (lo, hi) = (before.max(self.trim_in_ms), after.min(d - self.trim_out_ms));
        // (Between neighbours first: a point trimmed away next to it must not let it jump past.)
        let ms = if hi >= lo { file_ms.clamp(lo, hi) } else { self.vol_line[i].ms };
        self.vol_line[i] = VolPoint::clean(ms, gain, d);
    }
    /// What its volume line is, in a few characters, for the names of files made from it.
    pub fn line_key(&self) -> String {
        let text: String = self.vol_line.iter().map(|p| format!("{}:{};", p.ms, p.gain)).collect();
        content_hash(text.as_bytes())[..8].to_string()
    }
    /// Whether what plays is not simply its file: a WAV is written of it for Blender.
    pub fn is_shaped(&self) -> bool {
        self.is_trimmed() || self.has_fades() || self.is_stretched() || self.has_line()
    }
    pub fn kept_ms(&self) -> f64 {
        (self.duration_ms() - self.trim_in_ms - self.trim_out_ms).max(0.0)
    }
    /// Length on the timeline: the part of the file that plays, at its speed.
    pub fn played_ms(&self) -> f64 {
        self.kept_ms() / self.speed
    }
    pub fn end_ms(&self) -> f64 {
        self.start_ms + self.played_ms()
    }
    pub fn is_trimmed(&self) -> bool {
        self.trim_in_ms > 0.01 || self.trim_out_ms > 0.01
    }
    /// The fades in use: each at most half the played length, so they never overlap.
    pub fn fades(&self) -> (f64, f64) {
        let half = self.played_ms() / 2.0;
        (self.fade_in_ms.min(half), self.fade_out_ms.min(half))
    }
    pub fn has_fades(&self) -> bool {
        self.fade_in_ms > 0.0 || self.fade_out_ms > 0.0
    }
    /// Sets both trims, kept inside the file.
    pub fn set_trim(&mut self, trim_in: f64, trim_out: f64) {
        let d = self.duration_ms();
        let t_in = if trim_in.is_finite() { trim_in } else { 0.0 };
        let t_out = if trim_out.is_finite() { trim_out } else { 0.0 };
        self.trim_in_ms = t_in.max(0.0).min(d);
        self.trim_out_ms = t_out.max(0.0).min(d - self.trim_in_ms);
    }
    /// How the mixer plays it (`silent` leaves it out by gain 0 is not needed: callers skip).
    pub fn play_clip(&self) -> PlayClip {
        let (fi, fo) = self.fades();
        let pb = self.playback();
        PlayClip {
            audio: pb.audio,
            start_s: self.start_ms / 1000.0,
            head_s: pb.head_s,
            kept_s: pb.kept_s,
            pitch: pb.rate,
            gain: self.gain() as f32,
            fade_in_s: fi / 1000.0,
            fade_out_s: fo / 1000.0,
            line: pb.line,
        }
    }
}

/// What a sound plays: `kept_s` seconds of `audio` from `head_s` (in that audio's own time),
/// played `rate` times faster like tape.
pub struct Playback {
    pub audio: Arc<AudioData>,
    pub head_s: f64,
    pub kept_s: f64,
    pub rate: f64,
    /// The sound's volume line, in `audio`'s time.
    pub line: Option<Arc<VolumeLine>>,
}

// ------------------------------------------------------------------ the project

/// The first lane free at `start` (`ends`: where the last sound on each lane ends), opening a
/// new one if there is room for it; with none free and no room, the last.
fn free_lane(ends: &mut Vec<f64>, start: f64, most: usize) -> usize {
    match ends.iter().position(|&e| e <= start) {
        Some(l) => l,
        None if ends.len() < most => {
            ends.push(0.0);
            ends.len() - 1
        }
        None => most - 1,
    }
}

#[derive(Clone, Debug)]
pub struct VideoFile {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub duration_s: f64,
    pub width: u32,
    pub height: u32,
}

/// In / Out on the timeline. In is the start of the frame it is set on, Out the end of its frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    pub in_ms: Option<f64>,
    pub out_ms: Option<f64>,
}

/// Rows the timeline makes by itself (`Project::rows` 0) so that overlapping sounds stay apart.
pub const MAX_LANES: usize = 4;
/// The most rows that can be asked for.
pub const MAX_ROWS: usize = 12;
/// Sounds that overlap on a row set by hand share its height, as up to this many strips.
pub const MAX_STRIPS: usize = 3;

/// Where a sound is drawn on the timeline: its row, and the strip of that row (`strip` of
/// `strips`; 0 of 1 when it has the row's whole height).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub row: usize,
    pub strip: usize,
    pub strips: usize,
}

pub struct Project {
    pub video: Option<VideoFile>,
    pub fps: f64,
    /// Number shown for the video's first frame.
    pub frame_base: i64,
    pub groups: Vec<Group>,
    /// Group that new cues and sounds go to.
    pub active: Option<String>,
    /// Selected cue: (group id, index).
    pub selected_cue: Option<(String, usize)>,
    pub clips: Vec<Clip>,
    /// The sound last clicked.
    pub selected_clip: Option<String>,
    /// A selection of several sounds; counts only while it holds `selected_clip`.
    pub picked: HashSet<String>,
    pub project_id: String,
    pub project_name: String,
    /// Visible part of the timeline as fractions of the duration.
    pub view: [f64; 2],
    pub mark: Option<Mark>,
    pub dirty: bool,
    /// Mix speakers (see `Bus`).
    pub buses: Vec<Bus>,
    /// How many rows of sounds the timeline has, each group on the row chosen for it
    /// (`Group::row`). 0: as many as it takes (up to `MAX_LANES`), sounds going wherever they fit.
    pub rows: usize,
    /// The row of the sounds that are in no group (with `rows` set).
    pub loose_row: usize,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            video: None,
            fps: 24.0,
            frame_base: 0,
            groups: Vec::new(),
            active: None,
            selected_cue: None,
            clips: Vec::new(),
            selected_clip: None,
            picked: HashSet::new(),
            project_id: String::new(),
            project_name: String::new(),
            view: [0.0, 1.0],
            mark: None,
            dirty: false,
            buses: Vec::new(),
            rows: 0,
            loose_row: 0,
        }
    }
}

impl Project {
    // -------------------------------------------------------------- time and frames

    pub fn duration(&self) -> f64 {
        self.video.as_ref().map_or(0.0, |v| v.duration_s)
    }
    pub fn frame_of(&self, t: f64) -> i64 {
        (t * self.fps + 1e-4).floor().max(0.0) as i64
    }
    pub fn last_frame(&self) -> i64 {
        self.frame_of(self.duration() - 1e-3).max(0)
    }
    /// Same rounding as the phone app parks on: whole ms at or just before the frame's timestamp.
    pub fn ms_of_frame(&self, f: i64) -> f64 {
        (f as f64 * 1000.0 / self.fps + 1e-6).floor()
    }
    /// ...and its exact inverse: the frame a stored time belongs to.
    pub fn frame_of_ms(&self, ms: f64) -> i64 {
        (ms * self.fps / 1000.0 - 1e-6).ceil().max(0.0) as i64
    }
    pub fn frame_ms(&self) -> f64 {
        1000.0 / self.fps
    }
    /// Frame numbers as shown, counting from "First frame is".
    pub fn shown(&self, frame: i64) -> i64 {
        frame + self.frame_base
    }
    pub fn clamp_frame(&self, f: i64) -> i64 {
        f.clamp(0, self.last_frame())
    }

    // -------------------------------------------------------------- groups and cues

    pub fn group(&self, id: &str) -> Option<&Group> {
        if id.is_empty() {
            return None;
        }
        self.groups.iter().find(|g| g.id == id)
    }
    pub fn group_mut(&mut self, id: &str) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.id == id)
    }
    pub fn group_index(&self, id: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.id == id)
    }
    pub fn active_group(&self) -> Option<&Group> {
        self.active.as_deref().and_then(|id| self.group(id))
    }
    /// A sound is silent if it is muted itself or its group is.
    pub fn is_muted(&self, c: &Clip) -> bool {
        c.muted || self.group(&c.group).is_some_and(|g| g.muted) || self.bus_of(c).is_some_and(|b| b.muted)
    }
    pub fn bus(&self, id: &str) -> Option<&Bus> {
        if id.is_empty() { None } else { self.buses.iter().find(|b| b.id == id) }
    }
    /// The mix speaker a sound goes to, through its group.
    pub fn bus_of(&self, c: &Clip) -> Option<&Bus> {
        self.group(&c.group).and_then(|g| self.bus(&g.bus))
    }
    pub fn add_bus(&mut self, name: Option<&str>) -> String {
        let n = self.buses.len();
        let name = name.map(str::trim).filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| format!("Speaker {}", n + 1));
        let id = bus_id();
        self.buses.push(Bus { id: id.clone(), name, attach: None, muted: false, gain_db: 0.0 });
        id
    }
    /// Removes a mix speaker; its groups go back to a speaker per sound.
    pub fn remove_bus(&mut self, id: &str) {
        self.buses.retain(|b| b.id != id);
        for g in &mut self.groups {
            if g.bus == id {
                g.bus.clear();
            }
        }
    }
    /// Adds a group (named, or "Group N"), makes it the highlighted one, returns its id.
    pub fn add_group(&mut self, name: Option<&str>) -> String {
        let n = self.groups.len();
        let name = name.map(str::trim).filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| format!("Group {}", n + 1));
        let g = Group { id: group_id(), name, color: GROUP_COLORS[n % GROUP_COLORS.len()], cues: Vec::new(), mixdown: false, muted: false, hidden: false, attach: None, bus: String::new(), row: n };
        let id = g.id.clone();
        self.groups.push(g);
        self.active = Some(id.clone());
        id
    }
    /// Every cue, in time order: (group index, cue index, time).
    pub fn all_cues(&self) -> Vec<(usize, usize, i64)> {
        let mut v: Vec<_> = self
            .groups
            .iter()
            .enumerate()
            .flat_map(|(gi, g)| g.cues.iter().enumerate().map(move |(ci, c)| (gi, ci, c.time_ms)))
            .collect();
        v.sort_by_key(|x| x.2);
        v
    }
    pub fn cue_count(&self) -> usize {
        self.groups.iter().map(|g| g.cues.len()).sum()
    }
    pub fn has_work(&self) -> bool {
        !self.clips.is_empty() || self.cue_count() > 0
    }
    /// Sounds that pointed at a group which is gone now belong to none.
    pub fn drop_dangling_groups(&mut self) {
        let ids: HashSet<String> = self.groups.iter().map(|g| g.id.clone()).collect();
        for c in &mut self.clips {
            if !ids.contains(&c.group) {
                c.group.clear();
            }
        }
    }

    // -------------------------------------------------------------- sounds

    pub fn clip_index(&self, id: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }
    pub fn clip(&self, id: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }
    /// The selected sounds' ids, in timeline order.
    pub fn selected_clips(&self) -> Vec<String> {
        let Some(primary) = self.selected_clip.as_deref().and_then(|id| self.clip(id)) else { return Vec::new() };
        if !self.picked.contains(&primary.id) {
            return vec![primary.id.clone()];
        }
        let mut list: Vec<&Clip> = self.clips.iter().filter(|c| self.picked.contains(&c.id)).collect();
        list.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        list.into_iter().map(|c| c.id.clone()).collect()
    }
    pub fn is_selected(&self, c: &Clip) -> bool {
        match self.selected_clip.as_deref() {
            Some(sel) => c.id == sel || (self.picked.contains(sel) && self.picked.contains(&c.id)),
            None => false,
        }
    }
    /// Selects exactly `ids` (the last one becomes the sound last clicked).
    pub fn select_clips(&mut self, ids: &[String]) {
        self.picked = ids.iter().cloned().collect();
        self.selected_clip = ids.last().cloned();
        if !ids.is_empty() {
            self.selected_cue = None;
        }
    }
    /// Ctrl+click: adds the sound to the selection, or takes it out.
    pub fn toggle_clip(&mut self, id: &str) {
        let mut now = self.selected_clips();
        if let Some(i) = now.iter().position(|x| x == id) {
            now.remove(i);
        } else {
            now.push(id.to_string());
        }
        self.select_clips(&now);
    }
    pub fn remove_clips(&mut self, ids: &[String]) {
        let was_multi = self.selected_clip.as_ref().is_some_and(|s| self.picked.contains(s));
        self.clips.retain(|c| !ids.contains(&c.id));
        for id in ids {
            self.picked.remove(id);
        }
        if self.selected_clip.as_deref().and_then(|id| self.clip(id)).is_none() {
            // Out of a selection of several, the next one left becomes the one last clicked.
            let left = if was_multi { self.clips.iter().find(|c| self.picked.contains(&c.id)).map(|c| c.id.clone()) } else { None };
            self.selected_clip = left;
        }
    }
    pub fn move_clip_to(&mut self, i: usize, frame: i64) {
        let f = self.clamp_frame(frame);
        self.clips[i].start_ms = self.ms_of_frame(f);
    }
    /// Moves the start edge to `frame`: later trims the head off, earlier brings it back.
    /// `from` is (start_ms, trim_in_ms, trim_out_ms) as the drag began, so nothing drifts.
    pub fn trim_start_to(&mut self, i: usize, from: (f64, f64, f64), frame: i64) {
        let (from_start, from_in, from_out) = from;
        let c = &self.clips[i];
        let rate = c.speed;
        let file_start = from_start - from_in / rate; // video time of the file's first sample
        let end = from_start + (c.duration_ms() - from_in - from_out) / rate;
        let first = self.frame_of_ms(file_start.max(0.0)).max(0);
        let last = self
            .frame_of_ms(from_start)
            .max(((end - self.frame_ms()) * self.fps / 1000.0 + 1e-6).floor() as i64); // keep a frame
        let start = self.ms_of_frame(frame.max(first).min(last));
        let c = &mut self.clips[i];
        c.start_ms = start;
        c.set_trim((start - file_start) * rate, from_out);
    }
    /// Moves the end edge to frame boundary `frame`: earlier trims the tail off, later brings it back.
    pub fn trim_end_to(&mut self, i: usize, frame: i64) {
        let frame_ms = self.frame_ms();
        let at = self.ms_of_frame(frame);
        let c = &mut self.clips[i];
        let rate = c.speed;
        let file_end = c.start_ms + (c.duration_ms() - c.trim_in_ms) / rate; // where the whole file would end
        let end = file_end.min((c.start_ms + frame_ms.min(file_end - c.start_ms)).max(at));
        let out = if end >= file_end - 0.01 { 0.0 } else { c.duration_ms() - c.trim_in_ms - (end - c.start_ms) * rate };
        let tin = c.trim_in_ms;
        c.set_trim(tin, out);
    }
    /// Cuts sound `i` in two at video time `at_ms` (inside it): it ends there, and a new sound
    /// with the rest of the file begins there, with the same settings. Nothing is cut from the
    /// file: each piece is the whole file trimmed, so either edge can be dragged back out.
    /// Returns the later piece's id.
    pub fn split_clip(&mut self, i: usize, at_ms: f64) -> Option<String> {
        let c = &self.clips[i];
        if !(at_ms >= c.start_ms + 1.0 && at_ms <= c.end_ms() - 1.0) {
            return None;
        }
        let cut = c.file_ms_at(at_ms);
        let mut later = c.duplicate();
        later.start_ms = at_ms;
        later.set_trim(cut, c.trim_out_ms);
        later.fade_in_ms = 0.0; // the fade in stays at the start, the fade out goes to the end
        let id = later.id.clone();
        let c = &mut self.clips[i];
        let (tin, d) = (c.trim_in_ms, c.duration_ms());
        c.set_trim(tin, d - cut);
        c.fade_out_ms = 0.0;
        self.clips.insert(i + 1, later);
        Some(id)
    }
    /// Takes the part between video times `a_ms` and `b_ms` out of a sound. What is left of it
    /// stays where it is: the sound is trimmed, cut in two around the gap, or (all of it
    /// inside) removed. Returns the edges cut: (sound id, whether it is its start).
    pub fn cut_range(&mut self, id: &str, a_ms: f64, b_ms: f64) -> Vec<(String, bool)> {
        let Some(i) = self.clip_index(id) else { return Vec::new() };
        let (start, end) = (self.clips[i].start_ms, self.clips[i].end_ms());
        if b_ms <= a_ms || b_ms <= start + 0.5 || a_ms >= end - 0.5 {
            return Vec::new();
        }
        let (head, tail) = (a_ms > start + 0.5, b_ms < end - 0.5); // what is left before and after
        match (head, tail) {
            (false, false) => {
                self.remove_clips(&[id.to_string()]);
                Vec::new()
            }
            (false, true) => {
                let c = &mut self.clips[i];
                let (cut, out) = (c.file_ms_at(b_ms), c.trim_out_ms);
                c.start_ms = b_ms;
                c.set_trim(cut, out);
                vec![(id.to_string(), true)]
            }
            (true, false) => {
                let c = &mut self.clips[i];
                let (tin, left) = (c.trim_in_ms, c.duration_ms() - c.file_ms_at(a_ms));
                c.set_trim(tin, left);
                vec![(id.to_string(), false)]
            }
            (true, true) => {
                let Some(later) = self.split_clip(i, a_ms) else { return Vec::new() };
                let c = &mut self.clips[i + 1];
                let (cut, out) = (c.file_ms_at(b_ms), c.trim_out_ms);
                c.start_ms = b_ms;
                c.set_trim(cut, out);
                vec![(id.to_string(), false), (later, true)]
            }
        }
    }
    /// The row a group's sounds are on (`group` empty or gone: the sounds in no group), with the
    /// rows set by hand.
    pub fn row_of(&self, group: &str) -> usize {
        self.group(group).map_or(self.loose_row, |g| g.row).min(self.rows.saturating_sub(1))
    }
    /// Whether a sound is drawn on the timeline: not when its group is hidden.
    pub fn shows(&self, c: &Clip) -> bool {
        !self.group(&c.group).is_some_and(|g| g.hidden)
    }
    /// A row set by hand that the timeline leaves out: one whose groups are all hidden (and
    /// that holds no sound without a group). A row no group is on stays.
    pub fn row_hidden(&self, row: usize) -> bool {
        let last = self.rows.saturating_sub(1);
        let mut on_it = self.groups.iter().filter(|g| g.row.min(last) == row).peekable();
        on_it.peek().is_some() && on_it.all(|g| g.hidden) && !(self.loose_row.min(last) == row && self.clips.iter().any(|c| self.group(&c.group).is_none()))
    }
    /// Sets how many rows the timeline has (0: by itself).
    pub fn set_rows(&mut self, rows: usize) {
        self.rows = rows.min(MAX_ROWS);
    }
    /// Where each sound is drawn, and how many rows there are. The sounds of hidden groups
    /// are not drawn: they have no place.
    ///
    /// By itself (`rows` 0): sounds go on the first row that is free, so overlapping sounds do
    /// not hide each other. Set by hand: a sound is on its group's row, and sounds overlapping
    /// there share the row's height as strips.
    pub fn clip_places(&self) -> (HashMap<String, Place>, usize) {
        let mut order: Vec<&Clip> = self.clips.iter().filter(|c| self.shows(c)).collect();
        order.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        let mut places = HashMap::new();
        if self.rows == 0 {
            let mut ends: Vec<f64> = Vec::new();
            for c in order {
                let row = free_lane(&mut ends, c.start_ms, MAX_LANES);
                ends[row] = c.end_ms();
                places.insert(c.id.clone(), Place { row, strip: 0, strips: 1 });
            }
            return (places, ends.len());
        }
        for row in 0..self.rows {
            // Runs of sounds that overlap (each touching the one before): a run shares the row.
            let mut run: Vec<(&Clip, usize)> = Vec::new();
            let mut ends: Vec<f64> = Vec::new();
            let mut run_end = f64::NEG_INFINITY;
            let mut close = |run: &mut Vec<(&Clip, usize)>, ends: &mut Vec<f64>| {
                for (c, strip) in run.drain(..) {
                    places.insert(c.id.clone(), Place { row, strip, strips: ends.len() });
                }
                ends.clear();
            };
            for c in order.iter().copied().filter(|c| self.row_of(&c.group) == row) {
                if c.start_ms >= run_end {
                    close(&mut run, &mut ends);
                    run_end = f64::NEG_INFINITY;
                }
                let strip = free_lane(&mut ends, c.start_ms, MAX_STRIPS);
                ends[strip] = ends[strip].max(c.end_ms());
                run_end = run_end.max(c.end_ms());
                run.push((c, strip));
            }
            close(&mut run, &mut ends);
        }
        (places, self.rows)
    }
    /// What the mixer plays: every sound that is not muted.
    pub fn play_clips(&self) -> Vec<PlayClip> {
        self.clips
            .iter()
            .filter(|c| !self.is_muted(c) && c.kept_ms() > 0.0)
            .map(|c| {
                let mut pc = c.play_clip();
                if let Some(b) = self.bus_of(c) {
                    pc.gain *= 10f64.powf(b.gain_db / 20.0) as f32;
                }
                pc
            })
            .collect()
    }

    // -------------------------------------------------------------- In / Out

    pub fn mark_done(&self) -> bool {
        matches!(self.mark, Some(Mark { in_ms: Some(a), out_ms: Some(b) }) if b > a)
    }
    pub fn mark_len_s(&self) -> f64 {
        match self.mark {
            Some(Mark { in_ms: Some(a), out_ms: Some(b) }) if b > a => (b - a) / 1000.0,
            _ => 0.0,
        }
    }
    pub fn set_mark(&mut self, which_in: bool, ms: f64) {
        let m = self.mark.get_or_insert_with(Mark::default);
        if which_in {
            m.in_ms = Some(ms);
            if m.out_ms.is_some_and(|o| o <= ms) {
                m.out_ms = None;
            }
        } else {
            m.out_ms = Some(ms);
            if m.in_ms.is_some_and(|i| i >= ms) {
                m.in_ms = None;
            }
        }
    }
}
