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
}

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

struct Mixer {
    rx: Receiver<Cmd>,
    chores: Sender<Chore>,
    published: Arc<Mutex<Published>>,
    clips: Arc<Vec<PlayClip>>,
    video: Vec<PlayClip>,
    preview_clip: Option<PlayClip>,
    standalone: Option<Standalone>,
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
