//! Audio: decoding sound files, the playback engine, and the mixing both playback and the
//! group mixdown share, so what is exported is exactly what is heard.

pub mod decode;
pub mod engine;
pub mod mix;
pub mod stretch;

use std::sync::Arc;

/// Decoded audio, planar `f32` at the file's own sample rate (never resampled on decode, so
/// parts cut from it are the original samples).
pub struct AudioData {
    pub rate: u32,
    /// One `Vec` per channel, all the same length.
    pub channels: Vec<Vec<f32>>,
}

impl AudioData {
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, |c| c.len())
    }
    pub fn channel_count(&self) -> usize {
        self.channels.len()
    }
    pub fn duration_s(&self) -> f64 {
        if self.rate == 0 {
            0.0
        } else {
            self.frames() as f64 / self.rate as f64
        }
    }
    /// Peaks of channel 0 in `buckets` buckets, normalised so the loudest is 1 (for drawing).
    pub fn peaks(&self, buckets: usize) -> Vec<f32> {
        let mut peaks = vec![0f32; buckets.max(1)];
        let Some(data) = self.channels.first() else { return peaks };
        let per = (data.len() / buckets.max(1)).max(1);
        let mut top = 0f32;
        for (b, p) in peaks.iter_mut().enumerate() {
            let start = (b * per).min(data.len());
            let end = (start + per).min(data.len());
            let m = data[start..end].iter().fold(0f32, |m, v| m.max(v.abs()));
            *p = m;
            top = top.max(m);
        }
        if top > 0.0 {
            for p in &mut peaks {
                *p /= top;
            }
        }
        peaks
    }
    /// Loudest sample (any channel) between two times in seconds.
    pub fn peak_between(&self, from_s: f64, to_s: f64) -> f32 {
        let i0 = ((from_s * self.rate as f64).floor().max(0.0) as usize).min(self.frames());
        let i1 = ((to_s * self.rate as f64).ceil().max(0.0) as usize).min(self.frames());
        let mut peak = 0f32;
        for ch in &self.channels {
            for v in &ch[i0..i1.max(i0)] {
                peak = peak.max(v.abs());
            }
        }
        peak
    }
}

// ------------------------------------------------------------------ volume lines
// A sound's volume can be shaped along its length by a line through points. The line is
// straight between points on a fader's scale ("height"): 0 is silence, 1 the loudest a point
// can be (+6 dB), and the sound's own volume sits about four fifths of the way up, so the quiet
// end has room. Drawn on that scale, the line on screen is the line that is heard.

/// The gain of the highest point a volume line can have (+6 dB).
pub const LINE_TOP_GAIN: f64 = 2.0;

/// The gain at a height of the line's scale (0..1): a cubic fader, `LINE_TOP_GAIN` at the top.
#[inline]
pub fn line_gain(height: f64) -> f64 {
    let h = height.clamp(0.0, 1.0);
    LINE_TOP_GAIN * h * h * h
}
/// The height at which a gain sits on the line's scale (the inverse of `line_gain`).
#[inline]
pub fn line_height(gain: f64) -> f64 {
    (gain.max(0.0) / LINE_TOP_GAIN).cbrt().min(1.0)
}

/// A volume line as the mixer and the WAV writer follow it: points in time order, each
/// (seconds in the audio's own time, height on the line's scale). Before the first point the
/// line is level at its height, after the last at that one's.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeLine {
    pub points: Vec<(f64, f32)>,
}

impl VolumeLine {
    /// Follows the line from `t` on (times asked for must not go back).
    pub fn walk(&self, t: f64) -> LineWalk<'_> {
        LineWalk { points: &self.points, i: self.points.partition_point(|p| p.0 <= t).saturating_sub(1) }
    }
}

/// A place on a volume line, moving forwards with the audio.
pub struct LineWalk<'a> {
    points: &'a [(f64, f32)],
    i: usize,
}

impl LineWalk<'_> {
    /// The gain at `t` seconds (not before the time last asked for).
    #[inline]
    pub fn gain(&mut self, t: f64) -> f32 {
        let n = self.points.len();
        if n == 0 {
            return 1.0;
        }
        while self.i + 1 < n && t >= self.points[self.i + 1].0 {
            self.i += 1;
        }
        let (t0, h0) = self.points[self.i];
        let h = if t <= t0 || self.i + 1 == n {
            h0
        } else {
            let (t1, h1) = self.points[self.i + 1];
            h0 + (h1 - h0) * ((t - t0) / (t1 - t0)) as f32
        };
        LINE_TOP_GAIN as f32 * h * h * h
    }
}

/// One sound as the mixer plays it, all in seconds.
///
/// Video time `v` plays file time `head_s + (v - start_s) * pitch`, for
/// `start_s <= v < end_s()`. The level at `v` is `gain * min(1, (v - start_s) / fade_in_s,
/// (end_s() - v) / fade_out_s)` (a zero fade is no fade), times the volume line's gain at the
/// file time playing, if it has one. Fades are in played (video) seconds and already capped to
/// half the played length each.
#[derive(Clone)]
pub struct PlayClip {
    pub audio: Arc<AudioData>,
    /// Video time at which `head_s` of the file is heard.
    pub start_s: f64,
    /// File time of the first sample played (the head trim).
    pub head_s: f64,
    /// How many seconds of the file are played (in file time).
    pub kept_s: f64,
    /// Playback-rate factor (tape speed): 2 is an octave up and half as long.
    pub pitch: f64,
    /// Linear gain.
    pub gain: f32,
    pub fade_in_s: f64,
    pub fade_out_s: f64,
    /// The sound's volume line, in `audio`'s own time (`None`: level).
    pub line: Option<Arc<VolumeLine>>,
}

impl PlayClip {
    /// All of `audio` from video time 0, as it is (the video's own sound).
    pub fn whole(audio: Arc<AudioData>) -> PlayClip {
        let kept_s = audio.duration_s();
        PlayClip { audio, start_s: 0.0, head_s: 0.0, kept_s, pitch: 1.0, gain: 1.0, fade_in_s: 0.0, fade_out_s: 0.0, line: None }
    }
    pub fn end_s(&self) -> f64 {
        self.start_s + self.kept_s / self.pitch.max(1e-9)
    }
    /// Envelope level (gain included) at video time `v`.
    #[inline]
    pub fn level(&self, v: f64) -> f32 {
        let mut env = 1f64;
        if self.fade_in_s > 0.0 {
            env = env.min((v - self.start_s) / self.fade_in_s);
        }
        if self.fade_out_s > 0.0 {
            env = env.min((self.end_s() - v) / self.fade_out_s);
        }
        self.gain * env.clamp(0.0, 1.0) as f32
    }
}
