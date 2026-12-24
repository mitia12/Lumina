use crate::{
    catalog::{entry, ext, is_link, name, relative, time},
    platform,
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const MAX: u64 = 10 * 1024 * 1024;
pub fn checked_name(s: &str) -> Result<&str> {
    let s = s.trim();
    ensure!(
        !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\0']),
        "Введите корректное имя."
    );
    if cfg!(windows) {
        let first = s.split('.').next().unwrap().trim_end().to_ascii_uppercase();
        ensure!(
            !s.ends_with('.') && !s.chars().any(|c| c < ' ' || r#"<>:"\|?*"#.contains(c)),
            "Недопустимое имя для Windows."
        );
        ensure!(
            !matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(first.len() == 4
                    && (first.starts_with("COM") || first.starts_with("LPT"))
                    && first.as_bytes()[3].is_ascii_digit()),
            "Это имя зарезервировано Windows."
        );
    }
    Ok(s)
}
pub fn safe(roots: &[PathBuf], p: &Path) -> Result<PathBuf> {
    ensure!(p.is_absolute(), "Нужен абсолютный путь.");
    let path = dunce::canonicalize(p).context("Путь недоступен")?;
    ensure!(
        roots.iter().any(|r| path.starts_with(r)),
        "Путь находится за пределами открытой папки."
    );
    ensure!(
        !is_link(&fs::symlink_metadata(p)?),
        "Ссылки не поддерживаются."
    );
    Ok(path)
}
pub fn mutable(roots: &[PathBuf], p: &Path) -> Result<()> {
    ensure!(
        !roots.iter().any(|r| r.starts_with(p)),
        "Сначала открепите корневую папку."
    );
    Ok(())
}
pub fn info(p: &Path) -> Result<Value> {
    let m = p.metadata()?;
    Ok(
        json!({"size":m.len(),"modifiedAt":time(m.modified()) as f64/1e6,"createdAt":time(m.created()) as f64/1e6}),
    )
}
pub fn read(p: &Path) -> Result<String> {
    ensure!(p.is_file(), "Выберите файл.");
    let mut buffer = Vec::new();
    File::open(p)?.take(MAX + 1).read_to_end(&mut buffer)?;
    ensure!(buffer.len() <= MAX as usize, "Файл больше 10 МБ.");
    Ok(String::from_utf8_lossy(&buffer)
        .trim_start_matches('\u{feff}')
        .to_owned())
}
pub fn atomic(p: &Path, data: &[u8], new: bool, expected: Option<&str>) -> Result<()> {
    ensure!(data.len() <= MAX as usize, "Размер файла превышает 10 МБ.");
    let tmp = p.with_file_name(format!(".lumina-{}.tmp", Uuid::new_v4()));
    let mut f = File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        if let Some(version) = expected {
            ensure!(
                version == revision(p)?,
                "Файл board изменён извне. Сохраните копию или откройте его заново."
            );
        }
        if new {
            platform::rename(&tmp, p)
                .context("Не удалось создать файл. Проверьте, свободно ли имя.")?;
        } else {
            fs::rename(&tmp, p)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn revision(p: &Path) -> Result<String> {
    let m = p.metadata()?;
    Ok(format!("{}-{}", time(m.modified()), m.len()))
}

fn copy_file(p: &Path, t: &Path) -> Result<()> {
    let mut input = File::open(p)?;
    let m = input.metadata()?;
    ensure!(m.is_file(), "Выберите обычный файл.");
    let mut output = OpenOptions::new().create_new(true).write(true).open(t)?;
    let result = (|| -> Result<()> {
        let n = std::io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        ensure!(
            n == m.len()
                && output.metadata()?.len() == n
                && revision(p)? == format!("{}-{}", time(m.modified()), m.len()),
            "Файл изменился во время копирования."
        );
        let _ = output.set_modified(m.modified()?);
        Ok(())
    })();
    drop(output);
    if result.is_err() {
        let _ = fs::remove_file(t);
    }
    result
}
fn copy_tree(p: &Path, t: &Path) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    ensure!(!is_link(&m), "Папка содержит ссылку.");
    if !m.is_dir() {
        return copy_file(p, t);
    }
    fs::create_dir(t)?;
    for item in fs::read_dir(p)? {
        let item = item?;
        copy_tree(&item.path(), &t.join(item.file_name()))?;
    }
    Ok(())
}
pub fn paste(p: &Path, dir: &Path) -> Result<Value> {
    ensure!(
        !dir.starts_with(p),
        "Нельзя копировать папку внутрь неё самой."
    );
    let n = name(p);
    let ext = if p.is_file() {
        p.extension()
            .map(|x| format!(".{}", x.to_string_lossy()))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let base = &n[..n.len() - ext.len()];
    let mut t = dir.join(&n);
    let mut i = 0;
    while t.try_exists()? {
        i += 1;
        let suffix = if i == 1 {
            String::new()
        } else {
            format!(" ({i})")
        };
        t = dir.join(format!("{base} — копия{suffix}{ext}"));
    }
    copy_tree(p, &t)?;
    entry(&t)
}
pub fn relocate(p: &Path, dir: &Path, view: &Path) -> Result<Value> {
    ensure!(
        dir.is_dir() && !dir.starts_with(p),
        "Выберите другую папку."
    );
    let t = dir.join(name(p));
    if t != p {
        ensure!(!t.try_exists()?, "Элемент с таким именем уже существует.");
        if let Err(e) = platform::rename(p, &t) {
            if e.kind() != std::io::ErrorKind::CrossesDevices {
                return Err(e.into());
            }
            copy_tree(p, &t)?;
            platform::trash(p).context("Копия создана, но исходник остался на месте")?;
        }
    }
    let mut item = entry(&t)?;
    item["directory"] = json!(dir);
    item["relativeDirectory"] = json!(relative(view, dir));
    Ok(json!({"moved":t!=p,"item":item}))
}
pub fn import(p: &Path, dir: &Path) -> Result<Value> {
    ensure!(
        p.is_absolute() && p.is_file() && !is_link(&fs::symlink_metadata(p)?),
        "Переносите обычные файлы."
    );
    let t = dir.join(name(p));
    ensure!(!t.try_exists()?, "В папке уже есть такой файл.");
    copy_file(p, &t)?;
    platform::trash(p).context("Копия создана, но исходник остался на месте")?;
    Ok(json!({"name":name(&t),"sourcePath":p,"targetPath":t,"destinationPath":dir}))
}

pub fn text(p: &Path, content: Option<&str>) -> Result<Value> {
    if !matches!(ext(p).as_str(), "txt" | "md") || !p.is_file() {
        bail!("Встроенный редактор поддерживает только TXT и MD.");
    }
    if let Some(s) = content {
        atomic(p, s.as_bytes(), false, None)?;
        info(p)
    } else {
        let mut data = info(p)?;
        data["text"] = json!(read(p)?);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_actions() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dir = d.path();
        let p = dir.join("Тест 100%.md");
        fs::write(&p, "Привет")?;
        assert_eq!(text(&p, None)?["text"], "Привет");
        text(&p, Some("Тест"))?;
        assert_eq!(paste(&p, dir)?["name"], "Тест 100% — копия.md");
        assert_eq!(paste(&p, dir)?["name"], "Тест 100% — копия (2).md");
        assert!(atomic(&p, b"x", true, None).is_err());
        assert_eq!(read(&p)?, "Тест");
        let sub = dir.join("sub");
        fs::create_dir(&sub)?;
        assert!(safe(std::slice::from_ref(&sub), &p).is_err());
        assert!(paste(dir, &sub).is_err());
        assert!(checked_name("../bad").is_err());
        assert_eq!(relocate(&p, &sub, dir)?["item"]["relativeDirectory"], "sub");
        assert!(!p.exists());
        Ok(())
    }
}
