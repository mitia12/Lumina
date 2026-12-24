use crate::{
    catalog::{entry, ext, name, relative},
    files::{self, checked_name, safe},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

fn number(v: &Value, max: f64) -> bool {
    v.as_f64().is_some_and(|x| x.abs() <= max)
}
fn coordinate(v: &Value) -> bool {
    number(v, 9007199254740991.)
}
fn dimension(v: &Value) -> bool {
    number(v, 100000.) && v.as_f64().unwrap() > 0.
}
fn valid_color(v: &Value) -> bool {
    v.as_str().is_some_and(|x| {
        x.len() == 7 && x.starts_with('#') && x[1..].bytes().all(|c| c.is_ascii_hexdigit())
    })
}
fn validate(data: &Value) -> Result<()> {
    let nodes = data["nodes"]
        .as_array()
        .context("У доски нет списка объектов.")?;
    ensure!(
        data["format"] == "lumina-board" && data["version"] == 1 && nodes.len() <= 10000,
        "Некорректный файл board или неподдерживаемая версия."
    );
    let mut ids = HashMap::new();
    let mut targets = Vec::new();
    for n in nodes {
        let id = n["id"].as_str().context("Не задан ID объекта.")?;
        let kind = n["type"].as_str().context("Не задан тип объекта.")?;
        ensure!(
            !id.is_empty() && id.encode_utf16().count() <= 100 && ids.insert(id, kind).is_none(),
            "Некорректный ID объекта."
        );
        ensure!(
            matches!(
                kind,
                "file" | "note" | "rectangle" | "square" | "circle" | "stroke" | "arrow"
            ),
            "Неизвестный тип объекта."
        );
        if kind == "arrow" {
            let from = n["from"].as_str().context("Не задано начало стрелки.")?;
            targets.push(from);
            if let Some(to) = n.get("to") {
                let to = to.as_str().context("Не задан конец стрелки.")?;
                ensure!(
                    to != from && n.get("end").is_none(),
                    "Некорректная стрелка."
                );
                targets.push(to);
            } else {
                ensure!(
                    coordinate(&n["end"]["x"]) && coordinate(&n["end"]["y"]),
                    "Некорректная стрелка."
                );
            }
        } else {
            ensure!(
                coordinate(&n["x"])
                    && coordinate(&n["y"])
                    && dimension(&n["width"])
                    && dimension(&n["height"]),
                "Некорректные координаты board."
            );
        }
        match kind {
            "file" => ensure!(
                n["path"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 4096),
                "Некорректное вложение."
            ),
            "note" => ensure!(
                n["text"]
                    .as_str()
                    .is_some_and(|s| s.encode_utf16().count() <= 100000),
                "Некорректная заметка."
            ),
            "stroke" => {
                let pts = n["points"].as_array().context("Нет точек.")?;
                ensure!(
                    (2..=100000).contains(&pts.len())
                        && pts.iter().all(|p| p
                            .as_array()
                            .is_some_and(|a| a.len() == 2 && a.iter().all(|x| number(x, 100000.)))),
                    "Некорректный рисунок."
                );
            }
            _ => (),
        }
        let styled = !matches!(kind, "file" | "note");
        if styled || n.get("color").is_some() {
            ensure!(valid_color(&n["color"]), "Некорректный цвет.");
        }
        if styled || n.get("lineWidth").is_some() {
            ensure!(
                n["lineWidth"]
                    .as_f64()
                    .is_some_and(|x| (1.0..=30.0).contains(&x)),
                "Некорректная толщина линии."
            );
        }
        ensure!(
            n.get("dashed").is_none_or(Value::is_boolean),
            "Некорректный стиль линии."
        );
    }
    ensure!(
        targets
            .iter()
            .all(|t| ids.get(t).is_some_and(|kind| *kind != "arrow")),
        "Стрелка ссылается на отсутствующий элемент."
    );
    Ok(())
}
fn check(p: &Path) -> Result<()> {
    ensure!(ext(p) == "board" && p.is_file(), "Выберите файл .board.");
    Ok(())
}
pub fn create(dir: &Path, s: &str, initial: &Value) -> Result<Value> {
    let s = if s.to_ascii_lowercase().ends_with(".board") {
        s.to_owned()
    } else {
        format!("{s}.board")
    };
    let p = dir.join(checked_name(&s)?);
    let empty = json!({"format":"lumina-board","version":1,"nodes":[]});
    let data = if initial.is_null() { &empty } else { initial };
    validate(data)?;
    files::atomic(&p, &serde_json::to_vec(data)?, true, None)?;
    entry(&p)
}
pub fn write(p: &Path, data: &Value, expected: &str) -> Result<Value> {
    check(p)?;
    validate(data)?;
    files::atomic(p, &serde_json::to_vec(data)?, false, Some(expected))?;
    Ok(json!({"modifiedAt":files::revision(p)?}))
}
fn attachment(roots: &[PathBuf], target: &Path) -> Result<Value> {
    let p = safe(roots, target)?;
    ensure!(p.is_file(), "Вложение не является файлом.");
    entry(&p)
}
pub fn read(roots: &[PathBuf], p: &Path) -> Result<Value> {
    check(p)?;
    let revision = files::revision(p)?;
    let data: Value = serde_json::from_str(&files::read(p)?)?;
    ensure!(
        revision == files::revision(p)?,
        "Файл изменился во время чтения."
    );
    validate(&data)?;
    let mut attachments = Map::new();
    for n in data["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["type"] == "file")
    {
        let path = p.parent().unwrap().join(n["path"].as_str().unwrap());
        let item = attachment(roots, &path)
            .unwrap_or_else(|e| json!({"error":e.to_string(),"name":name(&path)}));
        attachments.insert(n["id"].as_str().unwrap().to_owned(), item);
    }
    Ok(json!({"data":data,"attachments":attachments,"modifiedAt":revision}))
}
pub fn attach(roots: &[PathBuf], p: &Path, paths: &[PathBuf]) -> Result<Value> {
    check(p)?;
    ensure!(paths.len() <= 1000, "Слишком много вложений.");
    let mut items = Vec::new();
    for path in paths {
        let item = attachment(roots, path)?;
        items.push(json!({"path":relative(p.parent().unwrap(),path),"item":item}));
    }
    Ok(Value::Array(items))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_conflict() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dunce::canonicalize(dir.path())?;
        let p = root.join("тест.board");
        create(&root, "тест", &Value::Null)?;
        let mut b = read(std::slice::from_ref(&root), &p)?;
        let rev = b["modifiedAt"].as_str().unwrap().to_owned();
        b["data"]["nodes"] = json!([{"id":"f","type":"file","x":0,"y":0,"height":10,"width":20,"path":"missing.txt"}]);
        write(&p, &b["data"], &rev)?;
        let reloaded = read(&[root], &p)?;
        assert!(reloaded["attachments"]["f"]["error"].is_string());
        assert!(write(&p, &b["data"], &rev).is_err());
        b["data"]["nodes"][0]["width"] = json!(-1);
        assert!(validate(&b["data"]).is_err());
        Ok(())
    }
}
