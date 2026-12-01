//! Plain zip files: written uncompressed (audio barely compresses anyway), read with stored or
//! deflated entries, which covers what the phone and the web editor write.

use std::collections::HashMap;
use std::io::Read;

/// An uncompressed zip of `(path, bytes)` entries, with UTF-8 names.
pub fn write_stored(entries: &[(String, &[u8])]) -> Vec<u8> {
    let total: usize = entries.iter().map(|(p, b)| 30 + 46 + 2 * p.len() + b.len()).sum();
    let mut out = Vec::with_capacity(total + 22);
    let mut central = Vec::new();
    for (path, bytes) in entries {
        let name = path.as_bytes();
        let crc = crc32fast::hash(bytes);
        let size = bytes.len() as u32;
        let offset = out.len() as u32;
        // Local header.
        out.extend_from_slice(&0x04034B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&[0; 6]); // method 0, time, date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(bytes);
        // Central directory record.
        central.extend_from_slice(&0x02014B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&[0; 6]);
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0; 12]); // extra, comment, disk, attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054B50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// A zip held in memory; entries are extracted on demand.
pub struct ZipReader {
    data: Vec<u8>,
    entries: HashMap<String, (u16, usize, usize)>, // name -> (method, local header offset, compressed size)
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl ZipReader {
    pub fn new(data: Vec<u8>) -> Result<ZipReader, String> {
        let not_zip = || "That is not a zip file.".to_string();
        if data.len() < 22 {
            return Err(not_zip());
        }
        let lo = data.len().saturating_sub(66000);
        let at = (lo..=data.len() - 22).rev().find(|&i| u32_at(&data, i) == Some(0x06054B50)).ok_or_else(not_zip)?;
        let count = u16_at(&data, at + 10).ok_or_else(not_zip)? as usize;
        let cd_offset = u32_at(&data, at + 16).ok_or_else(not_zip)? as usize;
        let mut entries = HashMap::new();
        let mut o = cd_offset;
        for _ in 0..count {
            if u32_at(&data, o) != Some(0x02014B50) {
                break;
            }
            let method = u16_at(&data, o + 10).unwrap_or(0);
            let size = u32_at(&data, o + 20).unwrap_or(0) as usize;
            let name_len = u16_at(&data, o + 28).unwrap_or(0) as usize;
            let extra_len = u16_at(&data, o + 30).unwrap_or(0) as usize;
            let comment_len = u16_at(&data, o + 32).unwrap_or(0) as usize;
            let header_at = u32_at(&data, o + 42).unwrap_or(0) as usize;
            let Some(name) = data.get(o + 46..o + 46 + name_len) else { break };
            entries.insert(String::from_utf8_lossy(name).into_owned(), (method, header_at, size));
            o += 46 + name_len + extra_len + comment_len;
        }
        Ok(ZipReader { data, entries })
    }
    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }
    pub fn get(&self, name: &str) -> Result<Vec<u8>, String> {
        let &(method, header_at, size) = self.entries.get(name).ok_or_else(|| format!("{name} is not in the zip"))?;
        let bad = || format!("{name} is damaged in the zip");
        let name_len = u16_at(&self.data, header_at + 26).ok_or_else(bad)? as usize;
        let extra_len = u16_at(&self.data, header_at + 28).ok_or_else(bad)? as usize;
        let start = header_at + 30 + name_len + extra_len;
        let raw = self.data.get(start..start + size).ok_or_else(bad)?;
        match method {
            0 => Ok(raw.to_vec()),
            8 => {
                let mut out = Vec::new();
                flate2::read::DeflateDecoder::new(raw).read_to_end(&mut out).map_err(|_| bad())?;
                Ok(out)
            }
            _ => Err("Unsupported zip compression.".into()),
        }
    }
    pub fn text(&self, name: &str) -> Result<String, String> {
        String::from_utf8(self.get(name)?).map_err(|_| format!("{name} is not text"))
    }
}
