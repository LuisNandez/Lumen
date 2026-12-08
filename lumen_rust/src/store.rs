use rand::{Rng, rngs::OsRng};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn millis(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}
pub fn now() -> i64 {
    millis(SystemTime::now())
}
pub fn id(s: &str) -> String {
    format!("{:x}", Sha1::digest(s.as_bytes()))[..12].to_owned()
}
pub fn pin() -> String {
    OsRng.gen_range(100000..1000000).to_string()
}
pub fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}
pub fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
pub fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}
pub fn remove(v: &mut Value, key: &str) {
    if let Some(m) = v.as_object_mut() {
        m.remove(key);
    }
}
pub fn atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
pub struct Store {
    pub dir: PathBuf,
    pub docs: Value,
    pub pin: String,
    pub failures: u8,
    pub locks: HashMap<String, (u8, i64)>,
    pub timestamps: HashMap<String, i64>,
}
impl Store {
    pub fn load(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let mut docs = json!({});
        for key in [
            "tokens",
            "device_names",
            "device_info",
            "users",
            "device_profiles",
            "profiles",
            "requests",
            "progress",
            "watched",
            "news",
            "added",
            "meta",
            "upcoming",
            "comments",
        ] {
            docs[key] = match fs::read(dir.join(format!("{key}.json"))) {
                Ok(bytes) => {
                    let val: Value = serde_json::from_slice(&bytes).map_err(|e| {
                        io::Error::new(io::ErrorKind::InvalidData, format!("{key}.json: {e}"))
                    })?;
                    if !val.is_object() {
                        return Err(io::Error::other(format!(
                            "{key}.json: se esperaba un objeto"
                        )));
                    }
                    val
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
                Err(e) => return Err(e),
            };
        }
        let mut db = Self {
            dir,
            docs,
            pin: pin(),
            failures: 0,
            locks: HashMap::new(),
            timestamps: HashMap::new(),
        };
        // comments.json anterior (solo "Próximamente"): se pasa a claves "ámbito:clave",
        // guardando antes una copia del original.
        if crate::comments::migrate(&mut db.docs["comments"]) {
            let backup = db.dir.join("comments.json.v1.bak");
            if !backup.exists() {
                fs::copy(db.dir.join("comments.json"), backup)?;
            }
            db.save("comments")?;
        }
        if !db.docs["news"]["baselineMs"].is_i64() {
            db.docs["news"]["baselineMs"] = json!(now());
            db.save("news")?;
        }
        Ok(db)
    }
    pub fn save(&self, key: &str) -> io::Result<()> {
        atomic(
            &self.dir.join(format!("{key}.json")),
            &serde_json::to_vec(&self.docs[key])?,
        )
    }
    pub fn user(&self, token: &str) -> &Value {
        let key = string(&self.docs["device_profiles"][id(token)]);
        &self.docs["users"]["users"][key]
    }
    pub fn owner(&self, token: &str) -> Option<String> {
        self.user(token)["username"]
            .as_str()
            .map(|n| format!("u:{}", n.to_lowercase()))
    }
    pub fn rotate(&mut self) {
        self.failures = 0;
        self.pin = pin();
        println!("PIN de emparejamiento: {}", self.pin);
    }
}
