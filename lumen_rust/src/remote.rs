use crate::{store::*, *};
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, atomic::{AtomicI64, Ordering}};
use std::time::Duration;
use futures_util::stream::SplitSink;
use tokio::sync::mpsc;
#[derive(Default)]
pub struct Hub {
    peers: BTreeMap<String, Peer>,
    rooms: BTreeMap<String, Room>,
    next_peer: u64,
    next_room: u64,
}
struct Peer {
    tx: mpsc::Sender<Value>,
    token: String,
    name: String,
    alias: Option<String>,
    state: Value,
    profile: Value,
}
impl Peer {
    fn label(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }
}
#[derive(Default)]
struct Room {
    key: String,
    host: String,
    video: String,
    title: String,
    host_only: bool,
    members: Vec<String>,
    buffer: BTreeMap<String, i64>,
    voice: HashSet<String>,
    muted: HashSet<String>,
    pending: HashSet<String>,
    start: i64,
    started: bool,
    wants_play: bool,
    playing: bool,
    pos: i64,
    at: i64,
    epoch: u64,
    seq: u64,
}
impl Room {
    fn update(&mut self, pos: Option<i64>) {
        let t = now();
        self.pos = pos
            .unwrap_or_else(|| {
                self.pos
                    .saturating_add(if self.playing { t - self.at } else { 0 })
            })
            .max(0);
        self.at = t;
        self.playing = self.started && self.wants_play && self.buffer.is_empty();
        self.seq += 1;
    }
    fn view(&self, peers: &BTreeMap<String, Peer>) -> Value {
        let members:Vec<_>=self.members.iter().filter_map(|id|{let p=peers.get(id)?;Some(json!({"id":id,"name":p.label(),"buffering":self.buffer.contains_key(id),"voice":self.voice.contains(id),"muted":self.muted.contains(id),"profile":p.profile}))}).collect();
        json!({"type":"party_state","room":self.key,"host":self.host,"hostName":peers.get(&self.host).map(Peer::label).unwrap_or(""),"control":if self.host_only{"host"}else{"all"},"videoId":self.video,"title":self.title,"playing":self.playing,"started":self.started,"posMs":self.pos,"at":self.at,"epoch":self.epoch,"seq":self.seq,"members":members})
    }
}
impl Hub {
    pub fn connected(&self) -> Vec<String> {
        self.peers.values().map(|p| p.token.clone()).collect()
    }
    pub fn alias(&mut self, token: &str, alias: Option<String>) {
        for p in self.peers.values_mut().filter(|p| p.token == token) {
            p.alias = alias.clone();
        }
        self.devices();
    }
    pub fn revoke(&mut self, token: &str) {
        let ids: Vec<_> = self
            .peers
            .iter()
            .filter(|(_, p)| p.token == token)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.drop_peer(&id);
        }
    }
    fn send(&self, id: &str, v: Value) {
        if let Some(p) = self.peers.get(id) {
            let _ = p.tx.try_send(v);
        }
    }
    pub fn broadcast(&self, v: Value) {
        for p in self.peers.values() {
            let _ = p.tx.try_send(v.clone());
        }
    }
    fn devices(&self) {
        let devices: Vec<_> = self
            .peers
            .iter()
            .map(|(id, p)| json!({"id":id,"name":p.label(),"state":p.state,"profile":p.profile}))
            .collect();
        self.broadcast(json!({"type":"devices","devices":devices}));
    }
    fn parties(&self) -> Value {
        json!({"type":"parties","parties":self.rooms.values().map(|r|r.view(&self.peers)).collect::<Vec<_>>()})
    }
    fn announce(&self, key: &str, by: Option<&str>) {
        if let Some(r) = self.rooms.get(key) {
            let mut state = r.view(&self.peers);
            if let Some(id) = by {
                state["by"] = json!(id);
            }
            for id in &r.members {
                self.send(id, state.clone());
            }
        }
        self.broadcast(self.parties());
    }
    fn leave(&mut self, key: &str, id: &str) {
        let Some(r) = self.rooms.get_mut(key) else {
            return;
        };
        if !r.members.iter().any(|m| m == id) {
            return;
        }
        r.members.retain(|m| m != id);
        r.buffer.remove(id);
        r.pending.remove(id);
        r.voice.remove(id);
        r.muted.remove(id);
        if let Some(host) = r.members.first() {
            if r.host == id {
                r.host = host.clone();
            }
            r.update(None);
        } else {
            self.rooms.remove(key);
        }
        self.announce(key, None);
    }
    fn leave_all(&mut self, id: &str) {
        let rooms: Vec<_> = self.rooms.keys().cloned().collect();
        for r in rooms {
            self.leave(&r, id);
        }
    }
    fn drop_peer(&mut self, id: &str) {
        if self.peers.remove(id).is_some() {
            self.leave_all(id);
            self.devices();
        }
    }
    pub fn sweep(&mut self) {
        let keys: Vec<_> = self.rooms.keys().cloned().collect();
        for key in keys {
            let r = self.rooms.get_mut(&key).unwrap();
            let old = r.buffer.len();
            r.buffer.retain(|_, t| now() - *t <= 25000);
            let stale = old != r.buffer.len();
            let gone = if now() - r.start > 30000 {
                std::mem::take(&mut r.pending)
            } else {
                HashSet::new()
            };
            if stale {
                r.update(None);
                self.announce(&key, None);
            }
            for id in gone {
                self.leave(&key, &id);
            }
        }
    }
    fn message(&mut self, id: &str, mut msg: Value) {
        let Some(peer) = self.peers.get(id) else {
            return;
        };
        let label = peer.label().to_owned();
        let kind = string(&msg["type"]);
        let key = string(&msg["room"]);
        let to = string(&msg["to"]).to_owned();
        match kind {
            "hello" => {
                if let Some(n) = msg["name"].as_str() {
                    self.peers.get_mut(id).unwrap().name = n.chars().take(60).collect();
                }
                self.devices();
                self.send(id, self.parties());
            }
            "who" => {
                self.peers.get_mut(id).unwrap().profile = msg["profile"].clone();
                self.devices();
                self.broadcast(self.parties());
            }
            "state" => {
                self.peers.get_mut(id).unwrap().state = msg["state"].clone();
                self.devices();
            }
            "command" => {
                msg["from"] = json!(id);
                msg["fromName"] = json!(label);
                self.send(&to, msg);
            }
            "ping" => self.send(id, json!({"type":"pong","t0":msg["t0"],"ts":now()})),
            "party_create" => {
                let video = string(&msg["videoId"]);
                if video.is_empty() {
                    return;
                }
                self.leave_all(id);
                self.next_room += 1;
                let key = format!("p{}", self.next_room);
                let started = msg["lobby"] != true;
                let play = started && msg["playing"] != false;
                let room = Room {
                    key: key.clone(),
                    host: id.into(),
                    video: video.into(),
                    title: string(&msg["title"]).into(),
                    host_only: msg["control"] == "host",
                    members: vec![id.into()],
                    started,
                    wants_play: play,
                    playing: play,
                    pos: number(&msg["posMs"]),
                    at: now(),
                    ..Default::default()
                };
                self.rooms.insert(key.clone(), room);
                self.announce(&key, Some(id));
            }
            "party_join" => {
                let Some(r) = self.rooms.get(key) else {
                    self.send(
                        id,
                        json!({"type":"party_end","room":key,"reason":"La sala ya no existe."}),
                    );
                    return;
                };
                if !r.members.iter().any(|m| m == id) {
                    self.leave_all(id);
                    self.rooms.get_mut(key).unwrap().members.push(id.into());
                }
                let r = self.rooms.get_mut(key).unwrap();
                r.pending.remove(id);
                if r.started {
                    r.buffer.insert(id.into(), now());
                }
                r.update(None);
                self.announce(key, Some(id));
            }
            "party_leave" => self.leave(key, id),
            _ => {
                let Some(r) = self
                    .rooms
                    .get_mut(key)
                    .filter(|r| r.members.iter().any(|m| m == id))
                else {
                    return;
                };
                let mut pos = None;
                match kind {
                    "party_invite" => {
                        if !r.members.contains(&to) {
                            let invite = json!({"type":kind,"room":key,"videoId":r.video,"title":r.title,"from":id,"fromName":label});
                            self.send(&to, invite);
                        }
                        return;
                    }
                    "party_start" if r.host == id && !r.started => {
                        r.started = true;
                        r.wants_play = true;
                        r.start = now();
                        r.voice.clear();
                        r.muted.clear();
                        r.pending = r.members.iter().cloned().collect();
                        for m in &r.members {
                            r.buffer.insert(m.clone(), r.start - 13000);
                        }
                        pos = Some(r.pos);
                    }
                    "party_buf" => {
                        if msg["buffering"] == true {
                            if r.buffer.insert(id.into(), now()).is_some() {
                                return;
                            }
                        } else if r.buffer.remove(id).is_none() {
                            return;
                        }
                    }
                    "party_set" if r.host == id => r.host_only = msg["control"] == "host",
                    "party_ctl" if r.started => {
                        if r.host_only && r.host != id {
                            let mut v = r.view(&self.peers);
                            v["denied"] = json!(true);
                            self.send(id, v);
                            return;
                        }
                        pos = msg["posMs"].as_i64();
                        match string(&msg["action"]) {
                            "play" => r.wants_play = true,
                            "pause" => r.wants_play = false,
                            "seek" => (),
                            "next" if !string(&msg["videoId"]).is_empty() => {
                                r.video = string(&msg["videoId"]).into();
                                r.title = string(&msg["title"]).into();
                                r.epoch += 1;
                                r.wants_play = true;
                                pos = Some(0);
                                for m in &r.members {
                                    r.buffer.insert(m.clone(), now());
                                }
                            }
                            _ => return,
                        }
                    }
                    "voice_join" if !r.started => {
                        let others: Vec<_> = r.voice.iter().filter(|p| *p != id).cloned().collect();
                        r.voice.insert(id.into());
                        r.muted.remove(id);
                        self.send(id, json!({"type":"voice_peers","room":key,"peers":others}));
                        self.announce(key, None);
                        return;
                    }
                    "voice_leave" => {
                        r.voice.remove(id);
                        r.muted.remove(id);
                        self.announce(key, None);
                        return;
                    }
                    "voice_mute" if r.voice.contains(id) => {
                        if msg["muted"] == true {
                            r.muted.insert(id.into());
                        } else {
                            r.muted.remove(id);
                        }
                        self.announce(key, None);
                        return;
                    }
                    "voice_signal" if r.voice.contains(id) && r.voice.contains(&to) => {
                        self.send(
                            &to,
                            json!({"type":"voice_signal","room":key,"from":id,"data":msg["data"]}),
                        );
                        return;
                    }
                    _ => return,
                }
                r.update(pos);
                self.announce(key, Some(id));
            }
        }
    }
}
fn record_hello(app: &App, token: &str, msg: &Value) -> bool {
    let mut db = app.db.lock().unwrap();
    let Some(old) = db.docs["tokens"][token].as_str().map(str::to_owned) else {
        return false;
    };
    if let Some(name) = msg["name"]
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 60 && *n != old)
    {
        db.docs["tokens"][token] = json!(name);
        if let Some(items) = db.docs["requests"]["items"].as_object_mut() {
            for item in items.values_mut() {
                if let Some(by) = item["by"].as_array_mut() {
                    for n in by.iter_mut() {
                        if *n == old {
                            *n = json!(name);
                        }
                    }
                    let mut seen = HashSet::new();
                    by.retain(|n| seen.insert(n.to_string()));
                }
            }
        }
        if let Err(e) = db.save("tokens").and_then(|_| db.save("requests")) {
            eprintln!("{e}");
        }
    }
    if let Some(version) = msg["version"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 40)
    {
        db.docs["device_info"][token] =
            json!({"version":version,"code":msg["code"].as_i64(),"seen":now()});
        if let Err(e) = db.save("device_info") {
            eprintln!("{e}");
        }
    }
    app.event("changed", json!("devices"));
    true
}
/// Writes outgoing messages and sends keep-alive pings on its own task, so a
/// slow or stalled socket can never block the reader (which is what detects
/// pongs). If nothing arrives from the client for 45 s, or a write stalls for
/// more than 10 s, the connection is closed.
async fn write_loop(
    mut send: SplitSink<WebSocket, Message>,
    mut rx: mpsc::Receiver<Value>,
    last_seen: Arc<AtomicI64>,
) {
    let limit = Duration::from_secs(10);
    let mut heartbeat = tokio::time::interval(Duration::from_secs(15));
    heartbeat.tick().await;
    loop {
        tokio::select! {
            outgoing = rx.recv() => {
                let Some(value) = outgoing else { break };
                let frame = Message::Text(value.to_string().into());
                match tokio::time::timeout(limit, send.send(frame)).await {
                    Ok(Ok(())) => {}
                    _ => break,
                }
            }
            _ = heartbeat.tick() => {
                if now() - last_seen.load(Ordering::Relaxed) > 45_000 {
                    break;
                }
                match tokio::time::timeout(limit, send.send(Message::Ping(Default::default()))).await {
                    Ok(Ok(())) => {}
                    _ => break,
                }
            }
        }
    }
}
pub async fn session(app: Shared, socket: WebSocket, token: String) {
    let (tx, rx) = mpsc::channel(256);
    let id = {
        let db = app.db.lock().unwrap();
        if db.docs["tokens"].get(&token).is_none() {
            return;
        }
        let mut hub = app.hub.lock().unwrap();
        hub.next_peer += 1;
        let id = format!("d{}", hub.next_peer);
        hub.peers.insert(
            id.clone(),
            Peer {
                tx,
                token: token.clone(),
                name: "Dispositivo".into(),
                alias: db.docs["device_names"][&token].as_str().map(str::to_owned),
                state: Value::Null,
                profile: Value::Null,
            },
        );
        hub.send(&id, json!({"type":"welcome","id":id}));
        id
    };
    app.event("changed", json!("devices"));
    let (send, mut recv) = socket.split();
    let last_seen = Arc::new(AtomicI64::new(now()));
    let mut writer = tokio::spawn(write_loop(send, rx, last_seen.clone()));
    loop {
        tokio::select! {
            _ = &mut writer => break,
            incoming = recv.next() => {
                let Some(Ok(frame)) = incoming else { break };
                // Any inbound frame (text, pong, ping) proves the link is alive.
                last_seen.store(now(), Ordering::Relaxed);
                match frame {
                    Message::Text(text) => {
                        if let Ok(msg) = serde_json::from_str::<Value>(&text) {
                            if msg["type"] == "hello" {
                                // Disk writes (fsync) must not run on the async runtime.
                                let (a, t, m) = (app.clone(), token.clone(), msg.clone());
                                let known = tokio::task::spawn_blocking(move || record_hello(&a, &t, &m))
                                    .await
                                    .unwrap_or(false);
                                if !known {
                                    break;
                                }
                            }
                            app.hub.lock().unwrap().message(&id, msg);
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        }
    }
    writer.abort();
    app.hub.lock().unwrap().drop_peer(&id);
    app.event("changed", json!("devices"));
}
