//! Checks that what FoleyStudio writes is what the web editor, the phone app and the Blender
//! add-on expect, using the test exports in the repository.

use std::path::PathBuf;
use std::sync::Arc;

use crate::formats::{self, Snapshot};
use crate::model::*;

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)
}

fn sphere_export() -> formats::Opened {
    let bytes = std::fs::read(repo("test_recordings/blender_sphere_bounce/SphereBounceRender.foleyrec.zip")).expect("test export");
    formats::read_foley_zip(bytes).unwrap()
}

fn project_with(clips: Vec<Clip>) -> Project {
    let mut p = Project {
        video: Some(VideoFile { path: "v.mkv".into(), name: "v.mkv".into(), size: 1234, duration_s: 10.0, width: 1080, height: 1920 }),
        fps: 24.0,
        project_id: "abc123".into(),
        project_name: "v".into(),
        ..Default::default()
    };
    p.add_group(Some("Hits"));
    p.clips = clips;
    p
}

#[test]
fn frames_and_milliseconds_are_inverse() {
    for fps in [12.0, 23.976, 24.0, 25.0, 29.97, 30.0, 59.94, 60.0, 120.0] {
        let p = Project { fps, ..Default::default() };
        for f in 0..20000 {
            assert_eq!(p.frame_of_ms(p.ms_of_frame(f)), f, "fps {fps} frame {f}");
        }
    }
}

#[test]
fn trims_follow_the_web_editor() {
    let sound = Sound::decode(Arc::new(crate::wav::wav_of(&crate::audio::AudioData { rate: 48000, channels: vec![vec![0.5; 48000]] }, 0.0, 1.0, 16, 0.0, 0.0, 1.0).0), "one.wav").unwrap();
    let mut p = project_with(vec![Clip::new(sound, 1000.0)]);
    assert_eq!(p.clips[0].duration_ms(), 1000.0);
    // Start edge to frame 30 (1250 ms): 250 ms cut from the head, the audio stays where it was.
    let from = (1000.0, 0.0, 0.0);
    p.trim_start_to(0, from, 30);
    assert_eq!(p.clips[0].start_ms, 1250.0);
    assert_eq!(p.clips[0].trim_in_ms, 250.0);
    // It cannot go before the file's own start.
    p.trim_start_to(0, from, 0);
    assert_eq!((p.clips[0].start_ms, p.clips[0].trim_in_ms), (1000.0, 0.0));
    // End edge back to frame 36 (1500 ms): the tail after it is cut.
    p.trim_end_to(0, 36);
    assert_eq!(p.clips[0].trim_out_ms, 500.0);
    assert_eq!(p.clips[0].end_ms(), 1500.0);
    // Dragged past the file's end: whole again.
    p.trim_end_to(0, 1000);
    assert_eq!(p.clips[0].trim_out_ms, 0.0);
    // Pitch an octave up: half as long on the timeline.
    p.clips[0].set_pitch(12.0, true);
    assert!((p.clips[0].played_ms() - 500.0).abs() < 1e-9);
}

#[test]
fn session_round_trip_keeps_everything() {
    let opened = sphere_export();
    let (clips, missing) = formats::load_takes(&opened);
    assert!(missing.is_empty());
    assert_eq!(clips.len(), 2);
    let mut p = project_with(clips);
    let gid = p.groups[0].id.clone();
    {
        let c = &mut p.clips[0];
        c.group = gid.clone();
        c.gain_db = -6.5;
        c.pitch_st = 3.2;
        c.set_trim(120.0, 300.0);
        c.fade_in_ms = 10.0;
        c.fade_out_ms = 40.0;
        c.notes = "boot ü".into();
    }
    p.clips[1].muted = true;
    p.groups[0].muted = true;
    p.groups[0].hidden = true;
    p.frame_base = 1;
    let built = formats::build_zip(&Snapshot::of(&p).unwrap(), true);
    let back = formats::read_foley_zip(built.zip).unwrap();
    let s = back.session.as_ref().expect("session.json");
    assert_eq!(s["frame_base"], 1);
    assert_eq!(s["muted_groups"][0], gid.as_str());
    assert_eq!(s["hidden_groups"][0], gid.as_str());
    // Hidden groups come back hidden, from a session and from a draft.
    let mut groups = p.groups.clone();
    groups[0].hidden = false;
    formats::apply_flags(&mut groups, s);
    assert!(groups[0].hidden && groups[0].muted);
    groups[0].hidden = false;
    formats::apply_flags(&mut groups, &formats::draft_json(&p)["editor"]);
    assert!(groups[0].hidden);
    let (again, missing) = formats::load_takes(&back);
    assert!(missing.is_empty());
    let a = again.iter().find(|c| c.id == p.clips[0].id).unwrap();
    let b = &p.clips[0];
    // The whole file came back from originals/, with the exact trim and fades.
    assert_eq!(a.duration_ms(), b.duration_ms());
    assert_eq!((a.trim_in_ms, a.trim_out_ms, a.fade_in_ms, a.fade_out_ms), (120.0, 300.0, 10.0, 40.0));
    assert_eq!((a.gain_db, a.pitch_st), (-6.5, 3.2));
    assert_eq!(a.notes, "boot ü");
    assert_eq!(a.start_ms, b.start_ms);
    assert_eq!(a.sound.audio.channels[0], b.sound.audio.channels[0], "original audio is bit-exact");
    // The second sound: its own mute kept apart from its group's.
    let m = again.iter().find(|c| c.id == p.clips[1].id).unwrap();
    assert!(m.muted);
}

#[test]
fn export_for_blender_matches_the_format() {
    let (clips, _) = formats::load_takes(&sphere_export());
    let mut p = project_with(clips);
    let gid = p.groups[0].id.clone();
    for c in &mut p.clips {
        c.group = gid.clone();
    }
    p.clips[1].set_trim(50.0, 0.0);
    p.groups[0].mixdown = true;
    let built = formats::build_zip(&Snapshot::of(&p).unwrap(), false);
    assert_eq!(built.mixes.len(), 1);
    let back = formats::read_foley_zip(built.zip).unwrap();
    assert!(back.session.is_none());
    let m = &back.manifest;
    assert_eq!(m["format"], "foleyrec");
    assert_eq!(m["video"]["fps"].to_string(), "24", "whole numbers are written without .0");
    let takes = m["takes"].as_array().unwrap();
    assert_eq!(takes.len(), 1, "a mixed-down group is one take");
    let t = &takes[0];
    assert_eq!(t["id"], format!("mix-{gid}"));
    assert_eq!(t["name"], "Hits mix");
    assert_eq!(t["bit_depth"], 32);
    assert_eq!(t["mixed"].as_array().unwrap().len(), 2);
    assert!(t["start_ms"].is_i64());
    assert!(back.zip.has(t["file"].as_str().unwrap()));
    // The mix is as long as the sounds reach, at 48 kHz.
    let audio = crate::audio::decode::decode(&back.zip.get(t["file"].as_str().unwrap()).unwrap(), "mix.wav").unwrap();
    assert_eq!(audio.rate, 48000);
    let end = p.clips.iter().map(|c| c.end_ms()).fold(0.0, f64::max);
    let start = p.clips.iter().map(|c| c.start_ms).fold(f64::INFINITY, f64::min);
    assert!(((audio.duration_s() * 1000.0) - (end - start)).abs() < 1.0);
}

#[test]
fn pitch_and_speed_set_apart() {
    let sound = Sound::decode(Arc::new(crate::wav::wav_of(&crate::audio::AudioData { rate: 48000, channels: vec![vec![0.5; 48000]] }, 0.0, 1.0, 16, 0.0, 0.0, 1.0).0), "one.wav").unwrap();
    let mut c = Clip::new(sound, 1000.0);
    // Linked: tape. An octave up is half as long, and nothing is stretched.
    c.set_pitch(12.0, true);
    assert_eq!(c.speed, 2.0);
    assert!(!c.is_stretched());
    c.set_speed(1.5, true);
    assert!(!c.is_stretched(), "the pitch is rounded to 0.1 st and the speed follows it");
    assert!((c.pitch_st - 7.0).abs() < 1e-9);
    // Apart: pitch without length...
    c.set_speed(1.0, false);
    c.set_pitch(12.0, false);
    assert_eq!(c.played_ms(), 1000.0);
    assert!((c.stretch_factor() - 2.0).abs() < 1e-9);
    let pb = c.playback();
    assert!((pb.audio.duration_s() - 2.0).abs() < 1e-3, "stretched to twice as long");
    assert!((pb.kept_s / pb.rate - 1.0).abs() < 1e-6, "and played twice as fast: as long as before");
    // ...and length without pitch.
    c.set_pitch(0.0, false);
    c.set_speed(0.5, false);
    assert_eq!(c.played_ms(), 2000.0);
    assert_eq!(c.playback().rate, 1.0);
    let pc = c.play_clip();
    assert!((pc.end_s() - 3.0).abs() < 1e-6);
    // Trims are in the file's own time; the stretched copy is played from the matching place.
    c.set_trim(250.0, 250.0);
    assert_eq!(c.played_ms(), 1000.0);
    let pb = c.playback();
    assert!((pb.head_s - 0.5).abs() < 1e-9 && (pb.kept_s - 1.0).abs() < 1e-9);
}

#[test]
fn stretched_sounds_export_and_come_back() {
    let (clips, _) = formats::load_takes(&sphere_export());
    let mut p = project_with(clips);
    p.clips[0].set_pitch(-5.0, false);
    p.clips[0].set_speed(0.8, false);
    let (id, played, kept) = (p.clips[0].id.clone(), p.clips[0].played_ms(), p.clips[0].kept_ms());
    // For Blender: a stretched file, played at the pitch, as long as heard here.
    let built = formats::build_zip(&Snapshot::of(&p).unwrap(), false);
    let back = formats::read_foley_zip(built.zip).unwrap();
    let t = back.manifest["takes"].as_array().unwrap().iter().find(|t| t["id"] == id.as_str()).unwrap().clone();
    assert!(t["file"].as_str().unwrap().contains("_stretch"));
    let heard = t["duration_ms"].as_f64().unwrap() / t["pitch"].as_f64().unwrap();
    assert!((heard - played).abs() < 2.0, "{heard} vs {played}");
    // Opened as a plain export: tape at that pitch, still as long.
    let (plain, _) = formats::load_takes(&back);
    let c = plain.iter().find(|c| c.id == id).unwrap();
    assert!(!c.is_stretched());
    assert!((c.played_ms() - played).abs() < 2.0);
    // A session brings back the original file with its pitch and speed.
    let built = formats::build_zip(&Snapshot::of(&p).unwrap(), true);
    let (again, _) = formats::load_takes(&formats::read_foley_zip(built.zip).unwrap());
    let c = again.iter().find(|c| c.id == id).unwrap();
    assert_eq!((c.pitch_st, c.speed, c.kept_ms()), (-5.0, 0.8, kept));
    // A draft too.
    let draft = formats::draft_json(&p);
    let blob = p.clips[0].sound.bytes.clone();
    let hash = p.clips[0].sound.hash.clone();
    let (d, _) = formats::draft_clips(&draft, &|h| (h == hash).then(|| blob.as_ref().clone()));
    let c = d.iter().find(|c| c.id == id).unwrap();
    assert_eq!((c.pitch_st, c.speed), (-5.0, 0.8));
}

#[test]
fn cue_file_round_trip() {
    let text = std::fs::read_to_string(repo("testdata/sample_cues/clicks_24fps.foleycues.json")).unwrap();
    let data: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut p = project_with(Vec::new());
    let fps = formats::load_cue_file(&mut p, &data).unwrap();
    assert_eq!(fps, Some(24.0));
    let out = formats::cue_file(&p);
    assert_eq!(out["groups"], data["groups"], "groups survive unchanged");
}

/// Writes an export and a session for the Blender check (`FOLEYSTUDIO_EXPORT_DIR` set): see
/// the end-to-end test run by hand with Blender.
#[test]
fn write_files_for_blender() {
    let Some(dir) = std::env::var_os("FOLEYSTUDIO_EXPORT_DIR") else { return };
    let dir = PathBuf::from(dir);
    let (clips, _) = formats::load_takes(&sphere_export());
    let mut p = project_with(clips);
    let gid = p.groups[0].id.clone();
    p.clips[0].start_ms = p.ms_of_frame(12); // frame 12 at 24 fps = 500 ms
    p.clips[1].start_ms = p.ms_of_frame(30); // 1250 ms
    p.clips[1].group = gid;
    p.clips[1].set_trim(100.0, 50.0);
    p.clips[1].fade_out_ms = 20.0;
    p.clips[1].gain_db = -6.0;
    let snap = Snapshot::of(&p).unwrap();
    std::fs::write(dir.join("studio.foleyrec.zip"), formats::build_zip(&snap, false).zip).unwrap();
    std::fs::write(dir.join("studio.foleysession.zip"), formats::build_zip(&snap, true).zip).unwrap();
}

#[test]
fn mix_speakers_and_attachments_reach_the_export_and_sessions() {
    let (clips, _) = formats::load_takes(&sphere_export());
    let mut p = project_with(clips);
    let gid = p.groups[0].id.clone();
    let foot = Attach { object: "Rig".into(), bone: "foot.L".into() };
    let head = Attach { object: "Rig".into(), bone: "head".into() };
    p.groups[0].attach = Some(foot.clone());
    p.clips[0].group = gid.clone();
    p.clips[1].attach = Some(head.clone()); // a sound of its own, no group
    let hits = p.add_group(Some("Hits"));
    let bus = p.add_bus(Some("Body"));
    p.buses[0].attach = Some(head.clone());
    p.group_mut(&hits).unwrap().bus = bus.clone();
    let mut extra = p.clips[0].duplicate();
    extra.group = hits.clone();
    extra.start_ms = 2000.0;
    p.clips.push(extra.clone());

    let built = formats::build_zip(&Snapshot::of(&p).unwrap(), false);
    let back = formats::read_foley_zip(built.zip).unwrap();
    let takes = back.manifest["takes"].as_array().unwrap().clone();
    let take = |id: &str| takes.iter().find(|t| t["id"] == id).cloned().unwrap_or_else(|| panic!("no take {id}"));
    assert_eq!(take(&p.clips[0].id)["parent"], serde_json::json!({"object": "Rig", "bone": "foot.L"}), "the group's choice");
    assert_eq!(take(&p.clips[1].id)["parent"], serde_json::json!({"object": "Rig", "bone": "head"}), "the sound's own");
    let mix = take(&format!("bus-{bus}"));
    assert_eq!(mix["name"], "Body");
    assert_eq!(mix["mixed"], serde_json::json!([extra.id]));
    assert_eq!(mix["parent"]["bone"], "head");
    assert!(takes.iter().all(|t| t["id"] != extra.id), "a mixed sound is only in its mix");

    // A session keeps the routing and attachments exactly (and every sound separately).
    let built = formats::build_zip(&Snapshot::of(&p).unwrap(), true);
    let back = formats::read_foley_zip(built.zip).unwrap();
    let s = back.session.clone().unwrap();
    let mut groups = formats::read_groups(&back.manifest["cue_groups"]);
    let mut buses = Vec::new();
    formats::apply_speakers(&s["speakers"], &mut buses, &mut groups);
    assert_eq!(buses.len(), 1);
    assert_eq!((buses[0].name.as_str(), buses[0].attach.clone()), ("Body", Some(head.clone())));
    assert_eq!(groups.iter().find(|g| g.id == hits).unwrap().bus, bus);
    assert_eq!(groups.iter().find(|g| g.id == gid).unwrap().attach, Some(foot));
    let (again, _) = formats::load_takes(&back);
    assert_eq!(again.len(), 3);
    assert_eq!(again.iter().find(|c| c.id == p.clips[1].id).unwrap().attach, Some(head));
    assert_eq!(again.iter().find(|c| c.id == p.clips[0].id).unwrap().attach, None, "the group's choice stays the group's");
}

/// Diagnostic: renders the speakers for Blender from a real draft (read-only), to a scratch folder.
/// FOLEYSTUDIO_DRAFT=<draft.json> FOLEYSTUDIO_BLOBS=<blobs dir> FOLEYSTUDIO_OUT=<dir> cargo test live_from_draft -- --ignored --nocapture
#[test]
#[ignore]
fn live_from_draft() {
    let draft: serde_json::Value = serde_json::from_slice(&std::fs::read(std::env::var("FOLEYSTUDIO_DRAFT").unwrap()).unwrap()).unwrap();
    let blobs = PathBuf::from(std::env::var("FOLEYSTUDIO_BLOBS").unwrap());
    let read = move |h: &str| std::fs::read(blobs.join(h)).ok();
    let (clips, lost) = formats::draft_clips(&draft, &read);
    eprintln!("{} clips, {lost} lost", clips.len());
    let mut p = project_with(clips);
    p.groups = formats::read_groups(&draft["groups"]);
    formats::apply_flags(&mut p.groups, &draft["editor"]);
    formats::apply_speakers(&draft["editor"]["speakers"], &mut p.buses, &mut p.groups);
    p.fps = draft["video"]["fps"].as_f64().unwrap();
    let snap = Snapshot::of(&p).unwrap();
    for it in crate::live::plan(&snap) {
        eprintln!("item {} {} start {} dur {} mixed {:?}", it.id, it.name, it.start_ms, it.duration_ms, it.mixed.len());
    }
    let (msg, files, errors) = crate::live::speakers_message(&snap, std::path::Path::new(&std::env::var("FOLEYSTUDIO_OUT").unwrap()));
    eprintln!("files {files:?} errors {errors:?} items {}", msg["items"].as_array().unwrap().len());
}
