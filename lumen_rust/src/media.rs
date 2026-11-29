use crate::{
    catalog::{Video, extension, stem},
    store::*,
    *,
};
use axum::body::Body;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    process::Command,
};
use tokio_util::io::ReaderStream;

pub async fn file(path: &Path, mime: &str, range: Option<&str>) -> Api {
    let mut file = tokio::fs::File::open(path).await.map_err(|_| missing())?;
    let size = file.metadata().await?.len();
    let mut response = Response::builder()
        .header("accept-ranges", "bytes")
        .header("content-type", mime);
    let mut length = size;
    if let Some(header) = range {
        let fail = || response_range_error(size);
        let (left, right) = header
            .trim()
            .strip_prefix("bytes=")
            .and_then(|r| r.split_once('-'))
            .ok_or_else(fail)?;
        let (start, end) = if left.is_empty() {
            let suffix = right.parse::<u64>().map_err(|_| fail())?;
            (size.saturating_sub(suffix), size.saturating_sub(1))
        } else {
            let start = left.parse::<u64>().map_err(|_| fail())?;
            let end = if right.is_empty() {
                size.saturating_sub(1)
            } else {
                right
                    .parse::<u64>()
                    .map_err(|_| fail())?
                    .min(size.saturating_sub(1))
            };
            (start, end)
        };
        if start >= size || end < start {
            return Err(fail());
        }
        file.seek(SeekFrom::Start(start)).await?;
        length = end - start + 1;
        response = response
            .status(206)
            .header("content-range", format!("bytes {start}-{end}/{size}"));
    }
    Ok(response
        .header("content-length", length)
        .body(Body::from_stream(ReaderStream::new(file.take(length))))
        .unwrap())
}
fn response_range_error(size: u64) -> Error {
    Error::header(
        416,
        "Rango no disponible",
        "content-range",
        format!("bytes */{size}"),
    )
}
pub fn tool(name: &str) -> PathBuf {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    for dir in [
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned)),
        std::env::current_dir().ok(),
    ]
    .into_iter()
    .flatten()
    {
        let path = dir.join(&exe);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from(exe)
}
pub fn command(name: &str) -> Command {
    let cmd = Command::new(tool(name));
    #[cfg(windows)]
    let cmd = {
        let mut cmd = cmd;
        cmd.creation_flags(0x08000000);
        cmd
    };
    cmd
}
pub async fn probe(path: &Path) -> Option<Value> {
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        command("ffprobe")
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(path)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let streams = v["streams"].as_array()?;
    let video = streams.iter().find(|s| s["codec_type"] == "video");
    let tracks = |kind: &str| -> Vec<Value> {
        streams.iter().filter(|s|s["codec_type"]==kind).map(|s|{let tag=|key:&str|entries(&s["tags"]).find(|(k,_)|k.eq_ignore_ascii_case(key)).map(|(_,v)|v);json!({"codec":s["codec_name"],"lang":tag("language"),"title":tag("title"),"ch":s["channels"]})}).collect()
    };
    let audio = tracks("audio");
    Some(
        json!({"durationMs":v["format"]["duration"].as_str().and_then(|x|x.parse::<f64>().ok()).map(|d|(d*1000.).round() as i64),"width":video.map(|s|&s["width"]),"height":video.map(|s|&s["height"]),"vcodec":video.map(|s|&s["codec_name"]),"acodec":audio.first().map(|s|&s["codec"]),"audio":audio,"subs":tracks("subtitle")}),
    )
}
fn sidecars(v: &Video) -> Vec<PathBuf> {
    let base = v.title.to_lowercase();
    let mut found = vec![];
    if let Some(parent) = v.path.parent()
        && let Ok(dir) = parent.read_dir()
    {
        for e in dir.flatten() {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_file())
                && matches!(extension(&path).as_str(), "srt" | "vtt" | "ass" | "ssa")
                && stem(&path).to_lowercase().starts_with(&base)
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}
pub fn tracks(v: &Video, meta: &Value) -> (Vec<Value>, Vec<Value>) {
    fn label(t: &Value, i: usize) -> String {
        let mut labels = vec![];
        for s in [
            string(&t["title"]).to_owned(),
            string(&t["lang"]).to_uppercase(),
            string(&t["codec"]).to_owned(),
            t["ch"]
                .as_i64()
                .map(|n| format!("{n}ch"))
                .unwrap_or_default(),
        ] {
            if !s.is_empty() {
                labels.push(s);
            }
        }
        if labels.is_empty() {
            format!("Pista {}", i + 1)
        } else {
            labels.join(" · ")
        }
    }
    let audio = rows(&meta["audio"])
        .enumerate()
        .map(|(i, t)| json!({"id":i.to_string(),"label":label(t,i),"external":false,"text":true}))
        .collect();
    let mut subs:Vec<Value>=rows(&meta["subs"]).enumerate().map(|(i,t)|json!({"id":format!("e{i}.srt"),"label":format!("Incrustado: {}",label(t,i)),"external":false,"text":matches!(string(&t["codec"]),"subrip"|"srt"|"ass"|"ssa"|"webvtt"|"mov_text"|"text")})).collect();
    for (i, path) in sidecars(v).iter().enumerate() {
        let name = stem(path);
        let suffix = name
            .get(v.title.len()..)
            .unwrap_or("")
            .trim_start_matches(['.', ' ', '_', '-']);
        let ext = extension(path);
        let tag = if suffix.is_empty() {
            ext.to_uppercase()
        } else {
            suffix.to_string()
        };
        subs.push(json!({"id":format!("x{i}.{ext}"),"label":format!("Externo: {tag}"),"external":true,"text":true}));
    }
    (audio, subs)
}
async fn ffmpeg(args: &[&str], path: &Path, rest: &[&str], target: &Path) -> Result<(), Error> {
    let out = tokio::time::timeout(
        Duration::from_secs(60),
        command("ffmpeg")
            .args(["-y", "-nostdin", "-v", "error"])
            .args(args)
            .arg("-i")
            .arg(path)
            .args(rest)
            .arg(target)
            .kill_on_drop(true)
            .stdout(Stdio::null())
            .output(),
    )
    .await
    .map_err(|_| err(504, "FFmpeg tardó demasiado"))?
    .map_err(|_| err(501, "FFmpeg no disponible"))?;
    if !out.status.success() {
        return Err(err(504, "FFmpeg no pudo procesar el archivo"));
    }
    Ok(())
}
pub async fn thumbnail(app: &App, v: &Video, dur: i64) -> Api {
    for ext in ["jpg", "png"] {
        let p = app.data.join("thumbs").join(format!("{}.{ext}", v.id));
        if p.is_file() {
            return file(
                &p,
                if ext == "jpg" {
                    "image/jpeg"
                } else {
                    "image/png"
                },
                None,
            )
            .await;
        }
    }
    let _permit = app.encoders.acquire().await.unwrap();
    let dir = app.data.join("thumbs");
    let tmp = tempfile::Builder::new()
        .suffix(".jpg")
        .tempfile_in(&dir)?
        .into_temp_path();
    let seek = (dur as f64 / 10000.).clamp(0., 120.).to_string();
    if ffmpeg(
        &["-ss", &seek],
        &v.path,
        &["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "4"],
        &tmp,
    )
    .await
    .is_err()
        || tmp.metadata()?.len() == 0
    {
        ffmpeg(
            &[],
            &v.path,
            &["-frames:v", "1", "-vf", "scale=480:-2"],
            &tmp,
        )
        .await
        .map_err(|_| missing())?;
    }
    let p = dir.join(format!("{}.jpg", v.id));
    tmp.persist(&p).map_err(|e| e.error)?;
    file(&p, "image/jpeg", None).await
}
pub async fn subtitle(app: &App, v: &Video, name: &str) -> Api {
    let key = name.split('.').next().unwrap_or("");
    let n = key
        .get(1..)
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or_else(missing)?;
    let p = if key.starts_with('x') {
        sidecars(v).get(n).cloned().ok_or_else(missing)?
    } else if key.starts_with('e') {
        let dir = app.data.join("subs");
        let path = dir.join(format!("{}_{n}.srt", v.id));
        if !path.is_file() {
            let _permit = app.encoders.acquire().await.unwrap();
            let tmp = tempfile::Builder::new()
                .suffix(".srt")
                .tempfile_in(dir)?
                .into_temp_path();
            ffmpeg(
                &[],
                &v.path,
                &["-map", &format!("0:s:{n}"), "-c:s", "srt"],
                &tmp,
            )
            .await
            .map_err(|_| missing())?;
            tmp.persist(&path).map_err(|e| e.error)?;
        }
        path
    } else {
        return Err(missing());
    };
    let bytes = tokio::fs::read(p).await?;
    let s = std::str::from_utf8(&bytes)
        .map(str::to_owned)
        .unwrap_or_else(|_| bytes.into_iter().map(char::from).collect());
    Ok(s.trim_start_matches('\u{feff}').to_owned().into_response())
}
pub async fn hls(app: &App, v: &Video, meta: &Value, name: &str, q: &Query, token: &str) -> Api {
    let quality = q
        .get("q")
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(720);
    let rate = match quality {
        480 => 2,
        720 => 4,
        1080 => 8,
        _ => return Err(err(400, "Calidad inválida")),
    };
    let audio = q
        .get("a")
        .map(|s| s.parse::<usize>())
        .transpose()
        .map_err(|_| err(400, "Audio inválido"))?
        .unwrap_or(0);
    if !app.has_ffmpeg {
        return Err(err(501, "FFmpeg no disponible"));
    }
    let duration = meta["durationMs"]
        .as_u64()
        .ok_or_else(|| err(500, "Duración desconocida"))?;
    let count = duration.div_ceil(6000);
    if name == "index.m3u8" {
        let qs = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", &quality.to_string())
            .append_pair("a", &audio.to_string())
            .append_pair("token", token)
            .finish();
        let mut body = String::from(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n",
        );
        for i in 0..count {
            let secs = (duration - i * 6000).min(6000) as f64 / 1000.;
            body += &format!("#EXTINF:{secs:.3},\nseg_{i}.ts?{qs}\n");
        }
        body += "#EXT-X-ENDLIST\n";
        return Ok((
            [
                ("content-type", "application/vnd.apple.mpegurl"),
                ("cache-control", "no-store"),
            ],
            body,
        )
            .into_response());
    }
    let idx = name
        .strip_prefix("seg_")
        .and_then(|s| s.strip_suffix(".ts"))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|i| *i < count)
        .ok_or_else(missing)?;
    app.hls
        .serve(app.hls_dir.path(), v, quality, audio, rate, idx)
        .await
}
