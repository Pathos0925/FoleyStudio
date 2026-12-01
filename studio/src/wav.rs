//! Writing WAV files: trimmed and faded sounds, palette picks, and group mixes.

use crate::audio::decode::WavInfo;
use crate::audio::AudioData;

/// PCM WAV of `audio` from `from_s` for `len_s` seconds (in the audio's own time), with linear
/// fades of `fade_in_s` / `fade_out_s` (also the audio's time) at its ends and a gain.
/// `bits` is 16 or 24 (integer, clipped at full scale) or 32 (float, nothing clipped: for mixes).
pub fn wav_of(audio: &AudioData, from_s: f64, len_s: f64, bits: u16, fade_in_s: f64, fade_out_s: f64, gain: f64) -> (Vec<u8>, WavInfo) {
    let rate = audio.rate;
    let channels = audio.channel_count().max(1);
    let frames = audio.frames();
    let bytes = (bits / 8) as usize;
    let first = ((from_s * rate as f64).round().max(0.0) as usize).min(frames.saturating_sub(1));
    let count = ((len_s * rate as f64).round() as usize).min(frames - first.min(frames)).max(1);
    let data_len = count * channels * bytes;
    let mut out = Vec::with_capacity(44 + data_len);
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
    let full = ((1i64 << (bits - 1)) - 1) as f64;
    let fade_in = fade_in_s * rate as f64;
    let fade_out = fade_out_s * rate as f64;
    for k in 0..count {
        let i = first + k;
        let mut env = 1f64;
        if fade_in > 0.0 {
            env = env.min((k as f64 + 0.5) / fade_in);
        }
        if fade_out > 0.0 {
            env = env.min(((count - k) as f64 - 0.5) / fade_out);
        }
        let env = gain * env.max(0.0);
        for ch in 0..channels {
            let s = audio.channels.get(ch).and_then(|c| c.get(i)).copied().unwrap_or(0.0) as f64 * env;
            match bits {
                32 => out.extend_from_slice(&(s as f32).to_le_bytes()),
                16 => out.extend_from_slice(&((s.clamp(-1.0, 1.0) * full).round() as i16).to_le_bytes()),
                _ => {
                    let v = (s.clamp(-1.0, 1.0) * full).round() as i32;
                    out.extend_from_slice(&v.to_le_bytes()[..3]);
                }
            }
        }
    }
    (out, WavInfo { channels: channels as u16, sample_rate: rate, bit_depth: bits })
}
