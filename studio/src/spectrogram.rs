//! Spectrogram of a palette recording on a log frequency scale, as in the web editor: a column
//! every 5 ms (fewer for very long files), 128 rows from 40 Hz to half the sample rate, in
//! 0..255 for -90 dB..loudest. Computed on all cores.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::audio::AudioData;

pub const FFT: usize = 1024;
pub const ROWS: usize = 128;

pub struct Spec {
    pub cols: usize,
    /// Seconds per column.
    pub hop_s: f64,
    /// `cols × ROWS`, row 0 lowest.
    pub data: Vec<u8>,
    pub low: f64,
    pub top: f64,
}

struct Tables {
    rev: Vec<u32>,
    cos: Vec<f64>,
    sin: Vec<f64>,
    win: Vec<f64>,
}

fn tables() -> Tables {
    let n = FFT;
    let bits = n.trailing_zeros();
    let rev = (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect();
    let cos = (0..n / 2).map(|i| (-2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()).collect();
    let sin = (0..n / 2).map(|i| (-2.0 * std::f64::consts::PI * i as f64 / n as f64).sin()).collect();
    let win = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()).collect();
    Tables { rev, cos, sin, win }
}

fn fft(t: &Tables, re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    for i in 0..n {
        let j = t.rev[i] as usize;
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        let half = size / 2;
        let step = n / size;
        for start in (0..n).step_by(size) {
            for k in 0..half {
                let (a, b) = (start + k, start + k + half);
                let (wr, wi) = (t.cos[k * step], t.sin[k * step]);
                let tr = re[b] * wr - im[b] * wi;
                let ti = re[b] * wi + im[b] * wr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        size <<= 1;
    }
}

/// `progress` counts columns done (out of the returned `cols`); returns `None` if `cancel` is set.
pub fn compute(audio: &AudioData, progress: &AtomicUsize, cancel: &AtomicBool) -> Option<Spec> {
    let sr = audio.rate as f64;
    let len = audio.frames();
    let hop = ((sr / 200.0).round() as usize).max(len.div_ceil(60000)).max(1);
    let cols = len.div_ceil(hop).max(1);
    let bin_hz = sr / FFT as f64;
    let top = sr / 2.0;
    let low = 40f64.min(top / 4.0);
    let mut row_lo = [0usize; ROWS];
    let mut row_hi = [0usize; ROWS];
    for r in 0..ROWS {
        let f0 = low * (top / low).powf(r as f64 / ROWS as f64);
        let f1 = low * (top / low).powf((r + 1) as f64 / ROWS as f64);
        row_lo[r] = ((f0 / bin_hz).floor() as usize).min(FFT / 2 - 1);
        row_hi[r] = ((f1 / bin_hz).ceil() as usize).max(row_lo[r] + 1).min(FFT / 2 + 1);
    }
    // Channels mixed to mono once, so each window reads one slice.
    let mono: Vec<f32> = if audio.channel_count() == 1 {
        audio.channels[0].clone()
    } else {
        let k = 1.0 / audio.channel_count() as f32;
        (0..len).map(|i| audio.channels.iter().map(|c| c[i]).sum::<f32>() * k).collect()
    };
    let t = tables();
    let reference = (FFT as f64 / 4.0).powi(2); // power of a full-scale sine through the Hann window
    let mut data = vec![0u8; cols * ROWS];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    // Pairs of columns per thread chunk (each FFT does two frames: one real, one imaginary).
    let chunk_cols = (cols.div_ceil(threads) + 1) & !1;
    std::thread::scope(|scope| {
        for (ci, out) in data.chunks_mut(chunk_cols.max(2) * ROWS).enumerate() {
            let (t, mono, row_lo, row_hi) = (&t, &mono, &row_lo, &row_hi);
            scope.spawn(move || {
                let first_col = ci * chunk_cols.max(2);
                let n_cols = out.len() / ROWS;
                let sample = |i: isize| if i < 0 || i as usize >= len { 0.0 } else { mono[i as usize] as f64 };
                let (mut re, mut im) = (vec![0f64; FFT], vec![0f64; FFT]);
                let (mut p1, mut p2) = (vec![0f64; FFT / 2 + 1], vec![0f64; FFT / 2 + 1]);
                let store = |out: &mut [u8], col: usize, p: &[f64]| {
                    for r in 0..ROWS {
                        let m = p[row_lo[r]..row_hi[r]].iter().fold(0f64, |m, &v| m.max(v));
                        let db = 10.0 * (m / reference + 1e-12).log10();
                        out[col * ROWS + r] = ((db + 90.0) / 90.0 * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                };
                let mut c = 0;
                while c < n_cols {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let second = c + 1 < n_cols;
                    let base = ((first_col + c) * hop) as isize - (FFT / 2) as isize;
                    for n in 0..FFT {
                        re[n] = sample(base + n as isize) * t.win[n];
                        im[n] = if second { sample(base + hop as isize + n as isize) * t.win[n] } else { 0.0 };
                    }
                    fft(t, &mut re, &mut im);
                    for k in 0..=FFT / 2 {
                        let j = (FFT - k) % FFT;
                        let (ar, ai) = (re[k] + re[j], im[k] - im[j]); // 2 × spectrum of the first frame
                        let (br, bi) = (im[k] + im[j], re[j] - re[k]); // 2 × spectrum of the second
                        p1[k] = (ar * ar + ai * ai) / 4.0;
                        p2[k] = (br * br + bi * bi) / 4.0;
                    }
                    store(out, c, &p1);
                    if second {
                        store(out, c + 1, &p2);
                    }
                    c += 2;
                    if c % 256 == 0 {
                        progress.fetch_add(256, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    // Quiet recordings are lifted so their loudest spot reaches the top of the colour scale.
    let max = data.iter().copied().max().unwrap_or(0);
    let lift = 255 - max;
    if lift > 0 && max > 0 {
        for v in &mut data {
            if *v > 0 {
                *v += lift;
            }
        }
    }
    Some(Spec { cols, hop_s: hop as f64 / sr, data, low, top })
}

/// Colours from black through purple and red to pale yellow, loud is bright.
pub fn lut() -> [[u8; 3]; 256] {
    let stops: [(f64, [f64; 3]); 6] = [
        (0.0, [0.0, 0.0, 4.0]),
        (0.25, [59.0, 15.0, 112.0]),
        (0.5, [140.0, 41.0, 129.0]),
        (0.7, [222.0, 73.0, 104.0]),
        (0.85, [254.0, 159.0, 109.0]),
        (1.0, [252.0, 253.0, 191.0]),
    ];
    let mut lut = [[0u8; 3]; 256];
    for (i, px) in lut.iter_mut().enumerate() {
        let t = i as f64 / 255.0;
        let mut s = 1;
        while stops[s].0 < t {
            s += 1;
        }
        let (a, b) = (stops[s - 1], stops[s]);
        let f = (t - a.0) / (b.0 - a.0);
        for k in 0..3 {
            px[k] = (a.1[k] + (b.1[k] - a.1[k]) * f).round() as u8;
        }
    }
    lut
}

/// The visible part as an RGBA image `width` pixels wide and ROWS tall (top row = highest).
pub fn render(spec: &Spec, duration_s: f64, view: [f64; 2], width: usize, lut: &[[u8; 3]; 256]) -> Vec<u8> {
    let mut img = vec![0u8; width * ROWS * 4];
    let per_s = 1.0 / spec.hop_s;
    for px in 0..width {
        let t0 = (view[0] + (px as f64 / width as f64) * (view[1] - view[0])) * duration_s;
        let t1 = (view[0] + ((px + 1) as f64 / width as f64) * (view[1] - view[0])) * duration_s;
        let c0 = ((t0 * per_s).round().max(0.0) as usize).min(spec.cols - 1);
        let c1 = ((t1 * per_s).round() as usize).min(spec.cols).max(c0 + 1);
        for r in 0..ROWS {
            let mut m = 0u8;
            for c in c0..c1 {
                m = m.max(spec.data[c * ROWS + r]);
            }
            let o = ((ROWS - 1 - r) * width + px) * 4;
            let col = lut[m as usize];
            img[o..o + 4].copy_from_slice(&[col[0], col[1], col[2], 255]);
        }
    }
    img
}
