use crate::{Error, assets, catalog, err, images, missing, store};
use serde_json::{Value, json};
use std::{collections::HashSet, fs, path::Path};

fn referenced(book: &Value) -> HashSet<&str> {
    book["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["id"].as_str())
        .chain(
            ["poster", "backdrop"]
                .into_iter()
                .filter_map(|k| book[k].as_str()),
        )
        .collect()
}

/// Stage every new asset on the data volume. Readers switch to the new book
/// only when its complete manifest has been published.
pub fn save(data: &Path, input: &Value) -> Result<Value, Error> {
    let title = store::string(&input["title"]).trim();
    let tracks = input["tracks"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| err(400, "Añade al menos un capítulo"))?;
    if title.is_empty() {
        return Err(err(400, "Falta el título del audiolibro"));
    }
    let root = data.join("audiobooks");
    let previous = if let Some(id) = input["id"].as_str() {
        let b = assets::books(&root)
            .into_iter()
            .find(|b| b["id"] == id)
            .ok_or_else(missing)?;
        if b["revision"] != input["revision"] {
            return Err(err(
                409,
                "Otra edición cambió el libro. Actualiza su ficha.",
            ));
        }
        b
    } else {
        Value::Null
    };
    let id = previous["id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{:032x}", rand::random::<u128>()));
    let target = root.join(&id);
    let stage = tempfile::tempdir_in(data)?;
    let mut book = json!({"id":id,"title":title,"revision":store::number(&previous["revision"])+1});
    for k in ["author", "narrator", "description"] {
        book[k] = json!(store::string(&input[k]).trim());
    }
    for k in ["poster", "backdrop"] {
        book[k] = match input.get(k) {
            None => previous[k].clone(),
            Some(Value::Null) => Value::Null,
            Some(path) => {
                let name = format!("{:032x}.jpg", rand::random::<u128>());
                images::artwork(
                    Path::new(store::string(path)),
                    &stage.path().join(&name),
                    k == "backdrop",
                )?;
                json!(name)
            }
        };
    }
    let mut updated = Vec::new();
    for t in tracks {
        let title = store::string(&t["title"]).trim();
        if title.is_empty() {
            return Err(err(400, "Falta el título de un capítulo"));
        }
        let name = if let Some(path) = t["path"].as_str() {
            let src = Path::new(path);
            if !catalog::mime(src).is_some_and(|m| m.starts_with("audio/")) {
                return Err(err(400, "Archivo de audio no admitido"));
            }
            let name = format!(
                "{:032x}.{}",
                rand::random::<u128>(),
                catalog::extension(src)
            );
            fs::copy(src, stage.path().join(&name))?;
            name
        } else {
            previous["tracks"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|v| v["id"] == t["id"])
                .and_then(|v| v["id"].as_str())
                .ok_or_else(missing)?
                .to_owned()
        };
        updated.push(json!({"id":name,"title":title}));
    }
    book["tracks"] = json!(updated);
    if previous.is_null() {
        store::atomic(&stage.path().join("book.json"), book.to_string().as_bytes())?;
        fs::rename(stage.path(), target)?;
    } else {
        let mut installed = Vec::new();
        let publish = (|| -> std::io::Result<()> {
            for entry in stage.path().read_dir()? {
                let entry = entry?;
                let dest = target.join(entry.file_name());
                fs::rename(entry.path(), &dest)?;
                installed.push(dest);
            }
            store::atomic(&target.join("book.json"), book.to_string().as_bytes())
        })();
        if let Err(e) = publish {
            for path in installed {
                let _ = fs::remove_file(path);
            }
            return Err(e.into());
        }
        let keep = referenced(&book);
        for obsolete in referenced(&previous).difference(&keep) {
            let _ = fs::remove_file(target.join(obsolete));
        }
    }
    Ok(book)
}
