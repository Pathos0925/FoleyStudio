//! Time-stretching without changing pitch (WSOLA: waveform-similarity overlap-add).
//!
//! A sound whose pitch and speed are set apart is played as a stretched copy of its file,
//! resampled like tape: stretched by `pitch / speed` and then played `pitch` times faster, it
//! is `pitch` higher and `1 / speed` as long. Stretched copies are kept in a small cache, so the
//! mixer, the mixdown and the export for Blender all use the same audio.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;

use super::AudioData;

/// Window length and how far a window may move to line up with the last one.
const WINDOW_S: f64 = 0.040;
const SEEK_S: f64 = 0.012;
/// Coarse search step (samples) before the fine search around the best match.
const COARSE: usize = 4;

/// `audio` made `factor` times as long, at the same pitch. `factor` near 1 gives a copy.
pub fn stretch(audio: &AudioData, factor: f64) -> AudioData {
    let n = audio.frames();
    let rate = audio.rate;
    if n == 0 || audio.channels.is_empty() || !factor.is_finite() || factor <= 0.0 {
        return AudioData { rate, channels: audio.channels.clone() };
    }
    let out_len = ((n as f64 * factor).round() as usize).max(1);
    let win = (((WINDOW_S * rate as f64).round() as usize).max(64) / 2) * 2;
    let hop_out = win / 2; // 50% overlap: Hann windows add up to 1
    let hop_in = hop_out as f64 / factor;
    let seek = ((SEEK_S * rate as f64).round() as isize).max(1);
    let ov = win - hop_out; // the part of a window that overlaps the one before

    // The search runs on a mono sum, and every channel takes the same windows, so the stereo
    // image stays put.
    let mono: Vec<f32> = if audio.channels.len() == 1 {
        audio.channels[0].clone()
    } else {
        let k = 1.0 / audio.channels.len() as f32;
        (0..n).map(|i| audio.channels.iter().map(|c| c[i]).sum::<f32>() * k).collect()
    };
    let at = |data: &[f32], i: isize| if i >= 0 && (i as usize) < data.len() { data[i as usize] } else { 0.0 };
    let hann: Vec<f32> = (0..win).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / win as f64).cos()) as f32).collect();

    let frames_out = out_len.div_ceil(hop_out) + 1;
    let total = frames_out * hop_out + win;
    let mut channels: Vec<Vec<f32>> = audio.channels.iter().map(|_| vec![0f32; total]).collect();
    let mut wsum = vec![0f32; total];

    // Similarity of the candidate at `cand` with the target at `target`, over the overlap.
    let score = |cand: isize, target: isize, step: usize| -> f32 {
        let (mut xy, mut yy) = (0f32, 0f32);
        let mut i = 0;
        while i < ov {
            let x = at(&mono, target + i as isize);
            let y = at(&mono, cand + i as isize);
            xy += x * y;
            yy += y * y;
            i += step;
        }
        if yy > 1e-12 { xy / yy.sqrt() } else { 0.0 }
    };

    let mut prev: isize = 0;
    for m in 0..frames_out {
        let out_pos = m * hop_out;
        let cand = if m == 0 {
            0
        } else {
            let nominal = (m as f64 * hop_in).round() as isize;
            // What would follow the last window naturally; the new one should look like it.
            let target = prev + hop_out as isize;
            let (lo, hi) = (nominal - seek, nominal + seek);
            let mut best = (f32::NEG_INFINITY, nominal);
            let mut c = lo;
            while c <= hi {
                let s = score(c, target, COARSE);
                if s > best.0 {
                    best = (s, c);
                }
                c += COARSE as isize;
            }
            // Fine search, on every sample, around the coarse best.
            let centre = best.1;
            let mut fine = (score(centre, target, 1), centre);
            for c in (centre - COARSE as isize + 1)..(centre + COARSE as isize) {
                if c < lo || c > hi || c == centre {
                    continue;
                }
                let s = score(c, target, 1);
                if s > fine.0 {
                    fine = (s, c);
                }
            }
            fine.1
        };
        prev = cand;
        for (src, dst) in audio.channels.iter().zip(channels.iter_mut()) {
            for i in 0..win {
                dst[out_pos + i] += at(src, cand + i as isize) * hann[i];
            }
        }
        for i in 0..win {
            wsum[out_pos + i] += hann[i];
        }
    }
    // Even out where the windows do not add up to 1 (the very start).
    for ch in &mut channels {
        for (v, w) in ch.iter_mut().zip(&wsum) {
            if *w > 1e-3 {
                *v /= w.max(0.5);
            }
        }
        ch.truncate(out_len);
    }
    AudioData { rate, channels }
}

// ------------------------------------------------------------------ cache

/// Stretched copies kept, in samples (all channels): about 128 MB of `f32`.
const CACHE_SAMPLES: usize = 32 << 20;

#[derive(Default)]
struct Cache {
    map: HashMap<(String, i64), Arc<AudioData>>,
    order: VecDeque<(String, i64)>,
    samples: usize,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The cache key of a factor: the same factor always gives the same audio.
pub fn factor_key(factor: f64) -> i64 {
    (factor * 1e5).round() as i64
}

/// `audio` (whose content hash is `hash`) stretched by `factor`, from the cache if made before.
pub fn stretched(hash: &str, audio: &AudioData, factor: f64) -> Arc<AudioData> {
    let key = (hash.to_string(), factor_key(factor));
    if let Some(a) = cache().lock().map.get(&key) {
        return a.clone();
    }
    // Made outside the lock: another thread may make the same one meanwhile, which is harmless.
    let made = Arc::new(stretch(audio, key.1 as f64 / 1e5));
    let size = made.frames() * made.channel_count();
    let mut c = cache().lock();
    if !c.map.contains_key(&key) {
        while c.samples + size > CACHE_SAMPLES {
            let Some(old) = c.order.pop_front() else { break };
            if let Some(a) = c.map.remove(&old) {
                c.samples -= a.frames() * a.channel_count();
            }
        }
        c.samples += size;
        c.order.push_back(key.clone());
        c.map.insert(key, made.clone());
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: u32, secs: f64) -> AudioData {
        let n = (secs * rate as f64) as usize;
        let ch: Vec<f32> = (0..n).map(|i| (std::f64::consts::TAU * freq * i as f64 / rate as f64).sin() as f32 * 0.5).collect();
        AudioData { rate, channels: vec![ch.clone(), ch] }
    }

    /// Zero crossings per second, a rough frequency.
    fn crossings(data: &[f32], rate: u32) -> f64 {
        let n = data.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        n as f64 / 2.0 / (data.len() as f64 / rate as f64)
    }

    #[test]
    fn length_changes_and_pitch_stays() {
        let a = sine(440.0, 48000, 1.0);
        for factor in [0.5, 0.8, 1.5, 2.0] {
            let s = stretch(&a, factor);
            assert_eq!(s.frames(), (48000.0 * factor).round() as usize);
            assert_eq!(s.channel_count(), 2);
            assert_eq!(s.channels[0], s.channels[1], "both channels take the same windows");
            // Away from the ends, the tone is the same.
            let mid = &s.channels[0][s.frames() / 8..s.frames() * 7 / 8];
            let f = crossings(mid, 48000);
            assert!((f - 440.0).abs() < 8.0, "factor {factor}: {f} Hz");
            // ...and as loud (no gaps or doubled-up windows).
            let peak = mid.iter().fold(0f32, |m, v| m.max(v.abs()));
            assert!((peak - 0.5).abs() < 0.06, "factor {factor}: peak {peak}");
        }
    }

    #[test]
    fn cached_copies_are_shared() {
        let a = sine(220.0, 22050, 0.3);
        let x = stretched("test-sine", &a, 1.25);
        let y = stretched("test-sine", &a, 1.25);
        assert!(Arc::ptr_eq(&x, &y));
    }
}
