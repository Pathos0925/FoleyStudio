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

/// One sound as the mixer plays it, all in seconds.
///
/// Video time `v` plays file time `head_s + (v - start_s) * pitch`, for
/// `start_s <= v < end_s()`. The level at `v` is `gain * min(1, (v - start_s) / fade_in_s,
/// (end_s() - v) / fade_out_s)` (a zero fade is no fade). Fades are in played (video) seconds
/// and already capped to half the played length each.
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
}

impl PlayClip {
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
