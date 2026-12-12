//! Opening `.dem`, `.dem.zst` and `.dem.gz` files as one contiguous byte slice.
//! Compressed demos are unpacked into a temp file that is memory-mapped and removed on drop.

use anyhow::{Context, Result, bail};
use memmap2::Mmap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

pub struct DemoBytes {
    mmap: Mmap,
    temp: Option<PathBuf>,
}

impl DemoBytes {
    pub fn bytes(&self) -> &[u8] {
        &self.mmap
    }
}

impl Drop for DemoBytes {
    fn drop(&mut self) {
        if let Some(t) = self.temp.take() {
            // the mapping must be gone before Windows lets us delete the file
            let empty = memmap2::MmapOptions::new().len(1).map_anon().ok();
            if let Some(e) = empty {
                let _ = std::mem::replace(&mut self.mmap, e.make_read_only().expect("anon map"));
            }
            let _ = std::fs::remove_file(t);
        }
    }
}

pub fn is_demo_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".dem") || l.ends_with(".dem.zst") || l.ends_with(".dem.gz") || l.ends_with(".dem.bz2")
}

/// Open a demo. `tmp_dir` receives the unpacked copy of compressed demos.
/// `progress` gets the fraction of the compressed input consumed.
pub fn open(path: &Path, tmp_dir: &Path, progress: &dyn Fn(f32)) -> Result<DemoBytes> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    if name.ends_with(".dem") {
        let f = File::open(path).with_context(|| format!("не открыть {}", path.display()))?;
        let mmap = unsafe { Mmap::map(&f)? };
        return Ok(DemoBytes { mmap, temp: None });
    }
    let total = std::fs::metadata(path)?.len().max(1);
    std::fs::create_dir_all(tmp_dir)?;
    let tmp = tmp_dir.join(format!("{}-{}.dem", std::process::id(), name.replace(['.', ' '], "_")));
    {
        let src = File::open(path).with_context(|| format!("не открыть {}", path.display()))?;
        let counted = Counting { inner: BufReader::with_capacity(1 << 20, src), read: 0, total, progress };
        let mut dst = BufWriter::with_capacity(1 << 20, File::create(&tmp)?);
        if name.ends_with(".zst") {
            let mut dec = zstd::stream::read::Decoder::new(counted)?;
            std::io::copy(&mut dec, &mut dst).context("распаковка .zst")?;
        } else if name.ends_with(".gz") {
            let mut dec = flate2::read::GzDecoder::new(counted);
            std::io::copy(&mut dec, &mut dst).context("распаковка .gz")?;
        } else {
            bail!("неизвестный формат: {name} (нужен .dem, .dem.zst или .dem.gz)");
        }
        dst.flush()?;
    }
    let f = File::open(&tmp)?;
    let mmap = unsafe { Mmap::map(&f)? };
    Ok(DemoBytes { mmap, temp: Some(tmp) })
}

struct Counting<'a, R> {
    inner: R,
    read: u64,
    total: u64,
    progress: &'a dyn Fn(f32),
}

impl<R: Read> Read for Counting<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let before = self.read * 50 / self.total;
        self.read += n as u64;
        if self.read * 50 / self.total != before {
            (self.progress)(self.read as f32 / self.total as f32);
        }
        Ok(n)
    }
}
