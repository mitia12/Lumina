#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod board;
mod catalog;
mod files;
mod media;
mod platform;
use anyhow::{bail, ensure, Context, Result};
use catalog::{entry, name};
use files::{checked_name, mutable, safe};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
};
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, WindowEvent};

#[derive(Default, Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Session {
    roots: Vec<PathBuf>,
    restore_enabled: bool,
    current_directory: Option<PathBuf>,
    expanded_paths: Vec<PathBuf>,
    recursive: bool,
}
impl Session {
    fn clean(&mut self) {
        self.current_directory = self
            .current_directory
            .as_ref()
            .and_then(|p| safe(&self.roots, p).ok())
            .filter(|p| p.is_dir());
        self.expanded_paths
            .retain(|p| p.is_absolute() && self.roots.iter().any(|r| p.starts_with(r)));
        self.expanded_paths.sort();
        self.expanded_paths.dedup();
    }
    fn restore(file: &Path) -> Self {
        let mut s: Self = fs::read(file)
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default();
        if !s.restore_enabled {
            return Self::default();
        }
        s.roots = std::mem::take(&mut s.roots)
            .iter()
            .filter(|p| p.is_absolute())
            .filter_map(|p| dunce::canonicalize(p).ok())
            .filter(|p| p.is_dir())
            .collect();
        // The Electron session stored these keys in lowercase on Windows.
        #[cfg(windows)]
        for p in &mut s.expanded_paths {
            if let Some(q) = p
                .is_absolute()
                .then(|| dunce::canonicalize(&*p).ok())
                .flatten()
            {
                *p = q;
            }
        }
        s.clean();
        s
    }
}
struct Library {
    session: Mutex<Session>,
    session_path: PathBuf,
    copied: Mutex<Vec<PathBuf>>,
    dropped: Mutex<Vec<PathBuf>>,
    epoch: Arc<AtomicU64>,
    outbound: AtomicBool,
    scans: AtomicU64,
    mutations: Mutex<()>,
}
impl Library {
    fn roots(&self) -> Vec<PathBuf> {
        self.session.lock().unwrap().roots.clone()
    }
    fn list(&self) -> Value {
        Value::Array(
            self.roots()
                .iter()
                .map(|p| json!({"name":name(p),"path":p,"kind":"directory"}))
                .collect(),
        )
    }
    fn watch(&self, app: &AppHandle) {
        let generation = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        for root in self.roots() {
            let (app, epoch) = (app.clone(), self.epoch.clone());
            thread::spawn(move || platform::watch(app, root, epoch, generation));
        }
    }
    fn persist(&self, change: impl FnOnce(&mut Session)) -> Result<()> {
        let mut stored = self.session.lock().unwrap();
        let mut next = stored.clone();
        change(&mut next);
        if next == *stored && self.session_path.exists() {
            return Ok(());
        }
        next.clean();
        files::atomic(&self.session_path, &serde_json::to_vec(&next)?, false, None)?;
        *stored = next;
        Ok(())
    }
}

#[tauri::command]
async fn scan(
    lib: tauri::State<'_, Arc<Library>>,
    directory: PathBuf,
    recursive: bool,
) -> Result<tauri::ipc::Response, String> {
    let lib = lib.inner().clone();
    let ticket = if recursive {
        lib.scans.fetch_add(1, Ordering::Relaxed) + 1
    } else {
        0
    };
    tauri::async_runtime::spawn_blocking(move || {
        safe(&lib.roots(), &directory)
            .and_then(|p| catalog::scan(&p, recursive, ticket, &lib.scans))
            .map(tauri::ipc::Response::new)
            .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn action(app: &AppHandle, lib: &Library, op: &str, a: Value) -> Result<Value> {
    let _guard = if matches!(
        op,
        "roots"
            | "session"
            | "info"
            | "read_text"
            | "read_board"
            | "attach"
            | "drag"
            | "reveal"
            | "open"
    ) {
        None
    } else {
        Some(lib.mutations.lock().unwrap())
    };
    let roots = lib.roots();
    let arg = |i: usize| a[i].as_str().context("Не задан аргумент.");
    let path = |i| safe(&roots, Path::new(arg(i)?));
    let paths = |i: usize| -> Result<Vec<PathBuf>> { Ok(serde_json::from_value(a[i].clone())?) };
    match op {
        "roots" => return Ok(lib.list()),
        "session" => return Ok(serde_json::to_value(&*lib.session.lock().unwrap())?),
        "save_session" => {
            let mut session: Session = serde_json::from_value(a[0].clone())?;
            session.roots = roots;
            lib.persist(|s| *s = session)?;
        }
        "choose" => {
            let mut dialog = rfd::FileDialog::new().set_title("Добавить папки с файлами");
            if let Some(window) = app.get_webview_window("main") {
                dialog = dialog.set_parent(&window);
            }
            let Some(chosen) = dialog.pick_folders() else {
                return Ok(Value::Null);
            };
            lib.persist(|s| {
                for p in chosen
                    .into_iter()
                    .filter_map(|x| dunce::canonicalize(x).ok())
                    .filter(|p| p.is_dir())
                {
                    if !s.roots.contains(&p) {
                        s.roots.push(p);
                    }
                }
            })?;
            lib.watch(app);
            return Ok(lib.list());
        }
        "detach" | "trash_root" => {
            let p = PathBuf::from(arg(0)?);
            ensure!(roots.contains(&p), "Папка не открыта.");
            let deleting = op == "trash_root";
            if deleting {
                ensure!(
                    p.parent().is_some() && path(0)? == p,
                    "Нельзя удалить этот корень."
                );
                platform::trash(&p)?;
            }
            lib.persist(|s| {
                s.roots.retain(|r| {
                    if deleting {
                        !r.starts_with(&p)
                    } else {
                        r != &p
                    }
                })
            })?;
            lib.watch(app);
            return Ok(lib.list());
        }
        "info" => return files::info(&path(0)?),
        "open" => open::that_detached(path(0)?)?,
        "reveal" => platform::reveal(&path(0)?)?,
        "trash" => {
            let p = path(0)?;
            mutable(&roots, &p)?;
            platform::trash(&p)?;
        }
        "mkdir" => {
            let p = path(0)?.join(checked_name(arg(1)?)?);
            fs::create_dir(&p)?;
            return entry(&p);
        }
        "rename" => {
            let p = path(0)?;
            mutable(&roots, &p)?;
            let target = p.with_file_name(checked_name(arg(1)?)?);
            if p != target {
                platform::rename(&p, &target)?;
            }
            let mut item = entry(&target)?;
            item["renamed"] = json!(p != target);
            return Ok(item);
        }
        "move" => {
            let p = path(0)?;
            mutable(&roots, &p)?;
            return files::relocate(&p, &path(1)?, &path(2)?);
        }
        "copy" | "drag" => {
            let input = paths(0)?;
            ensure!(
                !input.is_empty() && input.len() <= if op == "drag" { 256 } else { 1000 },
                "Проверьте количество выбранных элементов."
            );
            let mut selected = Vec::new();
            for p in input {
                let p = safe(&roots, &p)?;
                if op == "drag" {
                    mutable(&roots, &p)?;
                }
                if !selected.contains(&p) {
                    selected.push(p);
                }
            }
            if op == "drag" {
                let (tx, rx) = std::sync::mpsc::channel();
                let drag = selected.clone();
                let handle = app.clone();
                app.run_on_main_thread(move || {
                    let lib = handle.state::<Arc<Library>>();
                    lib.outbound.store(true, Ordering::Release);
                    let result = platform::files(&drag, platform::Transfer::Drag);
                    lib.outbound.store(false, Ordering::Release);
                    let _ = tx.send(result);
                })?;
                let done = rx.recv()??;
                let results: Vec<_> = selected
                    .iter()
                    .map(|p| json!({"path":p,"sourceExists":p.exists()}))
                    .collect();
                return Ok(json!({"items":results,"cancelled":!done}));
            }
            let mode = if a[1].as_bool().unwrap_or(false) {
                platform::Transfer::FileOnly
            } else {
                platform::Transfer::Copy
            };
            let external = platform::files(&selected, mode).unwrap_or(false);
            let count = selected.len();
            *lib.copied.lock().unwrap() = selected;
            return Ok(json!({"count":count,"external":external}));
        }
        "paste" | "import" => {
            let importing = op == "import";
            let dir = path(if importing { 1 } else { 0 })?;
            ensure!(dir.is_dir(), "Выберите папку.");
            let sources = if importing {
                let requested = paths(0)?;
                let drop = std::mem::take(&mut *lib.dropped.lock().unwrap());
                ensure!(
                    requested.len() <= 256 && requested == drop,
                    "Повторите перетаскивание файлов из Проводника."
                );
                requested
            } else {
                lib.copied.lock().unwrap().clone()
            };
            ensure!(!sources.is_empty(), "Не выбраны файлы.");
            let mut errors = Vec::new();
            let mut items = Vec::new();
            for source in sources {
                let result = if importing {
                    files::import(&source, &dir)
                } else {
                    safe(&roots, &source).and_then(|p| files::paste(&p, &dir))
                };
                match result {
                    Ok(item) => items.push(item),
                    Err(e) => errors.push(
                        json!({"path":source,"name":name(&source),"message":format!("{e:#}")}),
                    ),
                }
            }
            return Ok(if importing {
                json!({"imported":items,"errors":errors})
            } else {
                json!({"copied":items,"errors":errors})
            });
        }
        "create_board" => return board::create(&path(0)?, arg(1)?, &a[2]),
        "read_board" => return board::read(&roots, &path(0)?),
        "write_board" => return board::write(&path(0)?, &a[1], arg(2)?),
        "attach" => return board::attach(&roots, &path(0)?, &paths(1)?),
        "read_text" => return files::text(&path(0)?, None),
        "write_text" => return files::text(&path(0)?, Some(arg(1)?)),
        _ => bail!("Неизвестная команда."),
    }
    Ok(Value::Bool(true))
}

#[tauri::command]
async fn request(
    app: AppHandle,
    lib: tauri::State<'_, Arc<Library>>,
    op: String,
    args: Value,
) -> Result<Value, String> {
    let lib = lib.inner().clone();
    if op == "exit" {
        if let Some(window) = app.get_webview_window("main") {
            window.destroy().map_err(|e| e.to_string())?;
        }
        return Ok(Value::Null);
    }
    #[cfg(feature = "smoke")]
    if op == "test" {
        let data = std::env::var_os("LUMINA_SMOKE_DIR").unwrap();
        fs::write(PathBuf::from(data).join("result.json"), args.to_string()).unwrap();
        return Ok(Value::Null);
    }
    tauri::async_runtime::spawn_blocking(move || {
        action(&app, &lib, &op, args).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

const CLOSE: &str = r#"
if (window.closeLumina) {
  window.closeLumina();
} else {
  window.__TAURI__.core.invoke('request', {op:'exit',args:[]});
}"#;
fn main() {
    #[cfg(feature = "smoke")]
    let data = PathBuf::from(std::env::var_os("LUMINA_SMOKE_DIR").expect("test directory"));
    #[cfg(not(feature = "smoke"))]
    let data = {
        let directory = if cfg!(windows) {
            "LOCALAPPDATA"
        } else {
            "HOME"
        };
        PathBuf::from(std::env::var_os(directory).expect("user directory"))
            .join("LuminaGalleryRust")
    };
    fs::create_dir_all(&data).expect("Каталог настроек");
    let session_path = data.join("last-session.json");
    let mut session = Session::restore(&session_path);
    #[cfg(feature = "smoke")]
    if session.roots.is_empty() {
        session.roots = vec![dunce::canonicalize(data.join("files")).unwrap()];
    }
    #[cfg(not(feature = "smoke"))]
    if !session_path.exists() {
        if let Some(config) = std::env::var_os(if cfg!(windows) {
            "APPDATA"
        } else {
            "XDG_CONFIG_HOME"
        }) {
            for folder in ["Lumina Gallery", "lumina-gallery"] {
                let previous = Path::new(&config).join(folder).join("last-session.json");
                if previous.exists() {
                    session = Session::restore(&previous);
                    break;
                }
            }
        }
    }
    let lib = Arc::new(Library {
        session: Mutex::new(session),
        session_path,
        copied: Mutex::default(),
        dropped: Mutex::default(),
        epoch: Arc::default(),
        outbound: AtomicBool::default(),
        scans: AtomicU64::default(),
        mutations: Mutex::new(()),
    });
    let cache = media::Media::new(data.join("cache")).expect("Каталог кэша");
    let builder = tauri::Builder::default()
        .manage(lib.clone())
        .invoke_handler(tauri::generate_handler![scan, request])
        .register_asynchronous_uri_scheme_protocol("lumina", move |_, req, reply| {
            cache.submit(lib.clone(), req, reply)
        })
        .setup(|app| {
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                platform::set_taskbar_icon(&window);
            }
            app.state::<Arc<Library>>().watch(app.handle());
            Ok(())
        })
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                if let Some(web) = w.get_webview_window("main") {
                    if web.eval(CLOSE).is_ok() {
                        api.prevent_close();
                    }
                }
            }
            if let WindowEvent::DragDrop(event) = e {
                let lib = w.state::<Arc<Library>>();
                if lib.outbound.load(Ordering::Acquire) {
                    return;
                }
                match event {
                    DragDropEvent::Drop {
                        paths, position, ..
                    } if paths.len() <= 256 => {
                        *lib.dropped.lock().unwrap() = paths.clone();
                        let _ = w.emit(
                            "native-drop",
                            json!({"paths":paths,"x":position.x,"y":position.y}),
                        );
                    }
                    DragDropEvent::Over { position, .. }
                    | DragDropEvent::Enter { position, .. } => {
                        let _ = w.emit("native-hover", json!({"x":position.x,"y":position.y}));
                    }
                    _ => {
                        let _ = w.emit("native-hover", Value::Null);
                    }
                }
            }
        });
    #[cfg(feature = "smoke")]
    let builder = builder.on_page_load(|web, load| {
        if load.event() == tauri::webview::PageLoadEvent::Finished {
            let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/smoke.js");
            let _ = web.eval(fs::read_to_string(tests).expect("smoke script"));
        }
    });
    builder
        .run(tauri::generate_context!())
        .expect("Не удалось запустить Lumina");
}

#[cfg(test)]
mod session_tests {
    use super::*;
    #[test]
    fn restore_only_existing_enabled_folders() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = dunce::canonicalize(d.path())?;
        let path = root.join("last-session.json");
        fs::write(&path, "{broken")?;
        assert!(Session::restore(&path).roots.is_empty());
        let mut saved = json!({"restoreEnabled":false,"roots":[root,root.join("missing")],
            "currentDirectory":root.join("moved"),"expandedPaths":[root],"recursive":true});
        fs::write(&path, serde_json::to_vec(&saved)?)?;
        assert!(Session::restore(&path).roots.is_empty());
        saved["restoreEnabled"] = Value::Bool(true);
        fs::write(&path, serde_json::to_vec(&saved)?)?;
        let restored = Session::restore(&path);
        assert!(restored.recursive && restored.current_directory.is_none());
        assert_eq!(restored.roots, vec![root.clone()]);
        assert_eq!(restored.expanded_paths, vec![root]);
        Ok(())
    }
}
