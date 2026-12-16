//! Writing WAV files: trimmed and faded sounds, palette picks, group mixes, and the mix of
//! everything.

use std::io::{self, Write};

use crate::audio::decode::WavInfo;
use crate::audio::mix::render_blocks;
use crate::audio::{AudioData, PlayClip, VolumeLine};

/// The 44 bytes before the samples of a WAV holding `data_len` bytes of them.
fn header(out: &mut Vec<u8>, channels: usize, rate: u32, bits: u16, data_len: usize) {
    let bytes = (bits / 8) as usize;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&(if bits == 32 { 3u16 } else { 1u16 }).to_le_bytes());
    out.extend_from_slice(&(channels as u16).to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * (channels * bytes) as u32).to_le_bytes());
    out.extend_from_slice(&((channels * bytes) as u16).to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
}

/// One sample as the WAV holds it: a float as it is, an integer clipped at full scale.
#[inline]
fn put(out: &mut Vec<u8>, s: f64, bits: u16) {
    match bits {
        32 => out.extend_from_slice(&(s as f32).to_le_bytes()),
        16 => out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()),
        _ => {
            let v = (s.clamp(-1.0, 1.0) * 8388607.0).round() as i32;
            out.extend_from_slice(&v.to_le_bytes()[..3]);
        }
    }
}

/// PCM WAV of `audio` from `from_s` for `len_s` seconds (in the audio's own time), with linear
/// fades of `fade_in_s` / `fade_out_s` (also the audio's time) at its ends and a gain.
/// `bits` is 16 or 24 (integer, clipped at full scale) or 32 (float, nothing clipped: for mixes).
pub fn wav_of(audio: &AudioData, from_s: f64, len_s: f64, bits: u16, fade_in_s: f64, fade_out_s: f64, gain: f64) -> (Vec<u8>, WavInfo) {
    wav_shaped(audio, from_s, len_s, bits, fade_in_s, fade_out_s, gain, None)
}

/// `wav_of`, with the sound's volume line (in the audio's own time) written in as well.
#[allow(clippy::too_many_arguments)]
pub fn wav_shaped(audio: &AudioData, from_s: f64, len_s: f64, bits: u16, fade_in_s: f64, fade_out_s: f64, gain: f64, line: Option<&VolumeLine>) -> (Vec<u8>, WavInfo) {
    let rate = audio.rate;
    let channels = audio.channel_count().max(1);
    let frames = audio.frames();
    let bytes = (bits / 8) as usize;
    let first = ((from_s * rate as f64).round().max(0.0) as usize).min(frames.saturating_sub(1));
    let count = ((len_s * rate as f64).round() as usize).min(frames - first.min(frames)).max(1);
    let data_len = count * channels * bytes;
    let mut out = Vec::with_capacity(44 + data_len);
    header(&mut out, channels, rate, bits, data_len);
    let fade_in = fade_in_s * rate as f64;
    let fade_out = fade_out_s * rate as f64;
    let mut walk = line.filter(|l| !l.points.is_empty()).map(|l| l.walk(first as f64 / rate as f64));
    for k in 0..count {
        let i = first + k;
        let shape = walk.as_mut().map_or(1.0, |w| w.gain(i as f64 / rate as f64) as f64);
        let mut env = 1f64;
        if fade_in > 0.0 {
            env = env.min((k as f64 + 0.5) / fade_in);
        }
        if fade_out > 0.0 {
            env = env.min(((count - k) as f64 - 0.5) / fade_out);
        }
        let env = gain * shape * env.max(0.0);
        for ch in 0..channels {
            let s = audio.channels.get(ch).and_then(|c| c.get(i)).copied().unwrap_or(0.0) as f64 * env;
            put(&mut out, s, bits);
        }
    }
    (out, WavInfo { channels: channels as u16, sample_rate: rate, bit_depth: bits })
}

/// Writes the clips' mix as a WAV: `frames` frames from video time 0 at `rate` Hz, mixed as
/// playback mixes them, so the file is what is heard. It is written as it is rendered, so a
/// long mix is never held in memory whole.
///
/// Returns the loudest sample of the mix. Over 1 it does not fit an integer WAV (`bits` 16 or
/// 24), and was clipped there; a float one (32) holds it as it is.
pub fn write_mix(out: &mut impl Write, clips: &[PlayClip], frames: usize, rate: u32, channels: usize, bits: u16) -> io::Result<f32> {
    let channels = channels.max(1);
    let data_len = frames.checked_mul(channels * (bits / 8) as usize).filter(|n| *n <= (u32::MAX - 36) as usize);
    let Some(data_len) = data_len else { return Err(io::Error::new(io::ErrorKind::InvalidInput, "that is more than a WAV file holds (4 GB)")) };
    let mut bytes = Vec::with_capacity(44);
    header(&mut bytes, channels, rate, bits, data_len);
    out.write_all(&bytes)?;
    let mut peak = 0f32;
    render_blocks(clips, 0.0, frames, rate, channels, |block| {
        bytes.clear();
        for s in block {
            peak = peak.max(s.abs());
            put(&mut bytes, *s as f64, bits);
        }
        out.write_all(&bytes)
    })?;
    out.flush()?;
    Ok(peak)
}
