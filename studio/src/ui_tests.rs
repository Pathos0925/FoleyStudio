//! Drives the real app (video decoding, audio engine, background jobs) with simulated mouse and
//! keyboard input, and checks the timeline does what the web editor does.

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;

use crate::app::App;

/// The UI tests point the app's data folder at a folder of their own through an environment
/// variable, so they run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)
}

fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..600 {
        h.step();
        if done(h.state()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

fn button(h: &Harness<'_, App>, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }, modifiers);
}

fn click(h: &mut Harness<'_, App>, pos: Pos2, modifiers: Modifiers) {
    h.hover_at(pos);
    h.step();
    button(h, pos, true, modifiers);
    h.step();
    button(h, pos, false, modifiers);
    h.step();
    h.step();
}

fn drag(h: &mut Harness<'_, App>, from: Pos2, to: Pos2, modifiers: Modifiers) {
    h.hover_at(from);
    h.step();
    button(h, from, true, modifiers);
    h.step();
    for i in 1..=8 {
        let p = from + (to - from) * (i as f32 / 8.0);
        if modifiers.any() {
            h.event_modifiers(Event::PointerMoved(p), modifiers);
        } else {
            h.hover_at(p);
        }
        h.step();
    }
    button(h, to, false, modifiers);
    h.step();
    h.step();
}

/// A drag with another mouse button than the main one.
fn drag_button(h: &mut Harness<'_, App>, which: PointerButton, from: Pos2, to: Pos2) {
    let press = |h: &Harness<'_, App>, pos: Pos2, pressed: bool| h.event(Event::PointerButton { pos, button: which, pressed, modifiers: Modifiers::NONE });
    h.hover_at(from);
    h.step();
    press(h, from, true);
    h.step();
    for i in 1..=8 {
        h.hover_at(from + (to - from) * (i as f32 / 8.0));
        h.step();
    }
    press(h, to, false);
    h.step();
    h.step();
}

/// A four-second tone, as a long recording for the palette.
fn tone_file(dir: &std::path::Path) -> PathBuf {
    let tone = crate::audio::AudioData { rate: 48000, channels: vec![(0..4 * 48000).map(|i| (i as f32 * 0.05).sin() * 0.25).collect()] };
    let path = dir.join("tone.wav");
    std::fs::write(&path, crate::wav::wav_of(&tone, 0.0, 4.0, 16, 0.0, 0.0, 1.0).0).unwrap();
    path
}

/// The buttons showing `icon`, left to right.
fn icon_buttons(h: &Harness<'_, App>, icon: crate::theme::Icon) -> Vec<Pos2> {
    use egui_kittest::kittest::Queryable;
    let mut v: Vec<Pos2> = h.query_all_by_label(&icon.0.to_string()).map(|n| n.rect().center()).collect();
    v.sort_by(|a, b| a.x.total_cmp(&b.x));
    v
}

fn notice(app: &App) -> String {
    app.notice.as_ref().map(|n| n.text.clone()).unwrap_or_default()
}

fn clip_id(app: &App, name: &str) -> String {
    app.p.clips.iter().find(|c| c.name == name).unwrap().id.clone()
}

#[test]
fn timeline_interactions() {
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and the export's two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    h.step();
    let fps = h.state().p.fps;
    assert_eq!(fps, 24.0);
    let cue_y = h.state().tl.rect.top() + 20.0;

    // A click on the timeline parks on the frame under it.
    let x = h.state().timeline_x(1.0 + 0.5 / fps);
    click(&mut h, pos2(x, cue_y), Modifiers::NONE);
    assert_eq!(h.state().cur_frame(), 24);

    // M puts a cue on that frame.
    h.key_press(Key::M);
    h.step();
    assert_eq!(h.state().p.groups[0].cues.iter().map(|c| c.time_ms).collect::<Vec<_>>(), vec![1000]);

    // Dragging a sound moves it by whole frames; the video stays where it was.
    let take2 = clip_id(h.state(), "Take 2");
    let start = h.state().p.clip(&take2).unwrap().start_ms;
    let r = h.state().clip_rect(&take2).unwrap();
    let dx = h.state().timeline_x(5.0 / fps) - h.state().timeline_x(0.0);
    drag(&mut h, r.center(), r.center() + vec2(dx, 0.0), Modifiers::NONE);
    let p = &h.state().p;
    assert_eq!(p.clip(&take2).unwrap().start_ms, p.ms_of_frame(p.frame_of_ms(start) + 5));
    assert_eq!(h.state().cur_frame(), 24);

    // Dragging the end edge of a block trims its tail to a frame boundary.
    let take1 = clip_id(h.state(), "Take 1");
    let r = h.state().clip_rect(&take1).unwrap();
    let edge = pos2(r.right() - 2.0, r.center().y);
    let to = pos2(h.state().timeline_x(1.5), r.center().y);
    drag(&mut h, edge, to, Modifiers::NONE);
    let c = h.state().p.clip(&take1).unwrap();
    assert!(c.trim_out_ms > 0.0, "tail trimmed");
    assert!((c.end_ms() - 1500.0).abs() < 0.5, "ends on the frame boundary at 1.5 s, got {}", c.end_ms());

    // Ctrl+click two sounds, copy, park elsewhere, paste: two more, spaced as before.
    // (Take 1 is selected after its trim; Ctrl+clicking it again would take it out, as on the page.)
    assert_eq!(h.state().p.selected_clips(), vec![take1.clone()]);
    let r2 = h.state().clip_rect(&take2).unwrap();
    click(&mut h, r2.center(), Modifiers::CTRL);
    assert_eq!(h.state().p.selected_clips().len(), 2);
    h.event(Event::Copy);
    h.step();
    let x = h.state().timeline_x(1.75 + 0.5 / fps);
    click(&mut h, pos2(x, cue_y), Modifiers::NONE);
    h.event(Event::Paste(String::new()));
    h.step();
    assert_eq!(h.state().p.clips.len(), 4);
    let pasted = h.state().p.selected_clips();
    assert_eq!(pasted.len(), 2);
    let starts: Vec<f64> = pasted.iter().map(|id| h.state().p.clip(id).unwrap().start_ms).collect();
    assert_eq!(starts[0], h.state().p.ms_of_frame(42));

    // Delete removes the selected (pasted) sounds.
    h.key_press(Key::Delete);
    h.step();
    assert_eq!(h.state().p.clips.len(), 2);

    // The right button scrubs, over a sound too, and leaves the sounds and the selection alone.
    let r1 = h.state().clip_rect(&take1).unwrap();
    let starts = |a: &App| a.p.clips.iter().map(|c| c.start_ms).collect::<Vec<_>>();
    let before = starts(h.state());
    let to = h.state().timeline_x(2.0 + 0.5 / fps);
    drag_button(&mut h, PointerButton::Secondary, r1.center(), pos2(to, r1.center().y));
    assert_eq!(h.state().cur_frame(), 48);
    assert_eq!(starts(h.state()), before);
    assert!(h.state().p.selected_clips().is_empty());

    // Shift+drag is a box: the sounds it touches are selected, and the playhead stays.
    let rows = h.state().tl.rows_rect;
    let (r1, r2) = (h.state().clip_rect(&take1).unwrap(), h.state().clip_rect(&take2).unwrap());
    let all = r1.union(r2);
    let from = pos2(all.right() + 30.0, rows.bottom() - 1.0);
    assert!(!r1.expand(4.0).contains(from) && !r2.expand(4.0).contains(from), "the box starts on empty timeline");
    drag(&mut h, from, pos2(all.left() - 3.0, rows.top() + 1.0), Modifiers::SHIFT);
    let mut sel = h.state().p.selected_clips();
    sel.sort();
    let mut both = vec![take1.clone(), take2.clone()];
    both.sort();
    assert_eq!(sel, both);
    assert_eq!(h.state().cur_frame(), 48);
    // Copied and pasted, they are two more.
    h.event(Event::Copy);
    h.step();
    h.event(Event::Paste(String::new()));
    h.step();
    assert_eq!(h.state().p.clips.len(), 4);
    h.key_press(Key::Delete);
    h.step();
    assert_eq!(h.state().p.clips.len(), 2);
    // A box over nothing selects none.
    let on_take1 = h.state().clip_rect(&take1).unwrap().center();
    click(&mut h, on_take1, Modifiers::NONE);
    assert_eq!(h.state().p.selected_clips(), vec![take1.clone()]);
    drag(&mut h, from, from + vec2(20.0, -6.0), Modifiers::SHIFT);
    assert!(h.state().p.selected_clips().is_empty());
    // A plain drag over empty timeline scrubs, and selects nothing.
    let to = h.state().timeline_x(1.0 + 0.5 / fps);
    drag(&mut h, pos2(from.x, cue_y), pos2(to, cue_y), Modifiers::NONE);
    assert_eq!(h.state().cur_frame(), 24);
    assert!(h.state().p.selected_clips().is_empty());

    // Ctrl+Shift+drag marks an In–Out range on frame boundaries.
    let (a, b) = (h.state().timeline_x(0.5), h.state().timeline_x(1.0));
    drag(&mut h, pos2(a, cue_y), pos2(b, cue_y), Modifiers::CTRL | Modifiers::SHIFT);
    let m = h.state().p.mark.expect("a range");
    assert_eq!((m.in_ms, m.out_ms), (Some(500.0), Some(1000.0)));
    h.key_press(Key::Escape);
    h.step();
    assert!(h.state().p.mark.is_none());

    // Scrolling zooms in around the pointer.
    h.hover_at(pos2(x, cue_y));
    h.step();
    h.event(Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 3.0), phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE });
    h.step();
    let [v0, v1] = h.state().p.view;
    assert!(v1 - v0 < 1.0, "zoomed in");

    // Space plays (the audio clock drives the playhead) and parks on a frame when paused.
    let before = h.state().cur_t;
    h.state_mut().seek_frame(0);
    h.key_press(Key::Space);
    h.step();
    assert!(h.state().playing);
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.key_press(Key::Space);
    h.step();
    let a = h.state();
    assert!(!a.playing);
    assert!(a.cur_t > 0.2, "played for a while (now {:.3}, was {before:.3})", a.cur_t);
    let f = a.cur_frame();
    assert!((a.cur_t - (f as f64 + 0.5) / fps).abs() < 1e-9, "parked in the middle of frame {f}");

    // The draft is written in the data folder shortly after a change.
    std::thread::sleep(Duration::from_millis(500));
    h.step();
    std::thread::sleep(Duration::from_millis(300));
    let drafts: Vec<_> = std::fs::read_dir(data.join("drafts")).unwrap().flatten().collect();
    assert_eq!(drafts.len(), 1, "one draft for the video");
    let draft: serde_json::Value = serde_json::from_slice(&std::fs::read(drafts[0].path()).unwrap()).unwrap();
    assert_eq!(draft["editor"]["clips"].as_array().unwrap().len(), 2);
    assert_eq!(draft["groups"][0]["cues"][0]["time_ms"], 1000);

    // ---------------------------------------------------------------- the palette
    // A 4 s tone as the long recording.
    let tone = crate::audio::AudioData { rate: 48000, channels: vec![(0..4 * 48000).map(|i| (i as f32 * 0.05).sin() * 0.25).collect()] };
    let wav_path = data.join("tone.wav");
    std::fs::write(&wav_path, crate::wav::wav_of(&tone, 0.0, 4.0, 16, 0.0, 0.0, 1.0).0).unwrap();
    h.state_mut().load_palette_sounds(vec![wav_path]);
    wait(&mut h, "the spectrogram", |a| a.palette.spec.is_some());
    h.step();
    let panel = h.state().palette.rect.expect("palette drawn");
    // The spectrogram is the bottom 150 px of the panel, inside its 8 / 6 px margins.
    let (left, right, y) = (panel.left() + 8.0, panel.right() - 8.0, panel.bottom() - 6.0 - 75.0);
    let sx = |t: f64| left + (t / 4.0) as f32 * (right - left);
    drag(&mut h, pos2(sx(1.0), y), pos2(sx(1.5), y), Modifiers::NONE);
    let sel = h.state().palette.sel.expect("a pick");
    assert!((sel[0] - 1.0).abs() < 0.01 && (sel[1] - 1.5).abs() < 0.01, "picked {sel:?}");

    // Enter places the pick at the frame on screen, cut into a WAV of its own.
    h.state_mut().seek_frame(12);
    h.key_press(Key::Enter);
    h.step();
    let a = h.state();
    assert_eq!(a.p.clips.len(), 3);
    let placed = a.p.clip(a.p.selected_clip.as_ref().unwrap()).unwrap();
    assert_eq!(placed.start_ms, 500.0);
    assert!(placed.name.starts_with("tone 0:0"), "named after the recording: {}", placed.name);
    assert!((placed.duration_ms() - (sel[1] - sel[0]) * 1000.0).abs() <= 1.0);
    assert_eq!(a.settings.used.values().map(|v| v.len()).sum::<usize>(), 1, "used part remembered");

    // With In and Out set, the pick takes exactly that length and fills the range.
    h.state_mut().seek_frame(24);
    h.key_press(Key::I);
    h.step();
    h.state_mut().seek_frame(35);
    h.key_press(Key::O);
    h.step();
    let a = h.state();
    assert_eq!(a.p.mark.map(|m| (m.in_ms, m.out_ms)), Some((Some(1000.0), Some(1500.0))));
    let sel = a.palette.sel.unwrap();
    assert!((sel[1] - sel[0] - 0.5).abs() < 1e-9, "pick fitted to the range: {sel:?}");
    h.key_press(Key::Enter);
    h.step();
    let a = h.state();
    assert_eq!(a.p.clips.len(), 4);
    let filled = a.p.clip(a.p.selected_clip.as_ref().unwrap()).unwrap();
    assert_eq!((filled.start_ms, filled.duration_ms()), (1000.0, 500.0));
    assert!(a.p.mark.is_none(), "In and Out are cleared once filled");
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

/// Reads the state the Blender driver writes (see blender/test_link_driver.py).
fn blender_state(work: &std::path::Path) -> serde_json::Value {
    std::fs::read(work.join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::Value::Null)
}

fn wait_blender(h: &mut Harness<'_, App>, work: &std::path::Path, what: &str, done: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    for _ in 0..1000 {
        h.step();
        let st = blender_state(work);
        if done(&st) {
            return st;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let a = h.state();
    let log = std::fs::read_to_string(work.join("blender.log")).unwrap_or_default() + &std::fs::read_to_string(work.join("blender.err")).unwrap_or_default();
    let tail: String = log.lines().rev().take(25).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("
");
    panic!(
        "timed out waiting for Blender: {what}; Blender's log ends:
{tail}
last state {}; notice {:?}; applied {:?}; link busy {:?}",
        blender_state(work),
        a.notice.as_ref().map(|n| n.text.clone()),
        a.blender.applied,
        a.busy
    );
}

/// The real app and a real (background) Blender running Sound Scrub's FoleyStudio link, talking.
#[test]
fn blender_link() {
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let blender = std::env::var_os("FOLEYSTUDIO_BLENDER").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Blender Foundation\Blender 5.2\blender.exe"));
    if !blender.is_file() {
        eprintln!("blender_link: no Blender at {} (set FOLEYSTUDIO_BLENDER), skipped", blender.display());
        return;
    }
    let port = 7911u16;
    let data = std::env::temp_dir().join(format!("foleystudio-link-{}", std::process::id()));
    let work = data.join("blender");
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(data.join("settings.json"), format!("{{\"link_port\": {port}}}")).unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and its two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    assert!(h.state().link.is_some(), "listening: {:?}", h.state().link_error);

    let driver = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("blender").join("test_link_driver.py");
    let mut child = std::process::Command::new(&blender)
        .args(["--background", "--factory-startup", "--python"])
        .arg(&driver)
        .arg("--")
        .arg(port.to_string())
        .arg(&work)
        .stdout(std::fs::File::create(work.join("blender.log")).unwrap())
        .stderr(std::fs::File::create(work.join("blender.err")).unwrap())
        .spawn()
        .expect("start Blender");
    let foot = crate::model::Attach { object: "Rig".into(), bone: "foot.L".into() };
    let head = crate::model::Attach { object: "Rig".into(), bone: "head".into() };
    let hand = crate::model::Attach { object: "OtherRig".into(), bone: "hand.R".into() };
    let (f2, h2, d2) = (foot.clone(), hand.clone(), head.clone());
    wait(&mut h, "Blender to connect and list its bones", move |a| {
        a.blender_connected() && a.blender.targets.contains(&f2) && a.blender.targets.contains(&h2) && a.blender.targets.contains(&d2)
    });
    assert_eq!(h.state().blender.fps, 24.0);

    // Events (Take 1, and a copy that follows its own bone) follow the left foot; Hits (Take 2)
    // go to a mix speaker on the head.
    {
        let a = h.state_mut();
        let events = a.p.groups[0].id.clone();
        a.p.groups[0].attach = Some(foot.clone());
        let t1 = a.p.clips.iter().position(|c| c.name == "Take 1").unwrap();
        a.p.clips[t1].group = events.clone();
        let mut copy = a.p.clips[t1].duplicate();
        copy.name = "Take 1 hand".into();
        copy.start_ms = 1000.0;
        copy.attach = Some(hand.clone());
        a.p.clips.push(copy);
        let hits = a.p.add_group(Some("Hits"));
        let bus = a.p.add_bus(Some("Hits bus"));
        a.p.buses[0].attach = Some(head.clone());
        a.p.buses[0].gain_db = -6.0;
        a.p.group_mut(&hits).unwrap().bus = bus;
        let t2 = a.p.clips.iter().position(|c| c.name == "Take 2").unwrap();
        a.p.clips[t2].group = hits;
        a.changed();
    }
    let managed = |st: &serde_json::Value| -> Vec<serde_json::Value> {
        st["speakers"].as_array().map(|a| a.iter().filter(|s| s["managed"] == true).cloned().collect()).unwrap_or_default()
    };
    let st = wait_blender(&mut h, &work, "three speakers from FoleyStudio", |st| managed(st).len() == 3);
    let by = |name: &str| managed(&st).into_iter().find(|s| s["name"] == name).unwrap_or_else(|| panic!("no speaker {name} in {st}"));
    // Every group has an empty; a group's speakers are its children, and the empty follows the group.
    let empty = |st: &serde_json::Value, name: &str| st["empties"].as_array().and_then(|a| a.iter().find(|e| e["name"] == name).cloned()).unwrap_or_else(|| panic!("no empty {name} in {st}"));
    let t1 = by("Take 1");
    assert_eq!(t1["parent"], "Events", "a group's sound sits on the group's empty");
    assert_eq!(t1["start"], 5.0, "208 ms at 24 fps lands on frame 5");
    let ev = empty(&st, "Events");
    assert_eq!((ev["parent"].as_str(), ev["parent_type"].as_str(), ev["parent_bone"].as_str()), (Some("Rig"), Some("BONE"), Some("foot.L")));
    let hits_empty = empty(&st, "Hits");
    assert_eq!(hits_empty["parent"], "Camera", "a group that follows nothing: its empty starts on the camera");
    let copy = by("Take 1 hand");
    assert_eq!(copy["parent"], "hand.R follower", "a bone not in the scene: the scrub copy's empty for it");
    assert_eq!(copy["start"], 24.0);
    let bus = by("Hits bus");
    assert_eq!((bus["parent"].as_str(), bus["parent_bone"].as_str()), (Some("Rig"), Some("head")));
    assert!(bus["sound"].as_str().unwrap().starts_with("Hits bus_"), "the mix is its own file");
    assert!(st["speakers"].as_array().unwrap().iter().any(|s| s["name"] == "My speaker" && s["managed"] == false), "Blender's own speaker is left alone");
    wait(&mut h, "Blender's speakers back in FoleyStudio", |a| a.blender.speakers.iter().filter(|s| s.managed).count() == 3);

    // The empty is the user's once made: fixed by hand in Blender, it stays so through FoleyStudio's
    // next changes, until the group's "Follows" is changed in FoleyStudio.
    std::fs::write(work.join("hand"), "Events").unwrap();
    wait_blender(&mut h, &work, "the empty constrained by hand", |st| empty(st, "Events")["constraints"] == 1);
    let moved = empty(&blender_state(&work), "Events")["location"].clone();
    {
        let a = h.state_mut();
        let t1 = a.p.clips.iter().position(|c| c.name == "Take 1").unwrap();
        a.p.clips[t1].gain_db = -3.0;
        a.changed();
    }
    let st_after = wait_blender(&mut h, &work, "the change sent", |st| managed(st).iter().any(|s| s["name"] == "Take 1" && (s["volume"].as_f64().unwrap() - 0.708).abs() < 0.01));
    let ev = empty(&st_after, "Events");
    assert_eq!((ev["constraints"].as_i64(), ev["location"].clone()), (Some(1), moved.clone()), "left as the user fixed it");
    assert_eq!(ev["parent_bone"], "foot.L");
    {
        let a = h.state_mut();
        a.p.groups[0].attach = Some(head.clone());
        a.changed();
    }
    let st_re = wait_blender(&mut h, &work, "the empty on the head", |st| empty(st, "Events")["parent_bone"] == "head");
    assert_eq!(managed(&st_re).iter().find(|s| s["name"] == "Take 1").unwrap()["parent"], "Events", "its speakers come along");
    let sp = h.state().blender.speakers.iter().find(|s| s.name == "Take 1 hand").unwrap().parent.clone();
    assert_eq!(sp, Some(hand.clone()), "reported by rig and bone, as in the original file");

    // Frames both ways.
    h.state_mut().seek_frame(12);
    wait_blender(&mut h, &work, "Blender on frame 12", |st| st["frame"] == 12);
    std::fs::write(work.join("goto"), "30").unwrap();
    wait(&mut h, "FoleyStudio on frame 30", |a| a.cur_frame() == 30);

    // Sound in Blender: its playback unmuted (and back).
    assert_eq!(blender_state(&work)["use_audio"], false, "muted while FoleyStudio plays the sound");
    h.state_mut().set_audio_in_blender(true);
    wait_blender(&mut h, &work, "Blender playing the sound", |st| st["use_audio"] == true);
    // A palette preview with video plays here even while Blender plays the sound: the picture
    // moves through the In–Out range, and Play afterwards is Blender's again.
    let tone = crate::audio::AudioData { rate: 48000, channels: vec![(0..2 * 48000).map(|i| (i as f32 * 0.05).sin() * 0.2).collect()] };
    let wav_path = data.join("tone.wav");
    std::fs::write(&wav_path, crate::wav::wav_of(&tone, 0.0, 2.0, 16, 0.0, 0.0, 1.0).0).unwrap();
    h.state_mut().load_palette_sounds(vec![wav_path]);
    wait(&mut h, "the spectrogram", |a| a.palette.spec.is_some());
    {
        let a = h.state_mut();
        a.palette.sel = Some([0.0, 1.0]);
        a.p.mark = Some(crate::model::Mark { in_ms: Some(a.p.ms_of_frame(6)), out_ms: Some(a.p.ms_of_frame(30)) });
        a.fit_sel_to_mark(false);
        assert!(a.engine_silent, "Blender plays the sound: the engine is silent");
        a.toggle_preview();
        assert!(a.palette.preview_with_video(), "previewing with the video");
        assert!(!a.engine_silent, "the preview plays the placed sounds here too");
    }
    wait_blender(&mut h, &work, "Blender muted during the preview", |st| st["use_audio"] == false);
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    let f = h.state().cur_frame();
    assert!(h.state().playing && f > 8, "the picture moves during the preview (frame {f})");
    wait(&mut h, "the preview to end at Out", |a| a.palette.preview.is_none() && !a.playing);
    assert!(h.state().cur_frame() >= 29, "it played to Out (frame {})", h.state().cur_frame());
    assert!(!h.state().local_play);
    assert!(h.state().engine_silent, "after the preview Blender plays the sound again");
    wait_blender(&mut h, &work, "Blender playing the sound again", |st| st["use_audio"] == true);

    h.state_mut().set_audio_in_blender(false);
    wait_blender(&mut h, &work, "Blender muted again", |st| st["use_audio"] == false);

    // Editing the mix makes a new file; removing its only sound removes the mix speaker.
    let before = by("Hits bus")["sound"].as_str().unwrap().to_string();
    {
        let a = h.state_mut();
        a.p.buses[0].gain_db = 0.0;
        a.changed();
    }
    let st2 = wait_blender(&mut h, &work, "a new mix file", |st| managed(st).iter().any(|s| s["name"] == "Hits bus" && s["sound"].as_str() != Some(before.as_str())));
    let _ = st2;
    {
        let a = h.state_mut();
        let t2 = a.p.clips.iter().find(|c| c.name == "Take 2").unwrap().id.clone();
        a.remove_clips(&[t2]);
    }
    wait_blender(&mut h, &work, "the mix speaker gone", |st| managed(st).len() == 2);

    std::fs::write(work.join("stop"), "").unwrap();
    let _ = child.wait();
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

/// The small buttons in the side panel take real pointer clicks (a row's own "click to select"
/// area must not swallow them): a sound's mute and delete, and a group's mute when it is not the
/// highlighted group.
#[test]
fn side_panel_buttons_take_clicks() {
    use egui_kittest::kittest::Queryable;
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-buttons-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7913}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and its two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    // A second group: the first ("Events") is then not the highlighted one.
    h.state_mut().p.add_group(Some("Hits"));
    h.run_steps(3);

    // Buttons by their icon, in the side panel, top to bottom.
    let buttons = |h: &Harness<'_, App>, icon: crate::theme::Icon| -> Vec<Pos2> {
        let mut v: Vec<Pos2> = h.query_all_by_label(&icon.0.to_string()).map(|n| n.rect().center()).filter(|p| p.x > 1440.0 - 384.0).collect();
        v.sort_by(|a, b| a.y.total_cmp(&b.y));
        v
    };
    // Volume icons: Events, Hits, then the two sounds.
    let vol = buttons(&h, crate::theme::I_VOLUME);
    assert_eq!(vol.len(), 4, "{vol:?}");
    click(&mut h, vol[0], Modifiers::NONE);
    assert!(h.state().p.groups[0].muted, "the group that is not highlighted mutes");
    let first_sound = { let a = h.state(); let mut order: Vec<_> = a.p.clips.iter().collect(); order.sort_by(|x, y| x.start_ms.total_cmp(&y.start_ms)); order[0].id.clone() };
    click(&mut h, vol[2], Modifiers::NONE);
    assert!(h.state().p.clip(&first_sound).unwrap().muted, "a sound's mute button mutes it");

    // The cards still take clicks on their empty parts: a sound row selects its sound, a group
    // card highlights its group (just inside their left edge, clear of any control).
    let edge = 1440.0 - 384.0 + 12.0 + 2.0;
    let second_sound = { let a = h.state(); let mut order: Vec<_> = a.p.clips.iter().collect(); order.sort_by(|x, y| x.start_ms.total_cmp(&y.start_ms)); order[1].id.clone() };
    h.state_mut().p.select_clips(&[]);
    h.run_steps(2);
    let vol = buttons(&h, crate::theme::I_MUTE).into_iter().chain(buttons(&h, crate::theme::I_VOLUME)).collect::<Vec<_>>();
    let mut ys: Vec<f32> = vol.iter().map(|p| p.y).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    click(&mut h, pos2(edge, ys[3]), Modifiers::NONE);
    assert_eq!(h.state().p.selected_clip.as_deref(), Some(second_sound.as_str()), "a click on a sound row selects it");
    click(&mut h, pos2(edge, ys[0]), Modifiers::NONE);
    let events = h.state().p.groups[0].id.clone();
    assert_eq!(h.state().p.active.as_deref(), Some(events.as_str()), "a click on a group card highlights it");

    // Delete icons: Events, Hits, then the two sounds; the last removes a sound.
    let del = buttons(&h, crate::theme::I_DELETE);
    assert_eq!(del.len(), 4, "{del:?}");
    click(&mut h, *del.last().unwrap(), Modifiers::NONE);
    assert_eq!(h.state().p.clips.len(), 1, "a sound's delete button removes it");
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

/// Diagnostic (needs a Blender window): play / pause while Blender plays the sound, before and
/// after adding a sound. Run by hand: FOLEYSTUDIO_GUI_CLIENT=<script> cargo test gui_play -- --ignored --nocapture
#[test]
#[ignore]
fn gui_play_with_sound_in_blender() {
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-gui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7915, \"audio_in_blender\": true}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv")];
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video", |a| a.has_video());
    let script = std::env::var("FOLEYSTUDIO_GUI_CLIENT").unwrap();
    let mut child = std::process::Command::new(r"C:\Program Files\Blender Foundation\Blender 5.2\blender.exe")
        .args(["--factory-startup", "--window-geometry", "0", "0", "640", "400", "--python", &script]).spawn().unwrap();
    wait(&mut h, "Blender", |a| a.blender_connected() && a.blender.fps > 0.0);
    let show = |h: &Harness<'_, App>, what: &str| {
        let a = h.state();
        eprintln!("{what:28} playing={} blender.playing={} frame={} blender.frame={} audio_in_blender={} notice={:?}",
            a.playing, a.blender.playing, a.cur_frame(), a.blender.frame, a.audio_in_blender(), a.notice.as_ref().map(|n| n.text.clone()));
    };
    let run = |h: &mut Harness<'_, App>, ms: u64| { let t = std::time::Instant::now(); while t.elapsed().as_millis() < ms as u128 { h.step(); std::thread::sleep(Duration::from_millis(15)); } };
    run(&mut h, 500); show(&h, "connected");
    h.key_press(Key::Space); run(&mut h, 1200); show(&h, "after Space (play)");
    h.key_press(Key::Space); run(&mut h, 600); show(&h, "after Space (pause)");
    let take = repo("test_recordings/blender_sphere_bounce/foleyrec/SphereBounceRender/takes/take_001.wav");
    h.state_mut().add_sounds(vec![take], None);
    wait(&mut h, "the sound", |a| a.p.clips.len() == 1);
    run(&mut h, 1500); show(&h, "after adding a sound");
    h.key_press(Key::Space); run(&mut h, 1200); show(&h, "after Space (play) 2");
    h.key_press(Key::Space); run(&mut h, 600); show(&h, "after Space (pause) 2");
    h.state_mut().seek_frame(5);
    run(&mut h, 400);
    for i in 0..4 {
        h.key_press(Key::Space);
        run(&mut h, 500);
        show(&h, &format!("after toggle {}", i + 3));
        assert_eq!(h.state().playing, i % 2 == 0, "Play / pause keeps working");
        assert_eq!(h.state().blender.playing, i % 2 == 0, "Blender follows");
    }
    let _ = child.kill();
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

/// Ctrl+Z and Ctrl+Y (and the header's buttons) take changes back and make them again: a sound
/// moved, a cue added, sounds deleted, a pick placed to fill In–Out.
#[test]
fn undo_and_redo() {
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-undo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7917}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and the export's two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    h.run_steps(3);
    let fps = h.state().p.fps;
    let undo = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::CTRL, Key::Z);
        h.step();
    };
    let redo = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::CTRL, Key::Y);
        h.step();
    };

    // The export's sounds arriving is a step too; from here on, count from a clean slate.
    {
        let a = h.state_mut();
        a.history.reset(&a.p);
    }
    undo(&mut h);
    assert_eq!(h.state().p.clips.len(), 2, "nothing to undo yet");
    assert_eq!(notice(h.state()), "Nothing to undo.");

    // A sound dragged along the timeline: one step, however many frames it passed.
    let take2 = clip_id(h.state(), "Take 2");
    let start = h.state().p.clip(&take2).unwrap().start_ms;
    let r = h.state().clip_rect(&take2).unwrap();
    let dx = h.state().timeline_x(5.0 / fps) - h.state().timeline_x(0.0);
    drag(&mut h, r.center(), r.center() + vec2(dx, 0.0), Modifiers::NONE);
    let moved = h.state().p.clip(&take2).unwrap().start_ms;
    assert!(moved > start);
    undo(&mut h);
    assert_eq!(h.state().p.clip(&take2).unwrap().start_ms, start, "back where it was");
    assert_eq!(notice(h.state()), "Undid moving “Take 2”.");
    undo(&mut h);
    assert_eq!(notice(h.state()), "Nothing to undo.", "the drag was one step");
    redo(&mut h);
    assert_eq!(h.state().p.clip(&take2).unwrap().start_ms, moved, "and moved again");
    assert_eq!(notice(h.state()), "Redid moving “Take 2”.");

    // A cue, then both sounds deleted; undone in turn, the sounds come back selected.
    h.state_mut().seek_frame(24);
    h.key_press(Key::M);
    h.step();
    assert_eq!(h.state().p.cue_count(), 1);
    h.key_press_modifiers(Modifiers::CTRL, Key::A);
    h.step();
    h.key_press(Key::Delete);
    h.step();
    assert!(h.state().p.clips.is_empty());
    undo(&mut h);
    assert_eq!(h.state().p.clips.len(), 2);
    assert_eq!(h.state().p.selected_clips().len(), 2, "selected as they were");
    assert_eq!(h.state().p.clip(&take2).unwrap().start_ms, moved);
    undo(&mut h);
    assert_eq!(h.state().p.cue_count(), 0);
    // Ctrl+Shift+Z is redo as well.
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::Z);
    h.step();
    assert_eq!(h.state().p.cue_count(), 1);

    // The buttons above the timeline do the same.
    let (u, r) = (icon_buttons(&h, crate::theme::I_UNDO), icon_buttons(&h, crate::theme::I_REDO));
    assert_eq!((u.len(), r.len()), (1, 1), "one of each: {u:?} {r:?}");
    assert!(u[0].x < r[0].x, "undo left of redo");
    click(&mut h, u[0], Modifiers::NONE);
    assert_eq!(h.state().p.cue_count(), 0, "the Undo button");
    assert_eq!((icon_buttons(&h, crate::theme::I_UNDO), icon_buttons(&h, crate::theme::I_REDO)), (u.clone(), r.clone()), "the buttons stay put while labels change");
    click(&mut h, r[0], Modifiers::NONE);
    assert_eq!(h.state().p.cue_count(), 1, "the Redo button");
    click(&mut h, r[0], Modifiers::NONE);
    assert!(h.state().p.clips.is_empty(), "redo again: the sounds are deleted again");
    click(&mut h, r[0], Modifiers::NONE);
    assert!(h.state().p.clips.is_empty(), "nothing more to redo");
    undo(&mut h);
    assert_eq!(h.state().p.clips.len(), 2);

    // A change of text (a name) is a step as well.
    {
        let a = h.state_mut();
        let i = a.p.clip_index(&take2).unwrap();
        a.p.clips[i].name = "Thud".into();
        a.edited();
    }
    undo(&mut h);
    assert_eq!(h.state().p.clip(&take2).unwrap().name, "Take 2");
    assert_eq!(notice(h.state()), "Undid renaming “Thud”.");
    redo(&mut h);
    assert_eq!(h.state().p.clip(&take2).unwrap().name, "Thud");

    // A pick placed to fill In–Out: undo takes the sound away and brings In and Out back.
    h.state_mut().load_palette_sounds(vec![tone_file(&data)]);
    wait(&mut h, "the spectrogram", |a| a.palette.spec.is_some());
    h.state_mut().seek_frame(24);
    h.key_press(Key::I);
    h.step();
    h.state_mut().seek_frame(35);
    h.key_press(Key::O);
    h.step();
    assert!(h.state().palette.sel.is_some(), "a pick as long as the range");
    h.key_press(Key::Enter);
    h.step();
    assert_eq!(h.state().p.clips.len(), 3);
    assert!(h.state().p.mark.is_none());
    undo(&mut h);
    let a = h.state();
    assert_eq!(a.p.clips.len(), 2);
    assert_eq!(a.p.mark.map(|m| (m.in_ms, m.out_ms)), Some((Some(1000.0), Some(1500.0))), "In and Out are back");
    assert!(notice(a).starts_with("Undid adding “tone "), "{}", notice(a));
    redo(&mut h);
    assert_eq!(h.state().p.clips.len(), 3);
    assert!(h.state().p.mark.is_none());

    // The draft that is kept is the state undone to.
    undo(&mut h);
    std::thread::sleep(Duration::from_millis(500));
    h.step();
    std::thread::sleep(Duration::from_millis(300));
    let drafts: Vec<_> = std::fs::read_dir(data.join("drafts")).unwrap().flatten().collect();
    let draft: serde_json::Value = serde_json::from_slice(&std::fs::read(drafts[0].path()).unwrap()).unwrap();
    assert_eq!(draft["editor"]["clips"].as_array().unwrap().len(), 2);
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

/// The palette's own playhead: Shift+Space plays the recording from it and pauses it there
/// (without a video, and without touching one), the right mouse button slides it, and so does
/// the ruler under the spectrogram.
#[test]
fn palette_playhead() {
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-playhead-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7919}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, Vec::new()));
    h.state_mut().load_palette_sounds(vec![tone_file(&data)]);
    wait(&mut h, "the spectrogram", |a| a.palette.spec.is_some());
    h.run_steps(2);
    let panel = h.state().palette.rect.expect("palette drawn");
    // The spectrogram is the bottom 150 px of the panel (its last 16 px the ruler), inside 8 / 6 px margins.
    let (left, right, bottom) = (panel.left() + 8.0, panel.right() - 8.0, panel.bottom() - 6.0);
    let (y, ruler_y) = (bottom - 75.0, bottom - 8.0);
    let sx = |t: f64| left + (t / 4.0) as f32 * (right - left);
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert_eq!(h.state().palette.cursor, 0.0);

    // A pick, made with the left button as before.
    drag(&mut h, pos2(sx(0.5), y), pos2(sx(1.0), y), Modifiers::NONE);
    let pick = h.state().palette.sel.expect("a pick");

    // The right button slides the playhead: it follows the pointer and the pick stays as it is.
    h.hover_at(pos2(sx(1.5), y));
    h.step();
    h.event(Event::PointerButton { pos: pos2(sx(1.5), y), button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    assert!(h.state().palette.scrubbing());
    assert!(near(h.state().palette.cursor, 1.5), "the playhead jumps to the press: {}", h.state().palette.cursor);
    h.hover_at(pos2(sx(2.0), y));
    h.step();
    assert!(near(h.state().palette.cursor, 2.0), "and follows the pointer: {}", h.state().palette.cursor);
    h.event(Event::PointerButton { pos: pos2(sx(2.0), y), button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(!h.state().palette.scrubbing());
    assert_eq!(h.state().palette.sel, Some(pick), "the pick is untouched");
    drag_button(&mut h, PointerButton::Secondary, pos2(sx(2.0), y), pos2(sx(3.0), y));
    assert!(near(h.state().palette.cursor, 3.0), "slid to 3 s: {}", h.state().palette.cursor);
    assert_eq!(h.state().palette.sel, Some(pick));

    // Shift+Space plays the recording from the playhead, which moves along; again pauses it there.
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    h.step();
    assert!(h.state().palette.playing());
    wait(&mut h, "the playhead to move with the sound", |a| a.palette.cursor > 3.1);
    let at = h.state().palette.cursor;
    assert!(h.state().palette.playing() && at < 4.0, "still playing, at {at}");
    assert!(!h.state().playing, "the video's own transport is not involved");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    h.step();
    let paused = h.state().palette.cursor;
    assert!(!h.state().palette.playing() && paused >= at && paused < 4.0, "paused at {paused}");
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    assert_eq!(h.state().palette.cursor, paused, "and stays there");

    // The play button in the palette's bar is the same thing; left alone, it plays to the end and stops.
    let play = icon_buttons(&h, crate::theme::I_PLAY);
    let in_bar: Vec<Pos2> = play.into_iter().filter(|p| panel.contains(*p)).collect();
    assert!(!in_bar.is_empty(), "a play button in the palette");
    click(&mut h, in_bar[0], Modifiers::NONE);
    assert!(h.state().palette.playing(), "the bar's play button");
    wait(&mut h, "the recording to play out", |a| !a.palette.playing());
    assert!(near(h.state().palette.cursor, 4.0), "the playhead ends at the end: {}", h.state().palette.cursor);
    // From the end, Play starts over.
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    h.step();
    assert!(h.state().palette.playing() && h.state().palette.cursor < 0.5);
    // Sliding the playhead takes it out of the playback's hands.
    drag(&mut h, pos2(sx(2.5), ruler_y), pos2(sx(1.25), ruler_y), Modifiers::NONE);
    assert!(!h.state().palette.playing(), "a slide stops the playback");
    assert!(near(h.state().palette.cursor, 1.25), "the ruler slides it with the left button too: {}", h.state().palette.cursor);
    assert_eq!(h.state().palette.sel, Some(pick), "and makes no pick");

    // P still previews the pick, from its start, without moving the playhead.
    h.key_press(Key::P);
    h.step();
    let a = h.state();
    assert!(a.palette.preview.is_some() && !a.palette.playing());
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    assert!(near(h.state().palette.cursor, 1.25));
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

/// The Rows menu over the timeline: how many rows of sounds there are, and which group is on
/// which; a group's card chooses its row too.
#[test]
fn timeline_rows() {
    use crate::ui_timeline::{LANE, MIN_STRIP};
    use egui_kittest::kittest::{By, Queryable};
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7921}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and the export's two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    // Two groups, a sound in each, apart in time: by itself the timeline needs one row for them.
    let (take1, take2) = (clip_id(h.state(), "Take 1"), clip_id(h.state(), "Take 2"));
    {
        let a = h.state_mut();
        let events = a.p.groups[0].id.clone();
        let hits = a.p.add_group(Some("Hits"));
        for c in &mut a.p.clips {
            c.set_trim(0.0, if c.id == take1 { 1500.0 } else { 0.0 }); // both about half a second
            c.group = if c.id == take1 { events.clone() } else { hits.clone() };
            c.start_ms = if c.id == take1 { 0.0 } else { 1000.0 };
        }
        a.p.active = Some(events);
        a.history.reset(&a.p);
    }
    h.run_steps(3);
    let rows_shown = |a: &App| a.tl.row_heights.len();
    let row_of = |a: &App, id: &str| a.row_at(a.clip_rect(id).unwrap().center().y).unwrap();
    assert_eq!((h.state().p.rows, rows_shown(h.state())), (0, 1));
    assert_eq!((row_of(h.state(), &take1), row_of(h.state(), &take2)), (0, 0));

    // The numbered row buttons showing `label`, top to bottom: in the menu (left of the side panel) or on a group's card.
    let side = 1440.0 - 384.0;
    let numbers = |h: &Harness<'_, App>, label: &str, in_menu: bool| -> Vec<Pos2> {
        let buttons = By::new().label(label).role(egui::accesskit::Role::Button);
        let mut v: Vec<Pos2> = h.query_all(buttons).map(|n| n.rect().center()).filter(|p| (p.x < side) == in_menu).collect();
        v.sort_by(|a, b| a.y.total_cmp(&b.y));
        v
    };

    // Rows › Set by hand: a row per group to begin with, each group on its own.
    let rows_button = h.get_by_label_contains("Rows").rect().center();
    click(&mut h, rows_button, Modifiers::NONE);
    h.run_steps(3);
    let by_hand = h.get_by_label("Set by hand").rect().center();
    click(&mut h, by_hand, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!((h.state().p.rows, rows_shown(h.state())), (2, 2));
    assert_eq!((row_of(h.state(), &take1), row_of(h.state(), &take2)), (0, 1));
    // + adds a row; the menu stays open, so Hits can go straight onto it.
    let plus = h.get_by_label("+").rect().center();
    click(&mut h, plus, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!((h.state().p.rows, rows_shown(h.state())), (3, 3));
    let threes = numbers(&h, "3", true);
    assert_eq!(threes.len(), 3, "Events, Hits and the sounds in no group: {threes:?}");
    click(&mut h, threes[1], Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(h.state().p.groups[1].row, 2);
    assert_eq!((row_of(h.state(), &take1), row_of(h.state(), &take2)), (0, 2));
    // Two sounds overlapping on one row share its height.
    let ones = numbers(&h, "1", true);
    click(&mut h, ones[1], Modifiers::NONE);
    {
        let a = h.state_mut();
        a.p.clips.iter_mut().for_each(|c| c.start_ms = 0.0);
        a.changed();
    }
    h.run_steps(3);
    let (a, b) = (h.state().clip_rect(&take1).unwrap(), h.state().clip_rect(&take2).unwrap());
    assert_eq!((row_of(h.state(), &take1), row_of(h.state(), &take2)), (0, 0));
    assert!(!a.intersects(b), "a strip each: {a:?} {b:?}");
    assert!(a.height() >= MIN_STRIP && b.height() >= MIN_STRIP && h.state().tl.row_heights[0] > LANE, "the row grows rather than squeeze them: {a:?} {b:?}");

    // Rows can all be kept the same height: the two then share it, squeezed.
    h.state_mut().settings.grow_rows = false;
    h.run_steps(2);
    let (a, b) = (h.state().clip_rect(&take1).unwrap(), h.state().clip_rect(&take2).unwrap());
    assert!(h.state().tl.row_heights.iter().all(|x| *x == LANE) && a.height() < LANE / 2.0 && !a.intersects(b), "{a:?} {b:?}");
    h.state_mut().settings.grow_rows = true;
    h.run_steps(2);

    // A click elsewhere closes the menu. The highlighted group's card has its row as well.
    click(&mut h, pos2(700.0, 892.0), Modifiers::NONE);
    h.run_steps(3);
    assert!(numbers(&h, "3", true).is_empty(), "the menu is closed");
    let card = numbers(&h, "2", false);
    assert_eq!(card.len(), 1, "the highlighted group's Row: {card:?}");
    click(&mut h, card[0], Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(h.state().p.groups[0].row, 1);
    assert_eq!((row_of(h.state(), &take1), row_of(h.state(), &take2)), (1, 0));

    // Hiding a group (the eye on its card) takes its sounds off the timeline, and its row with
    // them: the rows left close up. A sound of it that was selected is not selected any more.
    assert_eq!(h.state().tl.row_heights, vec![LANE; 3]);
    h.state_mut().p.select_clips(&[take1.clone(), take2.clone()]);
    h.run_steps(2);
    let eyes = icon_buttons(&h, crate::theme::I_HIDE);
    let mut eyes: Vec<Pos2> = eyes.into_iter().filter(|p| p.x > side).collect();
    eyes.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(eyes.len(), 2, "{eyes:?}");
    click(&mut h, eyes[1], Modifiers::NONE);
    h.run_steps(2);
    assert!(h.state().p.groups[1].hidden);
    assert_eq!(h.state().tl.row_heights, vec![0.0, LANE, LANE], "Hits was alone on the first row");
    assert!(h.state().clip_rect(&take2).is_none() && h.state().clip_rect(&take1).is_some());
    assert_eq!(h.state().clip_rect(&take1).unwrap().top(), h.state().tl.rows_rect.top() + 2.0, "the second row is now the first one drawn");
    assert_eq!(h.state().p.selected_clips(), vec![take1.clone()]);
    h.key_press_modifiers(Modifiers::CTRL, Key::A);
    h.step();
    assert_eq!(h.state().p.selected_clips(), vec![take1.clone()], "Ctrl+A takes the sounds in sight");
    click(&mut h, eyes[1], Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(h.state().tl.row_heights, vec![LANE; 3]);
    assert!(h.state().clip_rect(&take2).is_some());
    // Hiding and showing are steps of their own.
    for hidden in [true, false] {
        h.key_press_modifiers(Modifiers::CTRL, Key::Z);
        h.step();
        assert_eq!((h.state().p.groups[1].hidden, notice(h.state()).as_str()), (hidden, "Undid changing the group “Hits”."));
    }

    // Each of these is a step to undo, and the draft keeps the rows.
    h.key_press_modifiers(Modifiers::CTRL, Key::Z);
    h.step();
    assert_eq!(notice(h.state()), "Undid moving the group “Events” to another row.");
    assert_eq!(h.state().p.groups[0].row, 0);
    std::thread::sleep(Duration::from_millis(500));
    h.step();
    std::thread::sleep(Duration::from_millis(300));
    let drafts: Vec<_> = std::fs::read_dir(data.join("drafts")).unwrap().flatten().collect();
    let draft: serde_json::Value = serde_json::from_slice(&std::fs::read(drafts[0].path()).unwrap()).unwrap();
    assert_eq!(draft["editor"]["rows"]["count"], 3);
    for _ in 0..5 {
        h.key_press_modifiers(Modifiers::CTRL, Key::Z);
        h.step();
    }
    assert_eq!(h.state().p.rows, 0, "back to rows made by the timeline itself");
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

/// Sizes: the rows scroll when they do not all fit and are as tall as asked; the grip over the
/// timeline, the line under its cues, the grip over the palette and the side panel's edge drag.
#[test]
fn timeline_and_panel_sizes() {
    use crate::ui_timeline::LANE;
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-sizes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7925}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    // (Short steps, so that two clicks in a row are a double-click.)
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and the export's two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    let (take1, take2) = (clip_id(h.state(), "Take 1"), clip_id(h.state(), "Take 2"));
    // Twelve rows, a sound on the first and one on the last: more than the timeline shows by itself.
    {
        let a = h.state_mut();
        let events = a.p.groups[0].id.clone();
        let hits = a.p.add_group(Some("Hits"));
        a.p.set_rows(12);
        a.p.group_mut(&hits).unwrap().row = 11;
        for c in &mut a.p.clips {
            c.group = if c.id == take1 { events.clone() } else { hits.clone() };
        }
        a.p.select_clips(&[]);
        a.changed();
    }
    h.run_steps(4);
    let wheel = |h: &mut Harness<'_, App>, at: Pos2, lines: f32, modifiers: Modifiers| {
        h.event_modifiers(Event::PointerMoved(at), modifiers);
        h.step();
        h.event_modifiers(Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, lines), phase: egui::TouchPhase::Move, modifiers }, modifiers);
        h.step();
        h.event_modifiers(Event::PointerMoved(at), Modifiers::NONE);
        h.step();
    };
    let shows = |a: &App, id: &str| a.clip_rect(id).is_some_and(|r| r.top() >= a.tl.rows_rect.top() && r.bottom() <= a.tl.rows_rect.bottom());
    {
        let a = h.state();
        assert_eq!(a.tl.row_heights, vec![LANE; 12]);
        assert!(a.tl.rect.height() < a.timeline_full_h(), "the picture keeps its room: the rows scroll instead");
        assert!(shows(a, &take1) && !shows(a, &take2), "the last row is out of sight");
        assert!(a.tl.rect.bottom() < 900.0 && a.tl.rect.top() > 300.0, "{:?}", a.tl.rect);
    }

    // Ctrl+scroll moves the rows; a sound selected elsewhere is scrolled into sight.
    let over_rows = h.state().tl.rows_rect.center();
    wheel(&mut h, over_rows, -2.0, Modifiers::CTRL);
    let most = h.state().tl.rows_total - h.state().tl.rows_rect.height();
    assert!(most > LANE, "{most}");
    assert_eq!(h.state().tl.scroll_y, most.min(80.0));
    assert!(!shows(h.state(), &take1), "the first row has scrolled away");
    wheel(&mut h, over_rows, 50.0, Modifiers::CTRL);
    assert_eq!(h.state().tl.scroll_y, 0.0, "not past the first row");
    h.state_mut().p.select_clips(std::slice::from_ref(&take2));
    h.run_steps(2);
    assert!(shows(h.state(), &take2), "the selected sound's row is in sight");
    // A sound scrolled out of sight is not there to be clicked: the click lands on the cues' strip.
    let hidden = h.state().clip_rect(&take1).unwrap();
    assert!(hidden.bottom() < h.state().tl.rows_rect.top());
    h.state_mut().p.select_clips(&[]);
    h.run_steps(2);
    let where_it_was = pos2(hidden.center().x, hidden.center().y.max(h.state().tl.rect.top() + 4.0));
    click(&mut h, where_it_was, Modifiers::NONE);
    assert!(h.state().p.selected_clips().is_empty());

    // Alt+scroll: taller rows (up) and lower ones (down); the plain wheel still zooms.
    wheel(&mut h, over_rows, 1.0, Modifiers::ALT);
    wheel(&mut h, over_rows, 1.0, Modifiers::ALT);
    let tall = h.state().settings.row_h;
    assert!(tall > LANE + 6.0 && h.state().tl.row_heights[0] == tall, "{tall}");
    wheel(&mut h, over_rows, -1.0, Modifiers::ALT);
    assert!(h.state().settings.row_h < tall);
    assert_eq!(h.state().p.view, [0.0, 1.0]);

    // The grip over the timeline makes it taller (the picture lower); a double-click fits it to its rows again.
    let before = h.state().tl.rect;
    let grip = pos2(before.center().x, before.top() - 5.0);
    drag(&mut h, grip, grip - vec2(0.0, 60.0), Modifiers::NONE);
    h.run_steps(2);
    let after = h.state().tl.rect;
    assert_eq!(h.state().settings.timeline_h, Some(before.height() + 60.0));
    assert_eq!((after.height(), after.bottom()), (before.height() + 60.0, before.bottom()));
    // Dragged all the way up, it stops while some of the picture is left.
    let grip = pos2(after.center().x, after.top() - 5.0);
    drag(&mut h, grip, pos2(grip.x, 20.0), Modifiers::NONE);
    h.run_steps(3);
    assert!(h.state().tl.rect.top() > 46.0 + 120.0, "{:?}", h.state().tl.rect);
    let grip = pos2(after.center().x, h.state().tl.rect.top() - 5.0);
    click(&mut h, grip, Modifiers::NONE);
    click(&mut h, grip, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(h.state().settings.timeline_h, None, "a double-click on the grip");

    // The line under the strip of cues drags to size the strip.
    let cue = h.state().tl.cue_h;
    let line = pos2(over_rows.x, h.state().tl.rows_rect.top() - 1.0);
    drag(&mut h, line, line + vec2(0.0, 30.0), Modifiers::NONE);
    h.run_steps(2);
    assert_eq!((h.state().settings.cue_h, h.state().tl.cue_h), (Some(cue + 29.0), cue + 29.0));

    // The palette: the grip over it makes the spectrogram taller.
    h.state_mut().show_palette(true);
    h.run_steps(4);
    let panel = h.state().palette.rect.expect("palette drawn");
    assert_eq!(h.state().spec_h, crate::palette::SPEC_H);
    let grip = pos2(panel.center().x, panel.top() - 5.0);
    drag(&mut h, grip, grip - vec2(0.0, 40.0), Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(h.state().settings.spec_h, crate::palette::SPEC_H + 40.0);
    assert_eq!(h.state().palette.rect.unwrap().height(), panel.height() + 40.0);
    assert!(h.state().tl.rect.bottom() < h.state().palette.rect.unwrap().top(), "the timeline moved up to make room");

    // The side panel's edge drags too, and all of it is remembered in the settings.
    let edge = pos2(1440.0 - 384.0, 450.0);
    drag(&mut h, edge, edge - vec2(96.0, 0.0), Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(h.state().settings.side_w, 480.0);
    std::thread::sleep(Duration::from_millis(400));
    h.step();
    std::thread::sleep(Duration::from_millis(300));
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(data.join("settings.json")).unwrap()).unwrap();
    assert_eq!((saved["side_w"].as_f64(), saved["spec_h"].as_f64(), saved["cue_h"].as_f64()), (Some(480.0), Some(190.0), Some((cue + 29.0) as f64)));
    assert_eq!(saved["row_h"].as_f64(), Some(h.state().settings.row_h as f64));
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn cutting_sounds_and_volume_lines() {
    use crate::model::{Mark, VolPoint};
    use egui_kittest::kittest::Queryable;
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-cut-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7927, \"auto_fade_on\": true, \"auto_fade_ms\": 12}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    // (Short steps, so that two clicks in a row are a double-click.)
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and the export's two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    h.run_steps(3);
    {
        let a = h.state_mut();
        a.history.reset(&a.p);
    }
    let key = |h: &mut Harness<'_, App>, m: Modifiers, k: Key| {
        h.key_press_modifiers(m, k);
        h.step();
    };
    let take1 = clip_id(h.state(), "Take 1");
    let take2 = clip_id(h.state(), "Take 2");
    let (start, end) = { let c = h.state().p.clip(&take1).unwrap(); (c.start_ms, c.end_ms()) };
    let (first, last) = (h.state().p.frame_of_ms(start), h.state().p.frame_of_ms(end));
    assert!(last - first >= 12, "Take 1 is long enough to cut up: frames {first} to {last}");

    // S with nothing selected says what it is for; with the playhead outside the sound, where to park.
    key(&mut h, Modifiers::NONE, Key::S);
    assert!(notice(h.state()).starts_with("Select a sound first"), "{}", notice(h.state()));
    let r = h.state().clip_rect(&take1).unwrap();
    click(&mut h, r.center(), Modifiers::NONE);
    assert_eq!(h.state().p.selected_clips(), vec![take1.clone()]);
    h.state_mut().seek_frame(last + 3);
    key(&mut h, Modifiers::NONE, Key::S);
    assert!(notice(h.state()).starts_with("The playhead is not inside"), "{}", notice(h.state()));
    assert_eq!(h.state().p.clips.len(), 2);

    // Parked inside it, S cuts it in two there. The later piece is selected; with Auto fade on,
    // both sides of the cut are faded.
    let cut = first + 4;
    h.state_mut().seek_frame(cut);
    h.step();
    key(&mut h, Modifiers::NONE, Key::S);
    let at = h.state().p.ms_of_frame(cut);
    assert_eq!(h.state().p.clips.len(), 3);
    let later = h.state().p.selected_clips();
    assert_eq!(later.len(), 1);
    let (a, b) = (h.state().p.clip(&take1).unwrap().clone(), h.state().p.clip(&later[0]).unwrap().clone());
    assert_eq!((a.start_ms, a.end_ms(), b.start_ms), (start, at, at));
    assert!((b.end_ms() - end).abs() < 1e-6 && b.name == "Take 1");
    assert_eq!((a.fade_out_ms, b.fade_in_ms), (12.0, 12.0));
    // Each piece has a block of its own, one after the other.
    h.run_steps(2);
    let (ra, rb) = (h.state().clip_rect(&take1).unwrap(), h.state().clip_rect(&later[0]).unwrap());
    assert!((ra.right() - rb.left()).abs() < 1.0 && rb.width() > 4.0, "{ra:?} {rb:?}");
    key(&mut h, Modifiers::CTRL, Key::Z);
    assert_eq!(notice(h.state()), "Undid cutting “Take 1”.");
    assert_eq!((h.state().p.clips.len(), h.state().p.clip(&take1).unwrap().end_ms(), h.state().p.clip(&take1).unwrap().fade_out_ms), (2, end, 0.0));
    key(&mut h, Modifiers::CTRL, Key::Y);
    assert_eq!(h.state().p.clips.len(), 3);

    // The inspector's button does the same, on the sound that is open.
    h.state_mut().seek_frame(cut + 4);
    h.run_steps(3);
    let split = h.get_by_label("Split here").rect().center();
    click(&mut h, split, Modifiers::NONE);
    assert_eq!(h.state().p.clips.len(), 4);
    let third = h.state().p.selected_clips()[0].clone();
    assert_eq!(h.state().p.clip(&third).unwrap().start_ms, h.state().p.ms_of_frame(cut + 4));
    // The middle piece, selected and deleted: the sound has a gap there.
    let middle = h.state().clip_rect(&later[0]).unwrap().center();
    click(&mut h, middle, Modifiers::NONE);
    key(&mut h, Modifiers::NONE, Key::Delete);
    assert!(h.state().p.clip(&later[0]).is_none() && h.state().p.clips.len() == 3);

    // In and Out over a part of a sound, Shift+Del: that part is taken out, the rest stays put.
    let (s3, e3) = { let c = h.state().p.clip(&third).unwrap(); (c.start_ms, c.end_ms()) };
    let f3 = h.state().p.frame_of_ms(s3);
    let block = h.state().clip_rect(&third).unwrap().center();
    click(&mut h, block, Modifiers::NONE);
    key(&mut h, Modifiers::SHIFT, Key::Delete);
    assert!(notice(h.state()).starts_with("Mark In and Out first"), "{}", notice(h.state()));
    h.state_mut().seek_frame(f3 + 1);
    key(&mut h, Modifiers::NONE, Key::I);
    h.state_mut().seek_frame(f3 + 2);
    key(&mut h, Modifiers::NONE, Key::O);
    let (from, to) = (h.state().p.ms_of_frame(f3 + 1), h.state().p.ms_of_frame(f3 + 3));
    assert_eq!(h.state().p.mark, Some(Mark { in_ms: Some(from), out_ms: Some(to) }));
    key(&mut h, Modifiers::SHIFT, Key::Delete);
    assert_eq!(h.state().p.clips.len(), 4);
    let pieces = h.state().p.selected_clips();
    assert_eq!(pieces.len(), 2, "what is left of it stays selected");
    let (a, b) = (h.state().p.clip(&pieces[0]).unwrap().clone(), h.state().p.clip(&pieces[1]).unwrap().clone());
    assert_eq!((a.id.as_str(), a.start_ms, a.end_ms(), b.start_ms), (third.as_str(), s3, from, to));
    assert!((b.end_ms() - e3).abs() < 1e-6);
    key(&mut h, Modifiers::CTRL, Key::Z);
    assert_eq!(h.state().p.clips.len(), 3);
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(h.state().p.mark, None);

    // Volume lines: V shows every sound's line, on rows tall enough to work on.
    let low = h.state().tl.row_heights[0];
    key(&mut h, Modifiers::NONE, Key::V);
    h.run_steps(3);
    assert!(h.state().tl.vol_mode && notice(h.state()).starts_with("Volume lines"));
    assert!(low < crate::ui_timeline::VOL_LANE && h.state().tl.row_heights[0] >= crate::ui_timeline::VOL_LANE, "{low} {:?}", h.state().tl.row_heights);
    // A click on a sound's line puts a point there, at the volume the line has: nothing is heard yet.
    let (trim_in, kept) = { let c = h.state().p.clip(&take2).unwrap(); (c.trim_in_ms, c.kept_ms()) };
    let on_line = h.state().line_pos_at(&take2, trim_in + kept * 0.5).unwrap();
    click(&mut h, on_line, Modifiers::NONE);
    let line = h.state().p.clip(&take2).unwrap().vol_line.clone();
    assert_eq!(line.len(), 1);
    assert!((line[0].ms - (trim_in + kept * 0.5)).abs() < kept * 0.01 && line[0].gain == 1.0, "{line:?}");
    assert_eq!(h.state().p.selected_clips(), vec![take2.clone()], "its sound is the selected one");
    // Dragged down and along, the sound is quieter there; the block itself has not moved.
    let (at2, was) = (h.state().p.clip(&take2).unwrap().start_ms, h.state().line_point_pos(&take2, 0).unwrap());
    drag(&mut h, was, was + vec2(12.0, 22.0), Modifiers::NONE);
    let moved = h.state().p.clip(&take2).unwrap().vol_line[0];
    assert!(moved.gain < 0.6 && moved.gain > 0.05 && moved.ms > line[0].ms, "{moved:?}");
    assert_eq!(h.state().p.clip(&take2).unwrap().start_ms, at2);
    let now = h.state().line_point_pos(&take2, 0).unwrap();
    assert!((now - (was + vec2(12.0, 22.0))).length() < 1.5, "the point is under the pointer: {now:?}");
    // That is what plays.
    let played = h.state().p.clip(&take2).unwrap().play_clip();
    assert_eq!(played.line.as_ref().map(|l| l.points.len()), Some(1));
    key(&mut h, Modifiers::CTRL, Key::Z);
    assert_eq!(notice(h.state()), "Undid shaping the volume of “Take 2”.");
    assert_eq!(h.state().p.clip(&take2).unwrap().vol_line, vec![VolPoint { ms: line[0].ms, gain: 1.0 }], "the drag is one step, the click that put the point there another");
    key(&mut h, Modifiers::CTRL, Key::Y);
    assert_eq!(h.state().p.clip(&take2).unwrap().vol_line, vec![moved]);
    // A point dragged up to about the sound's own volume is on it exactly; never above +6 dB.
    let here = h.state().line_point_pos(&take2, 0).unwrap();
    let before = h.state().line_pos_at(&take2, trim_in).unwrap().y;
    assert!((before - here.y).abs() < 0.01, "before its first point the line is level with it: {before} {here:?}");
    let block = h.state().clip_rect(&take2).unwrap();
    let own = block.top() + 3.0 + (1.0 - 0.5f32.cbrt()) * (block.height() - 6.0);
    drag(&mut h, here, pos2(here.x, own + 2.0), Modifiers::NONE);
    assert_eq!(h.state().p.clip(&take2).unwrap().vol_line[0].gain, 1.0);
    let here = h.state().line_point_pos(&take2, 0).unwrap();
    drag(&mut h, here, pos2(here.x, block.top() - 30.0), Modifiers::NONE);
    assert_eq!(h.state().p.clip(&take2).unwrap().vol_line[0].gain, 2.0);
    // A second point, earlier: the line has them in time order. A point cannot pass its neighbour.
    let early = h.state().line_pos_at(&take2, trim_in + kept * 0.2).unwrap();
    click(&mut h, early, Modifiers::NONE);
    let line = h.state().p.clip(&take2).unwrap().vol_line.clone();
    assert!(line.len() == 2 && line[0].ms < line[1].ms && (line[0].ms - (trim_in + kept * 0.2)).abs() < kept * 0.01, "{line:?}");
    let p0 = h.state().line_point_pos(&take2, 0).unwrap();
    drag(&mut h, p0, pos2(block.right() - 12.0, block.bottom() + 40.0), Modifiers::NONE);
    let line = h.state().p.clip(&take2).unwrap().vol_line.clone();
    assert_eq!((line[0].ms, line[0].gain), (line[1].ms - 1.0, 0.0), "up against the next point, and silent");
    // A double-click on a point takes it away (and does not zoom the timeline out).
    h.state_mut().p.view = [0.0, 0.9];
    h.run_steps(2);
    let p1 = h.state().line_point_pos(&take2, 1).unwrap();
    click(&mut h, p1, Modifiers::NONE);
    click(&mut h, p1, Modifiers::NONE);
    h.run_steps(2);
    let line = h.state().p.clip(&take2).unwrap().vol_line.clone();
    assert_eq!((line.len(), line[0].gain, h.state().p.view), (1, 0.0, [0.0, 0.9]), "{line:?}");
    h.state_mut().p.view = [0.0, 1.0];
    h.run_steps(2);
    // Away from the line a block still drags as a block, and its edges still trim.
    let r = h.state().clip_rect(&take1).unwrap();
    let dx = h.state().timeline_x(3.0 / 24.0) - h.state().timeline_x(0.0);
    let body = pos2(r.center().x, r.bottom() - 10.0);
    drag(&mut h, body, body + vec2(dx, 0.0), Modifiers::NONE);
    let c = h.state().p.clip(&take1).unwrap();
    assert_eq!((c.start_ms, c.vol_line.len()), (h.state().p.ms_of_frame(first + 3), 0));

    // The inspector says how many points the open sound's line has, and clears it.
    let low_on_it = h.state().clip_rect(&take2).unwrap().center() + vec2(0.0, 12.0);
    click(&mut h, low_on_it, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(h.state().p.selected_clips(), vec![take2.clone()]);
    assert!(h.query_by_label("1 point").is_some());
    let clear = h.query_all_by_label("clear").map(|n| n.rect().center()).last().unwrap();
    click(&mut h, clear, Modifiers::NONE);
    assert!(h.state().p.clip(&take2).unwrap().vol_line.is_empty());
    key(&mut h, Modifiers::CTRL, Key::Z);
    assert_eq!(h.state().p.clip(&take2).unwrap().vol_line.len(), 1);
    // The chip over the timeline puts the lines away again; the rows are as low as they were, and
    // a click where a line was does nothing to it.
    let chip = h.get_by_label("Volume lines").rect().center();
    click(&mut h, chip, Modifiers::NONE);
    h.run_steps(3);
    assert!(!h.state().tl.vol_mode);
    assert_eq!(h.state().tl.row_heights[0], low);
    let r = h.state().clip_rect(&take2).unwrap();
    click(&mut h, r.center(), Modifiers::NONE);
    assert_eq!(h.state().p.clip(&take2).unwrap().vol_line.len(), 1);
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn mix_to_wav() {
    use crate::audio::{decode::decode, mix::render_offline, AudioData};
    use egui_kittest::kittest::Queryable;
    let _one_at_a_time = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let data = std::env::temp_dir().join(format!("foleystudio-mix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.json"), "{\"link_port\": 7931}").unwrap();
    std::env::set_var("FOLEYSTUDIO_DATA_DIR", &data);
    let dir = repo("test_recordings/blender_sphere_bounce");
    let files = vec![dir.join("SphereBounceRender.mkv"), dir.join("SphereBounceRender.foleyrec.zip")];
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(move |cc| App::new(cc, files));
    wait(&mut h, "the video and the export's two sounds", |a| a.has_video() && a.p.clips.len() == 2);
    h.run_steps(3);

    // The header's button opens the choices, which stay open while they are made.
    assert_eq!(h.state().settings.mix_bits, 24);
    let open = h.get_by_label_contains("Mix to WAV").rect().center();
    click(&mut h, open, Modifiers::NONE);
    h.run_steps(3);
    assert!(h.query_by_label_contains("Save WAV").is_some());
    for (label, bits) in [("32-bit float", 32), ("16-bit", 16)] {
        let choice = h.get_by_label(label).rect().center();
        click(&mut h, choice, Modifiers::NONE);
        h.run_steps(3);
        assert_eq!(h.state().settings.mix_bits, bits);
    }
    // This video has no sound of its own to put in.
    let with_video = h.get_by_label("With the video's own sound").rect().center();
    click(&mut h, with_video, Modifiers::NONE);
    h.run_steps(3);
    assert!(!h.state().settings.mix_video_sound && h.query_by_label_contains("Save WAV").is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);

    // The file is what playback mixes: from the video's start to its end, or the last sound's.
    let read = |path: &std::path::Path| decode(&std::fs::read(path).unwrap(), "mix.wav").unwrap();
    let clips = h.state().p.play_clips();
    let end_s = clips.iter().map(|c| c.end_s()).fold(h.state().p.duration(), f64::max);
    let frames = (end_s * 48000.0).ceil() as usize;
    let channels = clips.iter().map(|c| c.audio.channel_count()).max().unwrap().min(2);
    let heard = render_offline(&clips, 0.0, frames, 48000, channels);
    let path = data.join("mix.wav");
    h.state_mut().mix_to(path.clone());
    wait(&mut h, "the mix", |a| notice(a).starts_with("Mixed "));
    let said = notice(h.state());
    assert!(said.starts_with("Mixed 2 sounds into mix.wav: ") && said.contains("48 kHz, 16-bit, peak "), "{said}");
    assert!(!h.state().mixing() && !h.state().notice.as_ref().unwrap().error);
    let mix = read(&path);
    assert_eq!((mix.rate, mix.channel_count(), mix.frames()), (48000, channels, frames));
    assert!(heard.peak_between(0.0, end_s) > 0.01, "the sounds are heard");
    for (a, b) in mix.channels.iter().zip(&heard.channels) {
        assert!(a.iter().zip(b).all(|(x, y)| (x - y.clamp(-1.0, 1.0)).abs() < 1.0 / 32000.0), "what is heard, to 16 bits");
    }

    // With the video's own sound, that is in it as well; a sound that is muted is not.
    let hum = AudioData { rate: 48000, channels: vec![vec![0.25; 48000]] };
    h.state_mut().video_audio = Some(std::sync::Arc::new(hum));
    h.state_mut().settings.mix_video_sound = true;
    h.state_mut().settings.mix_bits = 32;
    h.state_mut().p.clips[0].muted = true;
    let (left, quiet_at) = {
        let a = h.state();
        let left = a.p.play_clips();
        // Somewhere in the hum's second that no sound still playing covers, if there is one.
        let quiet_at = (0..48).map(|i| i as f64 / 48.0).find(|t| left.iter().all(|c| *t < c.start_s - 0.01 || *t > c.end_s() + 0.01));
        (left, quiet_at)
    };
    assert_eq!(left.len(), 1);
    let path2 = data.join("mix with video.wav");
    h.state_mut().mix_to(path2.clone());
    wait(&mut h, "the mix with the video's sound", |a| notice(a).contains("and the video's sound"));
    let said = notice(h.state());
    assert!(said.starts_with("Mixed 1 sound and the video's sound into mix with video.wav: ") && said.contains("32-bit float") && said.contains("1 muted sound left out."), "{said}");
    let mix = read(&path2);
    assert_eq!(mix.frames(), frames.max((left[0].end_s().max(h.state().p.duration()) * 48000.0).ceil() as usize));
    if let Some(t) = quiet_at {
        assert_eq!(mix.channels[0][(t * 48000.0) as usize], 0.25, "the hum alone at {t} s");
    }

    // Nothing that plays: nothing is written.
    h.state_mut().settings.mix_video_sound = false;
    h.state_mut().p.clips[1].muted = true;
    let path3 = data.join("nothing.wav");
    h.state_mut().mix_to(path3.clone());
    h.run_steps(3);
    assert!(notice(h.state()).contains("muted") && h.state().notice.as_ref().unwrap().error && !h.state().mixing());
    assert!(!path3.exists());
    drop(h);
    let _ = std::fs::remove_dir_all(&data);
}
