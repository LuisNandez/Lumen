use crate::{store::*, *};
use base64::{Engine, engine::general_purpose::URL_SAFE};
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;
pub fn token<const N: usize>() -> String {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE.encode(bytes)
}
pub fn pair(app: &App, body: &Value) -> Api {
    if !body.is_object() {
        return Err(err(400, "JSON inválido"));
    }
    let mut db = app.db.lock().unwrap();
    let auto = app.open.load(Ordering::Relaxed) && body["pin"] == "731904";
    if auto && entries(&db.docs["tokens"]).count() >= 300 {
        return Err(err(429, "Demasiados dispositivos emparejados"));
    }
    if !auto && body["pin"] != db.pin {
        db.failures += 1;
        if db.failures >= 5 {
            db.rotate();
            app.event("changed", json!("pin"));
        }
        return Err(err(403, "PIN incorrecto"));
    }
    let t = token::<32>();
    let name = body["device"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("dispositivo")
        .chars()
        .take(60)
        .collect::<String>();
    db.docs["tokens"][&t] = json!(name);
    if let Err(e) = db.save("tokens") {
        remove(&mut db.docs["tokens"], &t);
        return Err(e.into());
    }
    db.docs["device_info"][&t]["seen"] = json!(now());
    if !auto {
        db.rotate();
    }
    app.event("changed", json!("devices"));
    ok(json!({"token":t}))
}
pub fn avatars(dir: &Path) -> Vec<(String, PathBuf, Value)> {
    let mut out = vec![];
    for e in WalkDir::new(dir)
        .max_depth(2)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
    {
        let path = e.path();
        let n = catalog::stem(path);
        if n.len() > 64
            || n.is_empty()
            || !n
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            || !matches!(catalog::extension(path).as_str(), "jpg" | "jpeg")
        {
            continue;
        }
        let pack = if e.depth() == 2 {
            path.parent()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
        } else {
            None
        };
        if pack.is_some_and(|p| {
            p.eq_ignore_ascii_case("originales")
                || p.starts_with('.')
                || p.len() > 64
                || p.trim() != p
                || p.contains(['%', '|', '\\', '/', ':', '*', '?', '"', '<', '>'])
        }) {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        if meta.len() > 2 * 1024 * 1024 {
            continue;
        }
        let mut h = [0; 3];
        if std::fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut h))
            .is_err()
            || h != [255, 216, 255]
        {
            continue;
        }
        let id = pack.map(|p| format!("{p}|{n}")).unwrap_or(n);
        let info = json!({"id":id,"pack":pack,"v":meta.modified().map(millis).unwrap_or(0)/1000});
        out.push((id, path.to_owned(), info));
    }
    out.sort_by_key(|a| (a.2["pack"].is_string(), a.0.to_lowercase()));
    out
}
fn hash(pin: &str, salt: &str) -> String {
    let mut value = format!("{salt}:{pin}").into_bytes();
    for _ in 0..4000 {
        let mut hash = Sha256::new();
        hash.update(&value);
        hash.update(salt.as_bytes());
        value = hash.finalize().to_vec();
    }
    URL_SAFE.encode(value)
}
fn check_pin(db: &mut Store, key: &str, pin: &str) -> Result<(), Error> {
    let u = &db.docs["users"]["users"][key];
    let Some(expected) = u["hash"].as_str() else {
        return Ok(());
    };
    let (fails, until) = db.locks.get(key).copied().unwrap_or_default();
    let locked = |s: i64| {
        Error::header(
            429,
            "Demasiados intentos. Espera antes de volver a probar.",
            "retry-after",
            s.to_string(),
        )
    };
    if until > now() {
        return Err(locked((until - now() + 999) / 1000));
    }
    if pin.is_empty() {
        return Err(err(403, "Este perfil tiene PIN."));
    }
    if valid_pin(pin) && hash(pin, string(&u["salt"])) == expected {
        db.locks.remove(key);
        return Ok(());
    }
    if fails >= 4 {
        db.locks.insert(key.to_owned(), (0, now() + 60000));
        return Err(locked(60));
    }
    db.locks.insert(key.to_owned(), (fails + 1, 0));
    Err(err(403, "PIN incorrecto."))
}
fn valid_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|c| c.is_ascii_digit())
}
fn set_pin(u: &mut Value, pin: &str) -> Result<(), Error> {
    if !valid_pin(pin) {
        return Err(err(400, "El PIN son 4 dígitos."));
    }
    let salt = token::<16>();
    u["hash"] = json!(hash(pin, &salt));
    u["salt"] = json!(salt);
    Ok(())
}
pub fn view(u: &Value, avatars: &[(String, PathBuf, Value)]) -> Value {
    let av = avatars.iter().find(|a| u["avatar"] == a.0);
    json!({"username":u["username"],"avatar":av.map(|a|&a.0),"avatarV":av.map_or(0,|a|number(&a.2["v"])),"hasPin":u["hash"].is_string(),"createdMs":number(&u["createdMs"]),"lastSeenMs":number(&u["lastSeenMs"])})
}
fn adopt(db: &mut Store, dev: &str, key: &str) -> Result<usize, Error> {
    let mut n = 0;
    let owner = format!("u:{key}");
    for f in ["progress", "watched"] {
        let data = db.docs[f][dev].clone();
        if let Some(map) = data.as_object() {
            if f == "progress" {
                n = map.len();
            }
            for (k, v) in map {
                if db.docs[f][&owner].get(k).is_none() {
                    db.docs[f][&owner][k] = v.clone();
                }
            }
            remove(&mut db.docs[f], dev);
            db.save(f)?;
        }
    }
    Ok(n)
}
pub fn handle(
    app: &App,
    token: &str,
    method: &str,
    path: &[&str],
    body: &Value,
    headers: &HeaderMap,
) -> Api {
    let av = avatars(&app.avatars);
    let mut db = app.db.lock().unwrap();
    let dev = id(token);
    let name = path
        .get(1)
        .copied()
        .unwrap_or_else(|| string(&body["username"]))
        .trim();
    let key = name.to_lowercase();
    if method == "GET" && path.len() == 1 {
        let mut items: Vec<_> = entries(&db.docs["users"]["users"])
            .map(|(_, u)| view(u, &av))
            .collect();
        items.sort_by_key(|v| number(&v["createdMs"]));
        return ok(
            json!({"items":items,"current":db.user(token)["username"],"max":8,"avatarCount":av.len(),"hasDeviceProgress":entries(&db.docs["progress"][&dev]).next().is_some()}),
        );
    }
    if method == "POST" && path == ["profiles", "current", "import-progress"] {
        let current = db.docs["device_profiles"][&dev]
            .as_str()
            .ok_or_else(|| err(409, "Elige un perfil primero."))?
            .to_owned();
        return ok(json!({"imported":adopt(&mut db,&dev,&current)?}));
    }
    let create = method == "POST" && path.len() == 1;
    let select = method == "POST" && path.len() == 3 && path[2] == "select";
    let update = method == "PUT" && path.len() == 2;
    let delete = method == "DELETE" && path.len() == 2;
    if !create && !select && !update && !delete {
        return Err(missing());
    }
    let mut u = db.docs["users"]["users"][&key].clone();
    if create {
        if !(2..=20).contains(&name.encode_utf16().count())
            || !name.chars().next().is_some_and(char::is_alphanumeric)
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "_.-".contains(c))
        {
            return Err(err(400, "Nombre de usuario inválido."));
        }
        // «todos» queda para avisar a todos en los comentarios (@todos).
        if key == "todos" {
            return Err(err(
                400,
                "Ese nombre está reservado para las menciones (@todos).",
            ));
        }
        if !u.is_null() || entries(&db.docs["users"]["users"]).count() >= 8 {
            return Err(err(
                409,
                "El perfil existe o se alcanzó el máximo de 8 perfiles.",
            ));
        }
        u = json!({"username":name,"createdMs":now(),"lastSeenMs":0,"avatar":null});
    } else {
        if u.is_null() {
            return Err(missing());
        }
        let pin = if delete {
            headers
                .get("x-profile-pin")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
        } else {
            string(&body[if select { "pin" } else { "currentPin" }])
        };
        check_pin(&mut db, &key, pin)?;
    }
    if delete {
        purge(&mut db, &key)?;
        drop(db);
        app.notify("profiles");
        return ok(json!({"ok":true}));
    }
    if create || update {
        if body.get("avatar").is_some() {
            if !body["avatar"].is_null() && !av.iter().any(|a| body["avatar"] == a.0) {
                return Err(err(400, "Ese avatar no existe."));
            }
            u["avatar"] = body["avatar"].clone();
        }
        if body["removePin"] == true {
            remove(&mut u, "hash");
            remove(&mut u, "salt");
        } else if let Some(pin) = body["pin"].as_str().filter(|p| !p.is_empty()) {
            set_pin(&mut u, pin)?;
        }
    }
    if create || select {
        u["lastSeenMs"] = json!(now());
    }
    db.docs["users"]["users"][&key] = u.clone();
    db.save("users")?;
    if create || select {
        db.docs["device_profiles"][&dev] = json!(key);
        db.save("device_profiles")?;
        if create && body["importProgress"] == true {
            adopt(&mut db, &dev, &key)?;
        }
    }
    let mut res = json!({"item":view(&u,&av)});
    if !update {
        res["current"] = u["username"].clone();
    }
    drop(db);
    app.notify("profiles");
    ok(res)
}
pub fn purge(db: &mut Store, key: &str) -> Result<(), Error> {
    let real = string(&db.docs["users"]["users"][key]["username"]).to_owned();
    remove(&mut db.docs["users"]["users"], key);
    db.save("users")?;
    db.locks.remove(key);
    if let Some(map) = db.docs["device_profiles"].as_object_mut() {
        map.retain(|_, v| *v != key);
    }
    db.save("device_profiles")?;
    let owner = format!("u:{key}");
    for f in ["progress", "watched"] {
        remove(&mut db.docs[f], &owner);
        db.save(f)?;
    }
    remove(&mut db.docs["news"]["profiles"], &owner);
    db.save("news")?;
    comments::purge_user(db, key)?;
    let mut dropped = vec![];
    if let Some(map) = db.docs["requests"]["items"].as_object_mut() {
        map.retain(|k, v| {
            if let Some(by) = v["by"].as_array_mut() {
                by.retain(|u| *u != real);
                if by.is_empty() {
                    dropped.push(k.clone());
                }
                !by.is_empty()
            } else {
                true
            }
        });
        db.save("requests")?;
    }
    // Peticiones que se quedaron sin nadie: sus comentarios también se van.
    for k in dropped {
        comments::purge(db, "t", &k)?;
    }
    Ok(())
}
pub fn progress(app: &App, token: &str, method: &str, id: Option<&str>, b: &Value) -> Api {
    let mut db = app.db.lock().unwrap();
    let owner = db.owner(token);
    if let Some(id) = id {
        if !app.catalog.read().unwrap().videos.contains_key(id) {
            return Err(missing());
        }
        if method == "GET" {
            let key = owner.as_deref().unwrap_or("");
            return ok(
                json!({"positionMs":number(&db.docs["progress"][key][id]),"watchedMs":number(&db.docs["watched"][key][id])}),
            );
        }
        let owner = owner.ok_or_else(|| err(409, "Elige un perfil para guardar el progreso."))?;
        let pos = b["positionMs"]
            .as_f64()
            .ok_or_else(|| err(400, "JSON inválido"))?
            .max(0.) as i64;
        let seq = format!("{}|{owner}|{id}", store::id(token));
        let ts = b["ts"].as_i64();
        if let (Some(ts), Some(last)) = (ts, db.timestamps.get(&seq))
            && ts < *last
        {
            return ok(json!({"stale":true,"lastTs":last}));
        }
        db.docs["progress"][&owner][id] = json!(pos);
        db.save("progress")?;
        db.docs["watched"][&owner][id] = json!(now());
        db.save("watched")?;
        if let Some(ts) = ts {
            if db.timestamps.len() > 5000 {
                db.timestamps.clear();
            }
            db.timestamps.insert(seq, ts);
        }
    } else {
        let owner = owner.ok_or_else(|| err(409, "Elige un perfil primero."))?;
        for f in ["progress", "watched"] {
            remove(&mut db.docs[f], &owner);
            db.save(f)?;
        }
        db.timestamps
            .retain(|k, _| !k.contains(&format!("|{owner}|")));
    }
    Ok("ok".into_response())
}