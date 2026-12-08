use crate::{
    catalog::{Video, clean},
    store::*,
    *,
};
use chrono::{Datelike, Days, Local};
use std::collections::BTreeSet;
type ResultV = Result<Value, Error>;
fn get<'a>(q: &'a Query, k: &str, default: &'a str) -> &'a str {
    q.get(k).map(String::as_str).unwrap_or(default)
}
pub(crate) async fn fetch(app: &App, path: &str, mut params: Query) -> ResultV {
    if app.tmdb.is_empty() {
        return Err(err(400, "Falta la clave de TMDB en el servidor."));
    }
    let key = format!("{path}?{params:?}");
    if let Some((t, v)) = app.cache.lock().unwrap().get(&key)
        && now() - t < 600000
    {
        return Ok(v.clone());
    }
    params.insert("language".into(), app.language.clone());
    let mut req = app.http.get(format!("https://api.themoviedb.org/3{path}"));
    if app.tmdb.len() > 40 {
        req = req.bearer_auth(&app.tmdb);
    } else {
        params.insert("api_key".into(), app.tmdb.clone());
    }
    let res = req
        .query(&params)
        .send()
        .await
        .map_err(|_| err(502, "No se pudo conectar con TMDB."))?;
    if res.status() == 404 {
        return Err(missing());
    }
    let v = res
        .error_for_status()
        .map_err(|_| err(502, "TMDB rechazó la petición."))?
        .json::<Value>()
        .await
        .map_err(|_| err(502, "Respuesta de TMDB inválida."))?;
    let mut cache = app.cache.lock().unwrap();
    if cache.len() > 200 {
        cache.clear();
    }
    cache.insert(key, (now(), v.clone()));
    Ok(v)
}
fn year(v: &Value) -> Option<i64> {
    v.as_str()?.get(..4)?.parse().ok()
}
fn movie(v: &Value, kind: &str, small: bool) -> Value {
    let tv = kind == "tv";
    json!({"id":v["id"],"type":kind,"title":v[if tv{"name"}else{"title"}].as_str().unwrap_or(""),"overview":string(&v["overview"]),"year":year(&v[if tv{"first_air_date"}else{"release_date"}]),"rating":v["vote_average"].as_f64().filter(|v|*v>0.).map(|v|(v*10.).round()/10.),"posterUrl":v["poster_path"].as_str().map(|p|format!("https://image.tmdb.org/t/p/w{}{p}",if small{185}else{342}))})
}
pub async fn search(
    app: &App,
    text: &str,
    y: Option<i64>,
    kind: &str,
) -> Result<Vec<Value>, Error> {
    if text.trim().is_empty() {
        return Ok(vec![]);
    }
    let r = fetch(
        app,
        "/search/multi",
        Query::from([
            ("query".into(), text.trim().into()),
            ("include_adult".into(), "false".into()),
        ]),
    )
    .await?;
    let mut hits: Vec<_> = rows(&r["results"])
        .filter(|v| {
            matches!(string(&v["media_type"]), "movie" | "tv")
                && (kind.is_empty() || v["media_type"] == kind)
        })
        .map(|v| movie(v, string(&v["media_type"]), true))
        .collect();
    if let Some(year) = y {
        hits.sort_by_key(|v| v["year"] != year);
    }
    Ok(hits)
}
fn req_key(id: i64, kind: &str) -> String {
    if kind == "tv" {
        format!("tv{id}")
    } else {
        id.to_string()
    }
}
pub(crate) fn owned(app: &App, db: &Store) -> BTreeSet<String> {
    let cat = app.catalog.read().unwrap();
    cat.videos
        .values()
        .filter(|v| v.series.is_none())
        .map(|v| (&v.id, "movie"))
        .chain(cat.shows.keys().map(|id| (id, "tv")))
        .filter_map(|(id, t)| {
            let p = &db.docs["profiles"][id];
            (p["mediaType"] == t)
                .then(|| p["tmdbId"].as_i64().map(|n| req_key(n, t)))
                .flatten()
        })
        .collect()
}
fn view(mut v: Value, db: &Store, owned: &BTreeSet<String>) -> Value {
    let k = req_key(number(&v["id"]), string(&v["type"]));
    let saved = &db.docs["requests"]["items"][&k];
    let by: Vec<_> = rows(&saved["by"]).collect();
    let names = by
        .iter()
        .map(|n| {
            entries(&db.docs["tokens"])
                .find(|(_, v)| *v == *n)
                .and_then(|(t, _)| db.docs["device_names"][t].as_str())
                .unwrap_or(string(n))
        })
        .collect::<Vec<_>>();
    v["requested"] = json!(saved.is_object());
    v["inLibrary"] = json!(owned.contains(&k));
    v["by"] = json!(by);
    v["byNames"] = json!(names);
    v["createdMs"] = saved["createdMs"].clone();
    v
}
pub fn list_requests(app: &App, db: &Store) -> Value {
    let own = owned(app, db);
    let mut items: Vec<_> = entries(&db.docs["requests"]["items"])
        .map(|(_, v)| view(v.clone(), db, &own))
        .collect();
    items.sort_by_key(|v| std::cmp::Reverse(number(&v["createdMs"])));
    json!({"items":items,"owned":own})
}
pub async fn requests(
    app: &App,
    token: &str,
    method: &str,
    path: &[&str],
    q: &Query,
    b: &Value,
) -> Api {
    if method == "GET" && path.is_empty() {
        return ok(list_requests(app, &app.db.lock().unwrap()));
    }
    let kind = if b["type"] == "tv" || get(q, "type", "") == "tv" {
        "tv"
    } else {
        "movie"
    };
    let del = method == "DELETE" && path.len() == 1;
    if !del && !(method == "POST" && path.is_empty()) {
        return Err(missing());
    }
    let id = if del {
        path[0].parse().ok()
    } else {
        b["tmdbId"].as_i64()
    }
    .ok_or_else(|| err(400, "Falta tmdbId."))?;
    let key = req_key(id, kind);
    let (person, label, existing) = {
        let db = app.db.lock().unwrap();
        let n = db.user(token)["username"]
            .as_str()
            .unwrap_or(string(&db.docs["tokens"][token]))
            .to_owned();
        let label = db.user(token)["username"]
            .as_str()
            .or(db.docs["device_names"][token].as_str())
            .unwrap_or(&n)
            .to_owned();
        (n, label, db.docs["requests"]["items"][&key].clone())
    };
    let summary = if !del && existing.is_null() {
        if owned(app, &app.db.lock().unwrap()).contains(&key) {
            return Err(err(409, "Ya está en la biblioteca."));
        }
        movie(
            &fetch(app, &format!("/{kind}/{id}"), Query::new()).await?,
            kind,
            false,
        )
    } else {
        existing
    };
    let mut db = app.db.lock().unwrap();
    let own = owned(app, &db);
    let mut v = db.docs["requests"]["items"]
        .get(&key)
        .cloned()
        .unwrap_or(summary);
    if v.is_null() {
        return ok(json!({"item":null}));
    }
    let mut by: Vec<String> = rows(&v["by"]).map(|n| string(n).into()).collect();
    let before = by.clone();
    if del {
        by.retain(|s| s != &person);
    } else {
        if own.contains(&key) {
            return Err(err(409, "Ya está en la biblioteca."));
        }
        if !by.contains(&person) {
            by.push(person.clone());
        }
    }
    if by.is_empty() {
        remove(&mut db.docs["requests"]["items"], &key);
    } else {
        v["by"] = json!(by);
        if v["createdMs"].is_null() {
            v["createdMs"] = json!(now());
        }
        db.docs["requests"]["items"][&key] = v.clone();
    }
    db.save("requests")?;
    if by.is_empty() {
        comments::purge(&mut db, "t", &key)?;
    }
    if !del && !before.contains(&person) {
        app.event("request",json!({"tmdbId":id,"title":v["title"],"year":v["year"],"posterUrl":v["posterUrl"],"device":label,"alsoBy":before}));
    }
    app.event("changed", json!("requests"));
    ok(json!({"item":view(v,&db,&own)}))
}
fn discover(q: &Query, kind: &str, p: &mut Query) -> Result<Option<String>, Error> {
    let list = get(q, "list", "popular");
    let tv = kind == "tv";
    let date = if tv {
        "first_air_date"
    } else {
        "primary_release_date"
    };
    let today = Local::now().date_naive();
    match list {
        "trending" => return Ok(Some(format!("/trending/{kind}/week"))),
        "now" => {
            return Ok(Some(
                if tv {
                    "/tv/on_the_air"
                } else {
                    "/movie/now_playing"
                }
                .into(),
            ));
        }
        "upcoming" if !tv => return Ok(Some("/movie/upcoming".into())),
        "search" => {
            let t = get(q, "q", "").trim();
            if t.is_empty() {
                return Ok(None);
            }
            p.insert("query".into(), t.into());
            p.insert("include_adult".into(), "false".into());
            if let Some(y) = q.get("year") {
                p.insert(
                    if tv { "first_air_date_year" } else { "year" }.into(),
                    y.clone(),
                );
            }
            return Ok(Some(format!("/search/{kind}")));
        }
        "popular" | "top" | "year" | "genre" | "recent" | "most_voted" | "upcoming" => (),
        _ => return Err(err(400, "Lista inválida.")),
    }
    p.insert("include_adult".into(), "false".into());
    if let Some(g) = q.get("genre") {
        p.insert("with_genres".into(), g.clone());
    } else if list == "genre" {
        return Err(err(400, "Falta el género."));
    }
    let sort = get(
        q,
        "sort",
        match list {
            "top" => "rating",
            "recent" => "date",
            "most_voted" => "votes",
            _ => "popularity",
        },
    );
    p.insert(
        "sort_by".into(),
        match sort {
            "popularity" => "popularity.desc".into(),
            "votes" => "vote_count.desc".into(),
            "rating" => "vote_average.desc".into(),
            "date" => format!("{date}.desc"),
            "date_asc" => format!("{date}.asc"),
            _ => return Err(err(400, "Orden inválido.")),
        },
    );
    let year = q
        .get("year")
        .cloned()
        .or_else(|| (list == "year").then(|| today.year().to_string()));
    let dated = year.is_some() || q.contains_key("yearFrom") || q.contains_key("yearTo");
    if let Some(y) = year {
        p.insert(
            if tv {
                "first_air_date_year"
            } else {
                "primary_release_year"
            }
            .into(),
            y,
        );
    } else {
        for (a, k, s) in [("yearFrom", "gte", "01-01"), ("yearTo", "lte", "12-31")] {
            if let Some(y) = q.get(a) {
                p.insert(format!("{date}.{k}"), format!("{y}-{s}"));
            }
        }
    }
    if sort == "date" || list == "recent" {
        let day = today.to_string();
        let to = p.entry(format!("{date}.lte")).or_insert(day.clone());
        if *to > day {
            *to = day;
        }
    }
    if list == "upcoming" {
        p.remove("first_air_date_year");
        p.remove("first_air_date.lte");
        p.insert(
            "first_air_date.gte".into(),
            (today + Days::new(1)).to_string(),
        );
    }
    let mut votes = match (sort, tv, dated) {
        ("rating", true, true) => 50,
        ("rating", true, false) => 150,
        ("rating", false, true) => 100,
        ("rating", false, false) => 300,
        ("date", true, _) => 5,
        ("date", false, _) => 10,
        _ => 0,
    };
    if let Some(r) = q.get("minRating").and_then(|s| s.parse::<f64>().ok()) {
        votes = votes.max(if tv { 20 } else { 50 });
        p.insert("vote_average.gte".into(), format!("{r:.1}"));
    }
    if votes > 0 {
        p.insert("vote_count.gte".into(), votes.to_string());
    }
    if let Some(l) = q
        .get("lang")
        .filter(|s| (2..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        p.insert("with_original_language".into(), l.to_lowercase());
    }
    if tv
        && let Some(status) = match get(q, "status", "") {
            "airing" => Some("0"),
            "ended" => Some("3"),
            "canceled" => Some("4"),
            _ => None,
        }
    {
        p.insert("with_status".into(), status.into());
    }
    Ok(Some(format!("/discover/{kind}")))
}
fn trailer(d: &Value) -> Value {
    let mut best = (0, Value::Null);
    for v in rows(&d["results"]).filter(|v| v["site"] == "YouTube") {
        let t = match string(&v["type"]) {
            "Trailer" => 50,
            "Teaser" => 10,
            _ => continue,
        };
        let name = string(&v["name"]).to_lowercase();
        let latino = v["iso_639_1"] == "es"
            && (name.contains("latino")
                || matches!(
                    string(&v["iso_3166_1"]),
                    "MX" | "AR" | "CO" | "CL" | "PE" | "VE" | "UY" | "EC"
                ));
        let points =
            t + match string(&v["iso_639_1"]) {
                "es" if latino => 400,
                "es" if v["iso_3166_1"] == "ES" || name.contains("castellano") => 150,
                "es" => 250,
                "en" => 100,
                _ => 0,
            } + if v["official"] == true { 5 } else { 0 };
        if points > best.0 {
            best = (
                points,
                json!({"key":v["key"],"name":v["name"],"lang":v["iso_639_1"],"latino":latino}),
            );
        }
    }
    best.1
}
pub async fn api(app: &App, args: &[&str], q: &Query) -> Api {
    if args == ["key"] {
        return ok(json!({"key":app.tmdb,"language":app.language}));
    }
    if app.tmdb.is_empty() {
        return Err(err(400, "Falta la clave de TMDB en el servidor."));
    }
    let kind = if get(q, "type", "") == "tv" {
        "tv"
    } else {
        "movie"
    };
    let page = get(q, "page", "1")
        .parse::<i64>()
        .unwrap_or(1)
        .clamp(1, 500);
    let mut params = Query::from([("page".into(), page.to_string())]);
    let (path, kind) = match args {
        ["search"] => {
            return ok(
                json!({"results":search(app,get(q,"q",""),get(q,"year","").parse().ok(),get(q,"type","")).await?}),
            );
        }
        ["genres"] => {
            return ok(
                json!({"genres":fetch(app,&format!("/genre/{kind}/list"),Query::new()).await?["genres"]}),
            );
        }
        ["discover"] => {
            let Some(path) = discover(q, kind, &mut params)? else {
                return ok(json!({"page":1,"totalPages":0,"totalResults":0,"items":[]}));
            };
            (path, kind)
        }
        [kind @ ("movie" | "tv"), id, action] => {
            let id = id.parse::<i64>().map_err(|_| err(400, "Id inválido."))?;
            match *action {
                "trailer" => {
                    return ok(
                        json!({"trailer":trailer(&fetch(app,&format!("/{kind}/{id}/videos"),Query::from([("include_video_language".into(),"es,en,null".into())])).await?)}),
                    );
                }
                "info" => {
                    let d = fetch(app, &format!("/{kind}/{id}"), Query::new()).await?;
                    return ok(
                        json!({"status":d["status"],"seasons":d["number_of_seasons"],"episodes":d["number_of_episodes"],"runtime":if *kind=="tv"{&d["episode_run_time"][0]}else{&d["runtime"]},"nextAir":d["next_episode_to_air"]["air_date"],"lastAir":d["last_air_date"],"released":d["release_date"],"tagline":d["tagline"],"genres":names(&d["genres"],None,100)}),
                    );
                }
                "recommendations" => (format!("/{kind}/{id}/recommendations"), *kind),
                _ => return Err(missing()),
            }
        }
        _ => return Err(missing()),
    };
    let d = fetch(app, &path, params).await?;
    let db = app.db.lock().unwrap();
    let own = owned(app, &db);
    ok(
        json!({"items":rows(&d["results"]).map(|v|view(movie(v,kind,false),&db,&own)).collect::<Vec<_>>(),"totalPages":number(&d["total_pages"]).min(500),"totalResults":number(&d["total_results"]),"page":page}),
    )
}
fn names<'a>(v: &'a Value, job: Option<&str>, max: usize) -> Vec<&'a str> {
    rows(v)
        .filter(|v| job.is_none_or(|j| v["job"] == j))
        .filter_map(|v| v["name"].as_str())
        .take(max)
        .collect()
}
async fn picture(app: &App, id: &str, kind: &str, url: &str) -> bool {
    let Ok(uri) = reqwest::Url::parse(url) else {
        return false;
    };
    if !matches!(uri.scheme(), "https" | "http") {
        return false;
    }
    let Ok(mut r) = app
        .http
        .get(uri)
        .send()
        .await
        .and_then(|r| r.error_for_status())
    else {
        return false;
    };
    let mut bytes = vec![];
    loop {
        match r.chunk().await {
            Ok(Some(x)) if bytes.len() + x.len() <= 32 * 1024 * 1024 => bytes.extend(x),
            Ok(None) => break,
            _ => return false,
        }
    }
    let ext = if kind == "logo" { "png" } else { "jpg" };
    // Logos must keep their transparency: only real PNG files are accepted.
    if kind == "logo" && !bytes.starts_with(b"\x89PNG") {
        return false;
    }
    !bytes.is_empty()
        && atomic(
            &app.data.join("art").join(format!("{id}_{kind}.{ext}")),
            &bytes,
        )
        .is_ok()
}
/// Tint for the detail screens, computed from the stored poster.
pub async fn poster_color(app: &App, id: &str) -> Option<String> {
    let path = app.data.join("art").join(format!("{id}_poster.jpg"));
    if !path.is_file() {
        return None;
    }
    tokio::task::spawn_blocking(move || images::accent(&path))
        .await
        .ok()
        .flatten()
}
/// Best title logo from a TMDB `images` block: the server language first,
/// then English, then logos without text language; most voted within each.
pub(crate) fn pick_logo(images: &Value, lang: &str) -> Option<String> {
    let mut best: Option<(u8, f64, String)> = None;
    for l in rows(&images["logos"]) {
        let Some(path) = l["file_path"].as_str().filter(|p| p.ends_with(".png")) else {
            continue;
        };
        let rank = match l["iso_639_1"].as_str() {
            Some(x) if x == lang => 3,
            Some("en") => 2,
            None | Some("xx") => 1,
            Some(_) => continue,
        };
        let score = l["vote_average"].as_f64().unwrap_or(0.);
        if best.as_ref().is_none_or(|b| (rank, score) > (b.0, b.1)) {
            best = Some((rank, score, path.to_owned()));
        }
    }
    best.map(|b| b.2)
}
pub(crate) fn language(app: &App) -> &str {
    app.language.split('-').next().unwrap_or("es")
}
/// Downloads the title logo for `id`. Returns the new `logoV` (or null when
/// TMDB has none, in which case a stale logo of a previous match is removed).
async fn fetch_logo(app: &App, id: &str, images: &Value) -> Value {
    let path = app.data.join("art").join(format!("{id}_logo.png"));
    if let Some(file) = pick_logo(images, language(app))
        && picture(
            app,
            id,
            "logo",
            &format!("https://image.tmdb.org/t/p/w500{file}"),
        )
        .await
    {
        return json!(now());
    }
    let _ = std::fs::remove_file(path);
    Value::Null
}
fn cert(d: &Value, kind: &str) -> (Option<String>, Option<String>) {
    let v = &d[if kind == "tv" {
        "content_ratings"
    } else {
        "release_dates"
    }]["results"];
    for country in ["MX", "US", "ES", "AR", "CL", "CO", "GB"]
        .into_iter()
        .chain(rows(v).filter_map(|r| r["iso_3166_1"].as_str()))
    {
        for r in rows(v).filter(|r| r["iso_3166_1"] == country) {
            let c = r["rating"].as_str().filter(|s| !s.is_empty()).or_else(|| {
                rows(&r["release_dates"])
                    .find_map(|x| x["certification"].as_str().filter(|s| !s.is_empty()))
            });
            if let Some(c) = c {
                return (Some(c.into()), Some(country.into()));
            }
        }
    }
    (None, None)
}
fn save_profile(app: &App, id: &str, p: Value) -> Result<(), Error> {
    let mut db = app.db.lock().unwrap();
    db.docs["profiles"][id] = p;
    remove(&mut db.docs["profiles"]["_tried"], id);
    db.save("profiles")?;
    drop(db);
    app.notify("library");
    Ok(())
}
async fn match_profile(app: &App, id: &str, tmdb: i64, kind: &str) -> Result<(), Error> {
    if !matches!(kind, "movie" | "tv") {
        return Err(err(400, "Tipo inválido."));
    }
    let tv = kind == "tv";
    let extra = if tv {
        "content_ratings"
    } else {
        "release_dates"
    };
    let d = fetch(
        app,
        &format!("/{kind}/{tmdb}"),
        Query::from([
            (
                "append_to_response".into(),
                format!("credits,videos,external_ids,images,{extra}"),
            ),
            ("include_video_language".into(), "es,en,null".into()),
            (
                "include_image_language".into(),
                format!("{},en,null", language(app)),
            ),
        ]),
    )
    .await?;
    let (c, cc) = cert(&d, kind);
    let m = movie(&d, kind, false);
    let mut p = json!({"title":m["title"],"year":m["year"],"rating":m["rating"],"overview":d["overview"],"originalTitle":d[if tv{"original_name"}else{"original_title"}],"tagline":d["tagline"],"runtime":if tv{&d["episode_run_time"][0]}else{&d["runtime"]},"genres":names(&d["genres"],None,10),"cast":names(&d["credits"]["cast"],None,10),"directors":if tv{names(&d["created_by"],None,3)}else{names(&d["credits"]["crew"],Some("Director"),3)},"tmdbId":tmdb,"mediaType":kind,"imdbId":if tv{&d["external_ids"]["imdb_id"]}else{&d["imdb_id"]},"trailerKey":trailer(&d["videos"])["key"],"certification":c,"certCountry":cc,"certAt":now()});
    for (k, size) in [("poster", 500), ("backdrop", 1280)] {
        let version = format!("{k}V");
        p[&version] = app.db.lock().unwrap().docs["profiles"][id][&version].clone();
        if let Some(path) = d[format!("{k}_path")].as_str()
            && picture(
                app,
                id,
                k,
                &format!("https://image.tmdb.org/t/p/w{size}{path}"),
            )
            .await
        {
            p[&version] = json!(now());
        }
    }
    p["color"] = json!(poster_color(app, id).await);
    let manual = {
        let db = app.db.lock().unwrap();
        let old = &db.docs["profiles"][id];
        (old["logoManual"] == true).then(|| old["logoV"].clone())
    };
    match manual {
        Some(v) => {
            p["logoV"] = v;
            p["logoManual"] = json!(true);
        }
        None => p["logoV"] = fetch_logo(app, id, &d["images"]).await,
    }
    p["logoAt"] = json!(now());
    save_profile(app, id, p)?;
    if tv {
        sync_episodes(app, id, tmdb, true).await?;
    }
    Ok(())
}
async fn sync_episodes(app: &App, sid: &str, tmdb: i64, force: bool) -> Result<(), Error> {
    let list = {
        let db = app.db.lock().unwrap();
        let cat = app.catalog.read().unwrap();
        cat.shows
            .get(sid)
            .into_iter()
            .flat_map(|s| s.episodes.iter())
            .filter(|id| {
                force
                    || db.docs["profiles"][id].is_null()
                    || db.docs["profiles"][id]["tmdbId"].is_number()
            })
            .map(|id| cat.videos[id].clone())
            .collect::<Vec<_>>()
    };
    for v in list {
        let season = match fetch(
            app,
            &format!("/tv/{tmdb}/season/{}", v.season),
            Query::new(),
        )
        .await
        {
            Err(e) if e.status == 404 => continue,
            other => other?,
        };
        let Some(ep) = rows(&season["episodes"]).find(|e| e["episode_number"] == v.episode) else {
            continue;
        };
        let mut p = json!({"title":ep["name"],"overview":ep["overview"],"airDate":ep["air_date"],"year":year(&ep["air_date"]),"runtime":ep["runtime"],"season":v.season,"episode":v.episode,"showTmdbId":tmdb,"rating":ep["vote_average"]});
        if let Some(path) = ep["still_path"].as_str()
            && picture(
                app,
                &v.id,
                "still",
                &format!("https://image.tmdb.org/t/p/w500{path}"),
            )
            .await
        {
            p["stillV"] = json!(now());
        }
        {
            let db = app.db.lock().unwrap();
            let old = &db.docs["profiles"][&v.id];
            if old["titleManual"] == true {
                p["title"] = old["title"].clone();
                p["titleManual"] = json!(true);
            }
        }
        save_profile(app, &v.id, p)?;
    }
    Ok(())
}
async fn auto_match(
    app: &App,
    id: &str,
    title: &str,
    year: Option<i64>,
    kind: &str,
) -> Result<bool, Error> {
    let (name, y) = clean(title);
    let yr = year.or(y);
    let hits = search(app, &name, yr, kind).await?;
    let Some(best) = hits.first() else {
        return Ok(false);
    };
    if let Some(y) = yr
        && best["year"].as_i64().is_none_or(|n| (n - y).abs() > 1)
        && !(kind == "tv" && string(&best["title"]).to_lowercase() == name.to_lowercase())
    {
        return Ok(false);
    }
    match_profile(app, id, number(&best["id"]), string(&best["type"])).await?;
    Ok(true)
}
pub async fn scrape(app: &App) -> Result<(), Error> {
    let list = {
        let cat = app.catalog.read().unwrap();
        cat.videos
            .iter()
            .filter(|(_, v)| v.series.is_none())
            .map(|(id, v)| (id.clone(), v.title.clone(), None, ""))
            .chain(
                cat.shows
                    .iter()
                    .map(|(id, s)| (id.clone(), s.name.clone(), s.year, "tv")),
            )
            .collect::<Vec<_>>()
    };
    for (id, title, y, ty) in list {
        let (exists, tried, tmdb) = {
            let db = app.db.lock().unwrap();
            let p = &db.docs["profiles"][&id];
            (
                p.is_object(),
                db.docs["profiles"]["_tried"][&id] == true,
                p["tmdbId"].as_i64(),
            )
        };
        if !exists && !tried && !auto_match(app, &id, &title, y, ty).await? {
            let mut db = app.db.lock().unwrap();
            db.docs["profiles"]["_tried"][&id] = json!(true);
            db.save("profiles")?;
        } else if ty == "tv"
            && let Some(n) = tmdb
        {
            sync_episodes(app, &id, n, false).await?;
        }
    }
    backfill(app).await;
    Ok(())
}
pub async fn edit(app: &App, id: &str, method: &str, rest: &[&str], b: &Value, owner: &str) -> Api {
    let (target, title, y, kind, episodes) = {
        let c = app.catalog.read().unwrap();
        let v = c.videos.get(id);
        if let Some((sid, s)) = c
            .shows
            .get_key_value(v.and_then(|v| v.series.as_deref()).unwrap_or(id))
        {
            (
                sid.clone(),
                s.name.clone(),
                s.year,
                "tv",
                s.episodes.clone(),
            )
        } else if let Some(v) = v {
            (id.to_owned(), v.title.clone(), None, "", vec![])
        } else {
            return Err(missing());
        }
    };
    match (method, rest) {
        ("GET", []) => (),
        ("DELETE", []) => {
            let mut db = app.db.lock().unwrap();
            let mut ids = vec![id.to_owned()];
            if target == id {
                ids.extend(episodes);
            }
            for k in &ids {
                remove(&mut db.docs["profiles"], k);
                for kind in ["poster", "backdrop", "still"] {
                    let _ =
                        std::fs::remove_file(app.data.join("art").join(format!("{k}_{kind}.jpg")));
                }
                let _ = std::fs::remove_file(app.data.join("art").join(format!("{k}_logo.png")));
            }
            db.docs["profiles"]["_tried"][id] = json!(true);
            db.save("profiles")?;
            drop(db);
            app.notify("library");
        }
        ("PUT", []) => {
            if !b.is_object() {
                return Err(err(400, "JSON inválido"));
            }
            let mut changes = json!({});
            for k in [
                "title",
                "originalTitle",
                "overview",
                "tagline",
                "certification",
                "certCountry",
                "titleManual",
                "year",
                "rating",
                "runtime",
                "genres",
                "cast",
                "directors",
            ] {
                if let Some(v) = b.get(k) {
                    changes[k] = match k {
                        "year" | "runtime" => {
                            json!(v.as_i64().or_else(|| string(v).trim().parse().ok()))
                        }
                        "rating" => json!(
                            v.as_f64()
                                .or_else(|| string(v).replace(',', ".").parse().ok())
                                .map(|x| x.clamp(0., 10.))
                        ),
                        "genres" | "cast" | "directors" => {
                            if v.is_array() {
                                v.clone()
                            } else {
                                json!(
                                    string(v)
                                        .split(',')
                                        .map(str::trim)
                                        .filter(|v| !v.is_empty())
                                        .collect::<Vec<_>>()
                                )
                            }
                        }
                        "titleManual" => json!(*v == true),
                        _ => json!(v.as_str().map(str::trim).filter(|s| !s.is_empty())),
                    };
                }
            }
            if b.get("certification").is_some() {
                changes["certAt"] = json!(now());
                if changes["certCountry"].is_null() && !changes["certification"].is_null() {
                    changes["certCountry"] = json!("MX");
                }
            }
            for k in ["poster", "backdrop"] {
                if let Some(url) = b[format!("{k}Url")].as_str()
                    && picture(app, id, k, url).await
                {
                    changes[format!("{k}V")] = json!(now());
                }
            }
            if !changes["posterV"].is_null() {
                changes["color"] = json!(poster_color(app, id).await);
            }
            let mut db = app.db.lock().unwrap();
            for (k, v) in entries(&changes) {
                db.docs["profiles"][id][k] = v.clone();
            }
            remove(&mut db.docs["profiles"]["_tried"], id);
            db.save("profiles")?;
            drop(db);
            app.notify("library");
        }
        ("POST", ["auto"]) => {
            if !auto_match(app, &target, &title, y, kind).await? {
                return Err(err(404, "Sin coincidencias en TMDB"));
            }
        }
        ("POST", ["match"]) => {
            let t = string(&b["type"]);
            if kind == "tv" && t != "tv" {
                return Err(err(400, "Elige una serie."));
            }
            match_profile(
                app,
                &target,
                b["tmdbId"]
                    .as_i64()
                    .ok_or_else(|| err(400, "Falta tmdbId."))?,
                t,
            )
            .await?;
        }
        _ => return Err(missing()),
    }
    let db = app.db.lock().unwrap();
    let c = app.catalog.read().unwrap();
    ok(
        json!({"item":c.card(id,&db,owner),"profile":db.docs["profiles"].get(id).cloned().unwrap_or(json!({}))}),
    )
}
pub async fn segments(app: &App, v: &Video, owner: &str) -> Api {
    let mut result = json!({"next":null});
    if let Some(sid) = &v.series {
        let tmdb = {
            let db = app.db.lock().unwrap();
            let c = app.catalog.read().unwrap();
            if let Some(s) = c.shows.get(sid)
                && let Some(i) = s.episodes.iter().position(|id| id == &v.id)
                && let Some(next) = s.episodes.get(i + 1)
            {
                let n = c.item(&c.videos[next], &db, owner);
                result["next"] = json!({"id":next,"title":n["epTitle"]});
            }
            db.docs["profiles"][sid]["tmdbId"].as_i64()
        };
        if let Some(n) = tmdb {
            let mut q = Query::from([
                ("tmdb_id".into(), n.to_string()),
                ("season".into(), v.season.to_string()),
                ("episode".into(), v.episode.to_string()),
            ]);
            if let Some(ms) =
                app.db.lock().unwrap().docs["meta"][&v.id]["meta"]["durationMs"].as_i64()
            {
                q.insert("duration_ms".into(), ms.to_string());
            }
            let key = format!("intro:{q:?}");
            let cached = {
                app.cache
                    .lock()
                    .unwrap()
                    .get(&key)
                    .filter(|(at, _)| now() - *at < 43200000)
                    .map(|(_, v)| v.clone())
            };
            let data = if let Some(v) = cached {
                v
            } else if let Ok(res) = app
                .http
                .get("https://api.theintrodb.org/v3/media")
                .query(&q)
                .timeout(Duration::from_secs(8))
                .send()
                .await
            {
                let data = res.json::<Value>().await.unwrap_or_default();
                app.cache.lock().unwrap().insert(key, (now(), data.clone()));
                data
            } else {
                Value::Null
            };
            for k in ["intro", "recap", "credits", "preview"] {
                if data[k].is_array() {
                    result[k] = json!(
                        rows(&data[k])
                            .map(|r| json!({"startMs":number(&r["start_ms"]),"endMs":r["end_ms"]}))
                            .collect::<Vec<_>>()
                    );
                }
            }
        }
    }
    ok(result)
}
async fn backfill(app: &App) {
    let items = {
        let db = app.db.lock().unwrap();
        entries(&db.docs["profiles"])
            .filter(|(k, v)| !k.starts_with('_') && v["tmdbId"].is_number())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<Vec<_>>()
    };
    for (id, p) in items {
        let mut changes = json!({});
        if p["color"].is_null()
            && let Some(c) = poster_color(app, &id).await
        {
            changes["color"] = json!(c);
        }
        if p["logoAt"].is_null() && p["logoManual"] != true {
            let kind = string(&p["mediaType"]);
            if let Ok(v) = fetch(
                app,
                &format!("/{kind}/{}/images", p["tmdbId"]),
                Query::from([(
                    "include_image_language".into(),
                    format!("{},en,null", language(app)),
                )]),
            )
            .await
            {
                changes["logoV"] = fetch_logo(app, &id, &v).await;
                changes["logoAt"] = json!(now());
            }
        }
        if p["certAt"].is_null()
            || (p["certification"].is_null() && now() - number(&p["certAt"]) > 60 * 86400000)
        {
            let kind = string(&p["mediaType"]);
            let k = if kind == "tv" {
                "content_ratings"
            } else {
                "release_dates"
            };
            if let Ok(v) = fetch(app, &format!("/{kind}/{}/{k}", p["tmdbId"]), Query::new()).await {
                let (c, cc) = cert(&json!({(k):v}), kind);
                changes["certification"] = json!(c);
                changes["certCountry"] = json!(cc);
                changes["certAt"] = json!(now());
            }
        }
        let imdb = string(&p["imdbId"]);
        if imdb
            .strip_prefix("tt")
            .is_some_and(|s| (5..=10).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
            && (p["oscarsAt"].is_null()
                || (number(&p["year"]) >= Local::now().year() as i64 - 1
                    && now() - number(&p["oscarsAt"]) > 30 * 86400000))
        {
            let query = format!(
                "SELECT DISTINCT ?award ?awardLabel WHERE {{ ?item wdt:P345 \"{imdb}\" . ?item wdt:P166 ?award . ?award wdt:P31/wdt:P279* wd:Q19020 . SERVICE wikibase:label {{ bd:serviceParam wikibase:language \"es,en\". }} }}"
            );
            if let Ok(res) = app
                .http
                .get("https://query.wikidata.org/sparql")
                .query(&[("query", query.as_str()), ("format", "json")])
                .timeout(Duration::from_secs(8))
                .send()
                .await
                && let Ok(v) = res.json::<Value>().await
                && v["results"]["bindings"].is_array()
            {
                let mut best = false;
                let mut labels = BTreeSet::new();
                for r in rows(&v["results"]["bindings"]) {
                    let label = string(&r["awardLabel"]["value"]);
                    if label.is_empty()
                        || label
                            .strip_prefix('Q')
                            .is_some_and(|v| v.parse::<u64>().is_ok())
                    {
                        continue;
                    }
                    best |= string(&r["award"]["value"]).ends_with("/Q102427");
                    labels.insert(label);
                }
                changes["oscars"] = json!({"categories":labels,"bestPicture":best});
                changes["oscarsAt"] = json!(now());
            }
        }
        if entries(&changes).next().is_some() {
            let mut db = app.db.lock().unwrap();
            if db.docs["profiles"][&id]["tmdbId"] == p["tmdbId"] {
                for (k, v) in entries(&changes) {
                    db.docs["profiles"][&id][k] = v.clone();
                }
                let _ = db.save("profiles");
                drop(db);
                app.notify("library");
            }
        }
    }
}
