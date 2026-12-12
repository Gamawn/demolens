//! Finds demos the browser downloaded: files whose name contains the match id.
//! A file counts as finished when its name is a demo name and its size did not change between two scans.

use crate::demo::source::is_demo_name;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const PARTIAL: &[&str] = &[".crdownload", ".part", ".tmp", ".download", ".partial"];

#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// Still downloading (browser temp name, or size still changing).
    Partial { path: PathBuf, size: u64 },
    Ready { path: PathBuf, size: u64 },
}

#[derive(Default)]
pub struct Watcher {
    last_size: HashMap<String, u64>,
}

impl Watcher {
    /// Look for the demo of `match_id` in `dirs`.
    pub fn check(&mut self, match_id: &str, dirs: &[PathBuf]) -> Option<Found> {
        let id = match_id.to_lowercase();
        let mut partial: Option<(PathBuf, u64)> = None;
        for d in dirs {
            let Ok(rd) = std::fs::read_dir(d) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if !name.contains(&id) {
                    continue;
                }
                let Ok(md) = e.metadata() else { continue };
                if !md.is_file() {
                    continue;
                }
                let size = md.len();
                if PARTIAL.iter().any(|p| name.ends_with(p)) {
                    partial = Some((e.path(), size));
                } else if is_demo_name(&name) {
                    let prev = self.last_size.insert(id.clone(), size);
                    if prev == Some(size) && size > 0 {
                        return Some(Found::Ready { path: e.path(), size });
                    }
                    return Some(Found::Partial { path: e.path(), size });
                }
            }
        }
        partial.map(|(path, size)| Found::Partial { path, size })
    }
}

/// Demo files in `dir` (non-recursive) that look like FACEIT demos: (match id, path).
pub fn faceit_demos_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let re = regex::Regex::new(r"(?i)1-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap();
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !is_demo_name(&name) {
                continue;
            }
            if let Some(m) = re.find(&name) {
                out.push((m.as_str().to_lowercase(), e.path()));
            }
        }
    }
    out
}

pub fn match_id_in(text: &str) -> Vec<String> {
    let re = regex::Regex::new(r"(?i)1-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap();
    let mut v: Vec<String> = re.find_iter(text).map(|m| m.as_str().to_lowercase()).collect();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_partial_then_ready() {
        let dir = std::env::temp_dir().join(format!("demolens-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = "1-0a1b2c3d-1111-4222-8333-444455556666";
        let part = dir.join(format!("{id}-1-1.dem.zst.crdownload"));
        std::fs::write(&part, b"abc").unwrap();
        let mut w = Watcher::default();
        assert!(matches!(w.check(id, std::slice::from_ref(&dir)), Some(Found::Partial { .. })));
        let done = dir.join(format!("{id}-1-1.dem.zst"));
        std::fs::rename(&part, &done).unwrap();
        // first sighting of the final name: size not yet confirmed stable
        assert!(matches!(w.check(id, std::slice::from_ref(&dir)), Some(Found::Partial { .. })));
        assert_eq!(w.check(id, std::slice::from_ref(&dir)), Some(Found::Ready { path: done.clone(), size: 3 }));
        assert!(w.check("1-00000000-0000-0000-0000-000000000000", std::slice::from_ref(&dir)).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn extracts_ids() {
        let ids = match_id_in("https://www.faceit.com/ru/cs2/room/1-0A1B2C3D-1111-4222-8333-444455556666/scoreboard x");
        assert_eq!(ids, vec!["1-0a1b2c3d-1111-4222-8333-444455556666"]);
    }
}
