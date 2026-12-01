//! Reading sound files into [`AudioData`].
//!
//! WAV is read by hand (fast, and exactly sample for sample from the first one). Everything
//! else goes through symphonia (FLAC, MP3, Ogg Vorbis, AAC/M4A, AIFF, CAF...), and what that
//! cannot read (Opus, say) through ffmpeg. The file's own sample rate and channels are kept.

use super::AudioData;
use std::io::{Read, Write};

/// What a WAV header says about its audio (other formats: none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WavInfo {
    pub channels: u16,
    pub sample_rate: u32,
    pub bit_depth: u16,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Sample rate, channels and bit depth straight from a WAV header.
pub fn wav_info(bytes: &[u8]) -> Option<WavInfo> {
    wav_layout(bytes).map(|w| w.info)
}

/// Where a WAV's samples are and how they are stored.
struct WavLayout {
    info: WavInfo,
    float: bool,
    /// Bytes per sample in the file (a 24-bit sample in a 32-bit container is 4).
    container: usize,
    data: std::ops::Range<usize>,
}

fn wav_layout(b: &[u8]) -> Option<WavLayout> {
    if b.len() < 28 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let mut fmt: Option<(u16, WavInfo, usize)> = None;
    let mut o = 12usize;
    while o + 8 <= b.len() {
        let tag = &b[o..o + 4];
        let size = u32_at(b, o + 4) as usize;
        if tag == b"fmt " && o + 24 <= b.len() {
            let mut format = u16_at(b, o + 8);
            let channels = u16_at(b, o + 10);
            let sample_rate = u32_at(b, o + 12);
            let block_align = u16_at(b, o + 20) as usize;
            let bit_depth = u16_at(b, o + 22);
            // WAVE_FORMAT_EXTENSIBLE: the real format is the first two bytes of the sub-format GUID.
            if format == 0xFFFE && size >= 40 && o + 8 + 26 <= b.len() {
                format = u16_at(b, o + 8 + 24);
            }
            let container = if channels > 0 { block_align / channels as usize } else { 0 };
            fmt = Some((format, WavInfo { channels, sample_rate, bit_depth }, container));
        } else if tag == b"data" {
            let (format, info, container) = fmt?;
            let start = o + 8;
            // A WAV written to a pipe has no length (0 or all ones): the data runs to the end.
            let end = if size == 0 || size == 0xFFFF_FFFF || start + size > b.len() { b.len() } else { start + size };
            return Some(WavLayout { info, float: format == 3, container, data: start..end })
                .filter(|_| format == 1 || format == 3);
        }
        // Chunks are padded to an even length.
        o = o.checked_add(8 + size + (size & 1))?;
    }
    None
}

/// Decodes a WAV by hand: integer PCM of 8 to 32 bits, 32- or 64-bit float.
fn decode_wav(b: &[u8]) -> Option<AudioData> {
    let w = wav_layout(b)?;
    let ch = w.info.channels as usize;
    if ch == 0 || w.info.sample_rate == 0 || w.container == 0 {
        return None;
    }
    let data = &b[w.data.clone()];
    let frame_bytes = ch * w.container;
    let frames = data.len() / frame_bytes;
    let mut channels: Vec<Vec<f32>> = (0..ch).map(|_| Vec::with_capacity(frames)).collect();
    // One tight loop per sample layout, so long files decode quickly.
    macro_rules! each {
        ($conv:expr) => {
            for frame in data.chunks_exact(frame_bytes) {
                for (c, s) in frame.chunks_exact(w.container).enumerate() {
                    channels[c].push($conv(s));
                }
            }
        };
    }
    match (w.float, w.container, w.info.bit_depth) {
        (true, 4, _) => each!(|s: &[u8]| f32::from_le_bytes([s[0], s[1], s[2], s[3]])),
        (true, 8, _) => each!(|s: &[u8]| f64::from_le_bytes(s.try_into().unwrap()) as f32),
        (false, 1, _) => each!(|s: &[u8]| (s[0] as f32 - 128.0) / 128.0),
        (false, 2, _) => each!(|s: &[u8]| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0),
        (false, 3, _) => each!(|s: &[u8]| (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0),
        // 32-bit container: real 32-bit samples, or 24 (or fewer) bits left-justified in it.
        (false, 4, _) => each!(|s: &[u8]| i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0),
        _ => return None,
    }
    Some(AudioData { rate: w.info.sample_rate, channels })
}

/// Decodes a sound file. `file_name` gives the format a hint by its extension.
pub fn decode(bytes: &[u8], file_name: &str) -> Result<AudioData, String> {
    if let Some(a) = decode_wav(bytes) {
        return Ok(a);
    }
    let symphonia_err = match decode_symphonia(bytes, file_name) {
        Ok(a) if a.frames() > 0 => return Ok(a),
        Ok(_) => "no audio in it".to_string(),
        Err(e) => e,
    };
    decode_ffmpeg(bytes, file_name).map_err(|ff| {
        format!("Could not read “{file_name}” as sound ({symphonia_err}; ffmpeg: {ff})")
    })
}

fn extension(file_name: &str) -> Option<String> {
    let (_, ext) = file_name.rsplit_once('.')?;
    Some(ext.to_ascii_lowercase())
}

fn decode_symphonia(bytes: &[u8], file_name: &str) -> Result<AudioData, String> {
    use symphonia::core::audio::AudioBuffer;
    use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let mut hint = Hint::new();
    if let Some(ext) = extension(file_name) {
        hint.with_extension(&ext);
    }
    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes.to_vec())), Default::default());
    // Gapless: encoder delay and padding (MP3, AAC) are cut, so the sound starts where it should.
    let opts = FormatOptions { enable_gapless: true, ..Default::default() };
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &opts, &MetadataOptions::default())
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track")?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let mut rate = track.codec_params.sample_rate.unwrap_or(0);
    let mut channels: Vec<Vec<f32>> = Vec::new();
    if let Some(n) = track.codec_params.n_frames {
        let ch = track.codec_params.channels.map_or(0, |c| c.count());
        channels = (0..ch).map(|_| Vec::with_capacity(n as usize)).collect();
    }
    let mut buf: Option<AudioBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => {
                // A damaged tail: keep what was read.
                if channels.first().map_or(true, |c| c.is_empty()) {
                    return Err(e.to_string());
                }
                break;
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(Error::DecodeError(_)) => continue, // a bad packet: skip it
            Err(Error::IoError(_)) => break,
            Err(e) => return Err(e.to_string()),
        };
        let spec = *decoded.spec();
        rate = spec.rate;
        let ch = spec.channels.count();
        if channels.len() != ch {
            if channels.iter().any(|c| !c.is_empty()) {
                return Err("the channel count changes inside the file".into());
            }
            channels = (0..ch).map(|_| Vec::new()).collect();
        }
        let b = match &mut buf {
            Some(b) if b.capacity() >= decoded.capacity() && *b.spec() == spec => b,
            _ => buf.insert(decoded.make_equivalent::<f32>()),
        };
        decoded.convert(b);
        use symphonia::core::audio::Signal;
        for (c, out) in channels.iter_mut().enumerate() {
            out.extend_from_slice(b.chan(c));
        }
    }
    if rate == 0 || channels.is_empty() {
        return Err("no audio decoded".into());
    }
    Ok(AudioData { rate, channels })
}

/// Last resort: ffmpeg turns the file into a float WAV (at its own rate and channels), read
/// by hand. The bytes go through a temporary file, since some containers (MP4 with its index
/// at the end) cannot be read from a pipe.
fn decode_ffmpeg(bytes: &[u8], file_name: &str) -> Result<AudioData, String> {
    let ext = extension(file_name).unwrap_or_else(|| "bin".into());
    let tmp = std::env::temp_dir().join(format!(
        "foleystudio_decode_{}_{}.{}",
        std::process::id(),
        fastrand::u64(..),
        ext.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()
    ));
    std::fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| format!("could not write a temporary file: {e}"))?;
    let result = (|| {
        let mut child = crate::ffmpeg::command("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(&tmp)
            .args(["-vn", "-sn", "-dn", "-map", "0:a:0", "-c:a", "pcm_f32le", "-f", "wav", "pipe:1"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not run ffmpeg ({e})"))?;
        let mut err = child.stderr.take().unwrap();
        let err_thread = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        });
        let mut out = Vec::new();
        child.stdout.take().unwrap().read_to_end(&mut out).map_err(|e| e.to_string())?;
        let status = child.wait().map_err(|e| e.to_string())?;
        let stderr = err_thread.join().unwrap_or_default();
        if !status.success() {
            let line = stderr.lines().last().unwrap_or("failed").trim().to_string();
            return Err(line);
        }
        decode_wav(&out).filter(|a| a.frames() > 0).ok_or_else(|| "no audio in it".to_string())
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}
