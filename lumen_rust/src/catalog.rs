use crate::store::*;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use walkdir::WalkDir;

pub fn extension(p: &Path) -> String {
    p.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase()
}
pub fn stem(p: &Path) -> String {
    p.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
pub fn mime(p: &Path) -> Option<&'static str> {
    Some(match extension(p).as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "webm" => "video/webm",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "m4a" | "m4b" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => return None,
    })
}
#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub path: PathBuf,
    pub id: String,
    pub title: String,
    pub size: u64,
    pub mtime: i64,
    pub added: i64,
    pub series: Option<String>,
    pub season: i64,
    pub episode: i64,
    pub ep_title: String,
}
#[derive(Clone, Default, PartialEq)]
pub struct Show {
    pub name: String,
    pub year: Option<i64>,
    pub episodes: Vec<String>,
}
#[derive(Default, PartialEq)]
pub struct Catalog {
    pub videos: BTreeMap<String, Video>,
    pub shows: BTreeMap<String, Show>,
}
macro_rules! pattern {
    ($name:ident,$p:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap());
    };
}
pattern!(
    SEASON,
    r"(?i)^(?:(?:season|temporada|temp|s)[\s._-]*(\d{1,2})|(\d{1,2})\s*[ªa]?\s*temporada)(?:[\s(\[._-].*)?$"
);
pattern!(
    SPECIAL,
    r"(?i)^(?:specials?|especiales|extras?|featurettes?)$"
);
pattern!(
    EXPLICIT,
    r"(?i)\b(?:s(\d{1,2})[ ._-]?e(\d{1,3})(?:[ ._-]?e\d{1,3})*|(\d{1,2})x(\d{2,3})|(?:temporada|temp|season)\s*(\d{1,2})\s*[,.\-]?\s*(?:cap[ií]tulo|cap|episodio|episode|ep)\s*\.?\s*(\d{1,3}))\b"
);
pattern!(
    CAP,
    r"(?i)\b(cap[ií]tulo|cap|episodio|episode|ep)\s*\.?\s*(\d{1,3})\b"
);
pattern!(NUMBER, r"^\s*(\d{1,3})(?:[\s.-]|$)");
pattern!(YEAR, r"[\(\s]((?:19|20)\d{2})");
pattern!(BRACKETS, r"\[[^\]]*\]");
pattern!(EP_NOTES, r"\[[^\]]*\]|\([^)]*\)");
pattern!(
    SEASON_IN_NAME,
    r"(?i)\b(?:s|season\s*|temporada\s*|temp\s*)(\d{1,2})\b"
);
pattern!(
    SHOW_SUFFIX,
    r"(?i)\b(?:s\d{1,2}(?:e\d{1,3})?|season\s*\d+|temporada\s*\d+|temp\s*\d+)\b.*$"
);
pattern!(
    TAGS,
    r"(?i)\b(?:2160p|1080p|720p|480p|4k|uhd|bluray|blu-ray|brrip|bdrip|webrip|web-dl|webdl|hdrip|dvdrip|x264|x265|h264|h265|hevc|hdr|remux|latino|castellano|dual|multi)\b"
);

/// ¿Es el nombre de una carpeta de temporada ("Temporada 02", "Season 1", "S01", "Especiales"...)?
/// Es la misma regla con la que el escaneo separa la carpeta de la serie de la de su temporada.
pub fn is_season_dir(name: &str) -> bool {
    SEASON.is_match(name) || SPECIAL.is_match(name)
}

/// Existing series IDs hash the *parsed* title and year. A year used as a
/// title ("1923") must survive, and "[release group]" is never part of the key.
pub fn clean(raw: &str) -> (String, Option<i64>) {
    let normalized = raw.replace(['.', '_'], " ");
    let s = BRACKETS.replace_all(&normalized, " ");
    let date = YEAR
        .captures_iter(&s)
        .filter_map(|m| {
            let whole = m.get(0)?;
            let after = s[whole.end()..].chars().next();
            (whole.start() > 0 && after.is_none_or(|c| c == ')' || c.is_whitespace()))
                .then(|| (whole.start(), m[1].parse::<i64>().ok()))
        })
        .last();
    let (end, year) = date.unwrap_or_else(|| {
        (
            TAGS.find(&s)
                .filter(|m| m.start() > 0)
                .map_or(s.len(), |m| m.start()),
            None,
        )
    });
    let title = s[..end]
        .replace(['(', ')', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (title, year)
}
fn classify(root: &Path, v: &mut Video) -> Option<(String, String, Option<i64>)> {
    let name = v.title.replace(['.', '_'], " ");
    let dirs = v.path.strip_prefix(root).ok()?.parent()?;
    let mut season = None;
    let mut folder = None;
    for d in dirs.components().rev() {
        let s = d.as_os_str().to_string_lossy();
        if let Some(c) = SEASON.captures(&s) {
            season = season.or_else(|| c.get(1).or(c.get(2))?.as_str().parse().ok());
        } else if SPECIAL.is_match(&s) {
            season.get_or_insert(0);
        } else if folder.is_none() {
            folder = Some(s.into_owned());
        }
    }
    if season.is_none() {
        season = dirs.components().rev().find_map(|d| {
            let part = d.as_os_str().to_string_lossy().replace(['.', '_'], " ");
            SEASON_IN_NAME
                .captures(&part)
                .and_then(|m| m[1].parse().ok())
        });
    }
    let marker = if let Some(c) = EXPLICIT.captures(&name) {
        let mut n = c
            .iter()
            .skip(1)
            .flatten()
            .filter_map(|m| m.as_str().parse::<i64>().ok());
        Some((n.next()?, n.next()?, c.get(0)?))
    } else if let Some(c) = CAP.captures(&name).filter(|c| {
        season.is_some() || (folder.is_some() && c[1].to_lowercase().starts_with("cap"))
    }) {
        Some((season.unwrap_or(1), c[2].parse().ok()?, c.get(0)?))
    } else if let Some(c) = NUMBER.captures(&name).filter(|_| season.is_some()) {
        Some((season?, c[1].parse().ok()?, c.get(0)?))
    } else {
        None
    };
    let raw = folder
        .as_deref()
        .or_else(|| marker.map(|(_, _, m)| &name[..m.start()]))?;
    let (title, year) = clean(raw);
    let show = SHOW_SUFFIX.replace(&title, "").trim().to_owned();
    if show.is_empty() {
        return None;
    }
    v.season = season.unwrap_or(1);
    if let Some((s, e, m)) = marker {
        v.season = s;
        v.episode = e;
        let tail = EP_NOTES.replace_all(&name[m.end()..], " ");
        let end = TAGS.find(&tail).map_or(tail.len(), |x| x.start());
        v.ep_title = tail[..end]
            .trim_matches(|c: char| c.is_whitespace() || "-:.".contains(c))
            .to_owned();
    } else {
        v.ep_title = name;
    }
    let norm = show
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>();
    let key = format!(
        "show:{norm}{}",
        year.map(|y| format!("_{y}")).unwrap_or_default()
    );
    Some((id(&key), show, year))
}
impl Catalog {
    pub fn scan(root: &Path, data: &Path) -> std::io::Result<Self> {
        let mut cat = Self::default();
        let mut groups: BTreeMap<String, (Show, Vec<(String, bool)>)> = BTreeMap::new();
        for entry in WalkDir::new(root)
            .into_iter()
            .filter_entry(|e| e.path() != data)
        {
            let e = entry?;
            if !e.file_type().is_file() || !mime(e.path()).is_some_and(|m| m.starts_with("video/"))
            {
                continue;
            }
            let st = e.metadata()?;
            let path = e.into_path();
            let key = id(&path.to_string_lossy());
            let mtime = millis(st.modified()?);
            let mut v = Video {
                title: stem(&path),
                path,
                id: key.clone(),
                size: st.len(),
                mtime,
                added: mtime.max(st.created().map(millis).unwrap_or(0)).min(now()),
                series: None,
                season: 1,
                episode: -1,
                ep_title: String::new(),
            };
            if let Some((sid, name, year)) = classify(root, &mut v) {
                groups
                    .entry(sid)
                    .or_insert_with(|| {
                        (
                            Show {
                                name,
                                year,
                                ..Show::default()
                            },
                            vec![],
                        )
                    })
                    .1
                    .push((key.clone(), v.episode >= 0));
            }
            cat.videos.insert(key, v);
        }
        for (sid, (mut show, mut group)) in groups {
            if group.len() == 1 && !group[0].1 {
                continue;
            }
            group.sort_by_key(|(id, _)| cat.videos[id].path.clone());
            let mut last = BTreeMap::<i64, i64>::new();
            for (id, explicit) in &group {
                if *explicit {
                    let v = &cat.videos[id];
                    let n = last.entry(v.season).or_default();
                    *n = (*n).max(v.episode);
                }
            }
            for (id, explicit) in group {
                let v = cat.videos.get_mut(&id).unwrap();
                if !explicit {
                    let n = last.entry(v.season).or_default();
                    *n += 1;
                    v.episode = *n;
                }
                v.series = Some(sid.clone());
                show.episodes.push(id);
            }
            show.episodes.sort_by_key(|id| {
                let v = &cat.videos[id];
                (v.season, v.episode, v.path.clone())
            });
            cat.shows.insert(sid, show);
        }
        Ok(cat)
    }
    pub fn index(&mut self, db: &mut Store) -> std::io::Result<()> {
        let mut added = false;
        for (id, v) in &mut self.videos {
            if let Some(n) = db.docs["added"][id].as_i64() {
                v.added = n;
            } else {
                db.docs["added"][id] = json!(v.added);
                added = true;
            }
        }
        if added {
            db.save("added")?;
        }
        let mut dirty = false;
        for (sid, s) in &self.shows {
            let first = s
                .episodes
                .iter()
                .map(|i| self.videos[i].added)
                .min()
                .unwrap();
            if db.docs["news"]["anchors"][sid]
                .as_i64()
                .is_none_or(|old| first < old)
            {
                db.docs["news"]["anchors"][sid] = json!(first);
                dirty = true;
            }
        }
        if dirty {
            db.save("news")?;
        }
        for key in ["progress", "watched"] {
            let mut moves = vec![];
            for (user, map) in entries(&db.docs[key]) {
                for (old, value) in entries(map) {
                    if self.videos.contains_key(old) {
                        continue;
                    }
                    let meta = &db.docs["meta"][old];
                    let mut found = self.videos.values().filter(|v| {
                        Some(v.size) == meta["size"].as_u64()
                            && Some(v.mtime) == meta["mtime"].as_i64()
                    });
                    if let Some(v) = found.next()
                        && found.next().is_none()
                        && map.get(&v.id).is_none()
                    {
                        moves.push((user.clone(), old.clone(), v.id.clone(), value.clone()));
                    }
                }
            }
            if !moves.is_empty() {
                for (user, old, new, val) in moves {
                    let map = &mut db.docs[key][user];
                    remove(map, &old);
                    map[new] = val;
                }
                db.save(key)?;
            }
        }
        Ok(())
    }
    pub fn item(&self, v: &Video, db: &Store, owner: &str) -> Value {
        let id = &v.id;
        let sp = &db.docs["profiles"][v.series.as_deref().unwrap_or("")];
        let mut p = &db.docs["profiles"][id];
        if v.series.is_some() && p["tmdbId"].is_number() {
            p = &Value::Null;
        }
        let meta = &db.docs["meta"][id]["meta"];
        let mut title = p["title"].as_str().unwrap_or(&v.title).to_owned();
        let mut show = None;
        let mut ep = None;
        if let Some(sid) = &v.series {
            let n = sp["title"].as_str().unwrap_or(&self.shows[sid].name);
            show = Some(n);
            let et = p["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| (!v.ep_title.is_empty()).then_some(v.ep_title.as_str()))
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    format!(
                        "{} {}",
                        if v.season == 0 {
                            "Especial"
                        } else {
                            "Episodio"
                        },
                        v.episode
                    )
                });
            title = format!("{n} · T{}E{:02} · {et}", v.season, v.episode);
            ep = Some(et);
        }
        let mut out = json!({"id":id,"title":title,"size":v.size,"addedMs":v.added,"isShow":false,"positionMs":number(&db.docs["progress"][owner][id]),"watchedMs":number(&db.docs["watched"][owner][id]),"showId":v.series,"show":show,"epTitle":ep,"matched":(if v.series.is_some(){sp}else{p})["tmdbId"].is_number(),"tmdbId":if v.series.is_none()&&p["mediaType"]=="movie"{p["tmdbId"].clone()}else{Value::Null},"season":v.series.as_ref().map(|_|v.season),"episode":v.series.as_ref().map(|_|v.episode),"stillV":number(&p["stillV"])});
        for k in ["posterV", "backdropV", "logoV"] {
            out[k] = json!(p[k].as_i64().or(sp[k].as_i64()).unwrap_or(0));
        }
        out["color"] = p.get("color").filter(|c| c.is_string()).or(sp.get("color")).cloned().unwrap_or(Value::Null);
        out["genres"] = p
            .get("genres")
            .or(sp.get("genres"))
            .cloned()
            .unwrap_or(json!([]));
        for k in ["year", "rating", "overview"] {
            out[k] = p[k].clone();
        }
        for k in ["durationMs", "width", "height", "vcodec", "acodec"] {
            out[k] = meta[k].clone();
        }
        out
    }
    pub fn episodes(&self, s: &Show, db: &Store, owner: &str) -> Vec<Value> {
        s.episodes
            .iter()
            .map(|id| self.item(&self.videos[id], db, owner))
            .collect()
    }
    pub fn show(&self, id: &str, s: &Show, db: &Store, owner: &str) -> Value {
        let p = &db.docs["profiles"][id];
        let eps = self.episodes(s, db, owner);
        let mut main: Vec<&Value> = eps.iter().filter(|v| v["season"] != 0).collect();
        if main.is_empty() {
            main = eps.iter().collect();
        }
        let last = main
            .iter()
            .enumerate()
            .filter(|(_, v)| fraction(v) > 0.)
            .max_by_key(|(_, v)| number(&v["watchedMs"]));
        let (idx, watch, active) = match last {
            None => (0, 0, false),
            Some((i, v)) => {
                let j = if fraction(v) < 0.95 { i } else { i + 1 };
                (j % main.len(), number(&v["watchedMs"]), j < main.len())
            }
        };
        let next = main[idx];
        json!({"id":id,"name":p["title"].as_str().unwrap_or(&s.name),"episodes":eps.len(),"seasons":eps.iter().map(|v|number(&v["season"])).collect::<HashSet<_>>().len(),"year":p["year"].as_i64().or(s.year),"rating":p["rating"],"overview":p["overview"],"genres":p.get("genres").cloned().unwrap_or(json!([])),"posterV":number(&p["posterV"]),"backdropV":number(&p["backdropV"]),"logoV":number(&p["logoV"]),"color":p["color"],"addedMs":eps.iter().map(|v|number(&v["addedMs"])).max(),"matched":p["tmdbId"].is_number(),"nextId":next["id"],"inProgress":active,"watchedMs":watch,"nextPositionMs":if fraction(next)<0.95{number(&next["positionMs"])}else{0},"nextDurationMs":next["durationMs"],"nextSeason":next["season"],"nextEpisode":next["episode"]})
    }
    pub fn card(&self, id: &str, db: &Store, owner: &str) -> Option<Value> {
        if let Some(v) = self.videos.get(id) {
            return Some(self.item(v, db, owner));
        }
        let mut card = self.show(id, self.shows.get(id)?, db, owner);
        card["title"] = card["name"].clone();
        card["show"] = card["name"].clone();
        card["size"] = json!(0);
        card["isShow"] = json!(true);
        Some(card)
    }
}
pub fn fraction(v: &Value) -> f64 {
    let pos = number(&v["positionMs"]);
    let dur = number(&v["durationMs"]);
    if pos <= 0 {
        0.
    } else if dur > 0 {
        pos as f64 / dur as f64
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn season_folders_are_told_apart_from_show_folders() {
        for name in ["Temporada 02", "Season 1", "S01", "2ª Temporada", "Especiales"] {
            assert!(is_season_dir(name), "{name}");
        }
        for name in ["Dark (2017)", "Extras Show", "1923 (2022)"] {
            assert!(!is_season_dir(name), "{name}");
        }
    }

    #[test]
    fn dates_and_release_groups_preserve_the_title() {
        assert_eq!(clean("1923"), ("1923".to_owned(), None));
        assert_eq!(clean("1923 (2022)"), ("1923".to_owned(), Some(2022)));
        assert_eq!(
            clean("[group] Dune.Part.Two.2024.2160p"),
            ("Dune Part Two".to_owned(), Some(2024))
        );
    }

    #[test]
    fn series_keep_their_keys_and_episode_numbers() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        for file in [
            "1923 (2022)/Temporada 01/02 - Otra.mp4",
            "Legacy.Show.S02.1080p/03 - Tres.mp4",
        ] {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(path, [])?;
        }
        let catalog = Catalog::scan(root.path(), &root.path().join("data"))?;
        for (key, season, episode) in [("show:1923_2022", 1, 2), ("show:legacyshow", 2, 3)] {
            let show = &catalog.shows[&id(key)];
            let video = &catalog.videos[&show.episodes[0]];
            assert_eq!((video.season, video.episode), (season, episode));
        }
        Ok(())
    }
}
