//! Radar geometry and images.
//!
//! World → radar pixel: `px = (x − pos_x) / scale`, `py = (pos_y − y) / scale` on a 1024×1024 image.
//! Maps with two levels (nuke, train, vertigo) have a second image for everything below `lower_z`.
//! Images come from the awpy-data release (`images.zip`, downloaded once into `<data>/maps`).

use crate::config::Paths;
use anyhow::{Context, Result, anyhow, bail};
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

pub const RADAR_PX: f32 = 1024.0;

#[derive(Debug, Clone, PartialEq)]
pub struct MapMeta {
    pub name: String,
    pub pos_x: f32,
    pub pos_y: f32,
    pub scale: f32,
    /// Positions with z below this are on the lower level.
    pub lower_z: Option<f32>,
}

const BUILTIN: &[(&str, f32, f32, f32, Option<f32>)] = &[
    ("de_mirage", -3230.0, 1713.0, 5.0, None),
    ("de_dust2", -2476.0, 3239.0, 4.4, None),
    ("de_inferno", -2087.0, 3870.0, 4.9, None),
    ("de_nuke", -3453.0, 2887.0, 7.0, Some(-495.0)),
    ("de_overpass", -4831.0, 1781.0, 5.2, None),
    ("de_ancient", -2953.0, 2164.0, 5.0, None),
    ("de_anubis", -2796.0, 3328.0, 5.22, None),
    ("de_train", -2308.0, 2078.0, 4.082077, Some(-50.0)),
    ("de_vertigo", -3168.0, 1762.0, 4.0, Some(11700.0)),
    ("de_cache", -2000.0, 3250.0, 5.5, None),
];

impl MapMeta {
    /// Built-in values, overridden by `map_data.json` from awpy-data when it was downloaded.
    pub fn get(paths: &Paths, map: &str) -> Option<MapMeta> {
        if let Some(m) = from_json(paths, map) {
            return Some(m);
        }
        BUILTIN.iter().find(|b| b.0 == map).map(|b| MapMeta { name: b.0.into(), pos_x: b.1, pos_y: b.2, scale: b.3, lower_z: b.4 })
    }

    /// World (x, y) → radar pixels on the 1024² image.
    pub fn to_px(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.pos_x) / self.scale, (self.pos_y - y) / self.scale)
    }

    pub fn to_world(&self, px: f32, py: f32) -> (f32, f32) {
        (px * self.scale + self.pos_x, self.pos_y - py * self.scale)
    }

    pub fn is_lower(&self, z: f32) -> bool {
        self.lower_z.is_some_and(|l| z < l)
    }

    /// World units per radar pixel.
    pub fn units_per_px(&self) -> f32 {
        self.scale
    }
}

fn from_json(paths: &Paths, map: &str) -> Option<MapMeta> {
    let text = std::fs::read_to_string(paths.maps().join("map_data.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let m = v.get(map)?;
    let f = |k: &str| m.get(k).and_then(|x| x.as_f64()).map(|x| x as f32);
    let lower = f("lower_level_max_units").filter(|z| *z > -5000.0);
    Some(MapMeta { name: map.into(), pos_x: f("pos_x")?, pos_y: f("pos_y")?, scale: f("scale").filter(|s| *s > 0.0)?, lower_z: lower })
}

/// Path of the radar PNG (upper or lower level), if it is on disk.
pub fn radar_image(paths: &Paths, map: &str, lower: bool) -> Option<PathBuf> {
    let name = if lower { format!("{map}_lower.png") } else { format!("{map}.png") };
    let p = paths.maps().join(name);
    p.exists().then_some(p)
}

pub fn have_radars(paths: &Paths) -> bool {
    radar_image(paths, "de_mirage", false).is_some()
}

const SOURCES: &[&str] = &[
    "https://github.com/pnxenopoulos/awpy-data/releases/latest/download/",
    "https://github.com/pnxenopoulos/awpy-data/releases/download/2000952/",
];

/// Download `images.zip` (~3 MB) and `map_data.json` from awpy-data and unpack the radar PNGs.
pub fn download_radars(paths: &Paths) -> Result<usize> {
    let dir = paths.maps();
    std::fs::create_dir_all(&dir)?;
    let agent = crate::faceit::agent(Some(Duration::from_secs(120)));
    let get = |name: &str| -> Result<Vec<u8>> {
        let mut last = anyhow!("нет источников");
        for base in SOURCES {
            let url = format!("{base}{name}");
            match agent.get(&url).call() {
                Ok(resp) if resp.status().as_u16() == 200 => {
                    let mut buf = vec![];
                    resp.into_body().into_reader().take(64 << 20).read_to_end(&mut buf)?;
                    return Ok(buf);
                }
                Ok(resp) => last = anyhow!("{url}: HTTP {}", resp.status().as_u16()),
                Err(e) => last = anyhow!("{url}: {e}"),
            }
        }
        Err(last)
    };
    let zip = get("images.zip")?;
    let mut n = 0;
    for (name, data) in unzip(&zip)? {
        let file = name.rsplit('/').next().unwrap_or(&name).to_string();
        if !file.ends_with(".png") || !(file.starts_with("de_") || file.starts_with("cs_") || file.starts_with("ar_")) {
            continue;
        }
        if file.contains("..") || file.contains('\\') {
            continue;
        }
        std::fs::write(dir.join(&file), data)?;
        n += 1;
    }
    if n == 0 {
        bail!("в images.zip нет радаров");
    }
    if let Ok(j) = get("map_data.json")
        && serde_json::from_slice::<serde_json::Value>(&j).is_ok() {
            std::fs::write(dir.join("map_data.json"), j)?;
        }
    Ok(n)
}

/// Minimal ZIP reader (stored and deflate entries), enough for one release archive.
fn unzip(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let u16_at = |i: usize| -> Result<u16> { data.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).context("zip: обрезан") };
    let u32_at = |i: usize| -> Result<u32> { data.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).context("zip: обрезан") };
    // end of central directory: last 0x06054b50 within the final 64 KiB
    let min = data.len().saturating_sub(65_557);
    let eocd = (min..data.len().saturating_sub(21)).rev().find(|&i| u32_at(i).ok() == Some(0x0605_4b50)).context("zip: нет оглавления")?;
    let count = u16_at(eocd + 10)? as usize;
    let mut off = u32_at(eocd + 16)? as usize;
    let mut out = vec![];
    for _ in 0..count {
        if u32_at(off)? != 0x0201_4b50 {
            bail!("zip: битое оглавление");
        }
        let method = u16_at(off + 10)?;
        let csize = u32_at(off + 20)? as usize;
        let usize_ = u32_at(off + 24)? as usize;
        let nlen = u16_at(off + 28)? as usize;
        let elen = u16_at(off + 30)? as usize;
        let clen = u16_at(off + 32)? as usize;
        let local = u32_at(off + 42)? as usize;
        let name = String::from_utf8_lossy(data.get(off + 46..off + 46 + nlen).context("zip: имя")?).to_string();
        off += 46 + nlen + elen + clen;
        if name.ends_with('/') {
            continue;
        }
        if u32_at(local)? != 0x0403_4b50 {
            bail!("zip: битый заголовок {name}");
        }
        let start = local + 30 + u16_at(local + 26)? as usize + u16_at(local + 28)? as usize;
        let raw = data.get(start..start + csize).context("zip: данные")?;
        let body = match method {
            0 => raw.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(usize_);
                flate2::read::DeflateDecoder::new(raw).take(usize_ as u64 + 1).read_to_end(&mut v)?;
                v
            }
            m => bail!("zip: метод сжатия {m} не поддерживается ({name})"),
        };
        out.push((name, body));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radar_roundtrip() {
        let m = MapMeta { name: "de_mirage".into(), pos_x: -3230.0, pos_y: 1713.0, scale: 5.0, lower_z: None };
        let (px, py) = m.to_px(-3230.0, 1713.0);
        assert_eq!((px, py), (0.0, 0.0));
        let (px, py) = m.to_px(-3230.0 + 5.0 * 512.0, 1713.0 - 5.0 * 100.0);
        assert!((px - 512.0).abs() < 1e-3 && (py - 100.0).abs() < 1e-3);
        let (x, y) = m.to_world(px, py);
        assert!((x - (-3230.0 + 2560.0)).abs() < 1e-2 && (y - 1213.0).abs() < 1e-2);
    }

    #[test]
    fn unzip_stored_and_deflate() {
        use std::io::Write;
        // build a two-entry zip by hand
        let a = b"hello".to_vec();
        let mut enc = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::default());
        enc.write_all(b"world world world").unwrap();
        let b = enc.finish().unwrap();
        let mut zip = vec![];
        let mut central = vec![];
        for (name, data, method, usize_) in [("a.txt", &a, 0u16, 5u32), ("dir/b.png", &b, 8u16, 17u32)] {
            let local = zip.len() as u32;
            zip.extend(0x0403_4b50u32.to_le_bytes());
            zip.extend([20, 0, 0, 0]);
            zip.extend(method.to_le_bytes());
            zip.extend([0; 8]); // time, date, crc
            zip.extend((data.len() as u32).to_le_bytes());
            zip.extend(usize_.to_le_bytes());
            zip.extend((name.len() as u16).to_le_bytes());
            zip.extend(0u16.to_le_bytes());
            zip.extend(name.as_bytes());
            zip.extend(data.iter());
            central.extend(0x0201_4b50u32.to_le_bytes());
            central.extend([20, 0, 20, 0, 0, 0]);
            central.extend(method.to_le_bytes());
            central.extend([0; 8]);
            central.extend((data.len() as u32).to_le_bytes());
            central.extend(usize_.to_le_bytes());
            central.extend((name.len() as u16).to_le_bytes());
            central.extend([0; 12]);
            central.extend(local.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let cd_off = zip.len() as u32;
        let cd_len = central.len() as u32;
        zip.extend(central);
        zip.extend(0x0605_4b50u32.to_le_bytes());
        zip.extend([0; 4]);
        zip.extend(2u16.to_le_bytes());
        zip.extend(2u16.to_le_bytes());
        zip.extend(cd_len.to_le_bytes());
        zip.extend(cd_off.to_le_bytes());
        zip.extend([0; 2]);
        let files = unzip(&zip).unwrap();
        assert_eq!(files[0], ("a.txt".to_string(), b"hello".to_vec()));
        assert_eq!(files[1], ("dir/b.png".to_string(), b"world world world".to_vec()));
    }
}
