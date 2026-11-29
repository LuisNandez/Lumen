use crate::{
    catalog::{extension, mime},
    store::*,
    *,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
pub fn books(dir: &Path) -> Vec<Value> {
    let valid = |s: &str| {
        s.split_once('.').is_some_and(|(n, ext)| {
            n.len() == 32
                && n.bytes()
                    .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
                && ext
                    .bytes()
                    .all(|v| v.is_ascii_lowercase() || v.is_ascii_digit())
                && mime(Path::new(s)).is_some()
        })
    };
    let mut books = vec![];
    for entry in dir.read_dir().into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(data) = fs::read(entry.path().join("book.json")) else {
            continue;
        };
        let Ok(b) = serde_json::from_slice::<Value>(&data) else {
            continue;
        };
        if b["id"].as_str() != entry.file_name().to_str()
            || !b["title"].is_string()
            || !b["tracks"].as_array().is_some_and(|a| {
                !a.is_empty()
                    && a.iter()
                        .all(|t| valid(string(&t["id"])) && t["title"].is_string())
            })
            || ["poster", "backdrop"]
                .iter()
                .any(|k| !b[k].is_null() && !valid(string(&b[k])))
        {
            continue;
        }
        books.push(b);
    }
    books.sort_by_key(|b| string(&b["title"]).to_lowercase());
    books
}
pub async fn book(app: &App, args: &[&str], range: Option<&str>) -> Api {
    let root = app.data.join("audiobooks");
    let books = books(&root);
    if args.is_empty() {
        return ok(json!({"items":books}));
    }
    let [id, kind, name] = args else {
        return Err(missing());
    };
    let b = books.iter().find(|b| b["id"] == *id).ok_or_else(missing)?;
    let asset = match *kind {
        "tracks" if rows(&b["tracks"]).any(|t| t["id"] == *name) => *name,
        "art" if matches!(*name, "poster" | "backdrop") => b[*name].as_str().ok_or_else(missing)?,
        _ => return Err(missing()),
    };
    let p = root.join(id).join(asset);
    media::file(&p, mime(&p).ok_or_else(missing)?, range).await
}

#[derive(Clone)]
pub struct Apk {
    pub path: PathBuf,
    pub info: Value,
}
#[derive(Default)]
pub struct Updates {
    pub current: Option<Apk>,
    pub skipped: HashMap<String, String>,
    cache: HashMap<(PathBuf, u64, i64), Apk>,
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "AndroidManifest.xml ilegible")
}
fn u16at(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn u32at(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize)
}
fn length(b: &[u8], p: &mut usize, wide: bool) -> Option<usize> {
    if wide {
        let hi = u16at(b, *p)?;
        *p += 2;
        if hi & 0x8000 == 0 {
            return Some(hi);
        }
        let lo = u16at(b, *p)?;
        *p += 2;
        Some(((hi & 0x7fff) << 16) | lo)
    } else {
        let hi = *b.get(*p)? as usize;
        *p += 1;
        if hi < 128 {
            return Some(hi);
        }
        let lo = *b.get(*p)? as usize;
        *p += 1;
        Some(((hi & 127) << 8) | lo)
    }
}
fn manifest(b: &[u8]) -> Option<(String, i64, String)> {
    if u16at(b, 0)? != 3 {
        return None;
    }
    let mut pos = u16at(b, 2)?;
    let mut strings = vec![];
    while pos + 8 <= b.len() {
        let section = b.get(pos..pos.checked_add(u32at(b, pos + 4)?)?)?;
        if section.len() < 8 {
            return None;
        }
        let hdr = u16at(section, 2)?;
        match u16at(section, 0)? {
            1 => {
                let count = u32at(section, 8)?;
                let start = u32at(section, 20)?;
                let utf8 = u32at(section, 16)? & 256 != 0;
                for i in 0..count {
                    let mut s = start.checked_add(u32at(section, hdr + 4 * i)?)?;
                    let n = length(section, &mut s, !utf8)?;
                    let value = if utf8 {
                        let bytes = length(section, &mut s, false)?;
                        String::from_utf8_lossy(section.get(s..s + bytes)?).into_owned()
                    } else {
                        let bytes = section.get(s..s + 2 * n)?;
                        String::from_utf16_lossy(
                            &bytes
                                .chunks_exact(2)
                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                .collect::<Vec<_>>(),
                        )
                    };
                    strings.push(value);
                }
            }
            0x102 if strings.get(u32at(section, hdr + 4)?)? == "manifest" => {
                let mut pkg = None;
                let mut code = None;
                let mut name = None;
                let start = hdr + u16at(section, hdr + 8)?;
                let size = u16at(section, hdr + 10)?;
                if size < 20 {
                    return None;
                }
                for i in 0..u16at(section, hdr + 12)? {
                    let at = start + i * size;
                    let k = strings.get(u32at(section, at + 4)?)?;
                    let data = u32at(section, at + 16)?;
                    let val = strings.get(u32at(section, at + 8)?).or_else(|| {
                        (*section.get(at + 15)? == 3)
                            .then(|| strings.get(data))
                            .flatten()
                    });
                    match k.as_str() {
                        "package" => pkg = val.cloned(),
                        "versionName" => name = val.cloned(),
                        "versionCode" => {
                            code = val.and_then(|s| s.parse().ok()).or(Some(data as i64))
                        }
                        _ => (),
                    }
                }
                return Some((pkg?, code?, name.unwrap_or_default()));
            }
            _ => (),
        }
        pos += section.len();
    }
    None
}
fn inspect(path: &Path, size: u64) -> io::Result<Apk> {
    let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;
    let f = archive.by_name("AndroidManifest.xml")?;
    if f.size() > 16 * 1024 * 1024 {
        return Err(invalid());
    }
    let mut xml = vec![];
    f.take(16 * 1024 * 1024).read_to_end(&mut xml)?;
    let (pkg, code, name) = manifest(&xml).ok_or_else(invalid)?;
    let mut hasher = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hasher)?;
    Ok(Apk {
        path: path.into(),
        info: json!({"available":true,"package":pkg,"versionCode":code,"versionName":name,"size":size,"sha256":format!("{:x}",hasher.finalize())}),
    })
}
impl Updates {
    pub fn scan(&mut self, dir: &Path) {
        let mut cache = HashMap::new();
        self.skipped.clear();
        for e in dir.read_dir().into_iter().flatten().flatten() {
            let path = e.path();
            if !e.file_type().is_ok_and(|t| t.is_file()) || extension(&path) != "apk" {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let t = meta.modified().map(millis).unwrap_or(0);
            if now() - t < 3000 {
                self.skipped.insert(name, "se está copiando".into());
                continue;
            }
            let key = (path.clone(), meta.len(), t);
            match self
                .cache
                .remove(&key)
                .map(Ok)
                .unwrap_or_else(|| inspect(&path, meta.len()))
            {
                Ok(apk) => {
                    cache.insert(key, apk);
                }
                Err(e) => {
                    self.skipped.insert(name, e.to_string());
                }
            }
        }
        self.current = cache
            .values()
            .max_by_key(|v| number(&v.info["versionCode"]))
            .cloned();
        self.cache = cache;
    }
}
pub async fn update(app: &App, apk: bool, range: Option<&str>) -> Api {
    let item = app.updates.lock().unwrap().current.clone();
    if !apk {
        return ok(item.map(|a| a.info).unwrap_or(json!({"available":false})));
    }
    let a = item.ok_or_else(missing)?;
    let mut res = media::file(&a.path, "application/vnd.android.package-archive", range).await?;
    if let Ok(etag) = format!("\"{}\"", string(&a.info["sha256"])).parse() {
        res.headers_mut().insert("etag", etag);
    }
    if let Some(name) = a.path.file_name().and_then(|n| n.to_str())
        && let Ok(h) = format!("attachment; filename=\"{name}\"").parse()
    {
        res.headers_mut().insert("content-disposition", h);
    }
    Ok(res)
}
pub fn news(app: &App, token: &str, mark: bool, b: &Value) -> Api {
    let mut db = app.db.lock().unwrap();
    let cat = app.catalog.read().unwrap();
    let owner = db.owner(token).unwrap_or_default();
    if mark && owner.is_empty() {
        return Err(err(409, "Elige un perfil primero."));
    }
    let mut read: Vec<String> = rows(&db.docs["news"]["profiles"][&owner]["read"])
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let baseline = number(&db.docs["news"]["baselineMs"]);
    let mut items = vec![];
    for (sid, s) in &cat.shows {
        if mark && b["showId"].is_string() && b["showId"] != *sid {
            continue;
        }
        let anchor = number(&db.docs["news"]["anchors"][sid]);
        let mut eps = vec![];
        let (mut latest, mut pending, mut unread) = (0, false, false);
        for id in &s.episodes {
            let v = &cat.videos[id];
            if v.added <= anchor + 86400000 || v.added < baseline || now() - v.added > 30 * 86400000
            {
                continue;
            }
            if mark {
                if !read.contains(id) {
                    read.push(id.clone());
                }
                continue;
            }
            let it = cat.item(v, &db, &owner);
            let watched = catalog::fraction(&it) >= 0.95;
            pending |= !watched;
            unread |= !watched && !read.contains(id);
            latest = latest.max(v.added);
            eps.push(json!({"id":id,"season":v.season,"episode":v.episode,"addedMs":v.added,"title":it["epTitle"],"stillV":it["stillV"],"durationMs":it["durationMs"],"watched":watched}));
        }
        if pending {
            let p = &db.docs["profiles"][sid];
            items.push(json!({"showId":sid,"show":p["title"].as_str().unwrap_or(&s.name),"posterV":number(&p["posterV"]),"backdropV":number(&p["backdropV"]),"latestMs":latest,"unread":unread,"episodes":eps}));
        }
    }
    if mark {
        let from = read.len().saturating_sub(1000);
        db.docs["news"]["profiles"][owner]["read"] = json!(&read[from..]);
        db.save("news")?;
        return ok(json!({"ok":true}));
    }
    items.sort_by_key(|v| std::cmp::Reverse(number(&v["latestMs"])));
    items.truncate(50);
    ok(json!({"unread":items.iter().filter(|v|v["unread"]==true).count(),"items":items}))
}
