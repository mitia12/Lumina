use crate::{
    catalog::{ext, kind, time},
    files::safe,
    platform, Library,
};
use anyhow::{bail, ensure, Context, Result};
use http_range::HttpRange;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use tauri::{
    http::{Request, Response},
    UriSchemeResponder,
};

const UI_ORIGIN: &str = if cfg!(windows) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};
type Reply = Response<Vec<u8>>;
type Job = Box<dyn FnOnce() + Send + 'static>;
type Pool = crossbeam_channel::Sender<Job>;
fn pool(n: usize) -> Pool {
    let (tx, rx) = crossbeam_channel::unbounded::<Job>();
    for _ in 0..n {
        let rx = rx.clone();
        thread::spawn(move || {
            for job in rx {
                job();
            }
        });
    }
    tx
}
pub struct Media {
    root: PathBuf,
    ffmpeg: PathBuf,
    thumbs: Pool,
    previews: Pool,
    reads: Pool,
    locks: Vec<Mutex<()>>,
    writes: AtomicUsize,
}
impl Media {
    pub fn new(root: PathBuf) -> Result<Arc<Self>> {
        let mut ffmpeg = std::env::current_exe()?.with_file_name(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        if !cfg!(windows) && !ffmpeg.is_file() {
            ffmpeg = "ffmpeg".into();
        }
        fs::create_dir_all(root.join("thumb"))?;
        fs::create_dir_all(root.join("preview"))?;
        let cache = Arc::new(Self {
            root,
            ffmpeg,
            thumbs: pool(4),
            previews: pool(2),
            reads: pool(4),
            locks: (0..257).map(|_| Mutex::new(())).collect(),
            writes: AtomicUsize::new(0),
        });
        let c = cache.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(8));
            c.prune();
        });
        Ok(cache)
    }
    fn prune(&self) {
        for (dir, extension, limit) in [
            ("thumb", "jpg", 768u64 << 20),
            ("preview", "webm", 1536u64 << 20),
        ] {
            let Ok(entries) = fs::read_dir(self.root.join(dir)) else {
                continue;
            };
            let mut total = 0;
            let mut files = Vec::new();
            for entry in entries.flatten() {
                let Ok(m) = entry.metadata() else { continue };
                if !m.is_file() {
                    continue;
                }
                let Ok(modified) = m.modified() else { continue };
                if entry.file_name().to_string_lossy().starts_with("tmp-") {
                    if modified.elapsed().unwrap_or_default().as_secs() > 3600 {
                        let _ = fs::remove_file(entry.path());
                    }
                } else if ext(&entry.path()) == extension {
                    total += m.len();
                    files.push((modified, m.len(), entry.path()));
                }
            }
            if total <= limit {
                continue;
            }
            files.sort_unstable_by_key(|x| x.0);
            for (_, size, path) in files {
                if total <= limit * 9 / 10 {
                    break;
                }
                if fs::remove_file(path).is_ok() {
                    total -= size;
                }
            }
        }
    }
    fn ffmpeg(
        &self,
        input: &Path,
        out: &Path,
        high: bool,
        preview: bool,
        duration: f64,
    ) -> Result<()> {
        let mut cmd = Command::new(&self.ffmpeg);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-protocol_whitelist",
                "file,pipe",
                "-threads",
                "2",
                "-i",
            ])
            .arg(input)
            .args(["-map", "0:v:0", "-an", "-sn", "-dn", "-filter_threads", "1"]);
        if preview {
            let (w, h, fps, b, max, buf) = if high {
                (1280, 720, 24, "1200k", "1600k", "3200k")
            } else {
                (360, 202, 12, "220k", "300k", "600k")
            };
            cmd.args(["-t",&duration.to_string(),"-vf",&format!("fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2"),
                "-c:v","libvpx","-deadline","realtime","-cpu-used","8","-b:v",b,"-maxrate",max,"-bufsize",buf,"-threads","2","-f","webm"]);
        } else {
            cmd.args([
                "-frames:v",
                "1",
                "-vf",
                if high {
                    "scale=1280:960:force_original_aspect_ratio=decrease"
                } else {
                    "scale=480:360:force_original_aspect_ratio=decrease"
                },
                "-c:v",
                "mjpeg",
                "-q:v",
                if high { "2" } else { "3" },
                "-threads",
                "1",
                "-f",
                "image2",
                "-update",
                "1",
            ]);
        }
        let mut child = cmd
            .arg("-y")
            .arg(out)
            .spawn()
            .context("Не найден FFmpeg рядом с Lumina")?;
        let deadline = Instant::now() + Duration::from_secs(if high && preview { 120 } else { 30 });
        loop {
            if let Some(result) = child.try_wait()? {
                ensure!(result.success(), "FFmpeg не смог создать превью.");
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Превышено время подготовки");
            }
            thread::sleep(Duration::from_millis(12));
        }
        Ok(())
    }
    fn cached(&self, p: &Path, preview: bool, high: bool, duration: f64) -> Result<PathBuf> {
        let meta = p.metadata()?;
        let (dir, extension) = if preview {
            ("preview", "webm")
        } else {
            ("thumb", "jpg")
        };
        let key = Sha256::digest(
            format!(
                "{}|{}|{}|{high}|{duration}",
                p.display(),
                meta.len(),
                time(meta.modified())
            )
            .as_bytes(),
        );
        let target = self.root.join(dir).join(format!("{key:x}.{extension}"));
        let _lock = self.locks[u16::from_le_bytes([key[0], key[1]]) as usize % self.locks.len()]
            .lock()
            .unwrap();
        if let Ok(existing) = target.metadata() {
            if existing.len() > 0 {
                if existing.modified()?.elapsed().unwrap_or_default().as_secs() > 3600 {
                    if let Ok(f) = File::options().write(true).open(&target) {
                        let _ = f.set_modified(SystemTime::now());
                    }
                }
                return Ok(target);
            }
        }
        let tmp = target.with_file_name(format!("tmp-{}.{extension}", uuid::Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let (w, h, q) = if high {
                (1280, 960, 86)
            } else {
                (480, 360, 72)
            };
            if preview || !platform::thumbnail(p, &tmp, w, h, q) {
                self.ffmpeg(p, &tmp, high, preview, duration)?;
            }
            ensure!(tmp.metadata()?.len() > 0, "Пустое превью");
            fs::rename(&tmp, &target)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result?;
        if self.writes.fetch_add(1, Ordering::Relaxed) % 256 == 255 {
            self.prune();
        }
        Ok(target)
    }
    pub fn submit(
        self: &Arc<Self>,
        lib: Arc<Library>,
        req: Request<Vec<u8>>,
        reply: UriSchemeResponder,
    ) {
        let route = req.uri().path().trim_matches('/').to_owned();
        let queue = match route.as_str() {
            "thumb" => &self.thumbs,
            "preview" => &self.previews,
            _ => &self.reads,
        };
        let me = self.clone();
        let _ = queue.send(Box::new(move || {
            let response = me.respond(&lib, &route, &req).unwrap_or_else(|_| {
                Response::builder()
                    .header("Access-Control-Allow-Origin", UI_ORIGIN)
                    .status(404)
                    .body(Vec::new())
                    .unwrap()
            });
            reply.respond(response);
        }));
    }
    fn respond(&self, lib: &Library, route: &str, req: &Request<Vec<u8>>) -> Result<Reply> {
        let args: HashMap<_, _> =
            url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).collect();
        let p = safe(
            &lib.roots(),
            Path::new(args.get("path").context("Путь")?.as_ref()),
        )?;
        ensure!(p.is_file() && kind(&p) != "file", "Не медиафайл");
        let high = args.get("quality").is_some_and(|s| s == "high");
        let duration = args
            .get("duration")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.)
            .unwrap_or(2.5)
            .clamp(0.5, 120.);
        let file = match route {
            "thumb" => self.cached(&p, false, high, 0.)?,
            "preview" if kind(&p) == "video" => self
                .cached(&p, true, high, (duration * 10.).round() / 10.)
                .unwrap_or(p),
            "asset" => p,
            _ => bail!("Неизвестный ресурс"),
        };
        stream(&file, req)
    }
}
fn mime(path: &Path) -> &'static str {
    match ext(path).as_str() {
        "png" => "image/png",
        "gif" => "image/gif",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mkv" => "video/x-matroska",
        "wmv" => "video/x-ms-wmv",
        "mpeg" | "mpg" => "video/mpeg",
        "ogv" => "video/ogg",
        "3gp" => "video/3gpp",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "wma" => "audio/x-ms-wma",
        "aif" | "aiff" => "audio/aiff",
        _ => "application/octet-stream",
    }
}
fn stream(p: &Path, req: &Request<Vec<u8>>) -> Result<Reply> {
    let mut f = File::open(p)?;
    let len = f.metadata()?.len();
    let mut response = Response::builder()
        .header("Content-Type", mime(p))
        .header("Accept-Ranges", "bytes")
        .header("Access-Control-Allow-Origin", UI_ORIGIN)
        .header("Access-Control-Expose-Headers", "Content-Range")
        .header("X-Content-Type-Options", "nosniff")
        .header(
            "Content-Security-Policy",
            "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        )
        .header(
            "Cache-Control",
            if req.uri().query().is_some_and(|q| q.contains("&v=")) {
                "private, max-age=86400"
            } else {
                "no-store"
            },
        );
    if req.method() == "HEAD" || len == 0 {
        return Ok(response.header("Content-Length", len).body(vec![])?);
    }
    let mut n = len;
    if let Some(range) = req.headers().get("range") {
        let ranges = HttpRange::parse(range.to_str()?, len).unwrap_or_default();
        let Some(range) = ranges.first().filter(|r| r.start < len && r.length > 0) else {
            return Ok(response
                .status(416)
                .header("Content-Range", format!("bytes */{len}"))
                .body(vec![])?);
        };
        n = range.length.min(2 * 1024 * 1024).min(len - range.start);
        f.seek(SeekFrom::Start(range.start))?;
        response = response.status(206).header(
            "Content-Range",
            format!("bytes {}-{}/{len}", range.start, range.start + n - 1),
        );
    } else if len > 8 * 1024 * 1024 && matches!(kind(p), "video" | "audio") {
        n = 2 * 1024 * 1024;
        response = response
            .status(206)
            .header("Content-Range", format!("bytes 0-{}/{len}", n - 1));
    }
    ensure!(n <= 512 * 1024 * 1024, "Слишком большой запрос.");
    let mut data = vec![0; n as usize];
    f.read_exact(&mut data)?;
    Ok(response.header("Content-Length", n).body(data)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path().join("test.mp4");
        fs::write(&p, b"0123456789")?;
        for (r, code, s) in [
            ("bytes=3-5", 206, "345"),
            ("bytes=7-", 206, "789"),
            ("bytes=-2", 206, "89"),
            ("bytes=100-", 416, ""),
        ] {
            let res = stream(&p, &Request::builder().header("Range", r).body(vec![])?)?;
            assert_eq!(res.status(), code);
            assert_eq!(res.body(), s.as_bytes());
        }
        Ok(())
    }
}
