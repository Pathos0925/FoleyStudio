//! What the app remembers between runs, in its data folder (`%APPDATA%\FoleyStudio` on
//! Windows): settings, the Recent list, the palette's sounds, used palette parts, a draft per
//! video, and the audio the drafts and Recent need (one copy per distinct file).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{unbounded, Sender};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Serialize, Deserialize)]
pub struct RecentEntry {
    /// `<file name>:<size>`, as in the web editor.
    pub key: String,
    pub name: String,
    pub file_name: String,
    /// The stored copy of its audio.
    pub blob: String,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct ShelfSaved {
    pub key: String,
    pub file_name: String,
    /// Where the recording is on disk (the palette reads it from there; it is not copied).
    pub path: PathBuf,
    #[serde(default)]
    pub boost: f64,
    #[serde(default)]
    pub sel: Option<[f64; 2]>,
    #[serde(default)]
    pub cursor: f64,
    #[serde(default = "full_view")]
    pub view: [f64; 2],
}
fn full_view() -> [f64; 2] {
    [0.0, 1.0]
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct PaletteSaved {
    pub open: bool,
    pub current: String,
    pub list: Vec<ShelfSaved>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct UsedPart {
    pub from: f64,
    pub to: f64,
    pub file: String,
    pub at: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub auto_fade_on: bool,
    pub auto_fade_ms: f64,
    pub own_groups: bool,
    /// Folder each open and save dialog was last used in.
    pub dialog_dirs: HashMap<String, PathBuf>,
    pub recent: Vec<RecentEntry>,
    pub palette: PaletteSaved,
    /// Used parts per palette recording (by key).
    pub used: HashMap<String, Vec<UsedPart>>,
    pub speed: f64,
    /// The port FoleyStudio listens on for Blender.
    pub link_port: u16,
    /// Sound plays in Blender (from speakers, in 3D) instead of here, while Blender is connected.
    pub audio_in_blender: bool,
    /// Keep FoleyStudio's speakers in Blender up to date while connected.
    pub live_speakers: bool,
    /// A sound's pitch and speed move together, like tape (off: each on its own).
    pub link_pitch_speed: bool,
    /// Height of a row of sounds on the timeline.
    pub row_h: f32,
    /// A row where sounds overlap grows to hold them (off: every row is as tall, and they share it).
    pub grow_rows: bool,
    /// Height of the strip over the rows (the video's waveform and the cues); `None`: tall
    /// with a waveform to show, low without.
    pub cue_h: Option<f32>,
    /// Height of the timeline; `None`: as tall as its rows, while there is room.
    pub timeline_h: Option<f32>,
    /// Height of the palette's spectrogram.
    pub spec_h: f32,
    /// Width of the side panel.
    pub side_w: f32,
    /// “Mix to WAV”: the bit depth of the file (16 or 24: integers; 32: float).
    pub mix_bits: u16,
    /// “Mix to WAV”: the video's own sound goes into the mix as well.
    pub mix_video_sound: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            auto_fade_on: false,
            auto_fade_ms: 10.0,
            own_groups: false,
            dialog_dirs: HashMap::new(),
            recent: Vec::new(),
            palette: PaletteSaved::default(),
            used: HashMap::new(),
            speed: 1.0,
            link_port: crate::link::DEFAULT_PORT,
            audio_in_blender: false,
            live_speakers: true,
            link_pitch_speed: true,
            row_h: crate::ui_timeline::LANE,
            grow_rows: true,
            cue_h: None,
            timeline_h: None,
            spec_h: crate::palette::SPEC_H,
            side_w: crate::app::SIDE_W,
            mix_bits: 24,
            mix_video_sound: false,
        }
    }
}

pub struct Store {
    root: PathBuf,
    writer: Sender<Box<dyn FnOnce() + Send>>,
}

impl Store {
    pub fn open() -> Store {
        // FOLEYSTUDIO_DATA_DIR keeps tests (or a second setup) apart from the real data.
        let root = std::env::var_os("FOLEYSTUDIO_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("FoleyStudio"));
        let _ = std::fs::create_dir_all(root.join("drafts"));
        let _ = std::fs::create_dir_all(root.join("blobs"));
        // Writes happen on their own thread, in order, so the UI never waits for the disk.
        let (writer, rx) = unbounded::<Box<dyn FnOnce() + Send>>();
        std::thread::Builder::new()
            .name("store-writer".into())
            .spawn(move || {
                for job in rx {
                    job();
                }
            })
            .ok();
        Store { root, writer }
    }

    fn write_later(&self, path: PathBuf, bytes: Vec<u8>) {
        let _ = self.writer.send(Box::new(move || {
            // Written next to it and renamed, so a crash never leaves half a file.
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, &bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }));
    }

    pub fn load_settings(&self) -> Settings {
        std::fs::read(self.root.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save_settings(&self, s: &Settings) {
        if let Ok(bytes) = serde_json::to_vec_pretty(s) {
            self.write_later(self.root.join("settings.json"), bytes);
        }
    }

    fn draft_path(&self, name: &str, size: u64) -> PathBuf {
        let safe: String = name.chars().map(|c| if c.is_alphanumeric() || "-_. ".contains(c) { c } else { '_' }).collect();
        self.root.join("drafts").join(format!("{safe}_{size}.json"))
    }
    pub fn load_draft(&self, name: &str, size: u64) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.draft_path(name, size)).ok()?).ok()
    }
    pub fn save_draft(&self, name: &str, size: u64, draft: &Value) {
        if let Ok(bytes) = serde_json::to_vec(draft) {
            self.write_later(self.draft_path(name, size), bytes);
        }
    }
    pub fn remove_draft(&self, name: &str, size: u64) {
        let path = self.draft_path(name, size);
        let _ = self.writer.send(Box::new(move || {
            let _ = std::fs::remove_file(path);
        }));
    }

    fn blob_path(&self, hash: &str) -> PathBuf {
        let safe: String = hash.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        self.root.join("blobs").join(safe)
    }
    /// Keeps a copy of a sound file's bytes (once per distinct file).
    pub fn put_blob(&self, hash: &str, bytes: Arc<Vec<u8>>) {
        let path = self.blob_path(hash);
        let _ = self.writer.send(Box::new(move || {
            if !path.exists() {
                let tmp = path.with_extension("tmp");
                if std::fs::write(&tmp, bytes.as_slice()).is_ok() {
                    let _ = std::fs::rename(&tmp, &path);
                }
            }
        }));
    }
    pub fn blob_reader(&self) -> impl Fn(&str) -> Option<Vec<u8>> + Send + 'static {
        let dir = self.root.join("blobs");
        move |hash: &str| {
            let safe: String = hash.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            if safe.is_empty() { None } else { std::fs::read(dir.join(safe)).ok() }
        }
    }

    /// Deletes stored audio that no draft and no Recent entry refers to any more.
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub fn collect_garbage(&self, settings: &Settings) {
        let root = self.root.clone();
        let mut keep: HashSet<String> = settings.recent.iter().map(|r| r.blob.clone()).collect();
        let _ = self.writer.send(Box::new(move || {
            for e in std::fs::read_dir(root.join("drafts")).into_iter().flatten().flatten() {
                if let Some(v) = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                    for c in v["editor"]["clips"].as_array().into_iter().flatten() {
                        if let Some(h) = c["blob"].as_str() {
                            keep.insert(h.to_string());
                        }
                    }
                }
            }
            for e in std::fs::read_dir(root.join("blobs")).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !keep.contains(&name) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }));
    }
}
