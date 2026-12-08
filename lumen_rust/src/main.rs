// A GUI executable: double-clicking it never opens a console window. The
// command-line server mode attaches to the console it was launched from.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod admin;
mod assets;
#[cfg(windows)]
mod book_editor;
mod catalog;
mod comments;
#[cfg(windows)]
mod console;
mod hls;
mod images;
mod media;
mod metadata;
#[cfg(windows)]
mod panel;
mod profiles;
mod remote;
mod store;
mod upcoming;

use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use store::{Store, now, number, string};
use tokio::net::{TcpListener, UdpSocket};
type Query = BTreeMap<String, String>;
type Shared = Arc<App>;
type Api = Result<Response, Error>;
#[derive(Debug)]
struct Error {
    status: u16,
    msg: String,
    header: Option<(&'static str, String)>,
}
impl Error {
    fn header(status: u16, msg: &str, key: &'static str, value: String) -> Self {
        Self {
            status,
            msg: msg.into(),
            header: Some((key, value)),
        }
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let mut r = (StatusCode::from_u16(self.status).unwrap(), self.msg).into_response();
        if let Some((key, value)) = self.header
            && let Ok(v) = value.parse()
        {
            r.headers_mut().insert(key, v);
        }
        r
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        eprintln!("{e}");
        err(500, "No se pudo acceder al archivo del servidor.")
    }
}
fn err(status: u16, msg: &str) -> Error {
    Error {
        status,
        msg: msg.into(),
        header: None,
    }
}
fn missing() -> Error {
    err(404, "No existe")
}
fn ok(v: Value) -> Api {
    Ok(Json(v).into_response())
}

struct App {
    root: PathBuf,
    data: PathBuf,
    avatars: PathBuf,
    updates_dir: PathBuf,
    port: u16,
    name: String,
    language: String,
    tmdb: String,
    open: AtomicBool,
    db: Mutex<Store>,
    catalog: RwLock<catalog::Catalog>,
    hub: Mutex<remote::Hub>,
    updates: Mutex<assets::Updates>,
    http: reqwest::Client,
    cache: Mutex<HashMap<String, (i64, Value)>>,
    scan_lock: tokio::sync::Mutex<()>,
    admin_lock: tokio::sync::Mutex<()>,
    scrape_lock: tokio::sync::Mutex<()>,
    encoders: tokio::sync::Semaphore,
    hls_dir: tempfile::TempDir,
    hls: hls::Sessions,
    has_ffmpeg: bool,
    managed: bool,
}
impl App {
    fn info(&self, discovery: bool) -> Value {
        json!({"port":self.port,"name":self.name,"version":if discovery{"0.1.0"}else{"0.6.0"},"tmdb":!discovery&&!self.tmdb.is_empty(),"open":self.open.load(Ordering::Relaxed)})
    }
    fn notify(&self, kind: &str) {
        self.hub.lock().unwrap().broadcast(json!({"type":kind}));
        self.event("changed", json!(kind));
    }
    fn event(&self, kind: &str, value: Value) {
        if self.managed {
            println!("{}", json!({"event":kind,"value":value}));
        }
    }
    async fn scan(self: &Arc<Self>) -> Result<(), Error> {
        let _g = self.scan_lock.lock().await;
        let root = self.root.clone();
        let data = self.data.clone();
        let mut index = tokio::task::spawn_blocking(move || catalog::Catalog::scan(&root, &data))
            .await
            .map_err(|_| err(500, "Error de escaneo"))??;
        {
            let mut db = self.db.lock().unwrap();
            index.index(&mut db)?;
            // Un fallo al limpiar comentarios no debe impedir actualizar la biblioteca.
            if let Err(e) = comments::sweep(&mut db, &index, &self.data.join("audiobooks")) {
                eprintln!("Comentarios: {e}");
            }
            *self.catalog.write().unwrap() = index;
        }
        self.notify("library");
        let app = self.clone();
        tokio::spawn(async move {
            app.probe_missing().await;
        });
        self.scrape();
        Ok(())
    }
    fn scrape(self: &Arc<Self>) {
        if !self.tmdb.is_empty() {
            let app = self.clone();
            tokio::spawn(async move {
                let _lock = app.scrape_lock.lock().await;
                if let Err(e) = metadata::scrape(&app).await {
                    eprintln!("Metadatos: {}", e.msg);
                }
            });
        }
    }
    async fn probe_missing(&self) {
        let todo = {
            let db = self.db.lock().unwrap();
            self.catalog
                .read()
                .unwrap()
                .videos
                .values()
                .filter(|v| {
                    let m = &db.docs["meta"][&v.id];
                    m["v"] != 2 || m["size"] != v.size || m["mtime"] != v.mtime
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        if todo.is_empty() {
            return;
        }
        let mut changed = false;
        for v in todo {
            if let Some(m) = media::probe(&v.path).await {
                let mut db = self.db.lock().unwrap();
                if self
                    .catalog
                    .read()
                    .unwrap()
                    .videos
                    .get(&v.id)
                    .is_some_and(|latest| latest.mtime == v.mtime && latest.size == v.size)
                {
                    db.docs["meta"][&v.id] = json!({"v":2,"size":v.size,"mtime":v.mtime,"meta":m});
                    changed = true;
                }
            }
        }
        if changed {
            if let Err(e) = self.db.lock().unwrap().save("meta") {
                eprintln!("{e}");
            }
            self.notify("library");
        }
    }
    async fn meta(&self, v: &catalog::Video) -> Value {
        let cached = {
            let db = self.db.lock().unwrap();
            let m = &db.docs["meta"][&v.id];
            (m["v"] == 2 && m["mtime"] == v.mtime && m["size"] == v.size).then(|| m["meta"].clone())
        };
        if let Some(m) = cached {
            return m;
        }
        let Some(m) = media::probe(&v.path).await else {
            return Value::Null;
        };
        let mut db = self.db.lock().unwrap();
        db.docs["meta"][&v.id] = json!({"v":2,"size":v.size,"mtime":v.mtime,"meta":m});
        let _ = db.save("meta");
        m
    }
}
fn query(uri: &Uri) -> Query {
    url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
        .into_owned()
        .collect()
}
fn auth(app: &App, h: &HeaderMap, u: &Uri) -> Result<String, Error> {
    let path = u.path();
    let t = h
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::to_owned)
        .or_else(|| {
            (path == "/ws" || path.contains("/hls/") || path.contains("/subtitles/"))
                .then(|| query(u).remove("token"))
                .flatten()
        });
    let mut db = app.db.lock().unwrap();
    let token = t
        .filter(|t| db.docs["tokens"][t].is_string())
        .ok_or_else(|| err(401, "No autorizado"))?;
    db.docs["device_info"][&token]["seen"] = json!(now());
    Ok(token)
}
async fn websocket(
    State(app): State<Shared>,
    uri: Uri,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Api {
    let token = auth(&app, &headers, &uri)?;
    Ok(upgrade
        .max_message_size(256 * 1024)
        .on_upgrade(move |socket| remote::session(app, socket, token)))
}
async fn request(State(app): State<Shared>, req: Request) -> Api {
    let (parts, body) = req.into_parts();
    let method = parts.method.as_str();
    let head = method == "HEAD";
    let method = if head { "GET" } else { method };
    let uri = &parts.uri;
    let path = uri.path();
    if path == "/api/info" && method == "GET" {
        return ok(app.info(false));
    }
    let token = if path == "/api/pair" && method == "POST" {
        String::new()
    } else {
        auth(&app, &parts.headers, uri)?
    };
    let bytes = to_bytes(body, 2 * 1024 * 1024)
        .await
        .map_err(|_| err(413, "Solicitud demasiado grande"))?;
    let b = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).map_err(|_| err(400, "JSON inválido"))?
    };
    if path == "/api/pair" && method == "POST" {
        return profiles::pair(&app, &b);
    }
    let q = query(uri);
    let raw = path.strip_prefix("/api/").ok_or_else(missing)?;
    let decoded = raw
        .split('/')
        .map(|p| {
            percent_encoding::percent_decode_str(p)
                .decode_utf8()
                .map_err(|_| err(400, "Ruta inválida"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let args: Vec<&str> = decoded.iter().map(|s| s.as_ref()).collect();
    let range = parts.headers.get("range").and_then(|v| v.to_str().ok());
    let owner = app.db.lock().unwrap().owner(&token).unwrap_or_default();
    match (method, args.as_slice()) {
        ("GET", ["library"]) => {
            let db = app.db.lock().unwrap();
            let cat = app.catalog.read().unwrap();
            let search = q.get("q").map(|s| s.to_lowercase()).unwrap_or_default();
            let mut items = cat
                .videos
                .values()
                .map(|v| cat.item(v, &db, &owner))
                .filter(|v| string(&v["title"]).to_lowercase().contains(&search))
                .collect::<Vec<_>>();
            items.sort_by_key(|v| string(&v["title"]).to_lowercase());
            ok(json!({"items":items}))
        }
        ("POST", ["library", "scan"]) => {
            app.scan().await?;
            ok(json!({"count":app.catalog.read().unwrap().videos.len()}))
        }
        ("POST", ["library", "autoscrape"]) => {
            app.scrape();
            ok(json!({"started":!app.tmdb.is_empty()}))
        }
        ("GET", ["shows"]) => {
            let db = app.db.lock().unwrap();
            let cat = app.catalog.read().unwrap();
            let mut items: Vec<_> = cat
                .shows
                .iter()
                .map(|(id, s)| cat.show(id, s, &db, &owner))
                .collect();
            items.sort_by_key(|v| string(&v["name"]).to_lowercase());
            ok(json!({"items":items}))
        }
        ("GET", ["shows", id]) => {
            let db = app.db.lock().unwrap();
            let c = app.catalog.read().unwrap();
            let s = c.shows.get(*id).ok_or_else(missing)?;
            ok(
                json!({"show":c.show(id,s,&db,&owner),"episodes":c.episodes(s,&db,&owner),"profile":db.docs["profiles"].get(id).cloned().unwrap_or(json!({}))}),
            )
        }
        ("GET", ["audiobooks", rest @ ..]) => assets::book(&app, rest, range).await,
        (_, ["comments", scope, key, rest @ ..]) => {
            comments::handle(&app, &token, method, scope, key, rest, &b)
        }
        // Avisos de menciones (@Nombre, @todos) del perfil de este dispositivo.
        (_, ["mentions", rest @ ..]) => comments::mentions(&app, &token, method, rest, &b),
        // Alias antiguo del ámbito `u`, para los clientes ya instalados.
        (_, ["upcoming", key, "comments", rest @ ..]) => {
            comments::handle(&app, &token, method, "u", key, rest, &b)
        }
        ("GET", ["upcoming", rest @ ..]) => upcoming::handle(&app, rest).await,
        ("GET", ["avatars"]) => ok(
            json!({"items":profiles::avatars(&app.avatars).into_iter().map(|a|a.2).collect::<Vec<_>>()}),
        ),
        ("GET", ["avatars", id]) => {
            let (_, path, _) = profiles::avatars(&app.avatars)
                .into_iter()
                .find(|a| a.0 == *id)
                .ok_or_else(missing)?;
            media::file(&path, "image/jpeg", None).await
        }
        ("GET", ["update", "android"]) => assets::update(&app, false, range).await,
        ("GET", ["update", "android", "apk"]) => assets::update(&app, true, range).await,
        ("GET", ["news"]) => assets::news(&app, &token, false, &b),
        ("POST", ["news", "read"]) => assets::news(&app, &token, true, &b),
        (_, ["profiles", ..]) => profiles::handle(&app, &token, method, &args, &b, &parts.headers),
        ("PUT" | "GET", ["videos", id, "progress"]) => {
            profiles::progress(&app, &token, method, Some(id), &b)
        }
        ("DELETE", ["progress"]) => profiles::progress(&app, &token, method, None, &b),
        ("GET", ["tmdb", rest @ ..]) => metadata::api(&app, rest, &q).await,
        (_, ["requests", rest @ ..]) => {
            metadata::requests(&app, &token, method, rest, &q, &b).await
        }
        ("GET" | "PUT" | "DELETE" | "POST", ["videos", id, "profile", rest @ ..]) => {
            metadata::edit(&app, id, method, rest, &b, &owner).await
        }
        (
            "GET",
            [
                "videos" | "shows",
                id,
                kind @ ("poster" | "backdrop" | "still" | "logo"),
            ],
        ) => {
            let parent = {
                let c = app.catalog.read().unwrap();
                if !c.videos.contains_key(*id) && !c.shows.contains_key(*id) {
                    return Err(missing());
                }
                c.videos.get(*id).and_then(|v| v.series.clone())
            };
            let (ext, mime) = if *kind == "logo" {
                ("png", "image/png")
            } else {
                ("jpg", "image/jpeg")
            };
            let mut path = app.data.join("art").join(format!("{id}_{kind}.{ext}"));
            if !path.is_file()
                && *kind != "still"
                && let Some(parent) = parent
            {
                path = app.data.join("art").join(format!("{parent}_{kind}.{ext}"));
            }
            media::file(&path, mime, None).await
        }
        ("GET", ["videos", id, rest @ ..]) => {
            let v = { app.catalog.read().unwrap().videos.get(*id).cloned() };
            if v.is_none() && rest.is_empty() {
                let db = app.db.lock().unwrap();
                let c = app.catalog.read().unwrap();
                let card = c.card(id, &db, &owner).ok_or_else(missing)?;
                return ok(
                    json!({"item":card,"audio":[],"subtitles":[],"profile":db.docs["profiles"].get(id).cloned().unwrap_or(json!({}))}),
                );
            }
            let v = v.ok_or_else(missing)?;
            match rest {
                ["stream"] => media::file(&v.path, catalog::mime(&v.path).unwrap(), range).await,
                ["subtitles", sid] => media::subtitle(&app, &v, sid).await,
                ["thumbnail"] => {
                    let m = app.meta(&v).await;
                    media::thumbnail(&app, &v, number(&m["durationMs"])).await
                }
                ["hls", name] => {
                    let m = app.meta(&v).await;
                    media::hls(&app, &v, &m, name, &q, &token).await
                }
                ["segments"] => metadata::segments(&app, &v, &owner).await,
                [] => {
                    let meta = app.meta(&v).await;
                    let (audio, subs) = media::tracks(&v, &meta);
                    let db = app.db.lock().unwrap();
                    let cat = app.catalog.read().unwrap();
                    let mut p = db.docs["profiles"].get(*id).cloned().unwrap_or(json!({}));
                    if p["certification"].is_null()
                        && let Some(sid) = &v.series
                    {
                        for k in ["certification", "certCountry"] {
                            p[k] = db.docs["profiles"][sid][k].clone();
                        }
                    }
                    ok(
                        json!({"item":cat.item(&v,&db,&owner),"audio":audio,"subtitles":subs,"profile":p}),
                    )
                }
                _ => Err(missing()),
            }
        }
        _ => Err(missing()),
    }
}
fn watch(app: &Shared) -> Result<notify::RecommendedWatcher, Box<dyn std::error::Error>> {
    use notify::{Event, RecursiveMode, Watcher};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut watcher = notify::recommended_watcher(move |e: notify::Result<Event>| {
        if let Ok(e) = e
            && !matches!(e.kind, notify::EventKind::Access(_))
        {
            let _ = tx.send(e.paths);
        }
    })?;
    watcher.watch(&app.root, RecursiveMode::Recursive)?;
    watcher.watch(&app.updates_dir, RecursiveMode::NonRecursive)?;
    watcher.watch(&app.data.join("audiobooks"), RecursiveMode::Recursive)?;
    let a = app.clone();
    tokio::spawn(async move {
        let mut pending = [false; 3];
        loop {
            let Some(paths) = rx.recv().await else { break };
            let mut events = paths;
            tokio::time::sleep(Duration::from_secs(4)).await;
            while let Ok(mut p) = rx.try_recv() {
                events.append(&mut p);
            }
            for p in events {
                if p.starts_with(&a.updates_dir) {
                    pending[0] = true;
                } else if p.starts_with(a.data.join("audiobooks")) {
                    pending[1] = true;
                } else if !p.starts_with(&a.data) {
                    pending[2] = true;
                }
            }
            if pending[0] {
                refresh_updates(&a).await;
            }
            if pending[1] {
                a.notify("library");
            }
            if pending[2]
                && let Err(e) = a.scan().await
            {
                eprintln!("{}", e.msg);
            }
            pending.fill(false);
        }
    });
    Ok(watcher)
}
async fn refresh_updates(app: &Shared) {
    let a = app.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let mut u = a.updates.lock().unwrap();
        let old = u.current.as_ref().map(|x| x.info.clone());
        u.scan(&a.updates_dir);
        let changed = old != u.current.as_ref().map(|x| x.info.clone());
        drop(u);
        if changed {
            a.notify("update");
        }
    })
    .await;
}
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.is_empty())
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if args.is_empty() || args.as_slice() == ["--panel"] || args.as_slice() == ["--minimized"] {
        return panel::run().map_err(Into::into);
    }
    #[cfg(windows)]
    if std::env::var_os("LUMEN_MANAGED").is_none() {
        // Managed servers talk to the panel through pipes; only the manual
        // command-line mode needs the parent console for its output.
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
    }
    if args.first().is_some_and(|s| s == "avatar") {
        let data = PathBuf::from(env("LUMEN_DATA").unwrap_or_else(|| "data".into()));
        let avatars = env("LUMEN_AVATARS")
            .map(PathBuf::from)
            .unwrap_or_else(|| data.join("avatars"));
        images::avatars(&args[1..], &avatars)?;
        return Ok(());
    }
    if args.first().is_some_and(|s| s == "--help" || s == "-h") {
        println!(
            "lumen-server <carpeta de videos> [puerto] [clave TMDB]\nLUMEN_DATA: carpeta de datos (por defecto ./data). LUMEN_OPEN=0: exigir PIN."
        );
        return Ok(());
    }
    let root = PathBuf::from(args.first().cloned().unwrap_or_else(|| {
        std::env::current_dir()
            .unwrap()
            .join("videos")
            .to_string_lossy()
            .into()
    }));
    if !root.is_dir() {
        return Err(format!("No existe la carpeta {}", root.display()).into());
    }
    let data = std::path::absolute(env("LUMEN_DATA").unwrap_or_else(|| "data".into()))?;
    let avatars = env("LUMEN_AVATARS")
        .map(PathBuf::from)
        .unwrap_or_else(|| data.join("avatars"));
    let updates_dir = env("LUMEN_UPDATES")
        .map(PathBuf::from)
        .unwrap_or_else(|| data.join("updates"));
    for dir in [
        avatars.clone(),
        updates_dir.clone(),
        data.join("art"),
        data.join("audiobooks"),
        data.join("thumbs"),
        data.join("subs"),
        data.join("hls"),
    ] {
        std::fs::create_dir_all(dir)?;
    }
    let port = args
        .get(1)
        .map(|s| s.parse::<u16>())
        .transpose()?
        .unwrap_or(8080);
    let tcp = TcpListener::bind(("0.0.0.0", port)).await?;
    let port = tcp.local_addr()?.port();
    let discovery_port = env("LUMEN_DISCOVERY_PORT")
        .map(|s| s.parse::<u16>())
        .transpose()?
        .unwrap_or(41234);
    let udp = UdpSocket::bind(("0.0.0.0", discovery_port))
        .await
        .map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!("Descubrimiento UDP {discovery_port}: {e}"),
            )
        })?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data.join("lumen.lock"))?;
    lock.try_lock()
        .map_err(|_| "La carpeta de datos está en uso")?;
    let db = Store::load(data.clone())?;
    let hls_dir = tempfile::Builder::new()
        .prefix("session-")
        .tempdir_in(data.join("hls"))?;
    let has_ffmpeg = media::command("ffmpeg")
        .arg("-version")
        .output()
        .await
        .is_ok_and(|o| o.status.success());
    let app = Arc::new(App {
        root,
        data,
        avatars,
        updates_dir,
        port,
        name: env("LUMEN_NAME")
            .or_else(|| env("COMPUTERNAME"))
            .or_else(|| env("HOSTNAME"))
            .unwrap_or_else(|| "Lumen".into()),
        language: env("LUMEN_LANGUAGE").unwrap_or_else(|| "es-MX".into()),
        tmdb: args
            .get(2)
            .cloned()
            .or_else(|| env("TMDB_KEY"))
            .unwrap_or_default(),
        open: AtomicBool::new(env("LUMEN_OPEN").as_deref() != Some("0")),
        managed: env("LUMEN_MANAGED").as_deref() == Some("1"),
        db: Mutex::new(db),
        catalog: Default::default(),
        hub: Default::default(),
        updates: Default::default(),
        cache: Default::default(),
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(25))
            .user_agent("Lumen/1.0")
            .build()?,
        scan_lock: Default::default(),
        admin_lock: Default::default(),
        scrape_lock: Default::default(),
        encoders: tokio::sync::Semaphore::new(3),
        hls_dir,
        hls: Default::default(),
        has_ffmpeg,
    });
    app.scan().await.map_err(|e| e.msg)?;
    refresh_updates(&app).await;
    // Comentarios de elementos que faltan: al cumplirse el plazo se reescanea (que es quien
    // confirma que siguen sin estar) aunque no haya habido cambios en las carpetas.
    let a = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            let due = comments::due(&a.db.lock().unwrap());
            if due && let Err(e) = a.scan().await {
                eprintln!("{}", e.msg);
            }
        }
    });
    // Fechas de estreno de "Próximamente": se consultan al arrancar y cada 6 horas.
    let a = app.clone();
    tokio::spawn(async move {
        loop {
            if !a.tmdb.is_empty() {
                upcoming::refresh(&a).await;
            }
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    });
    let _watch = watch(&app)
        .map_err(|err| eprintln!("Vigilancia de carpetas: {err}"))
        .ok();
    let a = app.clone();
    tokio::spawn(async move {
        let mut buf = [0; 2048];
        while let Ok((len, addr)) = udp.recv_from(&mut buf).await {
            if &buf[..len] == b"MISTREAMING_DISCOVER_V1" {
                let _ = udp.send_to(a.info(true).to_string().as_bytes(), addr).await;
            }
        }
    });
    let a = app.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        let mut last = now();
        loop {
            interval.tick().await;
            a.hub.lock().unwrap().sweep();
            let copying_apk = a
                .updates
                .lock()
                .unwrap()
                .skipped
                .values()
                .any(|reason| reason == "se está copiando");
            if copying_apk {
                refresh_updates(&a).await;
            }
            if now() - last >= 20000 {
                let on = a.hub.lock().unwrap().connected();
                {
                    let mut db = a.db.lock().unwrap();
                    for t in on {
                        db.docs["device_info"][t]["seen"] = json!(now());
                    }
                    let _ = db.save("device_info");
                }
                last = now();
                a.hls.sweep().await;
            }
        }
    });
    println!(
        "Servidor Lumen en el puerto {port}. PIN de emparejamiento: {}",
        app.db.lock().unwrap().pin
    );
    let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
    if app.managed {
        #[cfg(windows)]
        if env("LUMEN_DESKTOP").as_deref() == Some("1") {
            console::start(app.clone()).await?;
        }
        admin::listen(app.clone(), stop_tx.clone());
        app.event("ready", json!(port));
    }
    let router = Router::new()
        .route("/ws", get(websocket))
        .fallback(request)
        .with_state(app.clone());
    tokio::select! {result=axum::serve(tcp,router).into_future()=>result?,_=tokio::signal::ctrl_c()=>(),_=stop_rx.changed()=>()}
    app.hls.stop().await;
    app.db.lock().unwrap().save("device_info")?;
    Ok(())
}