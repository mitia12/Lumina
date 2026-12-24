use anyhow::{ensure, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn ext(p: &Path) -> String {
    p.extension()
        .and_then(|x| x.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
pub fn kind(p: &Path) -> &'static str {
    match ext(p).as_str() {
        "jpg" | "jpeg" | "jfif" | "png" | "gif" | "webp" | "bmp" | "avif" | "svg" | "ico"
        | "tif" | "tiff" => "image",
        "mp4" | "webm" | "mov" | "m4v" | "avi" | "mkv" | "wmv" | "mpeg" | "mpg" | "ogv" | "3gp" => {
            "video"
        }
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "wma" | "aif"
        | "aiff" => "audio",
        _ => "file",
    }
}
pub fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}
pub fn time(t: std::io::Result<SystemTime>) -> u128 {
    t.ok()
        .and_then(|x| x.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default()
        .as_nanos()
}
pub fn version(m: &fs::Metadata) -> u64 {
    (time(m.modified()) as u64 ^ m.len().rotate_left(17)) & ((1 << 53) - 1)
}
pub fn entry(p: &Path) -> Result<Value> {
    let m = p.metadata()?;
    Ok(
        json!({"path":p,"name":name(p),"kind":if m.is_dir(){"directory"}else{kind(p)},"version":version(&m)}),
    )
}
pub fn relative(base: &Path, p: &Path) -> PathBuf {
    let mut parent = base;
    let mut rel = PathBuf::new();
    while !p.starts_with(parent) {
        let Some(next) = parent.parent() else {
            return p.to_owned();
        };
        parent = next;
        rel.push("..");
    }
    rel.push(p.strip_prefix(parent).unwrap());
    if rel.as_os_str().is_empty() {
        rel.push(".")
    }
    rel
}
pub fn is_link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.is_symlink()
    }
}

// A tuple keeps names and directories compact across the WebView boundary.
// The UI derives full URLs only for the rows that it paints.
#[derive(Serialize, Debug)]
struct Row(String, String, &'static str, u64, #[serde(skip)] String);

fn sort_key(name: &str) -> String {
    // Keep Cyrillic before Latin, fold case and compare digit groups numerically.
    let mut key = String::with_capacity(name.len() + 8);
    let mut chars = name.chars().flat_map(char::to_lowercase).peekable();
    while let Some(c) = chars.next() {
        match c {
            '0'..='9' => {
                key.push('0');
                let mark = key.len();
                key.push('\0');
                let mut n = 0;
                let mut digit = c;
                loop {
                    if n != 0 || digit != '0' {
                        key.push(digit);
                        n += 1;
                    }
                    if !chars.peek().is_some_and(char::is_ascii_digit) {
                        break;
                    }
                    digit = chars.next().unwrap();
                }
                key.replace_range(
                    mark..mark + 1,
                    &char::from_u32(n).unwrap_or(char::MAX).to_string(),
                );
            }
            'а'..='я' | 'ё' => {
                key.push('@');
                key.push(if c == 'ё' { 'е' } else { c });
            }
            _ => key.push(c),
        }
    }
    key
}

fn read(
    base: &Path,
    dir: &Path,
    recursive: bool,
    ticket: u64,
    active: &AtomicU64,
) -> Result<(Vec<Row>, Vec<PathBuf>)> {
    let mut rows = Vec::new();
    let mut next = Vec::new();
    let rel = dir.strip_prefix(base)?.to_string_lossy();
    for (i, child) in fs::read_dir(dir)?.enumerate() {
        if i % 256 == 0 && recursive {
            ensure!(ticket == active.load(Relaxed), "Запрос отменён");
        }
        let Ok(child) = child else { continue };
        let Ok(t) = child.file_type() else { continue };
        if !t.is_dir() && !t.is_file() {
            continue;
        }
        // WIN32_FIND_DATA already contains times and sizes, no extra stat per file on Windows.
        let meta = child.metadata().ok();
        if meta.as_ref().is_some_and(is_link) {
            continue;
        }
        if t.is_dir() && recursive {
            next.push(child.path());
            continue;
        }
        let Ok(name) = child.file_name().into_string() else {
            continue;
        };
        let k = if t.is_dir() {
            "directory"
        } else {
            kind(Path::new(&name))
        };
        let version = if t.is_dir() {
            0
        } else {
            meta.as_ref().map(version).unwrap_or(0)
        };
        let key = sort_key(&name);
        rows.push(Row(name, rel.to_string(), k, version, key));
    }
    Ok((rows, next))
}
pub fn scan(base: &Path, recursive: bool, ticket: u64, active: &AtomicU64) -> Result<Vec<u8>> {
    let (mut rows, mut queue) = read(base, base, recursive, ticket, active)?;
    if !queue.is_empty() {
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
        std::thread::scope(|scope| -> Result<()> {
            let (send, recv) = crossbeam_channel::unbounded::<PathBuf>();
            let (done, results) = crossbeam_channel::unbounded();
            for _ in 0..workers {
                let (recv, done) = (recv.clone(), done.clone());
                scope.spawn(move || {
                    for dir in recv {
                        if done.send(read(base, &dir, true, ticket, active)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(done);
            let mut inflight = 0;
            while !queue.is_empty() || inflight > 0 {
                ensure!(ticket == active.load(Relaxed), "Запрос отменён");
                while inflight < workers * 2 && !queue.is_empty() {
                    send.send(queue.pop().unwrap())?;
                    inflight += 1;
                }
                if let Ok((mut more, mut subdirs)) = results.recv()? {
                    queue.append(&mut subdirs);
                    rows.append(&mut more);
                }
                inflight -= 1;
            }
            Ok(())
        })?;
    }
    rows.sort_unstable_by(|a, b| {
        let first = (b.2 == "directory").cmp(&(a.2 == "directory"));
        if first != Ordering::Equal {
            return first;
        }
        a.4.cmp(&b.4)
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    Ok(serde_json::to_vec(&rows)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_and_cancel() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path();
        let a = AtomicU64::new(1);
        fs::create_dir(p.join("dir"))?;
        for f in ["Фото11.JpG", "фото2.jpg", "dir/1.mp4", "2.wav", "%5F.md"] {
            fs::write(p.join(f), b"x")?;
        }
        let list: Value = serde_json::from_slice(&scan(p, false, 1, &a)?)?;
        assert_eq!(list[0][2], "directory");
        assert_eq!(list[3][0], "фото2.jpg");
        let list: Value = serde_json::from_slice(&scan(p, true, 1, &a)?)?;
        assert_eq!(list[1][1], "dir");
        assert_eq!(list[1][2], "video");
        assert!(scan(p, true, 2, &a).is_err());
        Ok(())
    }
}
