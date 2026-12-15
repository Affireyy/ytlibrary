use crate::settings::{Quality, Settings};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
        Arc, Mutex,
    },
};

#[derive(Clone, PartialEq, Debug)]
pub enum JobState {
    Queued,
    Downloading,
    Processing,
    Done,
    Failed(String),
    Cancelled,
}

impl JobState {
    pub fn is_active(&self) -> bool {
        matches!(self, JobState::Queued | JobState::Downloading | JobState::Processing)
    }
}

#[derive(Clone)]
pub struct Job {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub state: JobState,
    pub percent: f32,
    pub speed: String,
    pub eta: String,
    pub cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn new(id: u64, url: String) -> Self {
        Self {
            id,
            url,
            title: String::new(),
            state: JobState::Queued,
            percent: 0.0,
            speed: String::new(),
            eta: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub type SharedJobs = Arc<Mutex<Vec<Job>>>;

pub struct Task {
    pub id: u64,
    pub url: String,
    pub settings: Settings,
}

fn with_job(jobs: &SharedJobs, id: u64, f: impl FnOnce(&mut Job)) {
    if let Ok(mut list) = jobs.lock() {
        if let Some(j) = list.iter_mut().find(|j| j.id == id) {
            f(j);
        }
    }
}

/// Runs queued tasks one after another on a background thread.
pub fn spawn_worker(
    rx: Receiver<Task>,
    jobs: SharedJobs,
    ctx: eframe::egui::Context,
    rescan: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        for task in rx {
            let cancelled = jobs
                .lock()
                .ok()
                .and_then(|l| l.iter().find(|j| j.id == task.id).map(|j| j.cancel.load(Ordering::Relaxed)))
                .unwrap_or(true);
            if cancelled {
                with_job(&jobs, task.id, |j| j.state = JobState::Cancelled);
            } else {
                run_task(&jobs, &ctx, &rescan, &task);
            }
            rescan.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        }
    });
}

fn build_command(t: &Task) -> Command {
    let s = &t.settings;
    // <library>/<creator>/<title> [<id>].<ext>   <- this template is what sorts videos by creator
    let template = s
        .library_dir
        .join("%(channel,uploader|Unknown)s")
        .join("%(title).150s [%(id)s].%(ext)s");

    let mut cmd = Command::new(&s.ytdlp_path);
    cmd.args(["--newline", "--no-colors", "--ignore-errors"]);
    cmd.args([
        "--progress-template",
        "download:[PROG]%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s",
    ]);
    cmd.args(["--write-thumbnail", "--convert-thumbnails", "jpg", "--write-info-json"]);
    cmd.arg("--no-write-playlist-metafiles");
    cmd.arg(if s.download_playlists { "--yes-playlist" } else { "--no-playlist" });

    match s.quality {
        Quality::Best => {
            cmd.args(["-S", "ext:mp4:m4a", "--merge-output-format", "mp4"]);
        }
        Quality::P1080 => {
            cmd.args(["-f", "bv*[height<=1080]+ba/b[height<=1080]"]);
            cmd.args(["-S", "ext:mp4:m4a", "--merge-output-format", "mp4"]);
        }
        Quality::P720 => {
            cmd.args(["-f", "bv*[height<=720]+ba/b[height<=720]"]);
            cmd.args(["-S", "ext:mp4:m4a", "--merge-output-format", "mp4"]);
        }
        Quality::AudioOnly => {
            cmd.args(["-x", "--audio-format", "mp3"]);
        }
    }

    cmd.arg("-o").arg(template);
    cmd.arg("--").arg(&t.url);

    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// "Title [id].f137.mp4" -> "Title"
fn title_from_destination(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?;
    let stem = name.split_once(" [").map(|(t, _)| t).unwrap_or(name);
    (!stem.is_empty()).then(|| stem.to_string())
}

fn run_task(jobs: &SharedJobs, ctx: &eframe::egui::Context, _rescan: &AtomicBool, t: &Task) {
    let _ = std::fs::create_dir_all(&t.settings.library_dir);
    with_job(jobs, t.id, |j| j.state = JobState::Downloading);
    ctx.request_repaint();

    let mut child = match build_command(t).spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = if e.kind() == std::io::ErrorKind::NotFound {
                format!("Couldn't find “{}”. Install yt-dlp or set its path in Settings.", t.settings.ytdlp_path)
            } else {
                e.to_string()
            };
            with_job(jobs, t.id, |j| j.state = JobState::Failed(msg));
            return;
        }
    };

    // Collect stderr so we can show a useful error.
    let last_err = Arc::new(Mutex::new(String::new()));
    if let Some(stderr) = child.stderr.take() {
        let last_err = last_err.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stderr);
            let mut buf = Vec::new();
            while r.read_until(b'\n', &mut buf).unwrap_or(0) > 0 {
                let line = String::from_utf8_lossy(&buf).trim().to_string();
                buf.clear();
                if line.is_empty() {
                    continue;
                }
                if let Ok(mut e) = last_err.lock() {
                    if line.starts_with("ERROR") || e.is_empty() {
                        *e = line.trim_start_matches("ERROR:").trim().to_string();
                    }
                }
            }
        });
    }

    let cancel = jobs
        .lock()
        .ok()
        .and_then(|l| l.iter().find(|j| j.id == t.id).map(|j| j.cancel.clone()))
        .unwrap_or_default();

    let mut cancelled = false;
    if let Some(stdout) = child.stdout.take() {
        let mut r = BufReader::new(stdout);
        let mut buf = Vec::new();
        while r.read_until(b'\n', &mut buf).unwrap_or(0) > 0 {
            let line = String::from_utf8_lossy(&buf).trim().to_string();
            buf.clear();

            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                cancelled = true;
                break;
            }

            if let Some(rest) = line.strip_prefix("[PROG]") {
                let mut parts = rest.split('|').map(str::trim);
                let pct = parts
                    .next()
                    .and_then(|p| p.trim_end_matches('%').trim().parse::<f32>().ok());
                let speed = parts.next().unwrap_or("").to_string();
                let eta = parts.next().unwrap_or("").to_string();
                with_job(jobs, t.id, |j| {
                    if let Some(p) = pct {
                        j.percent = (p / 100.0).clamp(0.0, 1.0);
                    }
                    j.speed = speed;
                    j.eta = eta;
                    j.state = JobState::Downloading;
                });
            } else if let Some(dest) = line.strip_prefix("[download] Destination:") {
                if let Some(title) = title_from_destination(dest.trim()) {
                    with_job(jobs, t.id, |j| j.title = title);
                }
            } else if line.starts_with("[Merger]")
                || line.starts_with("[ExtractAudio]")
                || line.starts_with("[ThumbnailsConvertor]")
                || line.starts_with("[VideoConvertor]")
            {
                with_job(jobs, t.id, |j| {
                    j.state = JobState::Processing;
                    j.percent = 1.0;
                    j.speed.clear();
                    j.eta.clear();
                });
            }
            ctx.request_repaint();
        }
    }

    let status = child.wait();
    let err = last_err.lock().map(|e| e.clone()).unwrap_or_default();
    with_job(jobs, t.id, |j| {
        j.speed.clear();
        j.eta.clear();
        j.state = if cancelled {
            JobState::Cancelled
        } else if status.map(|s| s.success()).unwrap_or(false) {
            j.percent = 1.0;
            JobState::Done
        } else {
            JobState::Failed(if err.is_empty() { "yt-dlp exited with an error".into() } else { err })
        };
    });
}

/// Returns the yt-dlp version string, or an error message.
pub fn check_ytdlp(path: &str) -> Result<String, String> {
    let mut cmd = Command::new(path);
    cmd.arg("--version").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    match cmd.output() {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()),
        Ok(_) => Err("yt-dlp ran but returned an error".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("Not found".into()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn parses_progress_and_finishes() {
        let dir = std::env::temp_dir().join(format!("ytdl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake-yt-dlp");
        std::fs::write(
            &fake,
            "#!/bin/sh\n\
             echo '[download] Destination: /lib/Chan/My Title [id1].f137.mp4'\n\
             echo '[PROG] 42.0%|1.5MiB/s|00:10'\n\
             echo '[Merger] Merging formats'\n\
             exit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        let jobs: SharedJobs = Arc::new(Mutex::new(vec![Job::new(1, "https://x".into())]));
        let settings = Settings {
            library_dir: dir.join("lib"),
            ytdlp_path: fake.to_string_lossy().into(),
            ..Settings::default()
        };
        let ctx = eframe::egui::Context::default();
        run_task(&jobs, &ctx, &AtomicBool::new(false), &Task { id: 1, url: "https://x".into(), settings });

        let j = jobs.lock().unwrap()[0].clone();
        assert_eq!(j.title, "My Title");
        assert_eq!(j.state, JobState::Done);
        assert_eq!(j.percent, 1.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_binary_gives_helpful_error() {
        let jobs: SharedJobs = Arc::new(Mutex::new(vec![Job::new(1, "u".into())]));
        let settings = Settings { ytdlp_path: "definitely-not-installed-xyz".into(), ..Settings::default() };
        let ctx = eframe::egui::Context::default();
        run_task(&jobs, &ctx, &AtomicBool::new(false), &Task { id: 1, url: "u".into(), settings });
        match &jobs.lock().unwrap()[0].state {
            JobState::Failed(m) => assert!(m.contains("Settings")),
            s => panic!("unexpected state {s:?}"),
        }
    }
}
