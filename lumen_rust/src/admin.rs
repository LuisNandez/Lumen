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
    let upcoming = upcoming::items(app, &db, true);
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
    json!({"addresses":addresses(app.port),"avatars":profiles::avatars(&app.avatars).into_iter().map(|v|v.2).collect::<Vec<_>>(),"books":assets::books(&app.data.join("audiobooks")),"pin":db.pin,"open":app.open.load(Ordering::Relaxed),"devices":devices,"items":items,"episodes":episodes,"profiles":profiles,"users":users,"profileDevices":counts,"requests":requests["items"],"upcoming":upcoming,"count":c.videos.len(),"ffmpeg":app.has_ffmpeg,"update":u.current.as_ref().map(|a|&a.info),"updateSkipped":u.skipped})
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
                    comments::purge(&mut db, "t", &k)?;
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
            if !matches!(kind, "poster" | "backdrop" | "logo") {
                return Err(missing());
            }
            {
                let c = app.catalog.read().unwrap();
                if !c.videos.contains_key(id) && !c.shows.contains_key(id) {
                    return Err(missing());
                }
            }
            let logo = kind == "logo";
            let dest = app.data.join("art").join(format!(
                "{id}_{kind}.{}",
                if logo { "png" } else { "jpg" }
            ));
            // `remove` only applies to logos: posters and backdrops are reset instead.
            let removing = logo && b["remove"] == true;
            if removing {
                let _ = std::fs::remove_file(&dest);
            } else {
                let path = PathBuf::from(string(&b["path"]));
                let backdrop = kind == "backdrop";
                tokio::task::spawn_blocking(move || {
                    if logo {
                        images::logo(&path, &dest)
                    } else {
                        images::artwork(&path, &dest, backdrop)
                    }
                })
                .await
                .map_err(|_| err(500, "Error al leer la imagen"))??;
            }
            let color = if kind == "poster" {
                metadata::poster_color(app, id).await
            } else {
                None
            };
            let mut db = app.db.lock().unwrap();
            let profile = &mut db.docs["profiles"][id];
            profile[format!("{kind}V")] = if removing { Value::Null } else { json!(now()) };
            if kind == "poster" {
                profile["color"] = json!(color);
            }
            if logo {
                // A hand-picked (or removed) logo is never replaced by TMDB's.
                profile["logoManual"] = json!(true);
                profile["logoAt"] = json!(now());
            }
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
        "upcomingAdd" => return upcoming::add(app, b).await,
        "upcomingEdit" => upcoming::edit(app, b).await?,
        "upcomingDelete" => upcoming::delete(app, b)?,
        "upcomingPoster" => upcoming::poster(app, b).await?,
        "upcomingSuggest" => return upcoming::suggest(app).await,
        "upcomingRefresh" => upcoming::refresh(app).await,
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
/// Serie que ya está en la biblioteca, con lo necesario para añadirle capítulos.
struct Existing {
    id: String,
    show: crate::catalog::Show,
    /// Id de TMDB de su ficha, si está identificada.
    tmdb: Option<i64>,
    /// Título de su ficha (o el de la carpeta) y año, para nombrar los archivos nuevos.
    title: String,
    year: Option<i64>,
    /// Temporada, capítulo y ruta de cada capítulo que ya tiene.
    eps: Vec<(i64, i64, PathBuf)>,
}
/// Añade archivos a la biblioteca.
///
/// - Película: `{tmdbId, path, move}`; hace falta la petición de esa película.
/// - Serie: `{episodes:[{season,episode,path}], move}` más una de estas dos cosas:
///   `id` (la serie ya está en la biblioteca: se añaden capítulos o temporadas desde su ficha,
///   sin petición) o `tmdbId` (la petición de la serie, o la serie ya identificada con ese id).
///
/// Los capítulos nuevos quedan junto a los que la serie ya tiene (misma carpeta y misma
/// subcarpeta de temporada) para que el escaneo los agrupe en la misma serie; los que ya
/// existen se omiten y se avisa de ello.
async fn fulfill(app: &Shared, b: &Value) -> Result<Value, Error> {
    let tv = b["episodes"].is_array();
    let tmdb_arg = b["tmdbId"].as_i64();
    let show_id = string(&b["id"]);
    if !tv && tmdb_arg.is_none() {
        return Err(missing());
    }
    if tv && show_id.is_empty() && tmdb_arg.is_none() {
        return Err(missing());
    }
    let existing = if tv {
        let db = app.db.lock().unwrap();
        let c = app.catalog.read().unwrap();
        c.shows
            .iter()
            .find(|(id, _)| {
                if show_id.is_empty() {
                    db.docs["profiles"][id.as_str()]["tmdbId"].as_i64() == tmdb_arg
                } else {
                    id.as_str() == show_id
                }
            })
            .map(|(id, s)| {
                let profile = &db.docs["profiles"][id.as_str()];
                Existing {
                    id: id.clone(),
                    show: s.clone(),
                    tmdb: profile["tmdbId"].as_i64(),
                    title: profile["title"]
                        .as_str()
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or(&s.name)
                        .to_owned(),
                    year: profile["year"].as_i64().or(s.year),
                    eps: s
                        .episodes
                        .iter()
                        .map(|i| (c.videos[i].season, c.videos[i].episode, c.videos[i].path.clone()))
                        .collect(),
                }
            })
    } else {
        None
    };
    // Una serie ya presente no necesita petición; una película o una serie nueva, sí.
    let req = match tmdb_arg {
        Some(t) => {
            let k = if tv { format!("tv{t}") } else { t.to_string() };
            app.db.lock().unwrap().docs["requests"]["items"][k.as_str()].clone()
        }
        None => Value::Null,
    };
    let (title, year, tmdb) = if let Some(x) = &existing {
        (safe_name(&x.title), x.year, x.tmdb.or(tmdb_arg))
    } else if req.is_object() {
        (safe_name(string(&req["title"])), req["year"].as_i64(), tmdb_arg)
    } else {
        return Err(missing());
    };
    let base = year
        .map(|y| format!("{title} ({y})"))
        .unwrap_or(title.clone());
    let mut show_dir = app.root.join(&base);
    let mut seasons = BTreeMap::new();
    let mut have = std::collections::HashSet::new();
    let mut found = false;
    let mut loose = false;
    if let Some(x) = &existing {
        for (season, episode, path) in &x.eps {
            have.insert((*season, *episode));
            let Some(dir) = path.parent() else { continue };
            if dir == app.root {
                // Capítulos sueltos en la raíz: la serie se deduce del nombre del archivo.
                loose = true;
                continue;
            }
            let last = dir.file_name().unwrap_or_default().to_string_lossy();
            if crate::catalog::is_season_dir(&last) {
                if !found {
                    show_dir = dir.parent().unwrap_or(&app.root).to_owned();
                    found = true;
                }
                seasons.entry(*season).or_insert_with(|| dir.to_owned());
            } else if !found {
                show_dir = dir.to_owned();
                found = true;
            }
        }
    }
    // Si todos los capítulos están sueltos en la raíz, los nuevos también, con el mismo
    // nombre de serie (y año) que ya tienen para que sigan siendo la misma serie.
    let loose_prefix = match (&existing, loose && !found) {
        (Some(x), true) => Some(safe_name(&match x.show.year {
            Some(y) => format!("{} ({y})", x.show.name),
            None => x.show.name.clone(),
        })),
        _ => None,
    };
    let input = if tv {
        b["episodes"].as_array().cloned().unwrap_or_default()
    } else {
        vec![json!({"path":b["path"]})]
    };
    if input.is_empty() {
        return Err(err(400, "No elegiste ningún capítulo."));
    }
    // Todo se comprueba antes de tocar un solo archivo.
    let mut plan = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut skipped = vec![];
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
            if have.contains(&(s, n)) {
                skipped.push(format!("T{s}·E{n:02}"));
                continue;
            }
            let name = format!("{} S{s:02}E{n:02}.{ext}", loose_prefix.as_deref().unwrap_or(&title));
            if loose_prefix.is_some() {
                app.root.join(name)
            } else {
                let dir = seasons.get(&s).cloned().unwrap_or_else(|| {
                    show_dir.join(if s == 0 {
                        "Especiales".into()
                    } else {
                        format!("Temporada {s:02}")
                    })
                });
                dir.join(name)
            }
        } else {
            app.root.join(format!("{base}.{ext}"))
        };
        if dest.exists() {
            skipped.push(base_name(&dest));
        } else {
            plan.push((src, dest));
        }
    }
    if plan.is_empty() {
        return Err(err(
            409,
            &if skipped.is_empty() {
                "No se seleccionaron capítulos.".to_owned()
            } else {
                format!(
                    "Esos archivos ya están en la biblioteca ({}).",
                    skipped.join(", ")
                )
            },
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
    // Se enlaza con TMDB solo lo que aún no tiene ficha: una serie que ya estaba
    // identificada conserva sus datos (y lo que se haya editado a mano).
    let linked = match (tmdb, existing.as_ref().is_some_and(|x| x.tmdb.is_some())) {
        (Some(t), false) => {
            let id = match &existing {
                Some(x) => x.id.clone(),
                None => store::id(&first.to_string_lossy()),
            };
            Some(
                metadata::edit(
                    app,
                    &id,
                    "POST",
                    &["match"],
                    &json!({"tmdbId":t,"type":if tv{"tv"}else{"movie"}}),
                    "",
                )
                .await
                .is_ok(),
            )
        }
        _ => None,
    };
    let noun = if tv { "capítulo" } else { "archivo" };
    let mut msg = format!(
        "Se añadieron {count} {noun}{} de {title}{}",
        if count == 1 { "" } else { "s" },
        if linked == Some(false) {
            ", pero no se pudo enlazar la ficha de TMDB."
        } else {
            "."
        }
    );
    if !skipped.is_empty() {
        msg = format!("{msg} Ya existían y se omitieron: {}.", skipped.join(", "));
    }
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
fn base_name(p: &std::path::Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
