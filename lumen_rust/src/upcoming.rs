//! Sección "Próximamente": películas y series con fecha de estreno.
//!
//! La fecha sale de TMDB (se vuelve a consultar cada pocas horas, así que si el estreno
//! se mueve, el servidor lo corrige solo) o la escribe el dueño a mano desde la
//! administración. Los clientes lo leen en `GET /api/upcoming`.
//!
//! Los datos viven en `upcoming.json` como `{"items": {<clave>: <título>}}`. La clave es
//! `m<id>` / `tv<id>` para lo que viene de TMDB y `x<hex>` para lo escrito a mano.
use crate::{store::*, *};
use chrono::{Days, Local, NaiveDate};
use std::collections::BTreeSet;

/// Días que un estreno sigue visible después de su fecha si aún no llegó a la biblioteca.
const GRACE_DAYS: i64 = 14;
/// Tope de capítulos que se guardan para un mismo día de estreno.
const MAX_EPISODES: usize = 40;

fn parse(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}
/// Las claves acaban en nombres de archivo (pósters propios): solo letras y números.
fn valid_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 24 && k.bytes().all(|c| c.is_ascii_alphanumeric())
}
fn tmdb_key(id: i64, kind: &str) -> String {
    if kind == "tv" {
        format!("tv{id}")
    } else {
        format!("m{id}")
    }
}
fn text(v: &Value, max: usize) -> String {
    string(v).trim().chars().take(max).collect()
}
/// `""` = sin fecha. Cualquier otra cosa debe ser `AAAA-MM-DD`.
fn date_arg(v: &Value) -> Result<Option<String>, Error> {
    let s = string(v).trim();
    if s.is_empty() {
        return Ok(None);
    }
    parse(s)
        .map(|d| Some(d.to_string()))
        .ok_or_else(|| err(400, "Fecha inválida (usa AAAA-MM-DD)."))
}
/// Capítulos escritos a mano: `[{season, episode, title}]`. Valida, ordena y quita repetidos.
fn episodes_arg(v: &Value) -> Result<Vec<Value>, Error> {
    let mut out: Vec<(i64, i64, String)> = Vec::new();
    for e in rows(v) {
        let (season, episode) = (number(&e["season"]), number(&e["episode"]));
        if !(0..=99).contains(&season) || !(1..=9999).contains(&episode) {
            return Err(err(
                400,
                "Capítulo inválido (temporada y número, p. ej. 2x05).",
            ));
        }
        out.push((season, episode, text(&e["title"], 120)));
    }
    out.sort();
    out.dedup_by_key(|e| (e.0, e.1));
    out.truncate(MAX_EPISODES);
    Ok(out
        .into_iter()
        .map(|(s, n, t)| json!({"season": s, "episode": n, "title": t}))
        .collect())
}
/// Capítulos de la temporada `season` (desde el número `from`) que salen justo el día
/// `date`: así, si la plataforma suelta tres de golpe, salen los tres. Si TMDB no tiene la
/// temporada todavía, la lista queda vacía (no es un error: la fecha sigue valiendo).
async fn episodes_on(app: &App, id: i64, season: i64, from: i64, date: NaiveDate) -> Vec<Value> {
    let Ok(s) = metadata::fetch(app, &format!("/tv/{id}/season/{season}"), Query::new()).await
    else {
        return Vec::new();
    };
    let mut eps: Vec<Value> = rows(&s["episodes"])
        .filter(|e| number(&e["episode_number"]) >= from)
        .filter(|e| parse(string(&e["air_date"])) == Some(date))
        .map(|e| json!({"season": season, "episode": number(&e["episode_number"]), "title": text(&e["name"], 120)}))
        .collect();
    eps.truncate(MAX_EPISODES);
    eps
}
fn poster_path(app: &App, key: &str) -> PathBuf {
    app.data.join("upcoming").join(format!("{key}_poster.jpg"))
}
/// ¿Ya está en la biblioteca? Las claves de `owned` son las de las peticiones:
/// el id a secas para películas y `tv<id>` para series.
fn is_owned(owned: &BTreeSet<String>, v: &Value) -> bool {
    v["tmdbId"].as_i64().is_some_and(|id| {
        owned.contains(&if v["type"] == "tv" {
            format!("tv{id}")
        } else {
            id.to_string()
        })
    })
}

/// Datos de un título según TMDB: nombre, sinopsis, imágenes y fecha de estreno.
/// Para series, la fecha es la del estreno si aún no llegó; si ya estrenó, la del próximo
/// episodio (y si ese episodio es el primero de una temporada, la nota dice cuál).
/// `episodes` trae los capítulos que salen ese mismo día (vacío en películas).
async fn tmdb_card(app: &App, id: i64, kind: &str) -> Result<Value, Error> {
    // `images` trae los logos del título (el PNG transparente con el nombre estilizado).
    let lang = metadata::language(app).to_owned();
    let d = metadata::fetch(
        app,
        &format!("/{kind}/{id}"),
        Query::from([
            ("append_to_response".into(), "images".into()),
            ("include_image_language".into(), format!("{lang},en,null")),
        ]),
    )
    .await?;
    let tv = kind == "tv";
    let today = Local::now().date_naive();
    let first = parse(string(
        &d[if tv { "first_air_date" } else { "release_date" }],
    ));
    let next = &d["next_episode_to_air"];
    let (date, note, episodes) = if tv {
        match (
            first.filter(|f| *f >= today),
            parse(string(&next["air_date"])),
        ) {
            (Some(f), _) => (Some(f), String::new(), episodes_on(app, id, 1, 1, f).await),
            (None, Some(n)) => {
                let (season, from) = (
                    number(&next["season_number"]),
                    number(&next["episode_number"]),
                );
                (
                    Some(n),
                    if from == 1 {
                        format!("Temporada {season}")
                    } else {
                        String::new()
                    },
                    episodes_on(app, id, season, from, n).await,
                )
            }
            (None, None) => (first, String::new(), Vec::new()),
        }
    } else {
        (first, String::new(), Vec::new())
    };
    let image = |key: &str, size: &str| {
        d[key]
            .as_str()
            .map(|p| format!("https://image.tmdb.org/t/p/{size}{p}"))
    };
    Ok(json!({
        "title": d[if tv { "name" } else { "title" }].as_str().unwrap_or(""),
        "overview": string(&d["overview"]),
        "date": date.map(|x| x.to_string()),
        "note": note,
        "episodes": episodes,
        "posterUrl": image("poster_path", "w342"),
        "backdropUrl": image("backdrop_path", "w780"),
        // Logo del título: idioma del servidor, luego inglés, luego sin idioma.
        "logoUrl": metadata::pick_logo(&d["images"], &lang)
            .map(|p| format!("https://image.tmdb.org/t/p/w500{p}")),
    }))
}

/// Estrenos para los clientes (`all = false`: solo los visibles) o para la administración
/// (`all = true`: también los ya estrenados o ya en la biblioteca, marcados con `visible`).
/// Ordenados por fecha; los que no tienen fecha exacta van al final.
pub fn items(app: &App, db: &Store, all: bool) -> Vec<Value> {
    let owned = metadata::owned(app, db);
    let today = Local::now().date_naive();
    let mut out: Vec<Value> = entries(&db.docs["upcoming"]["items"])
        .filter_map(|(_, v)| {
            let days = v["date"]
                .as_str()
                .and_then(parse)
                .map(|d| (d - today).num_days());
            let in_library = is_owned(&owned, v);
            // Una serie que ya está en la biblioteca sigue visible mientras le falten
            // capítulos por salir (fecha de hoy o futura); lo demás en la biblioteca se oculta.
            let still_airing = v["type"] == "tv" && days.is_some_and(|d| d >= 0);
            let visible = (!in_library || still_airing) && days.is_none_or(|d| d >= -GRACE_DAYS);
            if !visible && !all {
                return None;
            }
            let mut o = v.clone();
            o["daysLeft"] = json!(days);
            o["inLibrary"] = json!(in_library);
            o["visible"] = json!(visible);
            if !o["episodes"].is_array() {
                o["episodes"] = json!([]);
            }
            Some(o)
        })
        .collect();
    out.sort_by_key(|v| {
        (
            v["date"].is_null(),
            string(&v["date"]).to_owned(),
            string(&v["title"]).to_lowercase(),
        )
    });
    out
}

/// `GET /api/upcoming` y `GET /api/upcoming/<clave>/poster` (póster propio).
pub async fn handle(app: &App, args: &[&str]) -> Api {
    match args {
        [] => {
            let db = app.db.lock().unwrap();
            ok(json!({"items": items(app, &db, false)}))
        }
        [key, "poster"] if valid_key(key) => {
            media::file(&poster_path(app, key), "image/jpeg", None).await
        }
        _ => Err(missing()),
    }
}

/// Agrega un estreno. Con `tmdbId` + `type` toma todo de TMDB (la fecha también, salvo que
/// se mande `date`); sin `tmdbId` se crea a mano con `title`, `date`/`dateText`, `overview`.
pub async fn add(app: &Shared, b: &Value) -> Result<Value, Error> {
    let kind = if b["type"] == "tv" { "tv" } else { "movie" };
    let manual_date = date_arg(&b["date"])?;
    let mut item = if let Some(id) = b["tmdbId"].as_i64() {
        let key = tmdb_key(id, kind);
        if app.db.lock().unwrap().docs["upcoming"]["items"][&key].is_object() {
            return Err(err(409, "Ya está en Próximamente."));
        }
        let card = tmdb_card(app, id, kind).await?;
        let mut v = json!({"key":key,"tmdbId":id,"type":kind,"posterV":0,"dateManual":false,"episodesManual":false});
        for k in [
            "title",
            "overview",
            "date",
            "note",
            "episodes",
            "posterUrl",
            "backdropUrl",
            "logoUrl",
        ] {
            v[k] = card[k].clone();
        }
        v
    } else {
        let title = text(&b["title"], 200);
        if title.is_empty() {
            return Err(err(400, "Falta el título."));
        }
        let key = format!("x{}", &format!("{:032x}", rand::random::<u128>())[..12]);
        json!({
            "key": key, "tmdbId": null, "type": kind, "title": title, "overview": "",
            "date": null, "note": "", "episodes": [], "posterUrl": null, "backdropUrl": null, "logoUrl": null,
            "posterV": 0, "dateManual": true, "episodesManual": true,
        })
    };
    if let Some(d) = manual_date {
        // Los capítulos de TMDB eran para la fecha de TMDB: con otra fecha ya no valen.
        if item["date"] != json!(d) {
            item["episodes"] = json!([]);
        }
        item["date"] = json!(d);
        item["dateManual"] = json!(true);
        item["episodesManual"] = json!(true);
    }
    if b["episodes"].is_array() {
        item["episodes"] = json!(episodes_arg(&b["episodes"])?);
        item["episodesManual"] = json!(true);
    }
    item["dateText"] = json!("");
    for (k, max) in [("dateText", 60), ("overview", 2000), ("note", 60)] {
        if b[k].is_string() && !text(&b[k], max).is_empty() {
            item[k] = json!(text(&b[k], max));
        }
    }
    item["addedMs"] = json!(now());
    let key = string(&item["key"]).to_owned();
    {
        let mut db = app.db.lock().unwrap();
        db.docs["upcoming"]["items"][&key] = item.clone();
        db.save("upcoming")?;
    }
    app.notify("upcoming");
    Ok(json!({"key": key, "title": item["title"]}))
}

/// Edita los campos que lleguen (`title`, `overview`, `note`, `dateText`, `date`, `episodes`).
/// Poner `date` marca la fecha como manual (TMDB ya no la cambia) y, si cambió, vacía los
/// capítulos salvo que lleguen también en `episodes`. Poner `episodes` (lista de
/// `{season, episode, title}`) los marca como manuales. `autoDate: true` vuelve a tomar la
/// fecha y los capítulos de TMDB y los deja en automático.
pub async fn edit(app: &Shared, b: &Value) -> Result<(), Error> {
    let key = string(&b["key"]).to_owned();
    if !valid_key(&key) {
        return Err(missing());
    }
    let (tmdb, kind) = {
        let db = app.db.lock().unwrap();
        let it = &db.docs["upcoming"]["items"][&key];
        if !it.is_object() {
            return Err(missing());
        }
        (it["tmdbId"].as_i64(), string(&it["type"]).to_owned())
    };
    let title = b["title"].is_string().then(|| text(&b["title"], 200));
    if title.as_deref() == Some("") {
        return Err(err(400, "Falta el título."));
    }
    let date = if b["date"].is_string() {
        Some(date_arg(&b["date"])?)
    } else {
        None
    };
    let episodes = if b["episodes"].is_array() {
        Some(episodes_arg(&b["episodes"])?)
    } else {
        None
    };
    let fresh = if b["autoDate"] == true {
        let id = tmdb.ok_or_else(|| err(400, "Este título no viene de TMDB."))?;
        Some(tmdb_card(app, id, &kind).await?)
    } else {
        None
    };
    {
        let mut db = app.db.lock().unwrap();
        let Some(it) = db.docs["upcoming"]["items"].get_mut(key.as_str()) else {
            return Err(missing());
        };
        if let Some(t) = title {
            it["title"] = json!(t);
            it["edited"] = json!(true);
        }
        for (k, max) in [("overview", 2000), ("note", 60), ("dateText", 60)] {
            if b[k].is_string() {
                it[k] = json!(text(&b[k], max));
                if k != "dateText" {
                    it["edited"] = json!(true);
                }
            }
        }
        if let Some(d) = date {
            if it["date"] != json!(d) {
                it["episodes"] = json!([]);
            }
            it["date"] = json!(d);
            it["dateManual"] = json!(true);
            it["episodesManual"] = json!(true);
        }
        if let Some(e) = episodes {
            it["episodes"] = json!(e);
            it["episodesManual"] = json!(true);
        }
        if let Some(f) = fresh {
            it["date"] = f["date"].clone();
            it["dateManual"] = json!(false);
            it["episodes"] = f["episodes"].clone();
            it["episodesManual"] = json!(false);
        }
        db.save("upcoming")?;
    }
    app.notify("upcoming");
    Ok(())
}

pub fn delete(app: &Shared, b: &Value) -> Result<(), Error> {
    let key = string(&b["key"]);
    if !valid_key(key) {
        return Err(missing());
    }
    {
        let mut db = app.db.lock().unwrap();
        remove(&mut db.docs["upcoming"]["items"], key);
        db.save("upcoming")?;
        comments::purge(&mut db, "u", key)?;
    }
    let _ = std::fs::remove_file(poster_path(app, key));
    app.notify("upcoming");
    Ok(())
}

/// Póster propio (`path` = imagen del disco) o, con `remove: true`, volver al de TMDB.
pub async fn poster(app: &Shared, b: &Value) -> Result<(), Error> {
    let key = string(&b["key"]).to_owned();
    if !valid_key(&key) || !app.db.lock().unwrap().docs["upcoming"]["items"][&key].is_object() {
        return Err(missing());
    }
    let dest = poster_path(app, &key);
    let removing = b["remove"] == true;
    if removing {
        let _ = std::fs::remove_file(&dest);
    } else {
        let src = PathBuf::from(string(&b["path"]));
        let out = dest.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::create_dir_all(out.parent().unwrap())?;
            images::artwork(&src, &out, false)
        })
        .await
        .map_err(|_| err(500, "Error al leer la imagen"))??;
    }
    {
        let mut db = app.db.lock().unwrap();
        if let Some(it) = db.docs["upcoming"]["items"].get_mut(key.as_str()) {
            it["posterV"] = if removing { json!(0) } else { json!(now()) };
        }
        db.save("upcoming")?;
    }
    app.notify("upcoming");
    Ok(())
}

/// Vuelve a consultar TMDB para lo que viene de allí. Lo que el dueño editó a mano
/// (título, sinopsis, nota) y las fechas manuales no se tocan.
pub async fn refresh(app: &Shared) {
    let todo: Vec<(String, i64, String)> = {
        let db = app.db.lock().unwrap();
        entries(&db.docs["upcoming"]["items"])
            .filter(|(_, v)| v["dateManual"] != true)
            .filter_map(|(k, v)| {
                Some((
                    k.clone(),
                    v["tmdbId"].as_i64()?,
                    string(&v["type"]).to_owned(),
                ))
            })
            .collect()
    };
    let mut changed = false;
    for (key, id, kind) in todo {
        let Ok(card) = tmdb_card(app, id, &kind).await else {
            continue;
        };
        let mut db = app.db.lock().unwrap();
        let Some(it) = db.docs["upcoming"]["items"].get_mut(key.as_str()) else {
            continue;
        };
        let fields: &[&str] = if it["edited"] == true {
            &["date", "posterUrl", "backdropUrl", "logoUrl"]
        } else {
            &[
                "date",
                "note",
                "posterUrl",
                "backdropUrl",
                "logoUrl",
                "overview",
                "title",
            ]
        };
        let date_moved = it["date"] != card["date"];
        for k in fields {
            if it[*k] != card[*k] {
                it[*k] = card[*k].clone();
                changed = true;
            }
        }
        // Capítulos: los de TMDB se siguen en automático; los escritos a mano se respetan
        // mientras la fecha no se mueva (si TMDB cambia el día, ya no corresponden).
        let current = if it["episodes"].is_array() {
            it["episodes"].clone()
        } else {
            json!([])
        };
        if (it["episodesManual"] != true || date_moved) && current != card["episodes"] {
            it["episodes"] = card["episodes"].clone();
            changed = true;
        }
        if date_moved && it["episodesManual"] == true {
            it["episodesManual"] = json!(false);
            changed = true;
        }
    }
    if changed {
        let _ = app.db.lock().unwrap().save("upcoming");
        app.notify("upcoming");
    }
}

/// Estrenos populares de TMDB que aún no están en la lista ni en la biblioteca, para que
/// el dueño los agregue con un clic desde la administración.
pub async fn suggest(app: &Shared) -> Result<Value, Error> {
    let today = Local::now().date_naive();
    let from = (today + Days::new(1)).to_string();
    let region = app
        .language
        .split('-')
        .nth(1)
        .unwrap_or("MX")
        .to_uppercase();
    let movies = metadata::fetch(
        app,
        "/discover/movie",
        Query::from([
            ("primary_release_date.gte".into(), from.clone()),
            ("sort_by".into(), "popularity.desc".into()),
            ("region".into(), region),
            ("include_adult".into(), "false".into()),
        ]),
    )
    .await?;
    let shows = metadata::fetch(
        app,
        "/discover/tv",
        Query::from([
            ("first_air_date.gte".into(), from),
            ("sort_by".into(), "popularity.desc".into()),
            ("include_adult".into(), "false".into()),
        ]),
    )
    .await?;
    let (have, owned) = {
        let db = app.db.lock().unwrap();
        (
            entries(&db.docs["upcoming"]["items"])
                .map(|(k, _)| k.clone())
                .collect::<BTreeSet<_>>(),
            metadata::owned(app, &db),
        )
    };
    let pick = |r: &Value, kind: &str| -> Vec<Value> {
        let tv = kind == "tv";
        rows(&r["results"])
            .filter_map(|v| {
                let id = v["id"].as_i64()?;
                let date = string(&v[if tv { "first_air_date" } else { "release_date" }]);
                let key = if tv {
                    format!("tv{id}")
                } else {
                    id.to_string()
                };
                if have.contains(&tmdb_key(id, kind)) || owned.contains(&key) {
                    return None;
                }
                parse(date).filter(|d| *d > today)?;
                Some(json!({
                    "id": id, "type": kind, "date": date,
                    "title": string(&v[if tv { "name" } else { "title" }]),
                    "overview": string(&v["overview"]),
                    "year": date.get(..4).and_then(|y| y.parse::<i64>().ok()),
                    "posterUrl": v["poster_path"].as_str()
                        .map(|p| format!("https://image.tmdb.org/t/p/w185{p}")),
                }))
            })
            .collect()
    };
    let mut out = pick(&movies, "movie");
    out.extend(pick(&shows, "tv"));
    out.sort_by_key(|v| string(&v["date"]).to_owned());
    Ok(json!(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claves_validas() {
        assert!(valid_key("m12345"));
        assert!(valid_key("tv987"));
        assert!(valid_key("x0a1b2c3d4e5f"));
        assert!(!valid_key(""));
        assert!(!valid_key("../etc"));
        assert!(!valid_key("a b"));
        assert!(!valid_key(&"a".repeat(25)));
    }

    #[test]
    fn claves_de_tmdb() {
        assert_eq!(tmdb_key(7, "movie"), "m7");
        assert_eq!(tmdb_key(7, "tv"), "tv7");
    }

    #[test]
    fn fechas_manuales() {
        assert_eq!(date_arg(&json!("")).unwrap(), None);
        assert_eq!(date_arg(&json!("  ")).unwrap(), None);
        assert_eq!(
            date_arg(&json!("2027-03-14")).unwrap(),
            Some("2027-03-14".into())
        );
        assert!(date_arg(&json!("14/03/2027")).is_err());
        assert!(date_arg(&json!("2027-02-30")).is_err());
    }

    #[test]
    fn capitulos_manuales() {
        let v = json!([
            {"season": 2, "episode": 6, "title": "  Seis "},
            {"season": 2, "episode": 5},
            {"season": 2, "episode": 5, "title": "repetido"},
        ]);
        let out = episodes_arg(&v).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["episode"], 5);
        assert_eq!(out[1]["title"], "Seis");
        assert!(episodes_arg(&json!([])).unwrap().is_empty());
        assert!(episodes_arg(&json!([{"season": 2, "episode": 0}])).is_err());
        assert!(episodes_arg(&json!([{"season": 100, "episode": 1}])).is_err());
    }

    #[test]
    fn biblioteca_oculta_el_estreno() {
        let owned: BTreeSet<String> = ["42".to_owned(), "tv9".to_owned()].into();
        assert!(is_owned(&owned, &json!({"tmdbId":42,"type":"movie"})));
        assert!(is_owned(&owned, &json!({"tmdbId":9,"type":"tv"})));
        assert!(!is_owned(&owned, &json!({"tmdbId":9,"type":"movie"})));
        assert!(!is_owned(&owned, &json!({"tmdbId":null,"type":"movie"})));
    }
}
