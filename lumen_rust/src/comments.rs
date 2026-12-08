//! Comentarios (estilo red social) de las fichas.
//!
//! Cada hilo pertenece a un elemento, identificado por su ámbito y su clave:
//!
//! | Ámbito | Elemento | Clave |
//! |---|---|---|
//! | `u` | Estreno de "Próximamente" | clave del estreno |
//! | `v` | Película de la biblioteca | id del video |
//! | `s` | Serie de la biblioteca (completa) | id de la serie |
//! | `t` | Petición | id de TMDB (`tv123` si es serie), como en `requests.json` |
//! | `b` | Audiolibro | id del audiolibro |
//!
//! Los datos viven en `comments.json` como
//! `{"items": {"<ámbito>:<clave>": {<id>: <comentario>}}, "gone": {"<ámbito>:<clave>": <ms>}}`.
//! `gone` apunta desde cuándo falta un elemento del disco (ver [`sweep`]).
//! Un comentario guarda su autor por la clave del perfil (nombre en minúsculas), nunca la
//! foto: el nombre y el avatar se leen del perfil en cada petición, así que si el usuario
//! cambia de foto, todos sus comentarios la muestran al instante.
//!
//! Rutas (todas con autenticación; escribir exige tener un perfil elegido):
//!
//! | Ruta | Qué hace |
//! |---|---|
//! | `GET    /api/comments/{ámbito}/{clave}` | Lista `{"items":[...],"me":"<perfil>"}` |
//! | `POST   /api/comments/{ámbito}/{clave}` | Crea. Cuerpo `{"text","parent"?}` |
//! | `PUT    /api/comments/{ámbito}/{clave}/{id}` | Edita (solo el autor). `{"text"}` |
//! | `DELETE /api/comments/{ámbito}/{clave}/{id}` | Borra (solo el autor) con sus respuestas |
//! | `POST   /api/comments/{ámbito}/{clave}/{id}/like` | Alterna "me gusta" |
//! | `POST   /api/comments/{ámbito}/{clave}/{id}/react` | Reacción `{"emoji"}` (`null` la quita) |
//!
//! `/api/upcoming/{clave}/comments[...]` sigue funcionando como alias del ámbito `u`
//! (clientes ya instalados).
//!
//! ## Menciones
//!
//! Un comentario puede nombrar a otros perfiles con `@Nombre` (sin distinguir mayúsculas) o a
//! todos con `@todos`. Al crear o editar un comentario se guarda un aviso para cada perfil
//! mencionado (nunca para el autor) en `comments.json`, en
//! `mentions.<perfil>.<id del comentario>`, con el hilo (`ámbito:clave`), un extracto del texto,
//! el título de la ficha (lo manda el cliente) y si ya se leyó. Así el aviso llega aunque el
//! perfil no tenga la app abierta: la verá la próxima vez que se conecte.
//!
//! | Ruta | Qué hace |
//! |---|---|
//! | `GET    /api/mentions` | Avisos del perfil actual `{"items":[...],"me":"<perfil>"}` |
//! | `POST   /api/mentions/read` | Marca leídos. Cuerpo `{"ids":[...]}` o `{"all":true}` |
//! | `DELETE /api/mentions/{id}` | Quita un aviso (`id` = id del comentario) |
//!
//! También se avisa (`reply: true`) a quien escribió el comentario al que alguien responde: el
//! comentario guarda en `to` la clave de ese autor. Si además lo mencionan, es un solo aviso.
//!
//! Al crear un aviso nuevo se emite por el WebSocket `{"type":"mentions","users":[...]}`
//! (claves de los perfiles avisados) y los clientes de esos perfiles vuelven a pedir su lista.
//! Si se borra el comentario, el hilo o el perfil, sus avisos se borran con ellos.
//!
//! Las respuestas tienen un solo nivel: responder a una respuesta cuelga del comentario raíz.
//! Cada cambio avisa por el WebSocket con `{"type":"comments","key":"<ámbito>:<clave>"}`.
//! En el ámbito `u` se envía además el aviso antiguo (`key` sin ámbito, con `legacy: true`)
//! para los clientes ya instalados.
use crate::{store::*, *};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

/// Máximo de caracteres de un comentario.
const MAX_TEXT: usize = 1200;
/// Máximo de comentarios (con respuestas) por elemento.
const MAX_PER_TITLE: usize = 1000;
/// Reacciones permitidas (aparte del "me gusta").
const REACTIONS: [&str; 6] = ["😂", "😮", "😢", "😡", "🔥", "👏"];
/// Ámbitos admitidos.
const SCOPES: [&str; 5] = ["u", "v", "s", "t", "b"];
/// Tiempo que debe faltar un video, serie o audiolibro antes de borrar sus comentarios.
const GRACE_MS: i64 = 24 * 3600 * 1000;
/// Máximo de caracteres del título de la ficha que acompaña a un aviso.
const MAX_TITLE: usize = 120;
/// Máximo de caracteres del extracto del comentario en un aviso.
const MAX_PREVIEW: usize = 160;
/// Máximo de avisos guardados por perfil (se descartan los más antiguos).
const MAX_MENTIONS: usize = 100;

fn valid_key(k: &str) -> bool {
    // Hasta 64: los ids de audiolibro tienen 32 caracteres.
    !k.is_empty() && k.len() <= 64 && k.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// Clave del perfil que usa este dispositivo (`None` si aún no eligió uno).
fn current(db: &Store, token: &str) -> Option<String> {
    db.user(token)["username"]
        .as_str()
        .map(|n| n.to_lowercase())
}

fn clean(v: &Value) -> Result<String, Error> {
    let t = string(v).trim().to_owned();
    if t.is_empty() {
        return Err(err(400, "Escribe algo antes de enviar."));
    }
    if t.chars().count() > MAX_TEXT {
        return Err(err(400, "El comentario es demasiado largo."));
    }
    Ok(t)
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '-')
}

/// Perfiles que `text` nombra con `@Nombre` (claves en minúsculas) y si hay un `@todos`.
/// El `@` debe ir al principio o tras un espacio o signo (así `a@b.com` no cuenta) y la
/// puntuación final (`@Ana.`) no forma parte del nombre. Un perfil que se llame «todos»
/// tiene prioridad sobre `@todos` (la creación de ese nombre está reservada, ver `profiles`).
fn mentions_in(users: &Value, text: &str) -> (BTreeSet<String>, bool) {
    let chars: Vec<char> = text.chars().collect();
    let mut direct = BTreeSet::new();
    let mut all = false;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '@' || (i > 0 && is_name_char(chars[i - 1])) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && is_name_char(chars[j]) {
            j += 1;
        }
        let mut word: String = chars[i + 1..j].iter().collect::<String>().to_lowercase();
        while !word.is_empty() {
            if users[word.as_str()].is_object() {
                direct.insert(word.clone());
                break;
            }
            if word == "todos" {
                all = true;
                break;
            }
            if word.ends_with(['_', '.', '-']) {
                word.pop();
            } else {
                break;
            }
        }
        i = j.max(i + 1);
    }
    (direct, all)
}

/// Título de la ficha que manda el cliente para el aviso (una línea, con tope).
fn title_of(b: &Value) -> String {
    string(&b["title"])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_TITLE)
        .collect()
}

/// Quita los avisos para los que `gone(id del comentario, aviso)` es cierto, y los perfiles
/// que se quedan sin ninguno. Devuelve true si cambió algo.
fn drop_mentions(doc: &mut Value, gone: impl Fn(&str, &Value) -> bool) -> bool {
    let mut changed = false;
    if let Some(users) = doc.get_mut("mentions").and_then(Value::as_object_mut) {
        for list in users.values_mut() {
            if let Some(map) = list.as_object_mut() {
                let before = map.len();
                map.retain(|cid, m| !gone(cid, m));
                changed |= map.len() != before;
            }
        }
        let before = users.len();
        users.retain(|_, l| l.as_object().is_some_and(|m| !m.is_empty()));
        changed |= users.len() != before;
    }
    changed
}

/// Un hilo cambió de clave (película movida): sus avisos siguen apuntando a él.
fn retarget(doc: &mut Value, old: &str, new: &str) -> bool {
    let mut changed = false;
    if let Some(users) = doc.get_mut("mentions").and_then(Value::as_object_mut) {
        for list in users.values_mut() {
            if let Some(map) = list.as_object_mut() {
                for m in map.values_mut() {
                    if m["thread"].as_str() == Some(old) {
                        m["thread"] = json!(new);
                        changed = true;
                    }
                }
            }
        }
    }
    changed
}

/// Guarda (o actualiza) los avisos de un comentario recién creado o editado y quita los de
/// quien ya no aparece en el texto. Devuelve las claves de los perfiles a los que hay que
/// avisar ahora (los que no tenían ya el aviso de este comentario).
fn record_mentions(
    db: &mut Store,
    thread: &str,
    cid: &str,
    author: &str,
    text: &str,
    title: &str,
    reply_to: Option<&str>,
) -> std::io::Result<Vec<String>> {
    let (direct, all) = mentions_in(&db.docs["users"]["users"], text);
    let mut targets = direct.clone();
    if all {
        targets.extend(entries(&db.docs["users"]["users"]).map(|(k, _)| k.clone()));
    }
    if let Some(r) = reply_to {
        targets.insert(r.to_owned());
    }
    targets.remove(author);
    let preview: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_PREVIEW)
        .collect();
    let mut changed = drop_mentions(&mut db.docs["comments"], |id, m| {
        id == cid && !targets.contains(string(&m["user"]))
    });
    let mut fresh = vec![];
    for user in &targets {
        let slot = &mut db.docs["comments"]["mentions"][user.as_str()][cid];
        let existing = slot.is_object();
        let read = existing && slot["read"] == true;
        let ts = if existing { number(&slot["ts"]) } else { now() };
        let value = json!({
            "cid": cid,
            "thread": thread,
            "by": author,
            "user": user,
            "text": preview,
            "title": title,
            "ts": ts,
            "read": read,
            "all": !direct.contains(user) && reply_to != Some(user.as_str()),
            "reply": reply_to == Some(user.as_str()),
        });
        if *slot != value {
            *slot = value;
            changed = true;
        }
        if !existing {
            fresh.push(user.clone());
        }
        // Tope por perfil: se descartan los avisos más antiguos.
        if let Some(map) = db.docs["comments"]["mentions"][user.as_str()].as_object_mut()
            && map.len() > MAX_MENTIONS
        {
            let mut by_age: Vec<(i64, String)> =
                map.iter().map(|(k, m)| (number(&m["ts"]), k.clone())).collect();
            by_age.sort();
            for (_, k) in by_age.into_iter().take(map.len() - MAX_MENTIONS) {
                map.remove(&k);
            }
        }
    }
    if changed {
        db.save("comments")?;
    }
    Ok(fresh)
}

/// Un aviso tal como lo ven los clientes, con el nombre y el avatar actuales de quien mencionó.
fn mention_view(db: &Store, av: &[(String, PathBuf, Value)], m: &Value) -> Value {
    let thread = string(&m["thread"]);
    let (scope, key) = thread.split_once(':').unwrap_or(("", thread));
    let by = string(&m["by"]);
    let u = &db.docs["users"]["users"][by];
    let a = av.iter().find(|a| u["avatar"] == a.0);
    json!({
        "id": m["cid"],
        "scope": scope,
        "key": key,
        "by": by,
        "byName": u["username"].as_str().unwrap_or("Alguien"),
        "avatar": a.map(|a| &a.0),
        "avatarV": a.map_or(0, |a| number(&a.2["v"])),
        "text": m["text"],
        "title": m["title"],
        "ts": m["ts"],
        "read": m["read"] == true,
        "all": m["all"] == true,
        "reply": m["reply"] == true,
    })
}

/// Rutas `/api/mentions`: los avisos del perfil que usa este dispositivo.
pub fn mentions(app: &App, token: &str, method: &str, rest: &[&str], b: &Value) -> Api {
    let av = profiles::avatars(&app.avatars);
    let mut db = app.db.lock().unwrap();
    let me = current(&db, token);
    match (method, rest) {
        ("GET", []) => {
            let Some(me) = me else {
                return ok(json!({"items": [], "me": null}));
            };
            let mut list: Vec<&Value> = entries(&db.docs["comments"]["mentions"][me.as_str()])
                .map(|(_, m)| m)
                .collect();
            list.sort_by_key(|m| std::cmp::Reverse(number(&m["ts"])));
            let items: Vec<Value> = list.into_iter().map(|m| mention_view(&db, &av, m)).collect();
            ok(json!({"items": items, "me": me}))
        }
        ("POST", ["read"]) => {
            let me = me.ok_or_else(|| err(409, "Elige un perfil primero."))?;
            let all = b["all"] == true;
            let ids: HashSet<&str> = rows(&b["ids"]).filter_map(Value::as_str).collect();
            let mut changed = false;
            if let Some(map) = db.docs["comments"]
                .get_mut("mentions")
                .and_then(|m| m.get_mut(me.as_str()))
                .and_then(Value::as_object_mut)
            {
                for (cid, m) in map.iter_mut() {
                    if (all || ids.contains(cid.as_str())) && m["read"] != true {
                        m["read"] = json!(true);
                        changed = true;
                    }
                }
            }
            if changed {
                db.save("comments")?;
                drop(db);
                // Otros dispositivos de este perfil actualizan su campanita.
                app.hub
                    .lock()
                    .unwrap()
                    .broadcast(json!({"type": "mentions", "users": [me]}));
            }
            ok(json!({"ok": true}))
        }
        ("DELETE", [cid]) => {
            let me = me.ok_or_else(|| err(409, "Elige un perfil primero."))?;
            let mut removed = false;
            if let Some(map) = db.docs["comments"]
                .get_mut("mentions")
                .and_then(|m| m.get_mut(me.as_str()))
                .and_then(Value::as_object_mut)
            {
                removed = map.remove(*cid).is_some();
            }
            if removed {
                drop_mentions(&mut db.docs["comments"], |_, _| false);
                db.save("comments")?;
            }
            ok(json!({"ok": true}))
        }
        _ => Err(missing()),
    }
}

/// Un comentario tal como lo ven los clientes, con el nombre y el avatar actuales del autor.
fn view(db: &Store, av: &[(String, PathBuf, Value)], c: &Value, me: &str) -> Value {
    let user = string(&c["user"]);
    let u = &db.docs["users"]["users"][user];
    let a = av.iter().find(|a| u["avatar"] == a.0);
    let mut counts = serde_json::Map::new();
    for (_, e) in entries(&c["reacts"]) {
        let e = string(e);
        let n = counts.get(e).and_then(Value::as_i64).unwrap_or(0);
        counts.insert(e.to_owned(), json!(n + 1));
    }
    let mine = if me.is_empty() {
        Value::Null
    } else {
        c["reacts"][me].clone()
    };
    json!({
        "id": c["id"],
        "parent": c["parent"],
        "user": user,
        "name": u["username"].as_str().unwrap_or("Usuario"),
        "avatar": a.map(|a| &a.0),
        "avatarV": a.map_or(0, |a| number(&a.2["v"])),
        "text": c["text"],
        "ts": c["ts"],
        "edited": c["edited"],
        "likes": rows(&c["likes"]).count(),
        "liked": rows(&c["likes"]).any(|x| x.as_str() == Some(me)),
        "reactions": counts,
        "mine": mine,
    })
}

fn pulse(app: &App, scope: &str, key: &str) {
    let mut hub = app.hub.lock().unwrap();
    hub.broadcast(json!({"type": "comments", "key": format!("{scope}:{key}")}));
    if scope == "u" {
        hub.broadcast(json!({"type": "comments", "key": key, "legacy": true}));
    }
}

pub fn handle(
    app: &App,
    token: &str,
    method: &str,
    scope: &str,
    key: &str,
    rest: &[&str],
    b: &Value,
) -> Api {
    if !SCOPES.contains(&scope) || !valid_key(key) {
        return Err(missing());
    }
    let mut notified = vec![];
    let (res, changed) = apply(app, token, method, scope, key, rest, b, &mut notified)?;
    if changed {
        pulse(app, scope, key);
    }
    if !notified.is_empty() {
        app.hub
            .lock()
            .unwrap()
            .broadcast(json!({"type": "mentions", "users": notified}));
    }
    ok(res)
}

/// ¿Existe el elemento al que se quiere comentar? `book` solo importa en el ámbito `b`.
fn exists(app: &App, db: &Store, scope: &str, key: &str, book: bool) -> bool {
    match scope {
        "u" => db.docs["upcoming"]["items"][key].is_object(),
        "t" => db.docs["requests"]["items"][key].is_object(),
        // Orden de bloqueo del servidor: primero `db`, después `catalog`.
        "v" => app
            .catalog
            .read()
            .unwrap()
            .videos
            .get(key)
            .is_some_and(|v| v.series.is_none()),
        "s" => app.catalog.read().unwrap().shows.contains_key(key),
        "b" => book,
        _ => false,
    }
}

/// `notified` recibe las claves de los perfiles a los que este cambio acaba de mencionar.
#[allow(clippy::too_many_arguments)]
fn apply(
    app: &App,
    token: &str,
    method: &str,
    scope: &str,
    key: &str,
    rest: &[&str],
    b: &Value,
    notified: &mut Vec<String>,
) -> Result<(Value, bool), Error> {
    let av = profiles::avatars(&app.avatars);
    // Los audiolibros se leen del disco antes de bloquear los datos.
    let book = scope == "b"
        && method == "POST"
        && rest.is_empty()
        && assets::books(&app.data.join("audiobooks"))
            .iter()
            .any(|x| x["id"] == key);
    let thread = format!("{scope}:{key}");
    let mut db = app.db.lock().unwrap();
    let me = current(&db, token);
    if method == "GET" && rest.is_empty() {
        let who = me.as_deref().unwrap_or("");
        let mut list: Vec<&Value> = entries(&db.docs["comments"]["items"][&thread])
            .map(|(_, c)| c)
            .collect();
        list.sort_by_key(|c| (number(&c["ts"]), string(&c["id"]).to_owned()));
        let items: Vec<Value> = list.into_iter().map(|c| view(&db, &av, c, who)).collect();
        return Ok((json!({"items": items, "me": me}), false));
    }
    let me = me.ok_or_else(|| err(409, "Elige un perfil para participar en los comentarios."))?;
    match (method, rest) {
        ("POST", []) => {
            if !exists(app, &db, scope, key, book) {
                return Err(err(404, "Este título ya no admite comentarios."));
            }
            let text = clean(&b["text"])?;
            let mut parent = Value::Null;
            // Autor del comentario al que se responde (para avisarle).
            let mut reply_to: Option<String> = None;
            if let Some(p) = b["parent"].as_str() {
                let pc = &db.docs["comments"]["items"][&thread][p];
                if pc.is_null() {
                    return Err(err(404, "El comentario al que respondes ya no existe."));
                }
                reply_to = pc["user"].as_str().map(str::to_owned);
                parent = if pc["parent"].is_string() {
                    pc["parent"].clone()
                } else {
                    json!(p)
                };
            }
            if entries(&db.docs["comments"]["items"][&thread]).count() >= MAX_PER_TITLE {
                return Err(err(
                    429,
                    "Se alcanzó el máximo de comentarios de este título.",
                ));
            }
            let cid = format!("{:x}{}", now(), profiles::token::<3>());
            let c = json!({"id": cid, "parent": parent, "to": reply_to, "user": me, "text": text, "ts": now(), "edited": 0, "likes": [], "reacts": {}});
            db.docs["comments"]["items"][&thread][&cid] = c.clone();
            db.save("comments")?;
            *notified = record_mentions(
                &mut db,
                &thread,
                &cid,
                &me,
                &text,
                &title_of(b),
                reply_to.as_deref(),
            )?;
            Ok((json!({"item": view(&db, &av, &c, &me)}), true))
        }
        (_, [cid, ..]) => {
            let existing = db.docs["comments"]["items"][&thread][*cid].clone();
            if existing.is_null() {
                return Err(missing());
            }
            let own = string(&existing["user"]) == me;
            match (method, &rest[1..]) {
                ("PUT", []) => {
                    if !own {
                        return Err(err(403, "Solo puedes editar tus comentarios."));
                    }
                    let text = clean(&b["text"])?;
                    if text != string(&existing["text"]) {
                        let c = &mut db.docs["comments"]["items"][&thread][*cid];
                        c["text"] = json!(text);
                        c["edited"] = json!(now());
                        db.save("comments")?;
                        let to = existing["to"].as_str();
                        *notified = record_mentions(
                            &mut db,
                            &thread,
                            cid,
                            &me,
                            &text,
                            &title_of(b),
                            to,
                        )?;
                    }
                    let c = db.docs["comments"]["items"][&thread][*cid].clone();
                    Ok((json!({"item": view(&db, &av, &c, &me)}), true))
                }
                ("DELETE", []) => {
                    if !own {
                        return Err(err(403, "Solo puedes eliminar tus comentarios."));
                    }
                    // Los avisos del comentario y de sus respuestas se van con ellos.
                    let mut gone: HashSet<String> = HashSet::from([cid.to_string()]);
                    for (id, c) in entries(&db.docs["comments"]["items"][&thread]) {
                        if c["parent"].as_str() == Some(*cid) {
                            gone.insert(id.clone());
                        }
                    }
                    drop_mentions(&mut db.docs["comments"], |id, _| gone.contains(id));
                    if let Some(map) = db.docs["comments"]["items"][&thread].as_object_mut() {
                        map.remove(*cid);
                        map.retain(|_, c| c["parent"].as_str() != Some(*cid));
                    }
                    let empty = db.docs["comments"]["items"][&thread]
                        .as_object()
                        .is_some_and(|m| m.is_empty());
                    if empty {
                        remove(&mut db.docs["comments"]["items"], &thread);
                    }
                    db.save("comments")?;
                    Ok((json!({"ok": true}), true))
                }
                ("POST", ["like"]) => {
                    let mut likes: Vec<Value> = rows(&existing["likes"]).cloned().collect();
                    if let Some(i) = likes.iter().position(|x| x.as_str() == Some(me.as_str())) {
                        likes.remove(i);
                    } else {
                        likes.push(json!(me));
                    }
                    db.docs["comments"]["items"][&thread][*cid]["likes"] = json!(likes);
                    db.save("comments")?;
                    let c = db.docs["comments"]["items"][&thread][*cid].clone();
                    Ok((json!({"item": view(&db, &av, &c, &me)}), true))
                }
                ("POST", ["react"]) => {
                    let wanted = b["emoji"].as_str().filter(|e| !e.is_empty());
                    if let Some(e) = wanted
                        && !REACTIONS.contains(&e)
                    {
                        return Err(err(400, "Reacción no permitida."));
                    }
                    let same = wanted.is_some() && existing["reacts"][&me].as_str() == wanted;
                    let c = &mut db.docs["comments"]["items"][&thread][*cid];
                    match wanted {
                        Some(e) if !same => c["reacts"][&me] = json!(e),
                        _ => {
                            if c["reacts"].is_object() {
                                remove(&mut c["reacts"], &me);
                            }
                        }
                    }
                    db.save("comments")?;
                    let c = db.docs["comments"]["items"][&thread][*cid].clone();
                    Ok((json!({"item": view(&db, &av, &c, &me)}), true))
                }
                _ => Err(missing()),
            }
        }
        _ => Err(missing()),
    }
}

/// Borra todos los comentarios de un elemento (estreno quitado, petición eliminada,
/// audiolibro borrado).
pub fn purge(db: &mut Store, scope: &str, key: &str) -> std::io::Result<()> {
    let thread = format!("{scope}:{key}");
    let mut changed = drop_mentions(&mut db.docs["comments"], |_, m| {
        string(&m["thread"]) == thread
    });
    if !db.docs["comments"]["items"][&thread].is_null() {
        remove(&mut db.docs["comments"]["items"], &thread);
        if db.docs["comments"]["gone"].is_object() {
            remove(&mut db.docs["comments"]["gone"], &thread);
        }
        changed = true;
    }
    if changed {
        db.save("comments")?;
    }
    Ok(())
}

/// Pasa el formato anterior (`items.<clave>`, solo estrenos) a `items."u:<clave>"`.
/// Devuelve true si cambió algo. Se puede ejecutar las veces que haga falta.
pub fn migrate(doc: &mut Value) -> bool {
    let Some(items) = doc.get_mut("items").and_then(Value::as_object_mut) else {
        return false;
    };
    let old: Vec<String> = items.keys().filter(|k| !k.contains(':')).cloned().collect();
    for key in &old {
        let Some(thread) = items.remove(key) else {
            continue;
        };
        let target = format!("u:{key}");
        // Si ya hay un hilo nuevo (p. ej. tras volver a un servidor anterior), se juntan.
        match (
            items.get_mut(&target).and_then(Value::as_object_mut),
            thread,
        ) {
            (Some(new), Value::Object(older)) => {
                for (id, c) in older {
                    new.entry(id).or_insert(c);
                }
            }
            (_, thread) => {
                items.insert(target, thread);
            }
        }
    }
    !old.is_empty()
}

/// Anota qué elementos faltan y borra los hilos de los que faltan desde hace [`GRACE_MS`].
/// `present(ámbito, clave)` solo se consulta para `v`, `s` y `b`.
fn expire(doc: &mut Value, now: i64, present: impl Fn(&str, &str) -> bool) -> bool {
    let mut changed = false;
    let threads: Vec<String> = entries(&doc["items"]).map(|(k, _)| k.clone()).collect();
    for thread in &threads {
        let Some((scope, key)) = thread.split_once(':') else {
            continue;
        };
        if !matches!(scope, "v" | "s" | "b") {
            continue;
        }
        let since = doc["gone"][thread].as_i64();
        if present(scope, key) {
            if since.is_some() {
                remove(&mut doc["gone"], thread);
                changed = true;
            }
        } else if let Some(since) = since {
            if now - since >= GRACE_MS {
                remove(&mut doc["items"], thread);
                remove(&mut doc["gone"], thread);
                drop_mentions(doc, |_, m| string(&m["thread"]) == thread.as_str());
                changed = true;
            }
        } else {
            doc["gone"][thread] = json!(now);
            changed = true;
        }
    }
    // Marcas de hilos que ya no existen (los borraron sus autores).
    let stale: Vec<String> = entries(&doc["gone"])
        .filter(|(k, _)| doc["items"][k.as_str()].is_null())
        .map(|(k, _)| k.clone())
        .collect();
    for thread in &stale {
        remove(&mut doc["gone"], thread);
        changed = true;
    }
    changed
}

/// Tras un escaneo **correcto** del catálogo: limpia los comentarios de videos, series y
/// audiolibros que ya no están. Para no perderlos por un fallo temporal:
/// - un escaneo con errores de lectura no llega aquí;
/// - si no aparece ningún video (disco desconectado), no se toca ni `v` ni `s`;
/// - solo se borra lo que sigue faltando 24 horas después de notarse la falta.
///
/// Una película movida o renombrada conserva sus comentarios (mismo tamaño y fecha).
pub fn sweep(db: &mut Store, cat: &catalog::Catalog, books: &Path) -> std::io::Result<()> {
    let mut changed = false;
    let moves: Vec<(String, String)> = entries(&db.docs["comments"]["items"])
        .filter_map(|(thread, _)| {
            let old = thread.strip_prefix("v:")?;
            if cat.videos.contains_key(old) {
                return None;
            }
            let meta = &db.docs["meta"][old];
            let mut found = cat.videos.values().filter(|v| {
                v.series.is_none()
                    && Some(v.size) == meta["size"].as_u64()
                    && Some(v.mtime) == meta["mtime"].as_i64()
            });
            let v = found.next()?;
            let target = format!("v:{}", v.id);
            (found.next().is_none() && db.docs["comments"]["items"][&target].is_null())
                .then(|| (thread.clone(), target))
        })
        .collect();
    let mut renamed = vec![];
    for (old, new) in moves {
        if let Some(items) = db.docs["comments"]["items"].as_object_mut()
            && !items.contains_key(&new)
            && let Some(thread) = items.remove(&old)
        {
            items.insert(new.clone(), thread);
            renamed.push((old, new));
            changed = true;
        }
    }
    for (old, new) in &renamed {
        changed |= retarget(&mut db.docs["comments"], old, new);
    }
    if !db.docs["comments"]["items"].is_null() {
        changed |= expire(&mut db.docs["comments"], now(), |scope, key| match scope {
            "v" => cat.videos.is_empty() || cat.videos.contains_key(key),
            "s" => cat.videos.is_empty() || cat.shows.contains_key(key),
            // Basta con que exista la carpeta (o que no se pueda saber).
            _ => !matches!(books.join(key).try_exists(), Ok(false)),
        });
    }
    if changed {
        db.save("comments")?;
    }
    Ok(())
}

/// ¿Hay algún elemento que ya cumplió el plazo? Entonces conviene volver a escanear.
pub fn due(db: &Store) -> bool {
    entries(&db.docs["comments"]["gone"]).any(|(_, since)| now() - number(since) >= GRACE_MS)
}

/// Borra lo que un perfil dejó en los comentarios (al eliminar el perfil): sus comentarios
/// con sus respuestas, sus "me gusta" y sus reacciones.
pub fn purge_user(db: &mut Store, user: &str) -> std::io::Result<()> {
    let mut changed = false;
    if let Some(items) = db.docs["comments"]["items"].as_object_mut() {
        for thread in items.values_mut() {
            let Some(map) = thread.as_object_mut() else {
                continue;
            };
            let before = map.len();
            map.retain(|_, c| c["user"].as_str() != Some(user));
            let ids: std::collections::HashSet<String> = map.keys().cloned().collect();
            map.retain(|_, c| c["parent"].as_str().is_none_or(|p| ids.contains(p)));
            changed |= map.len() != before;
            for c in map.values_mut() {
                if let Some(likes) = c["likes"].as_array_mut() {
                    let n = likes.len();
                    likes.retain(|x| x.as_str() != Some(user));
                    changed |= likes.len() != n;
                }
                if c["reacts"].is_object() && !c["reacts"][user].is_null() {
                    remove(&mut c["reacts"], user);
                    changed = true;
                }
            }
        }
        items.retain(|_, t| t.as_object().is_some_and(|m| !m.is_empty()));
    }
    // Sus avisos, y los de comentarios que ya no existen (suyos o respuestas colgadas de
    // ellos).
    if let Some(users) = db.docs["comments"]
        .get_mut("mentions")
        .and_then(Value::as_object_mut)
    {
        changed |= users.remove(user).is_some();
    }
    let alive: HashSet<String> = entries(&db.docs["comments"]["items"])
        .flat_map(|(_, t)| entries(t).map(|(id, _)| id.clone()))
        .collect();
    changed |= drop_mentions(&mut db.docs["comments"], |id, _| !alive.contains(id));
    if changed {
        db.save("comments")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_threads_move_to_the_upcoming_scope_without_losing_comments() {
        let mut doc = json!({"items": {
            "abc": {"1": {"text": "viejo"}},
            "u:abc": {"2": {"text": "nuevo"}},
            "def": {"3": {"text": "otro"}},
        }});
        assert!(migrate(&mut doc));
        assert_eq!(doc["items"]["u:abc"]["1"]["text"], "viejo");
        assert_eq!(doc["items"]["u:abc"]["2"]["text"], "nuevo");
        assert_eq!(doc["items"]["u:def"]["3"]["text"], "otro");
        assert!(doc["items"]["abc"].is_null());
        assert!(!migrate(&mut doc));
        assert!(!migrate(&mut json!({})));
    }

    #[test]
    fn missing_items_are_only_removed_after_the_grace_period() {
        let mut doc = json!({"items": {"v:a": {"1": {}}, "u:b": {"2": {}}}});
        assert!(expire(&mut doc, 1000, |_, _| false));
        assert!(!doc["items"]["v:a"].is_null());
        // Reaparece: se olvida la marca.
        assert!(expire(&mut doc, 2000, |_, _| true));
        assert!(doc["gone"]["v:a"].is_null());
        expire(&mut doc, 3000, |_, _| false);
        expire(&mut doc, 3000 + GRACE_MS - 1, |_, _| false);
        assert!(!doc["items"]["v:a"].is_null());
        expire(&mut doc, 3000 + GRACE_MS, |_, _| false);
        assert!(doc["items"]["v:a"].is_null());
        // Los demás ámbitos se limpian al quitar el elemento, no aquí.
        assert!(!doc["items"]["u:b"].is_null());
    }

    #[test]
    fn mentions_find_profiles_and_everyone() {
        let users = json!({"ana": {"username": "Ana"}, "luis.m": {"username": "Luis.M"}});
        let find = |t: &str| mentions_in(&users, t);
        let (d, all) = find("hola @Ana, ¿vienes? cc @LUIS.M.");
        assert_eq!(d.into_iter().collect::<Vec<_>>(), ["ana", "luis.m"]);
        assert!(!all);
        let (d, all) = find("@todos mirad esto");
        assert!(d.is_empty() && all);
        // Un correo no es una mención, ni un perfil que no existe.
        let (d, all) = find("escribe a ana@correo.com o a @nadie");
        assert!(d.is_empty() && !all);
        // Varias menciones seguidas y al final del texto.
        let (d, _) = find("@ana@ana @ana");
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn audiobook_ids_are_valid_keys() {
        assert!(valid_key(&"a".repeat(32)));
        assert!(valid_key("tv123"));
        assert!(!valid_key("u:abc"));
        assert!(!valid_key(""));
        assert!(!valid_key(&"a".repeat(65)));
    }
}