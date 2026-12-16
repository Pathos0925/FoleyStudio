//! Mixing sounds against video time. Playback and the group mixdown both come through here,
//! so a mix written for Blender is exactly what was heard.

use super::{AudioData, PlayClip};

/// 4-point cubic Hermite interpolation between `x0` and `x1` (`t` in 0..1).
#[inline]
fn hermite(xm1: f32, x0: f32, x1: f32, x2: f32, t: f32) -> f32 {
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    ((c3 * t + c2) * t + c1) * t + x0
}

/// Sample of `data` at fractional index `pos` (silence outside the file).
#[inline]
fn sample_at(data: &[f32], pos: f64) -> f32 {
    let i = pos.floor();
    let t = (pos - i) as f32;
    let i = i as isize;
    let n = data.len() as isize;
    let at = |k: isize| if k >= 0 && k < n { data[k as usize] } else { 0.0 };
    // Exactly on a sample (same rate, no pitch): the sample itself, untouched.
    if t == 0.0 {
        return at(i);
    }
    if i >= 1 && i + 2 < n {
        let k = i as usize;
        hermite(data[k - 1], data[k], data[k + 1], data[k + 2], t)
    } else {
        hermite(at(i - 1), at(i), at(i + 1), at(i + 2), t)
    }
}

/// Adds the clips' sound into interleaved `out` (`out_channels` channels at `out_rate` Hz),
/// for video time starting at `t0`, each output frame advancing video time by
/// `rate / out_rate`.
///
/// Channels are mapped like Web Audio's speakers: a mono sound goes to every output (the
/// first two of more than two), a stereo one to left and right (or their average on mono
/// output); of more than two channels the first two are used.
pub fn mix_into(clips: &[PlayClip], out: &mut [f32], out_channels: usize, out_rate: u32, t0: f64, rate: f64) {
    if out_channels == 0 || out_rate == 0 || rate <= 0.0 {
        return;
    }
    let frames = out.len() / out_channels;
    if frames == 0 {
        return;
    }
    let dv = rate / out_rate as f64; // video seconds per output frame
    let t_end = t0 + frames as f64 * dv;
    for clip in clips {
        let start = clip.start_s;
        let end = clip.end_s();
        // Cheap skip: clips not sounding in this block.
        if end <= t0 || start >= t_end || clip.kept_s <= 0.0 || clip.gain == 0.0 {
            continue;
        }
        let audio = &*clip.audio;
        if audio.channels.is_empty() || audio.rate == 0 {
            continue;
        }
        // Output frames i with start <= t0 + i*dv < end.
        let i0 = (((start - t0) / dv).ceil().max(0.0) as usize).min(frames);
        let i1 = (((end - t0) / dv).ceil().max(0.0) as usize).min(frames);
        if i0 >= i1 {
            continue;
        }
        let sr = audio.rate as f64;
        // Position in the file (in samples) at output frame i0, and its step per output frame.
        let v0 = t0 + i0 as f64 * dv;
        let mut pos = (clip.head_s + (v0 - start) * clip.pitch) * sr;
        let step = dv * clip.pitch * sr;
        let left = &audio.channels[0];
        let right = audio.channels.get(1);
        let flat = clip.fade_in_s <= 0.0 && clip.fade_out_s <= 0.0;
        // The volume line is followed in the file's time, so it stays on the audio it shapes.
        let mut line = clip.line.as_deref().filter(|l| !l.points.is_empty()).map(|l| l.walk(pos / sr));
        for i in i0..i1 {
            let mut gain = if flat { clip.gain } else { clip.level(t0 + i as f64 * dv) };
            if let Some(walk) = &mut line {
                gain *= walk.gain(pos / sr);
            }
            let o = &mut out[i * out_channels..(i + 1) * out_channels];
            let l = sample_at(left, pos) * gain;
            match (right, out_channels) {
                (None, 1) => o[0] += l,
                (None, _) => {
                    o[0] += l;
                    o[1] += l;
                }
                (Some(r), 1) => o[0] += 0.5 * (l + sample_at(r, pos) * gain),
                (Some(r), _) => {
                    o[0] += l;
                    o[1] += sample_at(r, pos) * gain;
                }
            }
            pos += step;
        }
    }
}

/// Renders `frames` frames of the clips from video time `start_s` at normal speed, handing
/// them to `each` a block of interleaved frames at a time, in order. Stops at its first error.
/// Every mix that is written goes through here, so they all come out the same.
pub fn render_blocks<E>(clips: &[PlayClip], start_s: f64, frames: usize, out_rate: u32, out_channels: usize, mut each: impl FnMut(&[f32]) -> Result<(), E>) -> Result<(), E> {
    let ch = out_channels.max(1);
    // In blocks, so a long mix never needs a second full-size interleaved copy.
    const BLOCK: usize = 65536;
    let mut buf = vec![0f32; BLOCK.min(frames) * ch];
    let dv = 1.0 / out_rate.max(1) as f64;
    let mut done = 0;
    while done < frames {
        let n = BLOCK.min(frames - done);
        let block = &mut buf[..n * ch];
        block.fill(0.0);
        mix_into(clips, block, ch, out_rate, start_s + done as f64 * dv, 1.0);
        each(block)?;
        done += n;
    }
    Ok(())
}

/// Renders `frames` frames of the clips from video time `start_s` at normal speed, for the
/// group mixdown. Nothing is clipped (the result is float).
pub fn render_offline(clips: &[PlayClip], start_s: f64, frames: usize, out_rate: u32, out_channels: usize) -> AudioData {
    let ch = out_channels.max(1);
    let mut channels: Vec<Vec<f32>> = (0..ch).map(|_| Vec::with_capacity(frames)).collect();
    let _ = render_blocks(clips, start_s, frames, out_rate, ch, |block| {
        for frame in block.chunks_exact(ch) {
            for (c, v) in frame.iter().enumerate() {
                channels[c].push(*v);
            }
        }
        Ok::<(), std::convert::Infallible>(())
    });
    AudioData { rate: out_rate, channels }
}
