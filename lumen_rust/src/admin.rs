//! Desktop administration travels over the child's inherited pipes. These commands
//! accept local filesystem paths and must never be exposed on the LAN router.
use crate::{
    catalog::{clean, extension, mime},
    store::*,
    *,
};
use tokio::io::{AsyncBufReadExt, BufReader};
pub fn listen(app: Shared, stop: tokio::sync::watch::Sender<bool>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(req) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if req["op"] == "stop" {
                break;
            }
            let _guard = app.admin_lock.lock().await;
            let reply = match command(&app, string(&req["op"]), &req["args"]).await {
                Ok(v) => json!({"reply":req["id"],"value":v}),
                Err(e) => json!({"reply":req["id"],"error":e.msg,"status":e.status}),
            };
            println!("{reply}");
        }
        let _ = stop.send(true);
    });
}
fn addresses(port: u16) -> Vec<String> {
    use std::net::ToSocketAddrs;
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    (host.as_str(), port)
        .to_socket_addrs()
        .into_iter()
        .flatten()
        .filter(|a| a.is_ipv4() && !a.ip().is_loopback())
        .map(|a| format!("http://{a}"))
        .collect()
}
fn snapshot(app: &App) -> Value {
    let db = app.db.lock().unwrap();
    let requests = metadata::list_requests(app, &db);
    let c = app.catalog.read().unwrap();
    let connected = app.hub.lock().unwrap().connected();
    let u = app.updates.lock().unwrap();
    let mut items = vec![];
    let mut episodes = json!({});
    let mut profiles = json!({});
    for id in c.shows.keys().chain(
        c.videos
            .values()
            .filter(|v| v.series.is_none())
            .map(|v| &v.id),
    ) {
        let show = c.shows.get(id);
        let v = c.videos.get(id);
        let mut card = c.card(id, &db, "").unwrap();
        let raw = show
            .map(|s| s.name.as_str())
            .or_else(|| v.map(|v| v.title.as_str()))
            .unwrap_or("");
        let (guess, y) = clean(raw);
        card["guessTitle"] = json!(guess);
        card["guessYear"] = json!(show.and_then(|s| s.year).or(y));
        card["fileName"] = json!(
            v.and_then(|v| v.path.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("{} capítulos", show.unwrap().episodes.len()))
        );
        card["hasPoster"] = json!(
            app.data
                .join("art")
                .join(format!("{id}_poster.jpg"))
                .exists()
        );
        card["hasBackdrop"] = json!(
            app.data
                .join("art")
                .join(format!("{id}_backdrop.jpg"))
                .exists()
        );
        if let Some(s) = show {
            card["size"] = json!(s.episodes.iter().map(|i| c.videos[i].size).sum::<u64>());
            episodes[id]=json!(s.episodes.iter().map(|i|{let v=&c.videos[i];let it=c.item(v,&db,"");json!({"id":i,"season":v.season,"episode":v.episode,"title":it["epTitle"],"manual":db.docs["profiles"][i]["titleManual"]==true,"fileName":v.path.file_name().unwrap_or_default().to_string_lossy()})}).collect::<Vec<_>>());
        }
        items.push(card);
        if let Some(p) = db.docs["profiles"].get(id) {
            profiles[id] = p.clone();
        }
    }
    items.sort_by_key(|v| string(&v["title"]).to_lowercase());
    let av = profiles::avatars(&app.avatars);
    let mut users: Vec<_> = entries(&db.docs["users"]["users"])
        .map(|(_, v)| profiles::view(v, &av))
        .collect();
    users.sort_by_key(|v| number(&v["createdMs"]));
    let mut counts = BTreeMap::<String, u32>::new();
    for (_, u) in entries(&db.docs["device_profiles"]) {
        *counts.entry(string(u).into()).or_default() += 1;
    }
    let devices=entries(&db.docs["tokens"]).map(|(t,n)|json!({"token":t,"name":n,"alias":db.docs["device_names"][t],"connected":connected.contains(t),"info":db.docs["device_info"][t]})).collect::<Vec<_>>();
    json!({"addresses":addresses(app.port),"avatars":profiles::avatars(&app.avatars).into_iter().map(|v|v.2).collect::<Vec<_>>(),"books":assets::books(&app.data.join("audiobooks")),"pin":db.pin,"open":app.open.load(Ordering::Relaxed),"devices":devices,"items":items,"episodes":episodes,"profiles":profiles,"users":users,"profileDevices":counts,"requests":requests["items"],"count":c.videos.len(),"ffmpeg":app.has_ffmpeg,"update":u.current.as_ref().map(|a|&a.info),"updateSkipped":u.skipped})
}
pub(crate) async fn command(app: &Shared, op: &str, b: &Value) -> Result<Value, Error> {
    let id = string(&b["id"]);
    let token = string(&b["token"]);
    match op {
        "snapshot" => return Ok(snapshot(app)),
        "importBook" | "bookArt" => {
            let root = app.data.join("audiobooks");
            let source = PathBuf::from(string(&b["path"]));
            let key = id.to_owned();
            let kind = string(&b["kind"]).to_owned();
            let importing = op == "importBook";
            tokio::task::spawn_blocking(move || -> Result<(), Error>{
                if importing {
                    if !mime(&source).is_some_and(|m|m.starts_with("audio/")){return Err(err(400,"Formato de audio desconocido"));}
                    let key=format!("{:032x}",rand::random::<u128>());
                    let stage=tempfile::tempdir_in(&root)?;
                    let track=format!("{:032x}.{}",rand::random::<u128>(),extension(&source));
                    std::fs::copy(&source,stage.path().join(&track))?;
                    let title=crate::catalog::stem(&source);
                    let book=json!({"id":key,"title":title,"description":"","author":"","narrator":"","revision":1,"tracks":[{"id":track,"title":title}],"poster":null,"backdrop":null});
                    std::fs::write(stage.path().join("book.json"),book.to_string())?;
                    std::fs::rename(stage.path(),root.join(key))?;
                }else{
                    if !matches!(kind.as_str(),"poster"|"backdrop"){return Err(missing());}
                    let mut book=assets::books(&root).into_iter().find(|b|b["id"]==key).ok_or_else(missing)?;
                    let path=root.join(key);
                    let art=format!("{:032x}.jpg",rand::random::<u128>());
                    images::artwork(&source,&path.join(&art),kind=="backdrop")?;
                    book[&kind]=json!(art);
                    book["revision"]=json!(number(&book["revision"])+1);
                    if let Err(e)=store::atomic(&path.join("book.json"),book.to_string().as_bytes()){
                        let _=std::fs::remove_file(path.join(art)); return Err(e.into());
                    }
                }
                Ok(())
            }).await.map_err(|_|err(500,"Error al importar el archivo"))??;
            app.notify("library");
        }
        "editBook" => {
            let root = app.data.join("audiobooks");
            let mut book = assets::books(&root)
                .into_iter()
                .find(|book| book["id"] == id)
                .ok_or_else(missing)?;
            let title = string(&b["title"]).trim();
            if title.is_empty() {
                return Err(err(400, "Falta el título"));
            }
            for key in ["title", "description", "author", "narrator"] {
                book[key] = json!(string(&b[key]).trim());
            }
            book["revision"] = json!(number(&book["revision"]) + 1);
            store::atomic(
                &root.join(id).join("book.json"),
                &serde_json::to_vec(&book).map_err(|_| err(500, "Error de formato"))?,
            )?;
            app.notify("library");
        }
        "scan" => app.scan().await?,
        "open" => app.open.store(b["open"] == true, Ordering::Relaxed),
        "alias" | "revoke" | "resetPin" | "deleteUser" | "deleteRequest" => {
            let mut db = app.db.lock().unwrap();
            match op {
                "alias" => {
                    let n = string(&b["name"]).trim();
                    if !db.docs["tokens"][token].is_string() {
                        return Err(missing());
                    }
                    let alias =
                        (!n.is_empty() && db.docs["tokens"][token] != n).then(|| n.to_owned());
                    if let Some(n) = &alias {
                        db.docs["device_names"][token] = json!(n);
                    } else {
                        remove(&mut db.docs["device_names"], token);
                    }
                    db.save("device_names")?;
                    app.hub.lock().unwrap().alias(token, alias);
                }
                "revoke" => {
                    let dk = store::id(token);
                    for (f, k) in [
                        ("tokens", token),
                        ("device_info", token),
                        ("device_names", token),
                        ("device_profiles", &dk),
                        ("progress", &dk),
                        ("watched", &dk),
                    ] {
                        remove(&mut db.docs[f], k);
                        db.save(f)?;
                    }
                    app.hub.lock().unwrap().revoke(token);
                }
                "deleteRequest" => {
                    let tmdb = number(&b["tmdbId"]);
                    let k = if b["type"] == "tv" {
                        format!("tv{tmdb}")
                    } else {
                        tmdb.to_string()
                    };
                    remove(&mut db.docs["requests"]["items"], &k);
                    db.save("requests")?;
                }
                "deleteUser" => {
                    profiles::purge(&mut db, &string(&b["username"]).to_lowercase())?;
                    app.notify("profiles");
                }
                _ => {
                    let key = string(&b["username"]).to_lowercase();
                    let u = &mut db.docs["users"]["users"][&key];
                    if u.is_object() {
                        remove(u, "hash");
                        remove(u, "salt");
                        db.locks.remove(&key);
                        db.save("users")?;
                        app.notify("profiles");
                    }
                }
            }
        }
        "search" => {
            return Ok(json!(
                metadata::search(app, string(&b["q"]), b["year"].as_i64(), string(&b["type"]))
                    .await?
            ));
        }
        "auto" | "match" | "edit" | "reset" => {
            let (method, rest) = match op {
                "auto" => ("POST", vec!["auto"]),
                "match" => ("POST", vec!["match"]),
                "edit" => ("PUT", vec![]),
                _ => ("DELETE", vec![]),
            };
            match metadata::edit(app, id, method, &rest, b.get("fields").unwrap_or(b), "").await {
                Err(e) if e.status == 404 && op == "auto" => return Ok(json!(false)),
                r => {
                    r?;
                }
            }
        }
        "thumb" => {
            let v = {
                let c = app.catalog.read().unwrap();
                let vid = c
                    .shows
                    .get(id)
                    .and_then(|s| s.episodes.first())
                    .map(String::as_str)
                    .unwrap_or(id);
                c.videos.get(vid).cloned().ok_or_else(missing)?
            };
            let m = app.meta(&v).await;
            media::thumbnail(app, &v, number(&m["durationMs"])).await?;
            for ext in ["jpg", "png"] {
                let path = app.data.join("thumbs").join(format!("{}.{ext}", v.id));
                if path.is_file() {
                    return Ok(json!(path));
                }
            }
            return Ok(Value::Null);
        }
        "art" => {
            let kind = string(&b["kind"]);
            if !matches!(kind, "poster" | "backdrop") {
                return Err(missing());
            }
            {
                let c = app.catalog.read().unwrap();
                if !c.videos.contains_key(id) && !c.shows.contains_key(id) {
                    return Err(missing());
                }
            }
            let path = PathBuf::from(string(&b["path"]));
            let dest = app.data.join("art").join(format!("{id}_{kind}.jpg"));
            let backdrop = kind == "backdrop";
            tokio::task::spawn_blocking(move || images::artwork(&path, &dest, backdrop))
                .await
                .map_err(|_| err(500, "Error al leer la imagen"))??;
            let mut db = app.db.lock().unwrap();
            db.docs["profiles"][id][format!("{kind}V")] = json!(now());
            db.save("profiles")?;
            app.notify("library");
        }
        "renameEpisodes" => {
            let mut count = 0;
            for (id, title) in entries(b) {
                if !app
                    .catalog
                    .read()
                    .unwrap()
                    .videos
                    .get(id)
                    .is_some_and(|v| v.series.is_some())
                {
                    continue;
                }
                let title = string(title).trim();
                metadata::edit(
                    app,
                    id,
                    "PUT",
                    &[],
                    &json!({"title":title,"titleManual":!title.is_empty()}),
                    "",
                )
                .await?;
                count += 1;
            }
            return Ok(json!(count));
        }
        "scrape" => app.scrape(),
        "libraryChanged" => app.notify("library"),
        "fulfill" => return fulfill(app, b).await,
        _ => return Err(err(400, "Acción desconocida")),
    }
    app.event("changed", json!(op));
    Ok(json!(true))
}
fn safe_name(s: &str) -> String {
    let s = s
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>();
    let s = s.trim_matches([' ', '.']);
    if s.is_empty() {
        "Título".into()
    } else {
        s.into()
    }
}
async fn fulfill(app: &Shared, b: &Value) -> Result<Value, Error> {
    let tmdb = b["tmdbId"].as_i64().ok_or_else(missing)?;
    let tv = b["episodes"].is_array();
    let k = if tv {
        format!("tv{tmdb}")
    } else {
        tmdb.to_string()
    };
    let req = app.db.lock().unwrap().docs["requests"]["items"][k].clone();
    if !req.is_object() {
        return Err(missing());
    }
    let title = safe_name(string(&req["title"]));
    let base = req["year"]
        .as_i64()
        .map(|y| format!("{title} ({y})"))
        .unwrap_or(title.clone());
    let mut show_dir = app.root.join(&base);
    let mut existing = std::collections::HashSet::new();
    let mut seasons = BTreeMap::new();
    if tv {
        let db = app.db.lock().unwrap();
        let c = app.catalog.read().unwrap();
        if let Some((_, s)) = c
            .shows
            .iter()
            .find(|(id, _)| db.docs["profiles"][id]["tmdbId"] == tmdb)
        {
            for id in &s.episodes {
                let v = &c.videos[id];
                existing.insert((v.season, v.episode));
                if let Some(dir) = v.path.parent()
                    && dir != app.root
                {
                    let last = dir
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase();
                    if last.starts_with("temporada")
                        || last.starts_with("season")
                        || last == "especiales"
                    {
                        show_dir = dir.parent().unwrap_or(&app.root).to_owned();
                        seasons.insert(v.season, dir.to_owned());
                    } else {
                        show_dir = dir.to_owned();
                    }
                }
            }
        }
    }
    let input = if tv {
        b["episodes"].as_array().cloned().unwrap_or_default()
    } else {
        vec![json!({"path":b["path"]})]
    };
    let mut plan = vec![];
    let mut seen = std::collections::HashSet::new();
    for e in input {
        let src = PathBuf::from(string(&e["path"]));
        if !src.is_file() || !mime(&src).is_some_and(|m| m.starts_with("video/")) {
            return Err(err(400, "Archivo de video no válido."));
        }
        let ext = extension(&src);
        let dest = if tv {
            let s = e["season"].as_i64().unwrap_or(-1);
            let n = number(&e["episode"]);
            if !(0..=99).contains(&s) || !(1..=999).contains(&n) || !seen.insert((s, n)) {
                return Err(err(400, "Temporada o episodio inválido o duplicado."));
            }
            if existing.contains(&(s, n)) {
                continue;
            }
            let dir = seasons.get(&s).cloned().unwrap_or_else(|| {
                show_dir.join(if s == 0 {
                    "Especiales".into()
                } else {
                    format!("Temporada {s:02}")
                })
            });
            dir.join(format!("{title} S{s:02}E{n:02}.{ext}"))
        } else {
            app.root.join(format!("{base}.{ext}"))
        };
        if !dest.exists() {
            plan.push((src, dest));
        }
    }
    if plan.is_empty() {
        return Err(err(
            409,
            "Los archivos ya existen o no se seleccionaron capítulos.",
        ));
    }
    let first = plan[0].1.clone();
    let move_files = b["move"] == true;
    let count = plan.len();
    let kept_sources = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<PathBuf>> {
        let mut staged = Vec::new();
        for (src, dst) in plan {
            let dir = dst.parent().unwrap();
            std::fs::create_dir_all(dir)?;
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            let mut file = std::fs::File::open(&src)?;
            std::io::copy(&mut file, &mut tmp)?;
            tmp.as_file().sync_all()?;
            staged.push((src, dst, tmp));
        }
        let mut installed = Vec::new();
        let mut sources = std::collections::BTreeSet::new();
        for (src, dst, tmp) in staged {
            if let Err(error) = tmp.persist_noclobber(&dst) {
                for path in installed {
                    let _ = std::fs::remove_file(path);
                }
                return Err(error.error);
            }
            installed.push(dst);
            sources.insert(src);
        }
        let mut kept = Vec::new();
        if move_files {
            for src in sources {
                if std::fs::remove_file(&src).is_err() {
                    kept.push(src);
                }
            }
        }
        Ok(kept)
    })
    .await
    .map_err(|_| err(500, "Error al importar"))??;
    app.scan().await?;
    let id = store::id(&first.to_string_lossy());
    let result = metadata::edit(
        app,
        &id,
        "POST",
        &["match"],
        &json!({"tmdbId":tmdb,"type":if tv{"tv"}else{"movie"}}),
        "",
    )
    .await;
    let msg = if result.is_ok() {
        format!("Se añadieron {count} archivos de {title}.")
    } else {
        format!(
            "Se añadieron {count} archivos de {title}, pero no se pudo enlazar la ficha de TMDB."
        )
    };
    if kept_sources.is_empty() {
        Ok(json!(msg))
    } else {
        let paths = kept_sources
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        Ok(json!(format!(
            "{msg} Estos originales permanecen en su ubicación: {paths}"
        )))
    }
}
