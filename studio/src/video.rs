//! The video: what ffprobe says about it, its sound track, and a frame decoder that keeps
//! a cache of decoded frames around the playhead so scrubbing and playback stay instant.
//!
//! Frames are decoded by ffmpeg into raw RGBA on a pipe. Frame N is the picture showing at
//! time (N + 0.5) / fps: ffmpeg's `fps` filter turns any stream into exactly that constant
//! frame rate, the same rule the web editor and the phone app use, so frame numbers agree.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use serde_json::Value;

use crate::audio::AudioData;

/// Frame rates a measured rate snaps to when within 2%.
const COMMON_FPS: [f64; 12] = [12.0, 15.0, 23.976, 24.0, 25.0, 29.97, 30.0, 48.0, 50.0, 59.94, 60.0, 120.0];
/// Decoded frames fit inside this box (never scaled up).
const MAX_W: u32 = 1280;
const MAX_H: u32 = 720;
/// Memory the frame cache may use.
const CACHE_BYTES: usize = 1024 * 1024 * 1024;

// ------------------------------------------------------------------ probing

/// What ffprobe says about a video.
#[derive(Clone, Debug)]
pub struct VideoInfo {
    /// Display size: after rotation and non-square pixels.
    pub width: u32,
    pub height: u32,
    /// Detected frame rate, snapped to a common rate when close to one.
    pub fps: Option<f64>,
    pub duration_s: f64,
    pub has_audio: bool,
    pub codec: String,
}

fn rational(v: Option<&Value>) -> Option<f64> {
    let s = v?.as_str()?;
    let (n, d) = s.split_once('/').unwrap_or((s, "1"));
    let (n, d) = (n.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
    (n > 0.0 && d > 0.0).then(|| n / d)
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// The measured rate snapped to a common one when within 2%, else rounded to 3 decimals.
fn snap_fps(raw: f64) -> f64 {
    let nearest = COMMON_FPS.iter().copied().fold(COMMON_FPS[0], |a, b| if (b - raw).abs() < (a - raw).abs() { b } else { a });
    if (nearest - raw).abs() / nearest < 0.02 {
        nearest
    } else {
        (raw * 1000.0).round() / 1000.0
    }
}

/// Runs ffprobe on the file and returns its JSON.
fn ffprobe_json(path: &Path) -> Result<Value, String> {
    let out = crate::ffmpeg::command("ffprobe")
        .args(["-v", "error", "-show_streams", "-show_format", "-of", "json"])
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run ffprobe ({e}). Install ffmpeg and make sure it is on the PATH."))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "ffprobe could not read that file.".into() } else { err });
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("ffprobe gave unreadable output: {e}"))
}

/// The first real video stream (not cover art).
fn video_stream(json: &Value) -> Option<&Value> {
    json["streams"].as_array()?.iter().find(|s| {
        s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64().unwrap_or(0) == 0
    })
}

pub fn probe(path: &Path) -> Result<VideoInfo, String> {
    let json = ffprobe_json(path)?;
    let v = video_stream(&json).ok_or("That file has no video.")?;
    let streams = json["streams"].as_array().cloned().unwrap_or_default();
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");

    let mut width = v["width"].as_u64().unwrap_or(0) as f64;
    let height = v["height"].as_u64().unwrap_or(0) as f64;
    // Non-square pixels: the picture is shown wider or narrower than it is stored.
    if let Some(sar) = v["sample_aspect_ratio"].as_str().and_then(|s| rational(Some(&Value::String(s.replace(':', "/"))))) {
        if (sar - 1.0).abs() > 1e-3 {
            width *= sar;
        }
    }
    // Phones store portrait video as landscape plus a rotation; ffmpeg turns it upright.
    let rotation = v["side_data_list"]
        .as_array()
        .and_then(|l| l.iter().find_map(|d| number(d.get("rotation"))))
        .or_else(|| number(v["tags"].get("rotate")))
        .unwrap_or(0.0);
    let quarter = ((rotation / 90.0).round() as i64).rem_euclid(2) == 1;
    let (width, height) = if quarter { (height, width) } else { (width, height) };

    let fps = rational(v.get("avg_frame_rate")).or_else(|| rational(v.get("r_frame_rate"))).filter(|f| *f >= 1.0 && *f <= 480.0).map(snap_fps);
    let duration_s = number(json["format"].get("duration")).or_else(|| number(v.get("duration"))).unwrap_or(0.0);
    Ok(VideoInfo {
        width: width.round() as u32,
        height: height.round() as u32,
        fps,
        duration_s,
        has_audio,
        codec: v["codec_name"].as_str().unwrap_or("").to_string(),
    })
}

// ------------------------------------------------------------------ the sound track

/// The whole first audio track at 48 kHz (stereo, or mono for a mono source), or `None` if
/// the video has no sound.
pub fn extract_audio(path: &Path) -> Result<Option<AudioData>, String> {
    let json = ffprobe_json(path)?;
    let Some(a) = json["streams"].as_array().and_then(|l| l.iter().find(|s| s["codec_type"] == "audio")) else {
        return Ok(None);
    };
    let channels: usize = if a["channels"].as_u64() == Some(1) { 1 } else { 2 };
    let out = crate::ffmpeg::command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", &channels.to_string(), "-ar", "48000", "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run ffmpeg ({e})."))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let frames = out.stdout.len() / (4 * channels);
    let mut planes = vec![Vec::with_capacity(frames); channels];
    for (i, chunk) in out.stdout.chunks_exact(4).take(frames * channels).enumerate() {
        planes[i % channels].push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(Some(AudioData { rate: 48000, channels: planes }))
}

// ------------------------------------------------------------------ frames

/// One decoded picture, RGBA, `width * height * 4` bytes.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Size frames are decoded at: the display size fitted inside MAX_W × MAX_H, never larger,
/// in even numbers (some pixel formats need that).
fn output_size(info: &VideoInfo) -> (u32, u32) {
    let (w, h) = (info.width.max(2) as f64, info.height.max(2) as f64);
    let s = (MAX_W as f64 / w).min(MAX_H as f64 / h).min(1.0);
    let even = |v: f64| ((v * s / 2.0).round() as u32 * 2).max(2);
    (even(w), even(h))
}

/// What the UI and the worker share.
struct State {
    /// The frame wanted now, and whether the video is playing.
    want: i64,
    playing: bool,
    /// The previous request, to tell scrubbing backwards from forwards.
    prev_want: i64,
    fps: f64,
    /// Bumped when the frame numbering changes (a new fps): the running decode is stale.
    generation: u64,
    cache: BTreeMap<i64, Arc<Frame>>,
    bytes: usize,
    /// First frame number that does not exist (estimated from the duration, then learned
    /// at the end of the stream).
    end: i64,
    duration_s: f64,
    error: Option<String>,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// Decodes frames in the background around the frame asked for. See the module docs.
pub struct VideoPlayer {
    shared: Arc<Shared>,
}

impl VideoPlayer {
    pub fn open(path: &Path, info: &VideoInfo, fps: f64, repaint: Arc<dyn Fn() + Send + Sync>) -> VideoPlayer {
        let (w, h) = output_size(info);
        let fps = if fps > 0.0 { fps } else { 24.0 };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                want: 0,
                playing: false,
                prev_want: 0,
                fps,
                generation: 0,
                cache: BTreeMap::new(),
                bytes: 0,
                end: end_frame(info.duration_s, fps),
                duration_s: info.duration_s,
                error: None,
                stop: false,
            }),
            wake: Condvar::new(),
        });
        let worker = Worker {
            shared: shared.clone(),
            path: path.to_path_buf(),
            width: w as usize,
            height: h as usize,
            repaint,
            proc: None,
        };
        // If the thread cannot start, frames simply never arrive; error() says why.
        if let Err(e) = std::thread::Builder::new().name("video-decoder".into()).spawn(move || worker.run()) {
            shared.state.lock().error = Some(format!("Could not start the video decoder: {e}"));
        }
        VideoPlayer { shared }
    }

    /// The project's frame rate changed: frames are numbered differently, so start over.
    pub fn set_fps(&self, fps: f64) {
        if !(fps > 0.0) {
            return;
        }
        let mut s = self.shared.state.lock();
        if (s.fps - fps).abs() < 1e-9 {
            return;
        }
        s.fps = fps;
        s.generation += 1;
        s.cache.clear();
        s.bytes = 0;
        s.end = end_frame(s.duration_s, fps);
        drop(s);
        self.shared.wake.notify_all();
    }

    /// The frame wanted now. The newest request always wins.
    pub fn request(&self, frame: i64, playing: bool) {
        let mut s = self.shared.state.lock();
        let frame = frame.max(0);
        if s.want == frame && s.playing == playing {
            return;
        }
        s.prev_want = s.want;
        s.want = frame;
        s.playing = playing;
        drop(s);
        self.shared.wake.notify_all();
    }

    /// The frame, if it is decoded.
    pub fn get(&self, frame: i64) -> Option<Arc<Frame>> {
        self.shared.state.lock().cache.get(&frame).cloned()
    }

    /// The nearest decoded frame at or before `frame`, no more than `within` frames back.
    pub fn latest_at_or_before(&self, frame: i64, within: i64) -> Option<(i64, Arc<Frame>)> {
        let s = self.shared.state.lock();
        s.cache.range(frame - within.max(0)..=frame).next_back().map(|(k, f)| (*k, f.clone()))
    }

    /// The last thing ffmpeg complained about, if decoding failed.
    pub fn error(&self) -> Option<String> {
        self.shared.state.lock().error.clone()
    }
}

impl Drop for VideoPlayer {
    /// Tells the worker to stop. It is not waited for (it may be in the middle of reading a
    /// frame): it ends on its own at its next check and kills its ffmpeg on the way out.
    fn drop(&mut self) {
        self.shared.state.lock().stop = true;
        self.shared.wake.notify_all();
    }
}

/// A frame past the end, worked out from the duration (corrected when ffmpeg reaches the end).
fn end_frame(duration_s: f64, fps: f64) -> i64 {
    if duration_s > 0.0 {
        // One extra: the real end comes from the stream itself.
        (duration_s * fps).ceil() as i64 + 1
    } else {
        i64::MAX
    }
}

/// A running ffmpeg, writing frames `next`, `next + 1`, ... to its stdout.
struct Proc {
    child: Child,
    out: ChildStdout,
    next: i64,
    /// Until the first frame is read: where showinfo says it really is (normally `next`).
    first_slot: Option<crossbeam_channel::Receiver<i64>>,
    generation: u64,
    stderr: Arc<Mutex<String>>,
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Worker {
    shared: Arc<Shared>,
    path: PathBuf,
    width: usize,
    height: usize,
    repaint: Arc<dyn Fn() + Send + Sync>,
    proc: Option<Proc>,
}

/// What the worker decides to do next.
enum Job {
    Idle,
    /// Decode frame `target` (and on from there), starting a new ffmpeg at `start` if the
    /// running one will not reach it soon.
    Decode { target: i64, start: i64, reuse_within: i64, fps: f64, generation: u64 },
}

impl Worker {
    fn run(mut self) {
        loop {
            let job = {
                let mut s = self.shared.state.lock();
                loop {
                    if s.stop {
                        return;
                    }
                    match self.plan(&s) {
                        Job::Idle => {
                            // Nothing missing: wait for a new request.
                            self.shared.wake.wait_for(&mut s, Duration::from_millis(250));
                        }
                        job => break job,
                    }
                }
            };
            let Job::Decode { target, start, reuse_within, fps, generation } = job else { continue };
            let usable = self.proc.as_ref().is_some_and(|p| {
                p.generation == generation && p.next <= target && target - p.next <= reuse_within
            });
            if !usable {
                self.proc = None;
                match self.spawn(start, fps, generation) {
                    Ok(p) => self.proc = Some(p),
                    Err(e) => {
                        let mut s = self.shared.state.lock();
                        s.error = Some(e);
                        // Do not spin on a decoder that cannot start: wait for the next request.
                        let want = s.want;
                        while !s.stop && s.want == want && s.generation == generation {
                            self.shared.wake.wait_for(&mut s, Duration::from_millis(500));
                        }
                        continue;
                    }
                }
            }
            self.read_one();
        }
    }

    /// The first frame that should be decoded but is not, and where to start ffmpeg for it.
    fn plan(&self, s: &State) -> Job {
        let fps = s.fps;
        let want = s.want.min((s.end - 1).max(0));
        // While playing keep a second ahead; while parked, a short run ahead so stepping
        // forward is instant.
        let ahead = if s.playing { fps.ceil() as i64 } else { (fps / 2.0).ceil() as i64 };
        let last = (want + ahead).min(s.end - 1);
        let Some(target) = (want..=last).find(|f| !s.cache.contains_key(f)) else {
            return Job::Idle;
        };
        // Scrubbing backwards: start a little earlier, so the next steps back are cached too.
        let back = if !s.playing && s.want < s.prev_want && target == want {
            ((fps / 4.0).round() as i64).clamp(0, 15)
        } else {
            0
        };
        let mut start = (target - back).max(0);
        // No point decoding frames we already have before the target.
        while start < target && s.cache.contains_key(&start) {
            start += 1;
        }
        // A running ffmpeg is kept if it gets to the target soon: cheaper than seeking again.
        let reuse_within = if s.playing { (fps * 2.0).ceil() as i64 } else { (fps / 3.0).ceil().max(8.0) as i64 };
        Job::Decode { target, start, reuse_within, fps, generation: s.generation }
    }

    fn spawn(&self, start: i64, fps: f64, generation: u64) -> Result<Proc, String> {
        // Seek half a frame before frame `start`. After `-ss`, timestamps count from the seek
        // point; `setpts` puts the video's own timeline back, so the `fps` filter's grid is
        // the same as in a decode from the very start, even for variable frame rate video
        // (phones). Without that the grid follows the seek point and can be off by one.
        let seek = ((start as f64 - 0.5) / fps).max(0.0);
        let mut cmd = crate::ffmpeg::command("ffmpeg");
        // `level+info` tags each line, so errors can be told from the showinfo lines.
        cmd.args(["-hide_banner", "-loglevel", "level+info", "-nostdin"]);
        if seek > 0.0 {
            cmd.args(["-ss", &format!("{seek:.6}")]);
        }
        cmd.arg("-i")
            .arg(&self.path)
            .args(["-map", "0:v:0", "-an", "-sn", "-dn", "-vf"])
            // showinfo reports each frame's slot (its pts, in frames) before it is written.
            .arg(format!("setpts=PTS+{seek:.6}/TB,fps={fps},showinfo,scale={}:{}:flags=bilinear", self.width, self.height))
            // The filter already made the frame rate constant; ffmpeg must not pad or drop more
            // (it would repeat the last frame to fill out the stream's duration).
            .args(["-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("Could not run ffmpeg ({e}). Install ffmpeg and make sure it is on the PATH."))?;
        let out = child.stdout.take().ok_or("ffmpeg gave no output")?;
        // Read stderr in the background: the first frame's slot, and any errors for error().
        let stderr = Arc::new(Mutex::new(String::new()));
        let (slot_tx, slot_rx) = crossbeam_channel::bounded(1);
        if let Some(err) = child.stderr.take() {
            let keep = stderr.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                let mut first = true;
                for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                    if line.contains("Parsed_showinfo") {
                        if first {
                            if let Some(slot) = showinfo_pts(&line) {
                                first = false;
                                let _ = slot_tx.send(slot);
                            }
                        }
                    } else if line.starts_with("[error]") || line.starts_with("[fatal]") || line.starts_with("[panic]") {
                        let mut k = keep.lock();
                        if !k.is_empty() {
                            k.push('\n');
                        }
                        k.push_str(line.splitn(2, "] ").nth(1).unwrap_or(&line));
                    }
                }
            });
        }
        Ok(Proc { child, out, next: start, first_slot: Some(slot_rx), generation, stderr })
    }

    /// Reads the next frame from the running ffmpeg into the cache.
    fn read_one(&mut self) {
        let Some(p) = self.proc.as_mut() else { return };
        let mut rgba = vec![0u8; self.width * self.height * 4];
        if p.out.read_exact(&mut rgba).is_err() {
            // End of the stream (or ffmpeg failed): no frames from here on.
            let p = self.proc.take().unwrap();
            let (next, generation) = (p.next, p.generation);
            let stderr = p.stderr.clone();
            drop(p); // waits for ffmpeg to exit, so stderr is complete
            std::thread::sleep(Duration::from_millis(5));
            let message = stderr.lock().clone();
            let mut s = self.shared.state.lock();
            if s.generation == generation {
                if next == 0 {
                    // Nothing at all from the very start: the file itself cannot be decoded.
                    s.error = Some(if message.is_empty() { "ffmpeg could not decode this video.".into() } else { message });
                    s.end = 0; // nothing to ask for until the frame rate changes
                } else {
                    // The stream ended here: frames from `next` on do not exist. (A seek past
                    // the end gives nothing at all, which marks the end there.)
                    s.end = s.end.min(next);
                    if !message.is_empty() {
                        s.error = Some(message);
                    }
                }
            }
            drop(s);
            (self.repaint)();
            return;
        }
        // The first frame's number comes from showinfo, in case the seek landed elsewhere (a
        // gap in a variable frame rate video); after that frames are consecutive.
        if let Some(rx) = p.first_slot.take() {
            if let Ok(slot) = rx.recv_timeout(Duration::from_secs(2)) {
                p.next = slot;
            }
        }
        let n = p.next;
        p.next += 1;
        let generation = p.generation;
        let frame = Arc::new(Frame { width: self.width, height: self.height, rgba });
        let mut s = self.shared.state.lock();
        if s.generation != generation {
            return;
        }
        s.error = None;
        let size = frame.rgba.len();
        if s.cache.insert(n, frame).is_none() {
            s.bytes += size;
        }
        evict(&mut s);
        let fps = s.fps;
        let near = n <= s.want && s.want - n <= (fps * 2.0) as i64 || n == s.want || s.playing;
        drop(s);
        if near {
            (self.repaint)();
        }
    }
}

/// The `pts:` of a showinfo line: with the fps filter's time base, the frame's slot number.
fn showinfo_pts(line: &str) -> Option<i64> {
    let rest = &line[line.find(" pts:")? + 5..];
    rest.split_whitespace().next()?.parse().ok()
}

/// Drops the frames farthest from the frame wanted until the cache fits its budget, keeping
/// the run just ahead of it.
fn evict(s: &mut State) {
    let keep_to = s.want + (s.fps * 2.0).ceil() as i64;
    while s.bytes > CACHE_BYTES && s.cache.len() > 1 {
        let (&first, _) = s.cache.first_key_value().unwrap();
        let (&last, _) = s.cache.last_key_value().unwrap();
        let victim = if last > keep_to && (last - s.want) >= (s.want - first) { last } else { first };
        if victim >= s.want && victim <= keep_to {
            break;
        }
        if let Some(f) = s.cache.remove(&victim) {
            s.bytes -= f.rgba.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_common_rates() {
        assert_eq!(snap_fps(6075000.0 / 203413.0), 29.97);
        assert_eq!(snap_fps(24000.0 / 1001.0), 23.976);
        assert_eq!(snap_fps(60.0), 60.0);
        assert_eq!(snap_fps(37.1234), 37.123);
    }

    #[test]
    fn reads_showinfo_slot() {
        let line = "[info] [Parsed_showinfo_2 @ 0000] n:   0 pts:     23 pts_time:0.767434 duration: 1";
        assert_eq!(showinfo_pts(line), Some(23));
    }

    #[test]
    fn output_fits_the_box() {
        let info = |w, h| VideoInfo { width: w, height: h, fps: None, duration_s: 1.0, has_audio: false, codec: String::new() };
        assert_eq!(output_size(&info(1920, 1080)), (1280, 720));
        assert_eq!(output_size(&info(1080, 1920)), (406, 720));
        assert_eq!(output_size(&info(256, 256)), (256, 256));
    }
}
