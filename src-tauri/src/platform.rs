use anyhow::{ensure, Result};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use tauri::{AppHandle, Emitter};

#[derive(PartialEq)]
pub enum Transfer {
    Drag,
    Copy,
    FileOnly,
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};
    extern "C" {
        fn shell_set_taskbar_icon(window: *mut c_void);
        fn shell_trash(p: *const u16) -> i32;
        fn shell_show(p: *const u16) -> i32;
        fn shell_files(names: *const *const u16, count: u32, drag: i32, image: i32) -> i32;
        fn shell_thumbnail(p: *const u16, out: *const u16, w: i32, h: i32, q: u32) -> i32;
        fn shell_move(from: *const u16, to: *const u16) -> u32;
        fn watch_open(p: *const u16) -> *mut c_void;
        fn watch_next(h: *mut c_void) -> i32;
        fn watch_close(h: *mut c_void);
    }
    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain([0]).collect()
    }
    pub fn set_taskbar_icon(window: &tauri::WebviewWindow) {
        if let Ok(hwnd) = window.hwnd() {
            unsafe { shell_set_taskbar_icon(hwnd.0) }
        }
    }
    pub fn trash(p: &Path) -> Result<()> {
        ensure!(
            unsafe { shell_trash(wide(p).as_ptr()) } != 0,
            "Не удалось переместить в корзину"
        );
        Ok(())
    }
    pub fn reveal(p: &Path) -> Result<()> {
        ensure!(
            unsafe { shell_show(wide(p).as_ptr()) } != 0,
            "Проводник не открыл файл"
        );
        Ok(())
    }
    pub fn files(paths: &[PathBuf], mode: Transfer) -> Result<bool> {
        let names: Vec<_> = paths.iter().map(|p| wide(p)).collect();
        let pointers: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
        // Keep the original file as the only paste option for web uploads.
        let image = mode == Transfer::Copy
            && paths.len() == 1
            && crate::catalog::kind(&paths[0]) == "image"
            && paths[0].metadata()?.len() <= 32 * 1024 * 1024;
        let r = unsafe {
            shell_files(
                pointers.as_ptr(),
                paths.len() as u32,
                (mode == Transfer::Drag) as i32,
                image as i32,
            )
        };
        ensure!(r >= 0, "Windows не удалось передать файлы");
        Ok(r > 0)
    }
    pub fn thumbnail(p: &Path, out: &Path, w: i32, h: i32, q: u32) -> bool {
        unsafe { shell_thumbnail(wide(p).as_ptr(), wide(out).as_ptr(), w, h, q) != 0 }
    }
    pub fn rename(p: &Path, out: &Path) -> std::io::Result<()> {
        let error = unsafe { shell_move(wide(p).as_ptr(), wide(out).as_ptr()) };
        if error == 0 {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(error as i32))
        }
    }
    pub fn watch(app: AppHandle, root: PathBuf, epoch: Arc<AtomicU64>, generation: u64) {
        let handle = unsafe { watch_open(wide(&root).as_ptr()) };
        if handle.is_null() {
            return;
        }
        while epoch.load(Ordering::Relaxed) == generation {
            match unsafe { watch_next(handle) } {
                1 => {
                    let _ = app.emit("disk-change", &root);
                    std::thread::sleep(std::time::Duration::from_millis(160));
                }
                0 => (),
                _ => break,
            }
        }
        unsafe { watch_close(handle) }
    }
}

#[cfg(not(windows))]
mod sys {
    use super::*;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    pub fn trash(p: &Path) -> Result<()> {
        ensure!(
            Command::new("gio").arg("trash").arg(p).status()?.success(),
            "Корзина недоступна"
        );
        Ok(())
    }
    pub fn reveal(p: &Path) -> Result<()> {
        open::that_detached(p.parent().unwrap_or(p))?;
        Ok(())
    }
    pub fn files(paths: &[PathBuf], mode: Transfer) -> Result<bool> {
        if mode == Transfer::Drag {
            return Ok(false);
        }
        let mut command = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            let mut c = Command::new("wl-copy");
            c.args(["--type", "text/uri-list"]);
            c
        } else {
            let mut c = Command::new("xclip");
            c.args(["-selection", "clipboard", "-t", "text/uri-list", "-i"]);
            c
        };
        let mut child = command.stdin(Stdio::piped()).spawn()?;
        let mut pipe = child.stdin.take().unwrap();
        for p in paths {
            write!(
                pipe,
                "{}\r\n",
                url::Url::from_file_path(p).map_err(|_| anyhow::anyhow!("Путь"))?
            )?;
        }
        drop(pipe);
        Ok(child.wait()?.success())
    }
    pub fn thumbnail(_: &Path, _: &Path, _: i32, _: i32, _: u32) -> bool {
        false
    }
    pub fn rename(p: &Path, out: &Path) -> std::io::Result<()> {
        if out.try_exists()? {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        std::fs::rename(p, out)
    }
    pub fn watch(app: AppHandle, root: PathBuf, epoch: Arc<AtomicU64>, generation: u64) {
        while epoch.load(Ordering::Relaxed) == generation {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let _ = app.emit("disk-change", &root);
        }
    }
}
pub use sys::*;
