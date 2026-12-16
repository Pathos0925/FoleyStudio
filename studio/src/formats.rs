//! The files FoleyStudio reads and writes (docs/FORMAT.md): cue files for the phone, FoleyRec
//! exports for Blender, sessions, and the automatic drafts. Written exactly as the web editor
//! writes them, so either can open the other's files.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::audio::mix::render_offline;
use crate::model::*;
use crate::wav::{wav_of, wav_shaped};
use crate::zipio::{write_stored, ZipReader};

/// A number as JavaScript writes it: whole numbers without ".0" (the phone app reads integers).
pub fn num(v: f64) -> Value {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9e15 {
        json!(v as i64)
    } else if v.is_finite() {
        json!(v)
    } else {
        json!(0)
    }
}
fn f(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}
fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

// ------------------------------------------------------------------ cue file (for the phone)

pub fn groups_json(groups: &[Group]) -> Value {
    Value::Array(
        groups
            .iter()
            .map(|g| {
                let name = g.name.trim();
                json!({
                    "id": g.id,
                    "name": if name.is_empty() { "Group" } else { name },
                    "color": color_hex(g.color),
                    "cues": g.cues.iter().map(|c| json!({ "time_ms": c.time_ms, "label": c.label.trim() })).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

pub fn cue_file(p: &Project) -> Value {
    let v = p.video.as_ref();
    json!({
        "format": "foleycues",
        "version": 1,
        "video": {
            "file_name": v.map(|v| v.name.as_str()).unwrap_or(""),
            "duration_ms": (p.duration() * 1000.0).round() as i64,
            "fps": num(p.fps),
        },
        "groups": groups_json(&p.groups),
    })
}

/// Groups from a cue file, a manifest's `cue_groups` or a draft, tolerating anything.
pub fn read_groups(list: &Value) -> Vec<Group> {
    let Some(list) = list.as_array() else { return Vec::new() };
    list.iter()
        .enumerate()
        .map(|(i, g)| {
            let id = g["id"].as_str().filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(group_id);
            let name = match &g["name"] {
                Value::Null => format!("Group {}", i + 1),
                v => {
                    let t = s(v);
                    if t.is_empty() { format!("Group {}", i + 1) } else { t }
                }
            };
            let color = g["color"].as_str().and_then(parse_hex).unwrap_or(GROUP_COLORS[i % GROUP_COLORS.len()]);
            let mut cues: Vec<Cue> = g["cues"]
                .as_array()
                .map(|cs| {
                    cs.iter()
                        .filter_map(|c| {
                            let t = f(&c["time_ms"])?;
                            (t >= 0.0).then(|| Cue { time_ms: t.round() as i64, label: s(&c["label"]) })
                        })
                        .collect()
                })
                .unwrap_or_default();
            cues.sort_by_key(|c| c.time_ms);
            Group { id, name, color, cues, mixdown: false, muted: false, hidden: false, attach: None, bus: String::new(), row: i }
        })
        .collect()
}

/// Replaces the groups with a cue file's. Returns the file's frame rate, if it has one.
pub fn load_cue_file(p: &mut Project, data: &Value) -> Result<Option<f64>, String> {
    if data["format"] != "foleycues" || !data["groups"].is_array() {
        return Err("That is not a FoleyRec cue file.".into());
    }
    p.groups = read_groups(&data["groups"]);
    p.active = p.groups.first().map(|g| g.id.clone());
    p.selected_cue = None;
    p.drop_dangling_groups();
    Ok(f(&data["video"]["fps"]).filter(|&x| x > 0.0))
}

/// The groups' flags from a session's or draft's `mixdown`, `muted_groups` and `hidden_groups`.
pub fn apply_flags(groups: &mut [Group], from: &Value) {
    let set = |v: &Value| -> HashSet<String> { v.as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default() };
    let (mix, mute, hide) = (set(&from["mixdown"]), set(&from["muted_groups"]), set(&from["hidden_groups"]));
    for g in groups {
        g.mixdown = mix.contains(&g.id);
        g.muted = mute.contains(&g.id);
        g.hidden = hide.contains(&g.id);
    }
}

// ------------------------------------------------------------------ export (for Blender) and sessions

/// Everything the export needs, copied so it can be built on another thread.
#[derive(Clone)]
pub struct Snapshot {
    pub video: VideoFile,
    pub fps: f64,
    pub frame_base: i64,
    pub groups: Vec<Group>,
    pub clips: Vec<Clip>,
    pub active: Option<String>,
    pub view: [f64; 2],
    pub project_id: String,
    pub project_name: String,
    pub buses: Vec<Bus>,
    pub rows: usize,
    pub loose_row: usize,
}

impl Snapshot {
    pub fn of(p: &Project) -> Option<Snapshot> {
        Some(Snapshot {
            video: p.video.clone()?,
            fps: p.fps,
            frame_base: p.frame_base,
            groups: p.groups.clone(),
            clips: p.clips.clone(),
            active: p.active.clone(),
            view: p.view,
            project_id: p.project_id.clone(),
            project_name: p.project_name.clone(),
            buses: p.buses.clone(),
            rows: p.rows,
            loose_row: p.loose_row,
        })
    }
    pub fn group_of(&self, c: &Clip) -> Option<&Group> {
        self.group(&c.group)
    }
    pub fn bus_by_id(&self, id: &str) -> Option<&Bus> {
        if id.is_empty() { None } else { self.buses.iter().find(|b| b.id == id) }
    }
    /// Silent: muted itself, or by its group, or by its mix speaker.
    pub fn clip_muted(&self, c: &Clip) -> bool {
        self.is_muted(c) || self.group_of(c).and_then(|g| self.bus_by_id(&g.bus)).is_some_and(|b| b.muted)
    }
    fn frame_of_ms(&self, ms: f64) -> i64 {
        (ms * self.fps / 1000.0 - 1e-6).ceil().max(0.0) as i64
    }
    fn group(&self, id: &str) -> Option<&Group> {
        if id.is_empty() { None } else { self.groups.iter().find(|g| g.id == id) }
    }
    fn is_muted(&self, c: &Clip) -> bool {
        c.muted || self.group(&c.group).is_some_and(|g| g.muted)
    }
}

pub struct Mix {
    pub group_id: String,
    pub group_name: String,
    pub wav: Vec<u8>,
    pub info: crate::audio::decode::WavInfo,
    pub crc: u32,
    pub start_ms: f64,
    pub duration_ms: f64,
    pub ids: Vec<String>,
    pub muted: bool,
    pub notes: String,
}

pub const MIX_RATE: u32 = 48000;

/// Renders a group's sounds into one 32-bit float WAV, exactly as heard: timing, trims, fades,
/// volume (and volume lines) and pitch. Muted sounds are left out (unless all are muted).
pub fn render_mix(snap: &Snapshot, g: &Group) -> Option<Mix> {
    let all: Vec<&Clip> = snap.clips.iter().filter(|c| c.group == g.id && c.kept_ms() > 0.0).collect();
    if all.is_empty() {
        return None;
    }
    let playing: Vec<&Clip> = all.iter().copied().filter(|c| !c.muted).collect();
    let used = if playing.is_empty() { &all } else { &playing };
    let start = used.iter().map(|c| c.start_ms).fold(f64::INFINITY, f64::min);
    let end = used.iter().map(|c| c.end_ms()).fold(f64::NEG_INFINITY, f64::max);
    let channels = used.iter().map(|c| c.sound.audio.channel_count()).max().unwrap_or(1).clamp(1, 2);
    let frames = (((end - start) / 1000.0 * MIX_RATE as f64).ceil() as usize).max(1);
    let clips: Vec<_> = used.iter().map(|c| c.play_clip()).collect();
    let rendered = render_offline(&clips, start / 1000.0, frames, MIX_RATE, channels);
    let (wav, info) = wav_of(&rendered, 0.0, rendered.duration_s(), 32, 0.0, 0.0, 1.0);
    let left = all.len() - used.len();
    Some(Mix {
        group_id: g.id.clone(),
        group_name: g.name.clone(),
        crc: crc32fast::hash(&wav),
        wav,
        info,
        start_ms: start,
        duration_ms: (rendered.duration_s() * 1000.0).round(),
        ids: all.iter().map(|c| c.id.clone()).collect(),
        muted: playing.is_empty() || g.muted,
        notes: format!(
            "Mix of {}: {}{}",
            plural(used.len(), "sound"),
            used.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "),
            if left > 0 { format!(" ({left} muted left out)") } else { String::new() }
        ),
    })
}

/// File names must be unique in the zip and safe on any disk (JavaScript's `\w` is ASCII).
fn safe_base(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut in_bad = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ' ') {
            out.push(ch);
            in_bad = false;
        } else if !in_bad {
            out.push('_');
            in_bad = true;
        }
    }
    let t = out.trim_matches(|c| c == '.' || c == ' ').to_string();
    if t.is_empty() { fallback.to_string() } else { t }
}
fn file_ext(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() && name[i + 1..].chars().all(|c| c.is_ascii_alphanumeric()) => name[i..].to_ascii_lowercase(),
        _ => ".wav".into(),
    }
}
fn info_into(m: &mut Map<String, Value>, info: Option<crate::audio::decode::WavInfo>) {
    if let Some(i) = info {
        m.insert("channels".into(), json!(i.channels));
        m.insert("sample_rate".into(), json!(i.sample_rate));
        m.insert("bit_depth".into(), json!(i.bit_depth));
    }
}

pub struct Built {
    pub zip: Vec<u8>,
    pub mixes: Vec<(String, usize)>, // (group name, sounds in it)
}

/// The export zip; with `as_session`, also session.json and the untrimmed files of trimmed
/// sounds. A session keeps every sound as it is; only the export for Blender gets the mixes.
pub fn build_zip(snap: &Snapshot, as_session: bool) -> Built {
    let mixes: Vec<Mix> = if as_session { Vec::new() } else { snap.groups.iter().filter(|g| g.mixdown && snap.bus_by_id(&g.bus).is_none()).filter_map(|g| render_mix(snap, g)).collect() };
    // Mix speakers: one take each, rendered exactly as `live` renders them for Blender.
    let bus_items: Vec<crate::live::Item> = if as_session { Vec::new() } else { crate::live::plan(snap).into_iter().filter(|i| i.id.starts_with("bus-")).collect() };
    let mixed: HashSet<&str> = mixes.iter().flat_map(|m| m.ids.iter().map(String::as_str)).chain(bus_items.iter().flat_map(|b| b.mixed.iter().map(String::as_str))).collect();
    let mut used = HashSet::new();
    let mut unique = |base: &str, ext: &str| -> String {
        let mut name = format!("{base}{ext}");
        let mut n = 2;
        while used.contains(&name.to_lowercase()) {
            name = format!("{base}_{n}{ext}");
            n += 1;
        }
        used.insert(name.to_lowercase());
        name
    };
    let mut takes: Vec<(f64, Value)> = Vec::new();
    let mut files: Vec<(String, Arc<Vec<u8>>)> = Vec::new();
    let mut originals: Vec<(String, String, Arc<Vec<u8>>)> = Vec::new(); // (clip id, path, bytes)
    let now = now_iso();
    let mut order: Vec<&Clip> = snap.clips.iter().collect();
    order.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    for c in order {
        if mixed.contains(c.id.as_str()) {
            continue; // in its group's mix instead
        }
        let ext = file_ext(&c.sound.file_name);
        let base = safe_base(&stem(&c.sound.file_name), "sound");
        let pb = c.playback();
        let (path, info) = if c.is_shaped() {
            // A WAV of the part that plays, with its fades and its volume line (and time-stretched,
            // if its pitch and speed are apart), named after them so a change is a new file and
            // Blender loads it afresh.
            let cut = if c.is_trimmed() { format!("_trim{}-{}", c.trim_in_ms.round(), c.trim_out_ms.round()) } else { String::new() };
            let fades = if c.has_fades() { format!("_fade{}-{}", c.fade_in_ms, c.fade_out_ms) } else { String::new() };
            let stretch = if c.is_stretched() { format!("_stretch{}", crate::audio::stretch::factor_key(c.stretch_factor())) } else { String::new() };
            let line = if c.has_line() { format!("_vol{}", c.line_key()) } else { String::new() };
            let name = unique(&format!("{base}{cut}{fades}{stretch}{line}"), ".wav");
            let (fi, fo) = c.fades();
            let bits = if c.sound.info.is_some_and(|i| i.bit_depth > 16) { 24 } else { 16 };
            let (wav, info) = wav_shaped(&pb.audio, pb.head_s, pb.kept_s, bits, fi * pb.rate / 1000.0, fo * pb.rate / 1000.0, 1.0, pb.line.as_deref());
            originals.push((c.id.clone(), format!("originals/{}", unique(&base, &ext)), c.sound.bytes.clone()));
            files.push((format!("takes/{name}"), Arc::new(wav)));
            (format!("takes/{name}"), Some(info))
        } else {
            let name = unique(&base, &ext);
            files.push((format!("takes/{name}"), c.sound.bytes.clone()));
            (format!("takes/{name}"), c.sound.info)
        };
        let name = c.name.trim();
        let mut t = Map::new();
        t.insert("id".into(), json!(c.id));
        t.insert("name".into(), json!(if name.is_empty() { base.clone() } else { name.to_string() }));
        t.insert("file".into(), json!(path));
        t.insert("start_ms".into(), num(c.start_ms));
        t.insert("start_frame".into(), json!(snap.frame_of_ms(c.start_ms)));
        // The length of its file (stretched, if it is): Blender plays it `pitch` times faster.
        t.insert("duration_ms".into(), json!((pb.kept_s * 1000.0).round() as i64));
        t.insert("offset_ms".into(), json!(0));
        t.insert("created_at".into(), json!(c.created_at.clone().unwrap_or_else(|| now.clone())));
        t.insert("notes".into(), json!(c.notes));
        t.insert("muted".into(), json!(snap.clip_muted(c)));
        t.insert("volume".into(), num((c.gain() * 1e6).round() / 1e6));
        t.insert("pitch".into(), num((pb.rate * 1e6).round() / 1e6));
        t.insert("group".into(), json!(if snap.group(&c.group).is_some() { c.group.as_str() } else { "" }));
        let attach = c.attach.clone().or_else(|| snap.group_of(c).and_then(|g| g.attach.clone()));
        if attach.is_some() {
            t.insert("parent".into(), crate::live::attach_json(&attach));
        }
        info_into(&mut t, info);
        takes.push((c.start_ms, Value::Object(t)));
    }
    for m in &mixes {
        let base = safe_base(&m.group_name, "group");
        let name = unique(&format!("{base}_mix_{:08x}", m.crc), ".wav");
        let gname = m.group_name.trim();
        let mut t = Map::new();
        t.insert("id".into(), json!(format!("mix-{}", m.group_id)));
        // Not just the group's name: in Blender that names the group's own object.
        t.insert("name".into(), json!(format!("{} mix", if gname.is_empty() { "Group" } else { gname })));
        t.insert("file".into(), json!(format!("takes/{name}")));
        t.insert("start_ms".into(), num(m.start_ms));
        t.insert("start_frame".into(), json!(snap.frame_of_ms(m.start_ms)));
        t.insert("duration_ms".into(), num(m.duration_ms));
        t.insert("offset_ms".into(), json!(0));
        t.insert("created_at".into(), json!(now));
        t.insert("notes".into(), json!(m.notes));
        t.insert("muted".into(), json!(m.muted));
        t.insert("volume".into(), json!(1));
        t.insert("pitch".into(), json!(1));
        t.insert("group".into(), json!(m.group_id));
        t.insert("mixed".into(), json!(m.ids));
        if let Some(g) = snap.group(&m.group_id).filter(|g| g.attach.is_some()) {
            t.insert("parent".into(), crate::live::attach_json(&g.attach));
        }
        info_into(&mut t, Some(m.info));
        files.push((format!("takes/{name}"), Arc::new(m.wav.clone())));
        takes.push((m.start_ms, Value::Object(t)));
    }
    for b in &bus_items {
        let wav = crate::live::render_bytes(b);
        let name = unique(&format!("{}_mix_{:08x}", safe_base(&b.name, "speaker"), crc32fast::hash(&wav)), ".wav");
        let mut t = Map::new();
        t.insert("id".into(), json!(b.id));
        t.insert("name".into(), json!(b.name));
        t.insert("file".into(), json!(format!("takes/{name}")));
        t.insert("start_ms".into(), num(b.start_ms.round()));
        t.insert("start_frame".into(), json!(snap.frame_of_ms(b.start_ms)));
        t.insert("duration_ms".into(), num(b.duration_ms.round()));
        t.insert("offset_ms".into(), json!(0));
        t.insert("created_at".into(), json!(now));
        t.insert("notes".into(), json!(format!("Mix speaker: {}", plural(b.mixed.len(), "sound"))));
        t.insert("muted".into(), json!(b.muted));
        t.insert("volume".into(), json!(1));
        t.insert("pitch".into(), json!(1));
        t.insert("group".into(), json!(""));
        t.insert("mixed".into(), json!(b.mixed));
        if b.attach.is_some() {
            t.insert("parent".into(), crate::live::attach_json(&b.attach));
        }
        info_into(&mut t, crate::audio::decode::wav_info(&wav));
        files.push((format!("takes/{name}"), Arc::new(wav)));
        takes.push((b.start_ms, Value::Object(t)));
    }
    let bus_mixes: Vec<(String, usize)> = bus_items.iter().map(|b| (b.name.clone(), b.mixed.len())).collect();
    takes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let manifest = json!({
        "format": "foleyrec",
        "version": 1,
        "id": snap.project_id,
        "name": if snap.project_name.is_empty() { stem(&snap.video.name) } else { snap.project_name.clone() },
        "created_at": now,
        "video": {
            "file_name": snap.video.name,
            "duration_ms": (snap.video.duration_s * 1000.0).round() as i64,
            "fps": num(snap.fps),
            "width": snap.video.width,
            "height": snap.video.height,
            "device_uri": "",
        },
        "takes": takes.into_iter().map(|t| t.1).collect::<Vec<_>>(),
        "cue_groups": groups_json(&snap.groups),
        "cue_view": "*",
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap_or_default();
    let mut entries: Vec<(String, &[u8])> = vec![("foleyrec.json".into(), &manifest_bytes)];
    let session_bytes;
    if as_session {
        session_bytes = serde_json::to_vec_pretty(&session_info(snap, &originals)).unwrap_or_default();
        entries.push(("session.json".into(), &session_bytes));
    }
    for (path, bytes) in &files {
        entries.push((path.clone(), bytes.as_slice()));
    }
    if as_session {
        for (_, path, bytes) in &originals {
            entries.push((path.clone(), bytes.as_slice()));
        }
    }
    Built { zip: write_stored(&entries), mixes: mixes.iter().map(|m| (m.group_name.clone(), m.ids.len())).chain(bus_mixes).collect() }
}

fn session_info(snap: &Snapshot, originals: &[(String, String, Arc<Vec<u8>>)]) -> Value {
    let original: HashMap<&str, &str> = originals.iter().map(|(id, path, _)| (id.as_str(), path.as_str())).collect();
    let mut sounds = Map::new();
    for c in &snap.clips {
        let mut e = Map::new();
        e.insert("gain_db".into(), num(c.gain_db));
        e.insert("pitch_st".into(), num(c.pitch_st));
        e.insert("speed".into(), num(c.speed));
        e.insert("muted".into(), json!(c.muted));
        if c.attach.is_some() {
            e.insert("attach".into(), crate::live::attach_json(&c.attach));
        }
        if let Some(path) = original.get(c.id.as_str()) {
            e.insert("trim_in_ms".into(), num(c.trim_in_ms));
            e.insert("trim_out_ms".into(), num(c.trim_out_ms));
            e.insert("fade_in_ms".into(), num(c.fade_in_ms));
            e.insert("fade_out_ms".into(), num(c.fade_out_ms));
            if c.has_line() {
                e.insert("volume_line".into(), line_json(&c.vol_line));
            }
            e.insert("original".into(), json!(path));
        }
        sounds.insert(c.id.clone(), Value::Object(e));
    }
    json!({
        "format": "foleyrec-session",
        "version": 1,
        "video": { "file_name": snap.video.name, "size": snap.video.size, "duration_ms": (snap.video.duration_s * 1000.0).round() as i64 },
        "frame_base": snap.frame_base,
        "active_group": snap.active,
        "view": [num(snap.view[0]), num(snap.view[1])],
        "mixdown": snap.groups.iter().filter(|g| g.mixdown).map(|g| g.id.clone()).collect::<Vec<_>>(),
        "muted_groups": snap.groups.iter().filter(|g| g.muted).map(|g| g.id.clone()).collect::<Vec<_>>(),
        "hidden_groups": snap.groups.iter().filter(|g| g.hidden).map(|g| g.id.clone()).collect::<Vec<_>>(),
        "speakers": speakers_json(&snap.buses, &snap.groups),
        "rows": rows_json(snap.rows, snap.loose_row, &snap.groups),
        "sounds": sounds,
    })
}

// ------------------------------------------------------------------ reading exports and sessions

pub struct Opened {
    pub zip: ZipReader,
    pub manifest: Value,
    /// Present for a session; `None` for a plain export.
    pub session: Option<Value>,
}

pub fn read_foley_zip(bytes: Vec<u8>) -> Result<Opened, String> {
    let zip = ZipReader::new(bytes)?;
    if !zip.has("foleyrec.json") {
        return Err("That zip has no foleyrec.json - is it a FoleyRec export?".into());
    }
    let manifest: Value = serde_json::from_str(&zip.text("foleyrec.json")?).map_err(|_| "That is not a FoleyRec export.".to_string())?;
    if manifest["format"] != "foleyrec" || !manifest["takes"].is_array() {
        return Err("That is not a FoleyRec export.".into());
    }
    let session = if zip.has("session.json") {
        zip.text("session.json").ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(|s| s["format"] == "foleyrec-session")
    } else {
        None
    };
    Ok(Opened { zip, manifest, session })
}

/// Decodes an export's takes into sounds (slow: call off the UI thread). With a session, the
/// exact settings are applied and trimmed sounds get their whole file back, so the trim can
/// still be undone or widened. Groups are taken as written; `drop_dangling_groups` tidies up.
pub fn load_takes(opened: &Opened) -> (Vec<Clip>, Vec<String>) {
    let mut clips = Vec::new();
    let mut missing = Vec::new();
    let exact = opened.session.as_ref().map(|s| &s["sounds"]);
    for take in opened.manifest["takes"].as_array().into_iter().flatten() {
        let path = s(&take["file"]);
        let label = || { let n = s(&take["name"]); if n.is_empty() { path.clone() } else { n } };
        let Ok(bytes) = opened.zip.get(&path) else {
            missing.push(label());
            continue;
        };
        let file_name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let Ok(sound) = Sound::decode(Arc::new(bytes), &file_name) else {
            missing.push(label());
            continue;
        };
        let mut c = Clip::new(sound, 0.0);
        let id = s(&take["id"]);
        if !id.is_empty() {
            c.id = id;
        }
        c.name = s(&take["name"]);
        // The phone keeps a take's nudge separately; here it is simply where the sound sits.
        c.start_ms = (f(&take["start_ms"]).unwrap_or(0.0) + f(&take["offset_ms"]).unwrap_or(0.0)).round().max(0.0);
        c.group = s(&take["group"]);
        c.muted = take["muted"].as_bool().unwrap_or(false);
        c.gain_db = f(&take["volume"]).map(db_of).unwrap_or(0.0);
        // An export's pitch is tape speed (a stretched sound's file is stretched already).
        c.pitch_st = f(&take["pitch"]).map(st_of).unwrap_or(0.0);
        c.speed = tape_speed(c.pitch_st);
        c.notes = s(&take["notes"]);
        c.created_at = take["created_at"].as_str().map(String::from);
        c.attach = crate::live::attach_from(&take["parent"]);
        if let Some(e) = exact.map(|x| &x[c.id.as_str()]).filter(|e| e.is_object()) {
            let mut whole_file = !e["original"].is_string(); // the take's file is the sound's own
            if let Some(orig) = e["original"].as_str().filter(|p| opened.zip.has(p)) {
                let name = orig.rsplit('/').next().unwrap_or(orig).to_string();
                if let Ok(whole) = opened.zip.get(orig).map_err(|_| ()).and_then(|b| Sound::decode(Arc::new(b), &name).map_err(|_| ())) {
                    c.sound = whole;
                    whole_file = true;
                    c.set_trim(f(&e["trim_in_ms"]).unwrap_or(0.0), f(&e["trim_out_ms"]).unwrap_or(0.0));
                    c.fade_in_ms = clean_fade(f(&e["fade_in_ms"]).unwrap_or(0.0));
                    c.fade_out_ms = clean_fade(f(&e["fade_out_ms"]).unwrap_or(0.0));
                    c.set_line(read_line(&e["volume_line"]));
                }
            }
            c.gain_db = clamp_to(GAIN_DB, f(&e["gain_db"]).unwrap_or(0.0));
            c.pitch_st = clamp_to(PITCH_ST, f(&e["pitch_st"]).unwrap_or(0.0));
            // Its own speed only on its own file: a stretched take, without the original, plays as tape.
            c.speed = match f(&e["speed"]) {
                Some(sp) if whole_file => clean_speed(sp),
                _ => tape_speed(c.pitch_st),
            };
            c.attach = crate::live::attach_from(&e["attach"]);
            if let Some(m) = e["muted"].as_bool() {
                c.muted = m;
            }
        }
        clips.push(c);
    }
    (clips, missing)
}

// ------------------------------------------------------------------ drafts
// Kept per video in the app's data folder, so reopening the same video brings the work back.
// The audio itself is stored once per distinct file (see store.rs), referenced by its hash.

pub fn draft_json(p: &Project) -> Value {
    let mut d = cue_file(p);
    d["editor"] = json!({
        "project_id": p.project_id,
        "project_name": p.project_name,
        "frame_base": p.frame_base,
        "active_group": p.active,
        "view": [num(p.view[0]), num(p.view[1])],
        "mixdown": p.groups.iter().filter(|g| g.mixdown).map(|g| g.id.clone()).collect::<Vec<_>>(),
        "muted_groups": p.groups.iter().filter(|g| g.muted).map(|g| g.id.clone()).collect::<Vec<_>>(),
        "hidden_groups": p.groups.iter().filter(|g| g.hidden).map(|g| g.id.clone()).collect::<Vec<_>>(),
        "speakers": speakers_json(&p.buses, &p.groups),
        "rows": rows_json(p.rows, p.loose_row, &p.groups),
        "clips": p.clips.iter().map(|c| json!({
            "id": c.id, "name": c.name, "file_name": c.sound.file_name, "blob": c.sound.hash,
            "start_ms": num(c.start_ms), "group": c.group, "muted": c.muted,
            "gain_db": num(c.gain_db), "pitch_st": num(c.pitch_st), "speed": num(c.speed),
            "trim_in_ms": num(c.trim_in_ms), "trim_out_ms": num(c.trim_out_ms),
            "fade_in_ms": num(c.fade_in_ms), "fade_out_ms": num(c.fade_out_ms),
            "notes": c.notes, "created_at": c.created_at, "attach": crate::live::attach_json(&c.attach),
            "volume_line": line_json(&c.vol_line),
        })).collect::<Vec<_>>(),
    });
    d
}

/// The clips of a draft, decoded from the stored audio (slow: off the UI thread). Returns the
/// clips and how many could not be restored.
pub fn draft_clips(draft: &Value, load_blob: &dyn Fn(&str) -> Option<Vec<u8>>) -> (Vec<Clip>, usize) {
    let mut clips = Vec::new();
    let mut lost = 0;
    let mut decoded: HashMap<String, Arc<Sound>> = HashMap::new();
    for meta in draft["editor"]["clips"].as_array().into_iter().flatten() {
        let hash = s(&meta["blob"]);
        let file_name = { let n = s(&meta["file_name"]); if n.is_empty() { "sound.wav".to_string() } else { n } };
        let sound = match decoded.get(&hash) {
            Some(sd) => sd.clone(),
            None => match load_blob(&hash).and_then(|b| Sound::decode(Arc::new(b), &file_name).ok()) {
                Some(sd) => {
                    decoded.insert(hash.clone(), sd.clone());
                    sd
                }
                None => {
                    lost += 1;
                    continue;
                }
            },
        };
        let mut c = Clip::new(sound, f(&meta["start_ms"]).unwrap_or(0.0).max(0.0));
        let id = s(&meta["id"]);
        if !id.is_empty() {
            c.id = id;
        }
        c.name = s(&meta["name"]);
        c.group = s(&meta["group"]);
        c.muted = meta["muted"].as_bool().unwrap_or(false);
        c.notes = s(&meta["notes"]);
        c.created_at = meta["created_at"].as_str().map(String::from);
        c.attach = crate::live::attach_from(&meta["attach"]);
        c.gain_db = clamp_to(GAIN_DB, f(&meta["gain_db"]).unwrap_or(0.0));
        c.pitch_st = clamp_to(PITCH_ST, f(&meta["pitch_st"]).unwrap_or(0.0));
        // Drafts from before speed was its own: like tape.
        c.speed = f(&meta["speed"]).map(clean_speed).unwrap_or_else(|| tape_speed(c.pitch_st));
        c.set_trim(f(&meta["trim_in_ms"]).unwrap_or(0.0), f(&meta["trim_out_ms"]).unwrap_or(0.0));
        c.fade_in_ms = clean_fade(f(&meta["fade_in_ms"]).unwrap_or(0.0));
        c.fade_out_ms = clean_fade(f(&meta["fade_out_ms"]).unwrap_or(0.0));
        c.set_line(read_line(&meta["volume_line"]));
        clips.push(c);
    }
    (clips, lost)
}

/// A sound's volume line as it is kept in session.json and drafts (`volume_line`): its points in
/// time order, each `[ms, volume]`: milliseconds into the sound's file, and the gain there (1:
/// the sound's own volume, 0: silence, at most 2).
pub fn line_json(line: &[VolPoint]) -> Value {
    Value::Array(line.iter().map(|p| json!([num(p.ms), num(p.gain)])).collect())
}

/// Reads `line_json` back, as (ms, gain), leaving out anything that is not a point.
pub fn read_line(v: &Value) -> Vec<(f64, f64)> {
    v.as_array().into_iter().flatten().filter_map(|p| Some((f(p.get(0)?)?, f(p.get(1)?)?))).collect()
}

pub fn valid_view(v: &Value) -> Option<[f64; 2]> {
    let a = v.as_array()?;
    if a.len() != 2 {
        return None;
    }
    let (x, y) = (f(&a[0])?, f(&a[1])?);
    (x >= 0.0 && y <= 1.0 && y > x).then_some([x, y])
}

// ------------------------------------------------------------------ mix speakers and attachments
// Kept in session.json and drafts as `speakers`: the mix speakers, what each group follows and
// which mix speaker it goes to. Readers of exports ignore it.

pub fn speakers_json(buses: &[Bus], groups: &[Group]) -> Value {
    json!({
        "buses": buses.iter().map(|b| json!({
            "id": b.id, "name": b.name, "attach": crate::live::attach_json(&b.attach),
            "muted": b.muted, "gain_db": num(b.gain_db),
        })).collect::<Vec<_>>(),
        "groups": groups.iter().map(|g| (g.id.clone(), json!({ "attach": crate::live::attach_json(&g.attach), "bus": g.bus }))).collect::<Map<String, Value>>(),
    })
}

/// Reads `speakers_json` back: the mix speakers, and each group's attachment and routing.
pub fn apply_speakers(v: &Value, buses: &mut Vec<Bus>, groups: &mut [Group]) {
    *buses = v["buses"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|b| {
                    let id = b["id"].as_str().filter(|s| !s.is_empty())?.to_string();
                    Some(Bus {
                        id,
                        name: s(&b["name"]),
                        attach: crate::live::attach_from(&b["attach"]),
                        muted: b["muted"].as_bool().unwrap_or(false),
                        gain_db: clamp_to(GAIN_DB, f(&b["gain_db"]).unwrap_or(0.0)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    for g in groups.iter_mut() {
        let e = &v["groups"][g.id.as_str()];
        g.attach = crate::live::attach_from(&e["attach"]);
        let bus = s(&e["bus"]);
        g.bus = if buses.iter().any(|b| b.id == bus) { bus } else { String::new() };
    }
}

// ------------------------------------------------------------------ timeline rows
// Kept in session.json and drafts as `rows`: how many rows of sounds the timeline has (0: as
// many as it takes, sounds going wherever they fit), and which row each group's sounds are on.

pub fn rows_json(count: usize, loose_row: usize, groups: &[Group]) -> Value {
    json!({
        "count": count,
        "none": loose_row,
        "groups": groups.iter().map(|g| (g.id.clone(), json!(g.row))).collect::<Map<String, Value>>(),
    })
}

/// Reads `rows_json` back. A group it does not name keeps the row it has (its place in the list).
pub fn apply_rows(v: &Value, p: &mut Project) {
    let row = |v: &Value| v.as_u64().map(|r| (r as usize).min(MAX_ROWS - 1));
    p.set_rows(v["count"].as_u64().unwrap_or(0) as usize);
    p.loose_row = row(&v["none"]).unwrap_or(0);
    for g in p.groups.iter_mut() {
        if let Some(r) = row(&v["groups"][g.id.as_str()]) {
            g.row = r;
        }
    }
}
