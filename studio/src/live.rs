//! Speakers for Blender: which speakers the project makes, and the sound files they play.
//!
//! Every sound is a speaker of its own, following what it (or its group) is attached to. An
//! event group marked "mix", and every mix speaker, is one speaker playing a mix of its sounds.
//! Nothing here changes a sound: what plays in Blender is rendered from the sounds as they
//! are set here (trims, fades, volume and volume lines, pitch), into files named after what went into them, so
//! an unchanged sound is never written twice and a changed one gets a new file Blender reloads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::audio::mix::render_offline;
use crate::formats::{num, Snapshot};
use crate::model::*;
use crate::wav::{wav_of, wav_shaped};

pub const MIX_RATE: u32 = 48000;

pub enum Source {
    /// The file as it was added.
    File(Arc<Sound>),
    /// The played part of a sound, with its fades, its volume line and any gain over 0 dB written in.
    Cut { clip: Clip, gain: f64 },
    /// Several sounds mixed, with a gain on the whole.
    Mix { clips: Vec<Clip>, gain: f64 },
}

pub struct Item {
    pub id: String,
    pub name: String,
    pub group: String,
    /// The event group whose empty in Blender the speaker goes on (none for a mix speaker).
    pub group_id: String,
    pub color: [u8; 3],
    pub attach: Option<Attach>,
    pub start_ms: f64,
    pub duration_ms: f64,
    pub muted: bool,
    /// Speaker volume (Blender's stops at 1; louder is written into the file).
    pub volume: f64,
    /// Speaker pitch (1 for mixes: their pitch is in the file).
    pub pitch: f64,
    pub mixed: Vec<String>,
    pub source: Source,
}

fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_ ".contains(c) { c } else { '_' }).collect();
    let s = s.trim().to_string();
    if s.is_empty() { "sound".into() } else { s.chars().take(40).collect() }
}

fn gain_of(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// A mix of `members` (the ones not muted; all of them, muted, if every one is).
fn mix_item(snap: &Snapshot, id: String, name: String, group: String, color: [u8; 3], attach: Option<Attach>, members: Vec<&Clip>, gain_db: f64, muted: bool) -> Option<Item> {
    let members: Vec<&Clip> = members.into_iter().filter(|c| c.kept_ms() > 0.0).collect();
    if members.is_empty() {
        return None;
    }
    let audible: Vec<&Clip> = members.iter().copied().filter(|c| !c.muted && !snap.group_of(c).is_some_and(|g| g.muted)).collect();
    let used = if audible.is_empty() { &members } else { &audible };
    let start = used.iter().map(|c| c.start_ms).fold(f64::INFINITY, f64::min);
    let end = used.iter().map(|c| c.end_ms()).fold(f64::NEG_INFINITY, f64::max);
    Some(Item {
        id,
        name,
        group,
        group_id: String::new(),
        color,
        attach,
        start_ms: start,
        duration_ms: end - start,
        muted: muted || audible.is_empty(),
        volume: 1.0,
        pitch: 1.0,
        mixed: members.iter().map(|c| c.id.clone()).collect(),
        source: Source::Mix { clips: used.iter().map(|c| (*c).clone()).collect(), gain: gain_of(gain_db) },
    })
}

/// The speakers the project makes, in time order.
pub fn plan(snap: &Snapshot) -> Vec<Item> {
    let mut items = Vec::new();
    let mut taken: HashSet<&str> = HashSet::new();
    for b in &snap.buses {
        let members: Vec<&Clip> = snap.clips.iter().filter(|c| snap.group_of(c).is_some_and(|g| g.bus == b.id)).collect();
        taken.extend(members.iter().map(|c| c.id.as_str()));
        if let Some(it) = mix_item(snap, format!("bus-{}", b.id), b.name.clone(), String::new(), [0x3d, 0xd6, 0xc3], b.attach.clone(), members, b.gain_db, b.muted) {
            items.push(it);
        }
    }
    for g in snap.groups.iter().filter(|g| g.mixdown && snap.bus_by_id(&g.bus).is_none()) {
        let members: Vec<&Clip> = snap.clips.iter().filter(|c| c.group == g.id).collect();
        taken.extend(members.iter().map(|c| c.id.as_str()));
        let name = format!("{} mix", if g.name.trim().is_empty() { "Group" } else { g.name.trim() });
        // A group's mix goes on the group's empty, which follows what the group follows.
        if let Some(mut it) = mix_item(snap, format!("mix-{}", g.id), name, g.name.clone(), g.color, None, members, 0.0, g.muted) {
            it.group_id = g.id.clone();
            items.push(it);
        }
    }
    for c in snap.clips.iter().filter(|c| !taken.contains(c.id.as_str()) && c.kept_ms() > 0.0) {
        let g = snap.group_of(c);
        let gain = c.gain();
        let source = if c.is_shaped() || gain > 1.0 + 1e-9 {
            Source::Cut { clip: c.clone(), gain: gain.max(1.0) }
        } else {
            Source::File(c.sound.clone())
        };
        items.push(Item {
            id: c.id.clone(),
            name: if c.name.trim().is_empty() { stem(&c.sound.file_name) } else { c.name.trim().to_string() },
            group: g.map(|g| g.name.clone()).unwrap_or_default(),
            group_id: g.map(|g| g.id.clone()).unwrap_or_default(),
            color: g.map(|g| g.color).unwrap_or([0x7b, 0x84, 0x94]),
            // Its own "Follows" only: otherwise it goes on its group's empty, which follows the group's.
            attach: c.attach.clone(),
            start_ms: c.start_ms,
            duration_ms: c.played_ms(),
            muted: snap.clip_muted(c),
            volume: gain.min(1.0),
            pitch: c.pitch_ratio(),
            mixed: Vec::new(),
            source,
        });
    }
    items.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    items
}

/// Everything that decides an item's audio, as a short hash for its file name.
fn key(item: &Item) -> String {
    let mut k = String::new();
    let clip_key = |c: &Clip| format!("{}|{}|{}|{}|{}|{}|{}|{}|{};", c.sound.hash, c.start_ms, c.trim_in_ms, c.trim_out_ms, c.fade_in_ms, c.fade_out_ms, c.gain_db, c.pitch_st, c.muted) + &format!("{};", c.speed) + &if c.has_line() { format!("line{};", c.line_key()) } else { String::new() };
    match &item.source {
        Source::File(s) => k.push_str(&s.hash),
        Source::Cut { clip, gain } => {
            k.push_str(&clip_key(clip));
            k.push_str(&gain.to_string());
        }
        Source::Mix { clips, gain } => {
            for c in clips {
                k.push_str(&clip_key(c));
            }
            k.push_str(&gain.to_string());
        }
    }
    content_hash(k.as_bytes())[..16].to_string()
}

/// Writes an item's audio into `dir` (if not there already) and returns its path.
pub fn write_audio(item: &Item, dir: &Path) -> Result<PathBuf, String> {
    let (ext, name) = match &item.source {
        Source::File(s) => (ext_lower(&s.file_name), stem(&s.file_name)),
        _ => ("wav".to_string(), item.name.clone()),
    };
    let path = dir.join(format!("{}_{}.{}", safe(&name), key(item), if ext.is_empty() { "wav" } else { &ext }));
    if path.is_file() {
        return Ok(path);
    }
    let bytes = render_bytes(item);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// An item's audio file, as bytes.
pub fn render_bytes(item: &Item) -> Vec<u8> {
    match &item.source {
        Source::File(s) => s.bytes.as_ref().clone(),
        Source::Cut { clip: c, gain } => {
            let (fi, fo) = c.fades();
            let bits = if c.sound.info.is_some_and(|i| i.bit_depth > 16) || *gain > 1.0 { 24 } else { 16 };
            let pb = c.playback();
            wav_shaped(&pb.audio, pb.head_s, pb.kept_s, bits, fi * pb.rate / 1000.0, fo * pb.rate / 1000.0, *gain, pb.line.as_deref()).0
        }
        Source::Mix { clips, gain } => {
            let channels = clips.iter().map(|c| c.sound.audio.channel_count()).max().unwrap_or(1).clamp(1, 2);
            let frames = ((item.duration_ms / 1000.0 * MIX_RATE as f64).ceil() as usize).max(1);
            let pcs: Vec<_> = clips.iter().map(|c| c.play_clip()).collect();
            let audio = render_offline(&pcs, item.start_ms / 1000.0, frames, MIX_RATE, channels);
            wav_of(&audio, 0.0, audio.duration_s(), 32, 0.0, 0.0, *gain).0
        }
    }
}

pub fn attach_json(a: &Option<Attach>) -> Value {
    match a {
        Some(a) => json!({ "object": a.object, "bone": a.bone }),
        None => Value::Null,
    }
}

pub fn attach_from(v: &Value) -> Option<Attach> {
    let object = v["object"].as_str()?.to_string();
    (!object.is_empty()).then(|| Attach { object, bone: v["bone"].as_str().unwrap_or("").to_string() })
}

/// The `speakers` message: every speaker with its file (written now if needed).
pub fn speakers_message(snap: &Snapshot, dir: &Path) -> (Value, Vec<PathBuf>, Vec<String>) {
    let mut out = Vec::new();
    let mut files = Vec::new();
    let mut errors = Vec::new();
    for it in plan(snap) {
        let file = match write_audio(&it, dir) {
            Ok(p) => p,
            Err(e) => {
                errors.push(format!("{}: {e}", it.name));
                continue;
            }
        };
        out.push(json!({
            "id": it.id,
            "name": it.name,
            "group": it.group,
            "group_id": it.group_id,
            "color": color_hex(it.color),
            "file": file.to_string_lossy(),
            "start_s": num((it.start_ms / 1000.0 * 1e6).round() / 1e6),
            "duration_s": num((it.duration_ms / 1000.0 * 1e6).round() / 1e6),
            "volume": num((it.volume * 1e6).round() / 1e6),
            "pitch": num((it.pitch * 1e6).round() / 1e6),
            "muted": it.muted,
            "parent": attach_json(&it.attach),
            "mixed": it.mixed,
        }));
        files.push(file);
    }
    let msg = json!({
        "type": "speakers",
        "project": if snap.project_name.is_empty() { stem(&snap.video.name) } else { snap.project_name.clone() },
        "project_id": snap.project_id,
        "video_start_frame": snap.frame_base,
        "items": out,
        // Every event group gets an empty in Blender, its speakers under it.
        "groups": snap.groups.iter().map(|g| json!({
            "id": g.id, "name": g.name, "color": color_hex(g.color), "parent": attach_json(&g.attach),
        })).collect::<Vec<_>>(),
    });
    (msg, files, errors)
}

/// Where the files for Blender go: `foleystudio/<project>/` beside the .blend (beside the
/// original for a scrub copy, so SoundScrub's export finds them), else the app's own folder.
pub fn folder_for(blend: Option<&str>, project: &str, fallback: &Path) -> PathBuf {
    match blend.filter(|b| !b.is_empty()).and_then(|b| Path::new(b).parent().map(Path::to_path_buf)) {
        Some(dir) => dir.join("foleystudio").join(safe(project)),
        None => fallback.join("live").join(safe(project)),
    }
}
