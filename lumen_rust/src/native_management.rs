#[path = "poster_wall.rs"]
mod poster_wall;
use super::*;
use std::sync::mpsc;
const PAGES: [(&str, &str); 7] = [
    ("Biblioteca", "items"),
    ("Peticiones", "requests"),
    ("Audiolibros", "books"),
    ("Perfiles", "users"),
    ("Dispositivos", "devices"),
    ("Avatares", "avatars"),
    ("Actualizaciones", "updateSkipped"),
];
type Payload = (String, Value);
struct Desk {
    url: String,
    page: usize,
    query: String,
    filter: usize,
    state: Value,
    rx: Option<mpsc::Receiver<Result<(String, Value), String>>>,
    hits: Vec<Value>,
}
thread_local! {static DESK:RefCell<Option<Desk>>=const{RefCell::new(None)};}
const LIST: i32 = 41;
const OPS: i32 = 42;
const GO: i32 = 43;
const BODY: i32 = 44;
const STATUS: i32 = 45;
const PICK: i32 = 46;
const LABEL: i32 = 47;
fn msg(w: HWND, id: i32, m: u32, a: usize, b: isize) -> isize {
    unsafe { SendMessageW(GetDlgItem(w, id), m, a, b) }
}
fn ops(page: usize) -> &'static [&'static str] {
    match page {
        0 => &[
            "Editar ficha",
            "Buscar en TMDB",
            "Aplicar coincidencia",
            "Identificar automáticamente",
            "Identificar biblioteca",
            "Portada local",
            "Fondo local",
            "Portada por URL",
            "Fondo por URL",
            "Títulos de episodios",
            "Copiar capítulos a biblioteca",
            "Mover capítulos a biblioteca",
            "Restablecer ficha",
            "Ver miniatura",
            "Ver portada",
            "Ver fondo",
        ],
        1 => &[
            "Copiar a biblioteca",
            "Mover a biblioteca",
            "Eliminar petición",
        ],
        2 => &[
            "Editar audiolibro",
            "Crear audiolibro",
            "Eliminar audiolibro",
        ],
        3 => &["Restablecer PIN", "Eliminar perfil"],
        4 => &["Cambiar nombre", "Desvincular"],
        5 => &[
            "Importar avatar",
            "Ver recorte",
            "Ver avatar",
            "Crear pack",
            "Reparar todos los packs",
            "Abrir carpeta",
        ],
        _ => &["Abrir carpeta de actualizaciones"],
    }
}
fn rows(d: &Desk) -> Vec<Value> {
    d.state[PAGES[d.page].1]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| {
            let label = ["title", "alias", "username", "name", "id"]
                .iter()
                .find_map(|k| v[k].as_str())
                .unwrap_or("");
            label.to_lowercase().contains(&d.query)
                && (d.page != 0
                    || match d.filter {
                        1 => v["hasPoster"] != true,
                        2 => v["isShow"] != true,
                        3 => v["isShow"] == true,
                        _ => true,
                    })
        })
        .cloned()
        .collect()
}
fn selected(w: HWND, d: &Desk) -> Value {
    rows(d)
        .get(msg(w, LIST, LB_GETCURSEL, 0, 0) as usize)
        .cloned()
        .unwrap_or_default()
}
fn action(w: HWND, d: &Desk) -> &'static str {
    ops(d.page)
        .get(msg(w, OPS, CB_GETCURSEL, 0, 0) as usize)
        .copied()
        .unwrap_or("")
}
const FIELD_COUNT: i32 = 12;
#[derive(Clone, Copy)]
struct Layout {
    list_width: i32,
    editor_left: i32,
    editor_width: i32,
    actions_y: i32,
}
impl Layout {
    fn new(width: i32, height: i32) -> Self {
        let list_width = ((width - 170) / 3).clamp(220, 430);
        let editor_left = 170 + list_width + 14;
        Self {
            list_width,
            editor_left,
            editor_width: (width - editor_left - 16).max(375),
            actions_y: (height - 136).max(402),
        }
    }
}
fn place(w: HWND, id: i32, x: i32, y: i32, width: i32, height: i32) {
    unsafe {
        let child = GetDlgItem(w, id);
        if !child.is_null() {
            MoveWindow(child, x, y, width, height, 1);
        }
    }
}
fn layout(w: HWND) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(w, &mut r);
        let l = Layout::new(r.right, r.bottom);
        let left = l.editor_left;
        let width = l.editor_width;
        let y = l.actions_y;
        place(w, 121, 170, 12, r.right - 190, 35);
        for i in 0..7 {
            place(w, 100 + i, 8, 60 + 40 * i, 146, 35);
        }
        for (id, top) in [(111, 365), (112, 406), (114, 493), (115, 532)] {
            place(w, id, 8, top, 146, 33);
        }
        for (id, top, h) in [
            (60, 57, 20),
            (61, 81, 28),
            (62, 117, 135),
            (LIST, 150, y - 118),
        ] {
            place(w, id, 170, top, l.list_width, h);
        }
        place(w, 113, 170, y + 40, 110, 30);
        place(w, OPS, left, 56, width, 320);
        place(w, LABEL, left, 94, width, 36);
        let col = (width - 8) / 2;
        let mut count = 0;
        for i in 0..FIELD_COUNT {
            let label = 300 + 2 * i;
            let x = left + (i % 2) * (col + 8);
            let top = 136 + (i / 2) * 44;
            place(w, label, x, top, col, 19);
            place(w, label + 1, x, top + 19, col, 24);
            if GetWindowLongW(GetDlgItem(w, label), GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                count = i + 1;
            }
        }
        let top = 137 + (count + 1) / 2 * 44;
        place(w, BODY, left, top, width, (y - top - 14).max(25));
        place(w, 117, left, top, width, 19);
        place(w, 118, left, top + 20, width, (y - top - 34).max(26));
        place(w, PICK, left, y, 145, 34);
        place(w, GO, left + width - 216, y, 216, 34);
        let bw = (width - 16) / 5;
        for i in 0..5 {
            place(w, 70 + i, left + (bw + 4) * i, y + 43, bw, 29);
        }
        place(w, STATUS, 170, y + 80, r.right - 186, 48);
    }
}
pub(super) fn fit(owner: HWND) {
    unsafe {
        let child = FindWindowExW(
            owner,
            null_mut(),
            wide("LumenNativeManagement").as_ptr(),
            null(),
        );
        if !child.is_null() {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(owner, &mut r);
            MoveWindow(child, 0, 0, r.right, r.bottom, 1);
        }
    }
}
fn settings_visible(owner: HWND, desk: HWND, visible: bool) {
    unsafe {
        let mut child = GetWindow(owner, GW_CHILD);
        while !child.is_null() {
            let next = GetWindow(child, GW_HWNDNEXT);
            if child != desk {
                ShowWindow(child, if visible { SW_SHOW } else { SW_HIDE });
            }
            child = next;
        }
    }
}
pub(super) fn disconnect(owner: HWND) {
    unsafe {
        let child = FindWindowExW(
            owner,
            null_mut(),
            wide("LumenNativeManagement").as_ptr(),
            null(),
        );
        if !child.is_null() {
            DestroyWindow(child);
        }
        DESK.with_borrow_mut(|s| *s = None);
    }
}
fn bind_fields(w: HWND, lines: &[String], book: bool) {
    let mut named = Vec::new();
    let mut extra = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(" = ") {
            named.push((k, v));
        } else {
            extra.push(line.as_str());
        }
    }
    if named.len() > FIELD_COUNT as usize {
        named.clear();
        extra = lines.iter().map(String::as_str).collect();
    }
    unsafe {
        for index in 0..FIELD_COUNT {
            let label = 300 + index * 2;
            let edit = label + 1;
            let visible = named.get(index as usize);
            for id in [label, edit] {
                ShowWindow(
                    GetDlgItem(w, id),
                    if visible.is_some() { SW_SHOW } else { SW_HIDE },
                );
            }
            if let Some((k, v)) = visible {
                set(w, label, k);
                set(w, edit, v);
            }
        }
        let body = GetDlgItem(w, BODY);
        let y = 106 + ((named.len() as i32 + 1) / 2) * 44;
        MoveWindow(body, 406, y, 386, (382 - y).max(25), 1);
        ShowWindow(
            body,
            if !extra.is_empty() || book {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
    }
    set(w, BODY, &extra.join("\r\n"));
    layout(w);
}
fn form_text(w: HWND) -> String {
    let mut lines = Vec::new();
    for index in 0..FIELD_COUNT {
        let label = 300 + index * 2;
        if unsafe { IsWindowVisible(GetDlgItem(w, label)) } != 0 {
            lines.push(format!("{} = {}", get(w, label), get(w, label + 1)));
        }
    }
    lines.push(get(w, BODY));
    lines.join("\r\n")
}
fn fields(w: HWND, d: &Desk) {
    let v = selected(w, d);
    let id = v["id"].as_str().unwrap_or("");
    let p = &d.state["profiles"][id];
    let op = action(w, d);
    let mut lines = Vec::new();
    let mut add = |k: &str, val: &Value| {
        lines.push(format!(
            "{} = {}",
            k,
            match val {
                Value::Null => String::new(),
                Value::String(s) => s.replace('\n', " "),
                Value::Array(a) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                v => v.to_string(),
            }
        ))
    };
    match op {
        "Editar ficha" => {
            for (label, k) in META {
                add(label, p.get(*k).unwrap_or(&v[*k]));
            }
        }
        "Buscar en TMDB" => {
            add("Título", &v["title"]);
            add("Año", &v["year"]);
        }
        "Aplicar coincidencia" => {
            add(
                "ID TMDB",
                &d.hits.first().map(|h| h["id"].clone()).unwrap_or_default(),
            );
            for h in &d.hits {
                lines.push(format!(
                    "{}  ·  {}  ({})",
                    h["id"],
                    h["title"].as_str().unwrap_or(""),
                    h["year"]
                ));
            }
        }
        "Portada local" | "Fondo local" | "Portada por URL" | "Fondo por URL" => {
            add("Origen", &Value::Null)
        }
        "Títulos de episodios" => {
            for e in d.state["episodes"][id].as_array().into_iter().flatten() {
                add(e["id"].as_str().unwrap_or(""), &e["title"]);
            }
        }
        "Copiar a biblioteca"
        | "Mover a biblioteca"
        | "Copiar capítulos a biblioteca"
        | "Mover capítulos a biblioteca" => {
            if v["type"] == "tv" || v["isShow"] == true {
                lines.push("1 | 1 | ".into())
            } else {
                add("Archivo", &Value::Null);
            }
        }
        "Editar audiolibro" | "Crear audiolibro" => {
            let b = if op == "Crear audiolibro" {
                &Value::Null
            } else {
                &v
            };
            for (key, k) in BOOK {
                add(key, &b[*k]);
            }
            for t in b["tracks"].as_array().into_iter().flatten() {
                lines.push(format!(
                    "{} | {}",
                    t["title"].as_str().unwrap_or(""),
                    t["id"].as_str().unwrap_or("")
                ));
            }
        }
        "Cambiar nombre" => add(
            "Nombre",
            v.get("alias")
                .filter(|x| x.is_string())
                .unwrap_or(&v["name"]),
        ),
        "Importar avatar" | "Ver recorte" | "Crear pack" => {
            add("Pack", &v["pack"]);
            if op != "Crear pack" {
                for (k, s) in [
                    ("Archivo", ""),
                    ("Nombre", ""),
                    ("Zoom", "1"),
                    ("X", "0"),
                    ("Y", "0"),
                    ("Fondo", "difuminado"),
                    ("Ajustar", "no"),
                    ("Reemplazar", "no"),
                ] {
                    add(k, &json!(s));
                }
            }
        }
        _ => {}
    }
    let summary = match d.page {
        3 => format!(
            "{} · {} dispositivos",
            if v["hasPin"] == true {
                "Con PIN"
            } else {
                "Sin PIN"
            },
            d.state["profileDevices"][v["username"].as_str().unwrap_or("").to_lowercase()]
                .as_u64()
                .unwrap_or(0)
        ),
        4 => format!(
            "{} · {} · {}",
            if v["connected"] == true {
                "Conectado"
            } else {
                "Desconectado"
            },
            v["info"]["version"]
                .as_str()
                .unwrap_or("Versión desconocida"),
            if v["info"]["code"].as_i64() < d.state["update"]["versionCode"].as_i64()
                && v["info"]["code"].is_number()
            {
                "Actualización disponible"
            } else {
                ""
            }
        ),
        1 => format!(
            "Solicitado por {}",
            v["byNames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => String::new(),
    };
    let book = matches!(op, "Editar audiolibro" | "Crear audiolibro");
    unsafe {
        for id in 70..75 {
            ShowWindow(GetDlgItem(w, id), if book { SW_SHOW } else { SW_HIDE });
        }
    }
    let help = match op {
        "Editar audiolibro" | "Crear audiolibro" => {
            "Capítulos en orden: título | archivo o ID. Para quitar una portada escribe -."
        }
        "Copiar a biblioteca" | "Mover a biblioteca" if v["type"] == "tv" => {
            "Un capítulo por línea: temporada | episodio | archivo."
        }
        "Copiar capítulos a biblioteca" | "Mover capítulos a biblioteca" => {
            "Para la serie elegida. Un capítulo por línea: temporada | episodio | archivo. Los que ya existen se omiten."
        }
        _ => "Datos de la acción",
    };
    set(w, LABEL, if summary.is_empty() { help } else { &summary });
    let global = matches!(
        op,
        "Crear audiolibro"
            | "Crear pack"
            | "Importar avatar"
            | "Ver recorte"
            | "Reparar todos los packs"
            | "Abrir carpeta"
            | "Abrir carpeta de actualizaciones"
            | "Identificar biblioteca"
    );
    let available = global || !v.is_null();
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
            GetDlgItem(w, GO),
            available.into(),
        );
        let choose = book
            || matches!(
                op,
                "Copiar a biblioteca"
                    | "Mover a biblioteca"
                    | "Copiar capítulos a biblioteca"
                    | "Mover capítulos a biblioteca"
                    | "Portada local"
                    | "Fondo local"
                    | "Importar avatar"
                    | "Ver recorte"
            );
        ShowWindow(
            GetDlgItem(w, PICK),
            if choose && available {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
    }
    if !available {
        set(
            w,
            LABEL,
            if d.query.is_empty() {
                "Selecciona un elemento para editarlo."
            } else {
                "Sin coincidencias. Prueba con otro nombre."
            },
        );
    }
    set(w, GO, op);
    let synopsis = op == "Editar ficha";
    if synopsis {
        lines.retain(|line| !line.starts_with("Sinopsis = "));
    }
    bind_fields(w, &lines, op.contains("audiolibro"));
    unsafe {
        ShowWindow(GetDlgItem(w, 117), if synopsis { SW_SHOW } else { SW_HIDE });
        ShowWindow(GetDlgItem(w, 118), if synopsis { SW_SHOW } else { SW_HIDE });
        if synopsis {
            set(
                w,
                118,
                p["overview"]
                    .as_str()
                    .or_else(|| v["overview"].as_str())
                    .unwrap_or("")
                    .replace("\r\n", "\n")
                    .replace('\n', "\r\n")
                    .as_str(),
            );
        }
    }
}
const META: &[(&str, &str)] = &[
    ("Título", "title"),
    ("Título original", "originalTitle"),
    ("Año", "year"),
    ("Duración", "runtime"),
    ("Valoración", "rating"),
    ("Clasificación", "certification"),
    ("Lema", "tagline"),
    ("Géneros", "genres"),
    ("Dirección", "directors"),
    ("Reparto", "cast"),
    ("Sinopsis", "overview"),
];
const BOOK: &[(&str, &str)] = &[
    ("Título", "title"),
    ("Autor", "author"),
    ("Narrador", "narrator"),
    ("Descripción", "description"),
    ("Portada", "poster"),
    ("Fondo", "backdrop"),
];
fn display(w: HWND, d: &Desk) {
    set(w, 60, "Buscar en la sección");
    set(w, 121, PAGES[d.page].0);
    unsafe {
        ShowWindow(
            GetDlgItem(w, 62),
            if d.page == 0 { SW_SHOW } else { SW_HIDE },
        );
    }
    for i in 0..PAGES.len() {
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                GetDlgItem(w, 100 + i as i32),
                (i != d.page).into(),
            );
        }
    }

    let ix = msg(w, LIST, LB_GETCURSEL, 0, 0).max(0);
    msg(w, LIST, LB_RESETCONTENT, 0, 0);
    for v in rows(d) {
        let label = ["title", "alias", "username", "name", "id"]
            .iter()
            .find_map(|k| v[k].as_str())
            .unwrap_or("?");
        msg(w, LIST, LB_ADDSTRING, 0, wide(label).as_ptr() as _);
    }
    msg(w, LIST, LB_SETCURSEL, ix as usize, 0);
    if msg(w, LIST, LB_GETCURSEL, 0, 0) < 0 {
        msg(w, LIST, LB_SETCURSEL, 0, 0);
    }
    msg(w, OPS, CB_RESETCONTENT, 0, 0);
    for op in ops(d.page) {
        msg(w, OPS, CB_ADDSTRING, 0, wide(op).as_ptr() as _);
    }
    msg(w, OPS, CB_SETCURSEL, 0, 0);
    fields(w, d);
    if d.page == 6 {
        unsafe {
            ShowWindow(GetDlgItem(w, BODY), SW_SHOW);
        }
        set(
            w,
            BODY,
            &format!(
                "Versión: {}\r\nSHA-256: {}\r\nArchivos omitidos: {}",
                d.state["update"]["versionName"],
                d.state["update"]["sha256"],
                d.state["updateSkipped"]
            ),
        );
    }
    poster_wall::sync(w, d);
}
fn payload(w: HWND, d: &Desk) -> Result<Payload, String> {
    let v = selected(w, d);
    let op = action(w, d);
    let id = &v["id"];
    let text = form_text(w);
    let mut map = std::collections::HashMap::new();
    let mut parts = Vec::new();
    for l in text.lines() {
        if l.contains(" | ") {
            parts.push(l.split(" | ").map(str::trim).collect::<Vec<_>>());
        } else if let Some((k, v)) = l.split_once(" =") {
            map.insert(k.trim(), v.trim());
        }
    }
    let val = |k: &str| map.get(k).copied().unwrap_or("");
    let ty = if v["isShow"] == true { "tv" } else { "movie" };
    let (cmd, b) = match op {
        "Ver miniatura" | "Ver portada" | "Ver fondo" | "Ver avatar" => (
            "preview",
            json!({"id":id,"kind":match op{"Ver miniatura"=>"thumb","Ver portada"=>"poster","Ver fondo"=>"backdrop",_=>"avatar"}}),
        ),

        "Editar ficha" => {
            let mut f = json!({"titleManual":true});
            for (k, key) in META {
                f[*key] = json!(val(k));
            }
            f["overview"] = json!(get(w, 118).replace("\r\n", "\n"));
            ("edit", json!({"id":id,"fields":f}))
        }
        "Buscar en TMDB" => (
            "search",
            json!({"q":val("Título"),"year":val("Año").parse::<i64>().ok(),"type":ty}),
        ),
        "Aplicar coincidencia" => (
            "match",
            json!({"id":id,"tmdbId":val("ID TMDB").parse::<i64>().map_err(|_|"ID inválido")?,"type":ty}),
        ),
        "Identificar automáticamente" => ("auto", json!({"id":id})),
        "Identificar biblioteca" => ("scrape", json!({})),
        "Restablecer ficha" => ("reset", json!({"id":id})),
        "Portada local" | "Fondo local" => (
            "art",
            json!({"id":id,"kind":if op.starts_with("Portada"){"poster"}else{"backdrop"},"path":val("Origen")}),
        ),
        "Portada por URL" | "Fondo por URL" => (
            "edit",
            json!({"id":id,"fields":{(if op.starts_with("Portada"){"posterUrl"}else{"backdropUrl"}):val("Origen")}}),
        ),
        "Títulos de episodios" => ("renameEpisodes", json!(map)),
        "Eliminar petición" => ("deleteRequest", json!({"tmdbId":id,"type":v["type"]})),
        "Copiar capítulos a biblioteca" | "Mover capítulos a biblioteca" => {
            if v["isShow"] != true {
                return Err("Elige una serie de la biblioteca".into());
            }
            let mut eps = Vec::new();
            for r in parts {
                if r.len() != 3 {
                    return Err("Se requieren temporada, episodio y archivo".into());
                }
                eps.push(json!({"season":r[0].parse::<i32>().map_err(|_|"Temporada inválida")?,"episode":r[1].parse::<i32>().map_err(|_|"Episodio inválido")?,"path":r[2]}));
            }
            (
                "fulfill",
                json!({"id":id,"move":op.starts_with("Mover"),"episodes":eps}),
            )
        }
        "Copiar a biblioteca" | "Mover a biblioteca" => {
            let mut a = json!({"tmdbId":id,"move":op.starts_with("Mover"),"path":val("Archivo")});
            if v["type"] == "tv" {
                let mut eps = Vec::new();
                for r in parts {
                    if r.len() != 3 {
                        return Err("Se requieren temporada, episodio y archivo".into());
                    }
                    eps.push(json!({"season":r[0].parse::<i32>().map_err(|_|"Temporada inválida")?,"episode":r[1].parse::<i32>().map_err(|_|"Episodio inválido")?,"path":r[2]}));
                }
                a["episodes"] = json!(eps);
            }
            ("fulfill", a)
        }
        "Editar audiolibro" | "Crear audiolibro" => {
            let mut a = json!({});
            if op == "Editar audiolibro" {
                a["id"] = id.clone();
                a["revision"] = v["revision"].clone();
            }
            for (k, key) in BOOK {
                let s = val(k);
                if matches!(*key, "poster" | "backdrop") {
                    if s == "-" {
                        a[*key] = Value::Null;
                    } else if !s.is_empty() && v[*key] != s {
                        a[*key] = json!(s);
                    }
                } else {
                    a[*key] = json!(s);
                }
            }
            let mut tracks = Vec::new();
            for r in parts {
                if r.len() != 2 {
                    return Err("Cada capítulo requiere título y archivo".into());
                }
                let existing = v["tracks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|t| t["id"] == r[1]);
                tracks.push(json!({"title":r[0],(if existing{"id"}else{"path"}):r[1]}));
            }
            a["tracks"] = json!(tracks);
            ("saveBook", a)
        }
        "Eliminar audiolibro" => ("deleteBook", json!({"id":id})),
        "Eliminar perfil" | "Restablecer PIN" => (
            if op == "Eliminar perfil" {
                "deleteUser"
            } else {
                "resetPin"
            },
            json!({"username":v["username"]}),
        ),
        "Cambiar nombre" | "Desvincular" => (
            if op == "Desvincular" {
                "revoke"
            } else {
                "alias"
            },
            json!({"token":v["token"],"name":val("Nombre")}),
        ),
        "Crear pack" => ("createPack", json!({"pack":val("Pack")})),
        "Importar avatar" | "Ver recorte" => (
            if op == "Ver recorte" {
                "avatarPreview"
            } else {
                "avatar"
            },
            json!({"path":val("Archivo"),"pack":val("Pack"),"name":val("Nombre"),"zoom":val("Zoom"),"x":val("X"),"y":val("Y"),"background":val("Fondo"),"contain":val("Ajustar")=="sí","replace":val("Reemplazar")=="sí"}),
        ),
        "Reparar todos los packs" => ("repairAvatars", json!({})),
        _ => (
            "folder",
            json!({"kind":if d.page==5{"avatars"}else{"updates"}}),
        ),
    };
    Ok((cmd.into(), b))
}
fn request(d: &mut Desk, op: String, args: Value) {
    if d.rx.is_some() {
        return;
    }
    let url = d.url.clone();
    let (tx, rx) = mpsc::channel();
    d.rx = Some(rx);
    thread::spawn(move || {
        let r = (|| -> Result<Value, String> {
            let (base, key) = url.split_once("/#").ok_or("Sesión no válida")?;
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            rt.block_on(async {
                let r = reqwest::Client::new()
                    .post(format!("{base}/command"))
                    .header("origin", base)
                    .bearer_auth(key)
                    .json(&json!({"op":op,"args":args}))
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                if !r.status().is_success() {
                    return Err(r.text().await.unwrap_or_default());
                }
                if matches!(op.as_str(), "preview" | "avatarPreview") {
                    use base64::Engine;
                    return Ok(json!(
                        base64::engine::general_purpose::STANDARD
                            .encode(r.bytes().await.map_err(|e| e.to_string())?)
                    ));
                }
                r.json().await.map_err(|e| e.to_string())
            })
        })();
        let _ = tx.send(r.map(|v| (op, v)));
    });
}
unsafe extern "system" fn proc(w: HWND, m: u32, a: usize, b: isize) -> isize {
    unsafe {
        if m == WM_DRAWITEM && poster_wall::draw(b) {
            return 1;
        }
        if let Some(result) = visual::message(w, m, a, b, true) {
            return result;
        }
        if m == WM_SIZE {
            layout(w);
            poster_wall::resize(w);
            return 0;
        }
        if m == WM_CREATE {
            control(w, "STATIC", "Lumen", 120, 24, 16, 116, 33, 0);
            control(w, "STATIC", "Biblioteca", 121, 170, 14, 560, 34, 0);
            control(w, "STATIC", "Sinopsis", 117, 406, 325, 386, 19, 0);
            control(
                w,
                "EDIT",
                "",
                118,
                406,
                345,
                386,
                45,
                ES_MULTILINE as u32 | ES_WANTRETURN as u32 | WS_VSCROLL | WS_BORDER | WS_TABSTOP,
            );
            ShowWindow(GetDlgItem(w, 117), SW_HIDE);
            ShowWindow(GetDlgItem(w, 118), SW_HIDE);
            control(
                w,
                "BUTTON",
                "Servidor y ajustes",
                111,
                12,
                360,
                145,
                35,
                WS_TABSTOP,
            );
            control(w, "BUTTON", "Registro", 112, 12, 403, 145, 35, WS_TABSTOP);
            control(w, "STATIC", "Buscar en la sección", 60, 170, 14, 222, 20, 0);
            control(
                w,
                "EDIT",
                "",
                61,
                170,
                37,
                222,
                25,
                WS_BORDER | ES_AUTOHSCROLL as u32 | WS_TABSTOP,
            );
            control(
                w,
                "COMBOBOX",
                "",
                62,
                170,
                68,
                222,
                135,
                CBS_DROPDOWNLIST as u32 | WS_TABSTOP,
            );
            for text in ["Toda la biblioteca", "Sin portada", "Películas", "Series"] {
                msg(w, 62, CB_ADDSTRING, 0, wide(text).as_ptr() as _);
            }
            msg(w, 62, CB_SETCURSEL, 0, 0);
            control(
                w,
                "BUTTON",
                "Actualizar",
                113,
                170,
                450,
                100,
                28,
                WS_TABSTOP,
            );
            control(
                w,
                "BUTTON",
                "Copiar dirección",
                114,
                12,
                500,
                145,
                28,
                WS_TABSTOP,
            );
            control(w, "BUTTON", "Copiar PIN", 115, 12, 534, 145, 28, WS_TABSTOP);
            control(w, "EDIT", "", 116, 0, 0, 1, 1, ES_READONLY as u32);
            ShowWindow(GetDlgItem(w, 116), SW_HIDE);
            for index in 0..FIELD_COUNT {
                let label = 300 + index * 2;
                let x = 406 + (index % 2) * 195;
                let y = 105 + (index / 2) * 44;
                control(w, "STATIC", "", label, x, y, 191, 19, 0);
                control(
                    w,
                    "EDIT",
                    "",
                    label + 1,
                    x,
                    y + 19,
                    189,
                    24,
                    ES_AUTOHSCROLL as u32 | WS_BORDER | WS_TABSTOP,
                );
            }

            for (i, (title, _)) in PAGES.iter().enumerate() {
                control(
                    w,
                    "BUTTON",
                    title,
                    100 + i as i32,
                    12,
                    14 + i as i32 * 43,
                    145,
                    35,
                    WS_TABSTOP,
                );
            }
            control(
                w,
                "LISTBOX",
                "",
                LIST,
                170,
                100,
                222,
                340,
                (LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_TABSTOP,
            );
            control(
                w,
                "COMBOBOX",
                "",
                OPS,
                406,
                14,
                386,
                320,
                CBS_DROPDOWNLIST as u32,
            );
            control(w, "STATIC", "", LABEL, 406, 57, 385, 42, 0);
            control(
                w,
                "EDIT",
                "",
                BODY,
                406,
                106,
                386,
                276,
                ES_MULTILINE as u32 | ES_WANTRETURN as u32 | WS_BORDER | WS_VSCROLL,
            );
            for (i, label) in ["Portada…", "Fondo…", "Subir", "Bajar", "Quitar pista"]
                .iter()
                .enumerate()
            {
                control(
                    w,
                    "BUTTON",
                    label,
                    70 + i as i32,
                    406 + i as i32 * 78,
                    450,
                    76,
                    28,
                    WS_TABSTOP,
                );
            }
            control(w, "BUTTON", "Elegir archivo", PICK, 406, 400, 145, 34, 0);
            control(w, "BUTTON", "Ejecutar", GO, 645, 400, 147, 34, 0);
            control(w, "STATIC", "", STATUS, 170, 500, 620, 55, 0);
            poster_wall::create(w);
            SetTimer(w, 1, 150, None);
            return 0;
        }
        if m == WM_TIMER && (a == 114 || a == 115) {
            KillTimer(w, a);
            set(
                w,
                a as i32,
                if a == 114 {
                    "Copiar dirección"
                } else {
                    "Copiar PIN"
                },
            );
            return 0;
        }
        if m == WM_TIMER {
            poster_wall::tick(w);
            DESK.with_borrow_mut(|ctx| {
                let Some(d) = ctx else { return };
                visual::activity(w, d.rx.is_some());
                let Some(result) = d.rx.as_ref().and_then(|r| r.try_recv().ok()) else {
                    return;
                };
                d.rx = None;
                match result {
                    Ok((op, v)) if op == "snapshot" => {
                        d.state = v;
                        display(w, d);
                    }
                    Ok((op, v)) if matches!(op.as_str(), "preview" | "avatarPreview") => {
                        if let Err(e) = picture(w, v.as_str().unwrap_or_default()) {
                            set(w, STATUS, &e);
                        }
                    }
                    Ok((op, v)) if op == "search" => {
                        d.hits = v.as_array().cloned().unwrap_or_default();
                        msg(w, OPS, CB_SETCURSEL, 2, 0);
                        fields(w, d);
                        set(w, STATUS, &format!("{} coincidencias", d.hits.len()));
                    }
                    Ok((_, v)) => {
                        set(w, STATUS, v.as_str().unwrap_or("Operación completada."));
                        request(d, "snapshot".into(), json!({}));
                    }
                    Err(e) => set(w, STATUS, &e),
                }
            });
            return 0;
        }
        if m == WM_COMMAND {
            let id = (a & 65535) as i32;
            let n = a >> 16;
            if n == 0 && poster_wall::command(w, id) {
                return 0;
            }
            if (id == 61 && n == EN_CHANGE as usize) || (id == 62 && n == CBN_SELCHANGE as usize) {
                DESK.with(|cell| {
                    if let Ok(mut slot) = cell.try_borrow_mut()
                        && let Some(d) = slot.as_mut()
                    {
                        d.query = get(w, 61).trim().to_lowercase();
                        d.filter = msg(w, 62, CB_GETCURSEL, 0, 0) as usize;
                        display(w, d);
                    }
                });
                return 0;
            }
            if (70..=74).contains(&id) {
                if id < 72 {
                    if let Some(path) =
                        editor::file_dialog(w, "Imágenes\0*.png;*.jpg;*.jpeg;*.webp;*.bmp\0")
                    {
                        set(w, if id == 70 { 309 } else { 311 }, &path);
                    }
                } else {
                    let raw = get(w, BODY);
                    let mut lines: Vec<_> = raw.lines().map(str::to_owned).collect();
                    let index = msg(
                        w,
                        BODY,
                        windows_sys::Win32::UI::Controls::EM_LINEFROMCHAR,
                        usize::MAX,
                        0,
                    ) as usize;
                    if index < lines.len() {
                        let target = if id == 72 {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(lines.len() - 1)
                        };
                        if id == 74 {
                            lines.remove(index);
                        } else {
                            lines.swap(index, target);
                        }
                        set(w, BODY, &lines.join("\r\n"));
                        let pos: usize = lines
                            .iter()
                            .take(target)
                            .map(|l| l.encode_utf16().count() + 2)
                            .sum();
                        msg(
                            w,
                            BODY,
                            windows_sys::Win32::UI::Controls::EM_SETSEL,
                            pos,
                            pos as isize,
                        );
                    }
                }
                return 0;
            }
            if id == 113 {
                DESK.with_borrow_mut(|slot| {
                    if let Some(d) = slot {
                        request(d, "snapshot".into(), json!({}));
                    }
                });
                return 0;
            }
            if id == 114 || id == 115 {
                let value = DESK.with_borrow(|s| {
                    s.as_ref()
                        .map(|d| {
                            if id == 114 {
                                d.state["addresses"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join("\r\n")
                            } else {
                                d.state["pin"].as_str().unwrap_or("").to_string()
                            }
                        })
                        .unwrap_or_default()
                });
                if value.is_empty() {
                    set(
                        w,
                        STATUS,
                        if id == 114 {
                            "Sin dirección disponible"
                        } else {
                            "Sin PIN disponible"
                        },
                    );
                    return 0;
                }
                let before = clipboard_sequence();
                set(w, 116, &value);
                msg(w, 116, windows_sys::Win32::UI::Controls::EM_SETSEL, 0, -1);
                msg(w, 116, WM_COPY, 0, 0);
                if clipboard_sequence() != before {
                    set(w, id, "Copiado");
                    SetTimer(w, id as usize, 1500, None);
                    set(w, STATUS, "Copiado al portapapeles");
                } else {
                    set(w, STATUS, "No se pudo copiar al portapapeles.");
                }
                return 0;
            }
            if id == 111 {
                ShowWindow(w, SW_HIDE);
                settings_visible(GetParent(w), w, true);
                return 0;
            }
            if id == 112 {
                PostMessageW(GetParent(w), WM_COMMAND, 1505, 0);
                return 0;
            }
            if !((100..107).contains(&id)
                || id == GO
                || id == PICK
                || id == LIST && n == LBN_SELCHANGE as usize
                || id == OPS && n == CBN_SELCHANGE as usize)
            {
                return 0;
            }
            // File and confirmation dialogs run nested message loops; release all UI borrows first.
            if id == PICK {
                let op = DESK.with_borrow(|s| s.as_ref().map(|d| action(w, d)).unwrap_or(""));
                let audio = op.contains("audiolibro");
                let video = op.contains("biblioteca");
                let filter = if audio {
                    "Audio\0*.mp3;*.m4a;*.m4b;*.flac;*.ogg;*.wav;*.aac;*.opus\0"
                } else if video {
                    "Video\0*.mp4;*.mkv;*.avi;*.mov;*.webm;*.ts;*.m4v\0"
                } else {
                    "Imágenes\0*.jpg;*.jpeg;*.png;*.webp;*.bmp\0"
                };
                let paths = editor::file_dialog_many(w, filter, audio || video);
                if paths.is_empty() {
                    return 0;
                }
                let mut text = form_text(w);
                if audio {
                    for path in paths {
                        text.push_str(&format!(
                            "\r\n{} | {path}",
                            std::path::Path::new(&path)
                                .file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                        ));
                    }
                } else if video && !text.starts_with("Archivo") {
                    text = text
                        .lines()
                        .filter(|l| !l.ends_with("| "))
                        .collect::<Vec<_>>()
                        .join("\r\n");
                    for (i, path) in paths.iter().enumerate() {
                        text.push_str(&format!("\r\n1 | {} | {path}", i + 1));
                    }
                } else {
                    let k = if op.contains("local") {
                        "Origen"
                    } else {
                        "Archivo"
                    };
                    text = text
                        .lines()
                        .map(|l| {
                            if l.starts_with(&format!("{k} =")) {
                                format!("{k} = {}", paths[0])
                            } else {
                                l.into()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\r\n");
                }
                bind_fields(
                    w,
                    &text.lines().map(str::to_owned).collect::<Vec<_>>(),
                    audio,
                );
                return 0;
            }
            if id == GO {
                let op = DESK.with_borrow(|s| s.as_ref().map(|d| action(w, d)).unwrap_or(""));
                if (op.starts_with("Eliminar")
                    || matches!(
                        op,
                        "Desvincular"
                            | "Restablecer PIN"
                            | "Restablecer ficha"
                            | "Mover a biblioteca"
                            | "Mover capítulos a biblioteca"
                    ))
                    && MessageBoxW(
                        w,
                        wide(op).as_ptr(),
                        wide("¿Confirmar acción?").as_ptr(),
                        MB_YESNO | MB_DEFBUTTON2,
                    ) != IDYES
                {
                    return 0;
                }
            }
            DESK.with_borrow_mut(|s| {
                let Some(d) = s else { return };
                if d.rx.is_some() {
                    return;
                }
                if (100..107).contains(&id) {
                    d.page = (id - 100) as usize;
                    poster_wall::reset();
                    d.query.clear();
                    set(w, 61, "");
                    display(w, d);
                } else if id == GO {
                    match payload(w, d) {
                        Ok((op, args)) => {
                            set(w, STATUS, "Procesando…");
                            request(d, op, args);
                        }
                        Err(e) => set(w, STATUS, &e),
                    }
                } else {
                    fields(w, d);
                }
            });
            return 0;
        }
        DefWindowProcW(w, m, a, b)
    }
}
pub(super) fn open(owner: HWND, url: &str, page: usize) {
    unsafe {
        let class = wide("LumenNativeManagement");
        let existing = FindWindowExW(owner, null_mut(), class.as_ptr(), null());
        if !existing.is_null() {
            let mut pid = 0;
            GetWindowThreadProcessId(existing, &mut pid);
            if pid == std::process::id() {
                settings_visible(owner, existing, false);
                ShowWindow(existing, SW_SHOW);
                BringWindowToTop(existing);
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(existing);
                DESK.with_borrow_mut(|s| {
                    if let Some(d) = s {
                        d.url = url.into();
                        d.page = page;
                        request(d, "snapshot".into(), json!({}));
                    }
                });
                return;
            }
        }
        DESK.with_borrow_mut(|s| {
            *s = Some(Desk {
                url: url.into(),
                page,
                query: String::new(),
                filter: 0,
                state: Value::Null,
                rx: None,
                hits: Vec::new(),
            })
        });
        let h = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: h,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let w = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Lumen · Administración").as_ptr(),
            WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            850,
            730,
            owner,
            null_mut(),
            h,
            null(),
        );
        settings_visible(owner, w, false);
        fit(owner);
        ShowWindow(w, SW_SHOW);
        BringWindowToTop(w);
        DESK.with_borrow_mut(|s| request(s.as_mut().unwrap(), "snapshot".into(), json!({})));
    }
}

fn picture(owner: HWND, data: &str) -> Result<(), String> {
    use base64::Engine;
    use windows_sys::Win32::Graphics::Gdi::*;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| e.to_string())?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| e.to_string())?
        .thumbnail(640, 480)
        .to_rgb8();
    let (width, height) = img.dimensions();
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for px in img.pixels() {
        bgra.extend_from_slice(&[px[2], px[1], px[0], 0]);
    }
    unsafe {
        let class = wide("LumenNativePreview");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(picture_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let w = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Vista previa").as_ptr(),
            WS_CAPTION | WS_SYSMENU,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width as i32 + 20,
            height as i32 + 44,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if w.is_null() {
            return Err("No se pudo abrir la vista previa".into());
        }
        let bitmap = CreateBitmap(width as i32, height as i32, 1, 32, bgra.as_ptr().cast());
        control(
            w,
            "STATIC",
            "",
            1,
            0,
            0,
            width as i32,
            height as i32,
            0x0000000e, /* SS_BITMAP */
        );
        SendMessageW(
            GetDlgItem(w, 1),
            STM_SETIMAGE,
            IMAGE_BITMAP as usize,
            bitmap as isize,
        );
        SetWindowLongPtrW(w, GWLP_USERDATA, bitmap as isize);
        ShowWindow(w, SW_SHOW);
    }
    Ok(())
}
unsafe extern "system" fn picture_proc(w: HWND, m: u32, a: usize, b: isize) -> isize {
    unsafe {
        if m == WM_DESTROY {
            use windows_sys::Win32::Graphics::Gdi::DeleteObject;
            let original = GetWindowLongPtrW(w, GWLP_USERDATA);
            let shown = SendMessageW(GetDlgItem(w, 1), STM_SETIMAGE, IMAGE_BITMAP as usize, 0);
            if shown != 0 && shown != original {
                DeleteObject(shown as _);
            }
            if original != 0 {
                DeleteObject(original as _);
            }
        }
        DefWindowProcW(w, m, a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wider_windows_keep_actions_and_fields_inside_the_editor() {
        for (w, h) in [(830, 642), (1280, 720), (1920, 1080)] {
            let l = Layout::new(w, h);
            assert_eq!(l.editor_left, 170 + l.list_width + 14);
            assert!(l.editor_left + l.editor_width <= w);
            assert!(l.actions_y + 128 <= h);
            assert!(l.actions_y - 106 - 5 * 44 >= 60);
        }
    }
    #[test]
    fn library_search_combines_title_and_media_filter() {
        let mut desk = Desk {
            url: String::new(),
            page: 0,
            query: "luna".into(),
            filter: 3,
            state: json!({"items":[{"title":"Luna","isShow":false,"hasPoster":true},
                {"title":"La Luna","isShow":true,"hasPoster":false},{"title":"Otra","isShow":true}]}),
            rx: None,
            hits: Vec::new(),
        };
        assert_eq!(rows(&desk).len(), 1);
        assert_eq!(rows(&desk)[0]["title"], "La Luna");
        desk.filter = 2;
        assert_eq!(rows(&desk)[0]["title"], "Luna");
        desk.filter = 1;
        assert_eq!(rows(&desk)[0]["title"], "La Luna");
    }
}

fn clipboard_sequence() -> u32 {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetClipboardSequenceNumber() -> u32;
    }
    unsafe { GetClipboardSequenceNumber() }
}
