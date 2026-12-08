use crate::store::rows;
use crate::*;

use axum::routing::post;

#[derive(Clone)]
struct Local {
    app: Shared,
    secret: String,
    origin: String,
}

pub async fn start(app: Shared) -> std::io::Result<()> {
    let socket = TcpListener::bind(("127.0.0.1", 0)).await?;
    let origin = format!("http://{}", socket.local_addr()?);
    let secret = format!("{:032x}", rand::random::<u128>());
    let url = format!("{origin}/#{secret}");
    let router = Router::new()
        .route("/", axum::routing::get(page))
        .route("/img", axum::routing::get(image))
        .route("/command", post(command))
        .with_state(Local {
            app: app.clone(),
            secret,
            origin,
        });
    tokio::spawn(async move {
        let _ = axum::serve(socket, router).await;
    });
    app.event("console", json!(url));
    Ok(())
}
/// The Plex-style administration page. The session secret travels in the URL
/// fragment, so it never reaches the server log or a referrer.
async fn page() -> Response {
    (
        [
            ("content-type", "text/html; charset=utf-8"),
            ("cache-control", "no-store"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "no-referrer"),
        ],
        include_str!("web/admin.html"),
    )
        .into_response()
}
/// Artwork for `<img>` tags, which cannot send the bearer header.
async fn image(State(local): State<Local>, uri: Uri) -> Api {
    let q: HashMap<String, String> =
        url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    if q.get("s").map(String::as_str) != Some(local.secret.as_str()) {
        return Err(err(403, "Sesión local no válida"));
    }
    let app = &local.app;
    let id = q.get("id").map(String::as_str).unwrap_or("");
    let kind = q.get("kind").map(String::as_str).unwrap_or("");
    let path = match kind {
        "poster" | "backdrop" | "logo" => {
            if id.is_empty() || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(missing());
            }
            let ext = if kind == "logo" { "png" } else { "jpg" };
            app.data.join("art").join(format!("{id}_{kind}.{ext}"))
        }
        "avatar" => {
            profiles::avatars(&app.avatars)
                .into_iter()
                .find(|v| v.0 == id)
                .ok_or_else(missing)?
                .1
        }
        "upcomingPoster" => {
            if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
                return Err(missing());
            }
            app.data.join("upcoming").join(format!("{id}_poster.jpg"))
        }
        "bookPoster" | "bookBackdrop" => {
            let key = if kind == "bookPoster" { "poster" } else { "backdrop" };
            let root = app.data.join("audiobooks");
            let book = assets::books(&root)
                .into_iter()
                .find(|b| b["id"] == id)
                .ok_or_else(missing)?;
            root.join(string(&book["id"]))
                .join(book[key].as_str().ok_or_else(missing)?)
        }
        "thumb" => PathBuf::from(string(
            &admin::command(app, "thumb", &json!({"id":id})).await?,
        )),
        _ => return Err(missing()),
    };
    if path.as_os_str().is_empty() || !path.is_file() {
        return Err(missing());
    }
    let mut response =
        media::file(&path, catalog::mime(&path).unwrap_or("image/jpeg"), None).await?;
    // Every URL carries the artwork version (`v`), so a cached copy never goes
    // stale and redraws of the page reuse it instead of fetching it again.
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    Ok(response)
}
async fn command(State(local): State<Local>, headers: HeaderMap, Json(req): Json<Value>) -> Api {
    if headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        != Some(local.secret.as_str())
        || headers.get("origin").and_then(|v| v.to_str().ok()) != Some(&local.origin)
    {
        return Err(err(403, "Sesión local no válida"));
    }
    let op = string(&req["op"]);
    let b = &req["args"];
    let app = &local.app;
    let _guard = app.admin_lock.lock().await;
    let value = match op {
        "pick" | "pickMany" => {
            let filter = match string(&b["type"]) {
                "audio" => "Audio\0*.mp3;*.m4a;*.m4b;*.aac;*.ogg;*.opus;*.flac;*.wav\0",
                "video" => "Video\0*.mp4;*.mkv;*.mov;*.avi;*.webm;*.m4v;*.ts;*.wmv;*.flv\0",
                _ => "Imagen\0*.jpg;*.jpeg;*.png;*.gif;*.bmp;*.webp;*.tiff\0",
            };
            let many = op == "pickMany";
            tokio::task::spawn_blocking(move || {
                if many {
                    json!(crate::panel::choose_many(filter))
                } else {
                    json!(crate::panel::choose(filter))
                }
            })
            .await
            .map_err(|_| err(500, "Selector de archivo"))?
        }
        "folders" => json!({"avatars":app.avatars,"updates":app.updates_dir}),
        "panel" => {
            app.event("panel", Value::Null);
            Value::Null
        }
        "folder" => {
            let dir = if b["kind"] == "avatars" {
                &app.avatars
            } else {
                &app.updates_dir
            };
            std::process::Command::new("explorer.exe")
                .arg(dir)
                .spawn()?;
            Value::Null
        }
        "repairAvatars" => {
            let root = app.avatars.clone();
            tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                let mut dirs = vec![root.clone()];
                for entry in root.read_dir()? {
                    let entry = entry?;
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if entry.file_type()?.is_dir()
                        && !name.starts_with('.')
                        && !name.eq_ignore_ascii_case("originales")
                    {
                        dirs.push(entry.path());
                    }
                }
                let mut errors = Vec::new();
                for dir in dirs {
                    if let Err(e) = images::avatars(&["--arreglar".to_owned()], &dir) {
                        errors.push(format!("{}: {e}", dir.display()));
                    }
                }
                if errors.is_empty() {
                    Ok(())
                } else {
                    Err(std::io::Error::other(errors.join("\n")))
                }
            })
            .await
            .map_err(|_| err(500, "Error al reparar avatares"))??;
            app.notify("profiles");
            Value::Null
        }
        "packs" => {
            let mut packs = Vec::new();
            for e in app.avatars.read_dir()? {
                let e = e?;
                let name = e.file_name().to_string_lossy().into_owned();
                if e.file_type()?.is_dir()
                    && !name.eq_ignore_ascii_case("originales")
                    && !name.starts_with('.')
                {
                    packs.push(name);
                }
            }
            packs.sort();
            json!(packs)
        }
        "avatar" | "avatarPreview" | "createPack" => {
            let mut folder = app.avatars.clone();
            let pack = string(&b["pack"]).trim();
            if !pack.is_empty() {
                if pack.starts_with('.')
                    || pack.ends_with('.')
                    || pack.eq_ignore_ascii_case("originales")
                    || pack.len() > 64
                    || pack.contains(['%', '|', '/', '\\', ':', '*', '?', '"', '<', '>'])
                {
                    return Err(err(400, "Nombre de pack inválido"));
                }
                folder.push(pack);
            }
            if op == "avatarPreview" {
                let args = b.clone();
                let bytes = tokio::task::spawn_blocking(move || images::preview(&args))
                    .await
                    .map_err(|_| err(500, "No se pudo preparar la vista previa"))??;
                return Ok(([("content-type", "image/jpeg")], bytes).into_response());
            }
            std::fs::create_dir_all(&folder)?;
            if op == "createPack" {
                if pack.is_empty() {
                    return Err(err(400, "Escribe un nombre de pack"));
                }
                return ok(json!(pack));
            }
            let mut args = Vec::new();
            if b["repair"] == true {
                args.push("--arreglar".into());
            } else {
                let path = std::path::absolute(string(&b["path"]))?;
                args.push(path.to_string_lossy().into_owned());
                for (k, flag) in [
                    ("name", "--id"),
                    ("zoom", "--zoom"),
                    ("x", "--x"),
                    ("y", "--y"),
                    ("background", "--fondo"),
                ] {
                    if let Some(v) = b[k].as_str().filter(|v| !v.is_empty()) {
                        args.extend([flag.into(), v.to_owned()]);
                    }
                }
                if b["contain"] == true {
                    args.push("--ajustar".into());
                }
                if b["replace"] == true {
                    args.push("--reemplazar".into());
                }
            }
            tokio::task::spawn_blocking(move || images::avatars(&args, &folder))
                .await
                .map_err(|_| err(500, "Error de avatar"))??;
            app.notify("profiles");
            Value::Null
        }
        "removeCover" => {
            let root = app.data.join("audiobooks");
            let mut book = assets::books(&root)
                .into_iter()
                .find(|book| book["id"] == b["id"])
                .ok_or_else(missing)?;
            let kind = string(&b["kind"]);
            if !matches!(kind, "poster" | "backdrop") {
                return Err(missing());
            }
            let dir = root.join(string(&book["id"]));
            book[kind] = Value::Null;
            book["revision"] = json!(number(&book["revision"]) + 1);
            store::atomic(&dir.join("book.json"), book.to_string().as_bytes())?;
            app.notify("library");
            Value::Null
        }
        "saveBook" => {
            let input = b.clone();
            let data = app.data.clone();
            let saved =
                tokio::task::spawn_blocking(move || crate::book_editor::save(&data, &input))
                    .await
                    .map_err(|_| err(500, "Error al publicar el libro"))??;
            app.notify("library");
            saved
        }
        "bookTracks" => edit_tracks(app, b).await?,
        "deleteBook" => {
            let book = assets::books(&app.data.join("audiobooks"))
                .into_iter()
                .find(|v| v["id"] == b["id"])
                .ok_or_else(missing)?;
            let dir = app.data.join("audiobooks").join(string(&book["id"]));
            let trash = tempfile::tempdir_in(&app.data)?;
            std::fs::rename(dir, trash.path().join("book"))?;
            if let Err(e) =
                comments::purge(&mut app.db.lock().unwrap(), "b", string(&book["id"]))
            {
                eprintln!("Comentarios: {e}");
            }
            app.notify("library");
            Value::Null
        }
        "preview" => {
            let id = string(&b["id"]);
            let path = match string(&b["kind"]) {
                "thumb" => PathBuf::from(string(&admin::command(app, "thumb", b).await?)),
                "avatar" => {
                    profiles::avatars(&app.avatars)
                        .into_iter()
                        .find(|v| v.0 == id)
                        .ok_or_else(missing)?
                        .1
                }
                kind @ ("poster" | "backdrop") => {
                    if !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                        return Err(missing());
                    }
                    app.data.join("art").join(format!("{id}_{kind}.jpg"))
                }
                _ => return Err(missing()),
            };
            return media::file(&path, catalog::mime(&path).unwrap_or("image/jpeg"), None).await;
        }
        _ => admin::command(app, op, b).await?,
    };
    ok(value)
}
async fn edit_tracks(app: &Shared, b: &Value) -> Result<Value, Error> {
    let root = app.data.join("audiobooks");
    let args = b.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Error> {
        let mut book = assets::books(&root)
            .into_iter()
            .find(|v| v["id"] == args["id"])
            .ok_or_else(missing)?;
        if book["revision"] != args["revision"] {
            return Err(err(
                409,
                "El libro ha cambiado. Actualiza antes de guardar.",
            ));
        }
        let dir = root.join(string(&book["id"]));
        let stage = tempfile::tempdir_in(&dir)?;
        let mut tracks = Vec::new();
        let mut files = Vec::new();
        for track in rows(&args["tracks"]) {
            let title = string(&track["title"]).trim();
            if title.is_empty() {
                return Err(err(400, "Falta el título del capítulo"));
            }
            let id = if let Some(path) = track["path"].as_str() {
                let src = PathBuf::from(path);
                if !catalog::mime(&src).is_some_and(|s| s.starts_with("audio/")) {
                    return Err(err(400, "Formato de audio no admitido"));
                }
                let name = format!(
                    "{:032x}.{}",
                    rand::random::<u128>(),
                    catalog::extension(&src)
                );
                std::fs::copy(src, stage.path().join(&name))?;
                files.push(name.clone());
                name
            } else {
                string(
                    &rows(&book["tracks"])
                        .find(|t| t["id"] == track["id"])
                        .ok_or_else(missing)?["id"],
                )
                .to_owned()
            };
            tracks.push(json!({"id":id,"title":title}));
        }
        if tracks.is_empty() {
            return Err(err(400, "Añade al menos un capítulo"));
        }
        for name in files {
            std::fs::rename(stage.path().join(&name), dir.join(name))?;
        }
        book["tracks"] = json!(tracks);
        book["revision"] = json!(number(&book["revision"]) + 1);
        store::atomic(&dir.join("book.json"), book.to_string().as_bytes())?;
        Ok(())
    })
    .await
    .map_err(|_| err(500, "Error al editar capítulos"))??;
    app.notify("library");
    Ok(Value::Null)
}
