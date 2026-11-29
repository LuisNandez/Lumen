//! One continuous encoder per source, quality and audio track. FFmpeg publishes
//! completed segments by rename, so concurrent HTTP reads never see a partial TS.
use crate::{catalog::Video, media, *};
use std::{path::Path, process::Stdio, time::Instant};
use tokio::{process::Child, sync::Mutex as AsyncMutex};

#[derive(Default)]
pub struct Sessions {
    jobs: AsyncMutex<HashMap<String, Job>>,
}
struct Job {
    directory: tempfile::TempDir,
    child: Option<Child>,
    start: u64,
    last_used: Instant,
}
impl Job {
    fn segment(&self, index: u64) -> PathBuf {
        self.directory.path().join(format!("seg_{index}.ts"))
    }
    fn first_missing(&self) -> u64 {
        let mut n = self.start;
        while self.segment(n).is_file() {
            n += 1;
        }
        n
    }
    async fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
        }
    }
    async fn start(
        &mut self,
        path: &Path,
        quality: i32,
        audio: usize,
        rate: i32,
        index: u64,
    ) -> Result<(), Error> {
        self.stop().await;
        let t = (index * 6).to_string();
        let mut cmd = media::command("ffmpeg");
        cmd.kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-y",
                "-ss",
                &t,
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-map",
                &format!("0:a:{audio}?"),
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "23",
                "-maxrate",
                &format!("{rate}M"),
                "-bufsize",
                &format!("{}M", rate * 2),
                "-vf",
                &format!("scale=-2:'min({quality},ih)',format=yuv420p"),
                "-force_key_frames",
                "expr:gte(t,n_forced*6)",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-ac",
                "2",
                "-f",
                "hls",
                "-hls_time",
                "6",
                "-hls_list_size",
                "0",
                "-hls_flags",
                "temp_file",
                "-start_number",
                &index.to_string(),
                "-output_ts_offset",
                &t,
                "-hls_segment_filename",
            ])
            .arg(self.directory.path().join("seg_%d.ts"))
            .arg(self.directory.path().join("out.m3u8"));
        self.child = Some(cmd.spawn()?);
        self.start = index;
        Ok(())
    }
}
impl Sessions {
    pub async fn serve(
        &self,
        root: &Path,
        v: &Video,
        quality: i32,
        audio: usize,
        rate: i32,
        index: u64,
    ) -> Api {
        let key = format!("{}-{}-{}-{quality}-{audio}", v.id, v.size, v.mtime);
        let mut jobs = self.jobs.lock().await;
        if !jobs.contains_key(&key) {
            let directory = tempfile::Builder::new()
                .prefix("stream-")
                .tempdir_in(root)?;
            jobs.insert(
                key.clone(),
                Job {
                    directory,
                    child: None,
                    start: 0,
                    last_used: Instant::now(),
                },
            );
        }
        let job = jobs.get_mut(&key).unwrap();
        job.last_used = Instant::now();
        let target = job.segment(index);
        if !target.is_file() {
            let running = match job.child.as_mut() {
                Some(child) => child.try_wait()?.is_none(),
                None => false,
            };
            if !running || index < job.start || index > job.first_missing() + 2 {
                job.start(&v.path, quality, audio, rate, index).await?;
            }
        }
        drop(jobs);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !target.is_file() {
            if Instant::now() >= deadline {
                return Err(err(504, "La transcodificación tardó demasiado"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            let mut jobs = self.jobs.lock().await;
            let running = match jobs.get_mut(&key).and_then(|j| j.child.as_mut()) {
                Some(child) => child.try_wait()?.is_none(),
                None => false,
            };
            if !running && !target.is_file() {
                return Err(err(504, "FFmpeg no produjo el segmento"));
            }
        }
        let mut res = media::file(&target, "video/mp2t", None).await?;
        res.headers_mut()
            .insert("cache-control", "no-store".parse().unwrap());
        Ok(res)
    }
    pub async fn sweep(&self) {
        let mut jobs = self.jobs.lock().await;
        for job in jobs
            .values_mut()
            .filter(|j| j.last_used.elapsed() > Duration::from_secs(90))
        {
            job.stop().await;
        }
        jobs.retain(|_, j| j.last_used.elapsed() < Duration::from_secs(900));
    }
    pub async fn stop(&self) {
        let mut jobs = self.jobs.lock().await;
        for job in jobs.values_mut() {
            job.stop().await;
        }
        jobs.clear();
    }
}
