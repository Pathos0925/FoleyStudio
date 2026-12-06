//! The playback engine: the sound card's clock drives the video position.
//!
//! The audio callback owns the mixer. The UI talks to it through a channel (drained at the
//! start of each callback) and reads back what it publishes (position, playing) under a
//! mutex the callback only ever `try_lock`s, so the callback never waits. Every transport
//! change carries a sequence number: what the callback publishes only counts once it has
//! seen the latest change, so `play(t)` followed by `position()` gives `t`, and after
//! `pause()` the position stays exactly where it was paused.
//!
//! Without a sound card (or when it goes away) a silent clock thread runs the same mixer in
//! real time, so playback still moves.

use super::mix::mix_into;
use super::{AudioData, PlayClip};
use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

enum Cmd {
    Clips(Arc<Vec<PlayClip>>),
    VideoAudio(Option<Arc<AudioData>>),
    Transport { seq: u64, playing: bool, pos: f64, rate: f64, stop_at: f64 },
    PreviewClip(Option<PlayClip>),
    Preview { seq: u64, clip: Option<PlayClip> },
    PreviewGain(f32),
    Scrub { audio: Arc<AudioData>, at: f64, gain: f32 },
    ScrubEnd,
}

/// Sliding over a recording by hand is heard as short grains of it, each from where the hand is
/// then and at the recording's own pitch (so a sound stays recognisable however fast the hand
/// moves, and backwards too). A grain lasts this long if the hand stops...
const GRAIN_S: f64 = 0.16;
/// ...and gives way to the next no sooner than this, so sliding is heard as sound, not as a buzz.
const GRAIN_HOP_S: f64 = 0.04;
/// Grains fade in and out, and into each other, over this long.
const GRAIN_FADE_S: f64 = 0.012;

/// Things the callback hands to the housekeeping thread: buffers to free (never freed in the
/// callback) and requests to repaint the UI.
enum Chore {
    Clips(#[allow(dead_code)] Arc<Vec<PlayClip>>),
    Audio(#[allow(dead_code)] Option<Arc<AudioData>>),
    Clip(#[allow(dead_code)] Option<PlayClip>),
    Repaint,
}

/// What the UI reads. Written by the UI on every transport change, and by the callback once
/// per block (only when it has caught up with the UI's last change).
struct Published {
    seq: u64,
    playing: bool,
    /// Video time at the start of the last block rendered (or as set by the UI).
    pos: f64,
    rate: f64,
    stop_at: f64,
    /// When `pos` was true, and how long a block lasts: the position moves on smoothly
    /// between blocks, up to one block ahead.
    stamp: Instant,
    block_s: f64,
    preview_seq: u64,
    /// Recording time of the standalone preview at `stamp`, if one is playing.
    preview_pos: Option<f64>,
    preview_end: f64,
    /// The last position handed out while playing, so it never steps back between blocks.
    shown: f64,
}

impl Published {
    fn ahead(&self) -> f64 {
        self.stamp.elapsed().as_secs_f64().min(self.block_s.max(0.002) * 1.5)
    }
    fn position(&self) -> f64 {
        if self.playing {
            (self.pos + self.ahead() * self.rate).min(self.stop_at)
        } else {
            self.pos
        }
    }
}

struct Standalone {
    clip: PlayClip,
    /// Seconds played so far.
    t: f64,
}

/// A recording being slid over by hand (see `GRAIN_S`).
struct Scrub {
    audio: Arc<AudioData>,
    gain: f32,
    /// Where the hand is, in recording seconds, and whether it has moved since the last grain began.
    target: f64,
    moved: bool,
    /// The grain sounding, and the one before it fading out under it.
    grains: [Option<Standalone>; 2],
    /// The hand let go: what sounds is played out, then this is done.
    ending: bool,
}

impl Scrub {
    fn mix(&mut self, out: &mut [f32], channels: usize, rate_hz: u32, block_s: f64) {
        let ready = self.grains[0].as_ref().is_none_or(|g| g.t >= GRAIN_HOP_S);
        if self.moved && ready {
            self.moved = false;
            let mut old = self.grains[0].take();
            if let Some(g) = &mut old {
                // It gives way to the new grain: faded out from here, unless it is ending already.
                if g.t < g.clip.kept_s - GRAIN_FADE_S {
                    g.clip.kept_s = g.t + GRAIN_FADE_S;
                }
            }
            self.grains[1] = old; // (the one before that has ended: a hop is longer than a fade)
            let clip = PlayClip { audio: self.audio.clone(), start_s: 0.0, head_s: self.target.max(0.0), kept_s: GRAIN_S, pitch: 1.0, gain: self.gain, fade_in_s: GRAIN_FADE_S, fade_out_s: GRAIN_FADE_S };
            self.grains[0] = Some(Standalone { clip, t: 0.0 });
        }
        for slot in &mut self.grains {
            let Some(g) = slot else { continue };
            g.clip.gain = self.gain;
            mix_into(std::slice::from_ref(&g.clip), out, channels, rate_hz, g.t, 1.0);
            g.t += block_s;
            if g.t >= g.clip.end_s() {
                *slot = None; // (not the last holder of the audio: nothing is freed here)
            }
        }
    }
    fn done(&self) -> bool {
        self.ending && !self.moved && self.grains.iter().all(Option::is_none)
    }
}

struct Mixer {
    rx: Receiver<Cmd>,
    chores: Sender<Chore>,
    published: Arc<Mutex<Published>>,
    clips: Arc<Vec<PlayClip>>,
    video: Vec<PlayClip>,
    preview_clip: Option<PlayClip>,
    standalone: Option<Standalone>,
    scrub: Option<Scrub>,
    preview_gain: f32,
    seq: u64,
    preview_seq: u64,
    playing: bool,
    pos: f64,
    rate: f64,
    stop_at: f64,
}

impl Mixer {
    fn apply(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Clips(c) => {
                let old = std::mem::replace(&mut self.clips, c);
                let _ = self.chores.send(Chore::Clips(old));
            }
            Cmd::VideoAudio(a) => {
                let old = self.video.pop().map(|c| c.audio);
                self.video = a
                    .map(|audio| {
                        let kept_s = audio.duration_s();
                        vec![PlayClip { audio, start_s: 0.0, head_s: 0.0, kept_s, pitch: 1.0, gain: 1.0, fade_in_s: 0.0, fade_out_s: 0.0 }]
                    })
                    .unwrap_or_default();
                let _ = self.chores.send(Chore::Audio(old));
            }
            Cmd::Transport { seq, playing, pos, rate, stop_at } => {
                self.seq = seq;
                self.playing = playing;
                self.pos = pos;
                self.rate = rate;
                self.stop_at = stop_at;
            }
            Cmd::PreviewClip(mut c) => {
                if let Some(c) = &mut c {
                    c.gain = self.preview_gain;
                }
                let old = std::mem::replace(&mut self.preview_clip, c);
                let _ = self.chores.send(Chore::Clip(old));
            }
            Cmd::Preview { seq, clip } => {
                self.preview_seq = seq;
                if let Some(c) = &clip {
                    self.preview_gain = c.gain;
                }
                let old = std::mem::replace(&mut self.standalone, clip.map(|clip| Standalone { clip, t: 0.0 }));
                let _ = self.chores.send(Chore::Clip(old.map(|s| s.clip)));
            }
            Cmd::PreviewGain(g) => {
                self.preview_gain = g;
                if let Some(c) = &mut self.preview_clip {
                    c.gain = g;
                }
                if let Some(s) = &mut self.standalone {
                    s.clip.gain = g;
                }
            }
            Cmd::Scrub { audio, at, gain } => match &mut self.scrub {
                Some(s) if Arc::ptr_eq(&s.audio, &audio) => {
                    s.gain = gain;
                    s.moved |= s.ending || at != s.target;
                    s.target = at;
                    s.ending = false;
                }
                _ => {
                    let old = self.scrub.replace(Scrub { audio, gain, target: at, moved: true, grains: [None, None], ending: false });
                    let _ = self.chores.send(Chore::Audio(old.map(|s| s.audio)));
                }
            },
            Cmd::ScrubEnd => {
                if let Some(s) = &mut self.scrub {
                    s.ending = true; // (a grain still owed for its last move is played first)
                }
            }
        }
    }

    /// Fills interleaved `out` with the next block.
    fn render(&mut self, out: &mut [f32], channels: usize, rate_hz: u32) {
        while let Ok(cmd) = self.rx.try_recv() {
            self.apply(cmd);
        }
        out.fill(0.0);
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let block_s = frames as f64 / rate_hz.max(1) as f64;
        let block_start = self.pos;
        let mut stopped = false;
        if self.playing {
            let dv = self.rate / rate_hz.max(1) as f64;
            let left = ((self.stop_at - self.pos) / dv).ceil().max(0.0);
            let n = if left < frames as f64 { left as usize } else { frames };
            let part = &mut out[..n * channels];
            mix_into(&self.clips, part, channels, rate_hz, self.pos, self.rate);
            mix_into(&self.video, part, channels, rate_hz, self.pos, self.rate);
            if let Some(c) = &self.preview_clip {
                mix_into(std::slice::from_ref(c), part, channels, rate_hz, self.pos, self.rate);
            }
            self.pos += n as f64 * dv;
            if n < frames || self.pos >= self.stop_at {
                self.pos = self.stop_at;
                self.playing = false;
                stopped = true;
            }
        }
        let mut preview_ended = false;
        if let Some(s) = &mut self.standalone {
            mix_into(std::slice::from_ref(&s.clip), out, channels, rate_hz, s.t, 1.0);
            s.t += block_s;
            if s.t >= s.clip.end_s() {
                preview_ended = true;
            }
        }
        let preview_at = self.standalone.as_ref().map(|s| s.clip.head_s + (s.t - block_s).max(0.0));
        if preview_ended {
            let old = self.standalone.take();
            let _ = self.chores.send(Chore::Clip(old.map(|s| s.clip)));
        }
        if let Some(s) = &mut self.scrub {
            s.mix(out, channels, rate_hz, block_s);
            if s.done() {
                let old = self.scrub.take();
                let _ = self.chores.send(Chore::Audio(old.map(|s| s.audio)));
            }
        }
        if let Some(mut p) = self.published.try_lock() {
            // Only once the callback has seen the UI's latest change does what it says count;
            // until then the UI's own value stands. (If the lock is busy, the next block publishes.)
            let transport = p.seq == self.seq;
            if transport {
                p.playing = self.playing;
                p.pos = if self.playing { block_start } else { self.pos };
                p.rate = self.rate;
            }
            if p.preview_seq == self.preview_seq {
                p.preview_pos = if preview_ended { None } else { preview_at };
            }
            if transport || p.playing || p.preview_pos.is_some() {
                p.stamp = Instant::now();
                p.block_s = block_s;
            }
        }
        if stopped || preview_ended {
            let _ = self.chores.send(Chore::Repaint);
        }
    }
}

/// The playback engine. Cheap to call from the UI thread; nothing here waits on the sound card.
pub struct Engine {
    tx: Sender<Cmd>,
    published: Arc<Mutex<Published>>,
    device: Arc<Mutex<String>>,
}

impl Engine {
    /// Starts the engine on the default output device (or a silent clock without one).
    pub fn start(repaint: Arc<dyn Fn() + Send + Sync>) -> Engine {
        let (tx, rx) = unbounded();
        let (chore_tx, chore_rx) = unbounded::<Chore>();
        let published = Arc::new(Mutex::new(Published {
            seq: 0,
            playing: false,
            pos: 0.0,
            rate: 1.0,
            stop_at: f64::INFINITY,
            stamp: Instant::now(),
            block_s: 0.01,
            preview_seq: 0,
            preview_pos: None,
            preview_end: 0.0,
            shown: 0.0,
        }));
        std::thread::Builder::new()
            .name("audio-housekeeping".into())
            .spawn(move || {
                for chore in chore_rx {
                    if let Chore::Repaint = chore {
                        repaint();
                    }
                    // Anything else is simply dropped here, off the audio thread.
                }
            })
            .expect("spawn housekeeping thread");
        let mixer = Arc::new(Mutex::new(Mixer {
            rx,
            chores: chore_tx,
            published: published.clone(),
            clips: Arc::new(Vec::new()),
            video: Vec::new(),
            preview_clip: None,
            standalone: None,
            scrub: None,
            preview_gain: 1.0,
            seq: 0,
            preview_seq: 0,
            playing: false,
            pos: 0.0,
            rate: 1.0,
            stop_at: f64::INFINITY,
        }));
        let device = Arc::new(Mutex::new(String::from("starting")));
        let dev = device.clone();
        std::thread::Builder::new()
            .name("audio-output".into())
            .spawn(move || output_thread(mixer, dev))
            .expect("spawn audio thread");
        Engine { tx, published, device }
    }

    /// The sound card in use, or why there is none.
    pub fn device_info(&self) -> String {
        self.device.lock().clone()
    }

    pub fn set_clips(&self, clips: Arc<Vec<PlayClip>>) {
        let _ = self.tx.send(Cmd::Clips(clips));
    }

    pub fn set_video_audio(&self, audio: Option<Arc<AudioData>>) {
        let _ = self.tx.send(Cmd::VideoAudio(audio));
    }

    /// Changes the transport; `f` gets the current state and returns (playing, pos, rate, stop_at).
    fn transport(&self, f: impl FnOnce(&Published) -> (bool, f64, f64, f64)) {
        let mut p = self.published.lock();
        let (playing, pos, rate, stop_at) = f(&p);
        p.seq += 1;
        p.playing = playing;
        p.pos = pos;
        p.rate = rate;
        p.stop_at = stop_at;
        p.stamp = Instant::now();
        p.shown = pos;
        let _ = self.tx.send(Cmd::Transport { seq: p.seq, playing, pos, rate, stop_at });
    }

    /// Plays from video time `at_s` at speed `rate`, stopping by itself at `stop_at_s`.
    pub fn play(&self, at_s: f64, rate: f64, stop_at_s: f64) {
        let rate = if rate > 0.0 { rate } else { 1.0 };
        self.transport(|_| (at_s < stop_at_s, at_s.min(stop_at_s), rate, stop_at_s));
    }

    pub fn pause(&self) {
        self.transport(|p| (false, p.position(), p.rate, p.stop_at));
    }

    /// Moves to video time `at_s`, playing on from there if playing.
    pub fn seek(&self, at_s: f64) {
        self.transport(|p| (p.playing && at_s < p.stop_at, at_s, p.rate, p.stop_at));
    }

    pub fn set_rate(&self, rate: f64) {
        let rate = if rate > 0.0 { rate } else { 1.0 };
        self.transport(|p| (p.playing, p.position(), rate, p.stop_at));
    }

    /// The current video time in seconds.
    pub fn position(&self) -> f64 {
        let mut p = self.published.lock();
        let v = p.position();
        if !p.playing {
            return v;
        }
        let v = v.max(p.shown).min(p.stop_at);
        p.shown = v;
        v
    }

    pub fn is_playing(&self) -> bool {
        self.published.lock().playing
    }

    /// An extra clip played against video time (the palette's "preview with video").
    pub fn set_preview_clip(&self, clip: Option<PlayClip>) {
        let _ = self.tx.send(Cmd::PreviewClip(clip));
    }

    /// Plays `from_s`..`to_s` of a recording on its own, at normal speed.
    pub fn preview(&self, audio: Arc<AudioData>, from_s: f64, to_s: f64, gain: f32) {
        let from_s = from_s.max(0.0);
        let to_s = to_s.min(audio.duration_s()).max(from_s);
        let clip = PlayClip { audio, start_s: 0.0, head_s: from_s, kept_s: to_s - from_s, pitch: 1.0, gain, fade_in_s: 0.0, fade_out_s: 0.0 };
        let mut p = self.published.lock();
        p.preview_seq += 1;
        p.preview_pos = Some(from_s);
        p.preview_end = to_s;
        p.stamp = Instant::now();
        let _ = self.tx.send(Cmd::Preview { seq: p.preview_seq, clip: Some(clip) });
    }

    pub fn set_preview_gain(&self, gain: f32) {
        let _ = self.tx.send(Cmd::PreviewGain(gain));
    }

    pub fn stop_preview(&self) {
        let mut p = self.published.lock();
        p.preview_seq += 1;
        p.preview_pos = None;
        let _ = self.tx.send(Cmd::Preview { seq: p.preview_seq, clip: None });
        let _ = self.tx.send(Cmd::PreviewClip(None));
    }

    /// Recording seconds now playing in the standalone preview; `None` once it has ended or stopped.
    pub fn preview_position(&self) -> Option<f64> {
        let p = self.published.lock();
        p.preview_pos.map(|t| (t + p.ahead()).min(p.preview_end))
    }

    /// A hand sliding over a recording is at `at_s` now: a short bit of it from there is heard.
    /// Call it again as the hand moves, and `end_scrub` when it lets go.
    pub fn scrub(&self, audio: Arc<AudioData>, at_s: f64, gain: f32) {
        let _ = self.tx.send(Cmd::Scrub { audio, at: at_s, gain });
    }

    pub fn end_scrub(&self) {
        let _ = self.tx.send(Cmd::ScrubEnd);
    }
}

/// Keeps a sound card stream running; while there is none, runs the silent clock and tries
/// again every couple of seconds.
fn output_thread(mixer: Arc<Mutex<Mixer>>, device: Arc<Mutex<String>>) {
    loop {
        let failed = Arc::new(AtomicBool::new(false));
        match open_stream(mixer.clone(), failed.clone()) {
            Ok((stream, name)) => {
                *device.lock() = name;
                while !failed.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                drop(stream);
                *device.lock() = "sound output lost: silent clock".into();
            }
            Err(e) => *device.lock() = format!("no sound output ({e}): silent clock"),
        }
        silent_clock(&mixer, Duration::from_secs(2));
    }
}

/// Runs the mixer in real time without a sound card, for `how_long`.
fn silent_clock(mixer: &Mutex<Mixer>, how_long: Duration) {
    const RATE: u32 = 48_000;
    let begun = Instant::now();
    let mut last = begun;
    let mut buf = Vec::new();
    let mut carry = 0f64;
    while begun.elapsed() < how_long {
        std::thread::sleep(Duration::from_millis(5));
        let now = Instant::now();
        carry += now.duration_since(last).as_secs_f64() * RATE as f64;
        last = now;
        let frames = carry.floor() as usize;
        carry -= frames as f64;
        buf.resize(frames * 2, 0.0);
        mixer.lock().render(&mut buf, 2, RATE);
    }
}

fn open_stream(mixer: Arc<Mutex<Mixer>>, failed: Arc<AtomicBool>) -> Result<(cpal::Stream, String), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no output device")?;
    let name = device.name().unwrap_or_else(|_| "sound output".into());
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let base: cpal::StreamConfig = supported.config();
    // A small buffer keeps the picture and the sound in step and changes heard at once.
    let mut configs = Vec::new();
    if let cpal::SupportedBufferSize::Range { min, max } = supported.buffer_size() {
        let want = 512u32.clamp(*min, *max);
        configs.push(cpal::StreamConfig { buffer_size: cpal::BufferSize::Fixed(want), ..base.clone() });
    }
    configs.push(base);
    let mut last_err = String::new();
    for config in configs {
        let built = match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config, mixer.clone(), failed.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, mixer.clone(), failed.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, mixer.clone(), failed.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, &config, mixer.clone(), failed.clone()),
            other => Err(format!("unsupported sample format {other:?}")),
        };
        match built {
            Ok(stream) => {
                stream.play().map_err(|e| e.to_string())?;
                return Ok((stream, format!("{name} ({} Hz)", config.sample_rate.0)));
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn build<T>(device: &cpal::Device, config: &cpal::StreamConfig, mixer: Arc<Mutex<Mixer>>, failed: Arc<AtomicBool>) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    use cpal::traits::DeviceTrait;
    let channels = config.channels as usize;
    let rate = config.sample_rate.0;
    let mut scratch: Vec<f32> = Vec::with_capacity(8192);
    let err_flag = failed.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                if scratch.len() != data.len() {
                    // Only grows past the first few callbacks; the size rarely changes.
                    scratch.resize(data.len(), 0.0);
                }
                mixer.lock().render(&mut scratch, channels, rate);
                for (o, v) in data.iter_mut().zip(scratch.iter()) {
                    *o = T::from_sample(*v);
                }
            },
            move |_err| err_flag.store(true, Ordering::Relaxed),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mixer on its own, rendered by hand: 48 kHz mono, 10 ms a block.
    fn mixer() -> (Sender<Cmd>, Mixer) {
        let (tx, rx) = unbounded();
        let (chores, chore_rx) = unbounded::<Chore>();
        std::mem::forget(chore_rx); // nobody listens: sends still succeed
        let published = Arc::new(Mutex::new(Published { seq: 0, playing: false, pos: 0.0, rate: 1.0, stop_at: f64::INFINITY, stamp: Instant::now(), block_s: 0.01, preview_seq: 0, preview_pos: None, preview_end: 0.0, shown: 0.0 }));
        let mixer = Mixer { rx, chores, published, clips: Arc::new(Vec::new()), video: Vec::new(), preview_clip: None, standalone: None, scrub: None, preview_gain: 1.0, seq: 0, preview_seq: 0, playing: false, pos: 0.0, rate: 1.0, stop_at: f64::INFINITY };
        (tx, mixer)
    }
    fn block(m: &mut Mixer) -> Vec<f32> {
        let mut out = vec![0f32; 480];
        m.render(&mut out, 1, 48000);
        out
    }

    #[test]
    fn sliding_over_a_recording_plays_what_is_under_the_hand() {
        // Two seconds: +0.5 all through the first, -0.5 all through the second.
        let audio = Arc::new(AudioData { rate: 48000, channels: vec![(0..96000).map(|i| if i < 48000 { 0.5 } else { -0.5 }).collect()] });
        let (tx, mut m) = mixer();
        assert!(block(&mut m).iter().all(|v| *v == 0.0), "silent before");

        // The hand comes down in the first second: that is heard, faded in.
        tx.send(Cmd::Scrub { audio: audio.clone(), at: 0.5, gain: 1.0 }).unwrap();
        let first = block(&mut m);
        assert_eq!(first[0], 0.0, "a grain starts from silence");
        block(&mut m);
        assert!(block(&mut m).iter().all(|v| (*v - 0.5).abs() < 1e-6), "then the recording at full level");

        // It slides into the second second: the sound follows within a few blocks, without a jump.
        tx.send(Cmd::Scrub { audio: audio.clone(), at: 1.5, gain: 1.0 }).unwrap();
        let mut last = 0.5f32;
        let mut heard = Vec::new();
        for _ in 0..8 {
            for v in block(&mut m) {
                assert!((v - last).abs() < 0.01, "no click while one grain gives way to the next ({last} to {v})");
                last = v;
                heard.push(v);
            }
        }
        assert!(heard.iter().any(|v| (*v + 0.5).abs() < 1e-6), "the second second is heard");

        // The hand stays where it is: its grain plays out and it goes quiet.
        for _ in 0..30 {
            block(&mut m);
        }
        assert!(block(&mut m).iter().all(|v| *v == 0.0), "quiet once the hand is still");
        assert!(m.scrub.is_some(), "but still held");

        // It moves again, then lets go: the grain is played out, and the scrub is over.
        tx.send(Cmd::Scrub { audio: audio.clone(), at: 0.25, gain: 0.5 }).unwrap();
        tx.send(Cmd::ScrubEnd).unwrap();
        block(&mut m);
        block(&mut m);
        assert!(block(&mut m).iter().all(|v| (*v - 0.25).abs() < 1e-6), "the last grain, at the gain asked for");
        for _ in 0..30 {
            block(&mut m);
        }
        assert!(m.scrub.is_none(), "over once it has played out");
        assert!(block(&mut m).iter().all(|v| *v == 0.0));
    }
}
