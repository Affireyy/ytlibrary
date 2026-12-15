use serde::Deserialize;
use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
    time::SystemTime,
};

const MEDIA_EXT: [&str; 8] = ["mp4", "mkv", "webm", "mov", "m4v", "mp3", "m4a", "opus"];
const THUMB_EXT: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

#[derive(Clone, Debug)]
pub struct Video {
    pub path: PathBuf,
    pub title: String,
    pub creator: String,
    pub thumb: Option<PathBuf>,
    pub info: Option<PathBuf>,
    pub duration: Option<f64>,
    pub size: u64,
    pub modified: SystemTime,
}

impl Video {
    /// Every file that belongs to this video (media, thumbnail, metadata).
    pub fn all_files(&self) -> Vec<PathBuf> {
        let mut v = vec![self.path.clone()];
        v.extend(self.thumb.clone());
        v.extend(self.info.clone());
        v
    }
}

#[derive(Deserialize)]
struct Info {
    title: Option<String>,
    duration: Option<f64>,
}

/// `Some Title [abc123].f137` style intermediate files left by yt-dlp while merging.
fn is_fragment(stem: &str) -> bool {
    match stem.rsplit_once(".f") {
        Some((_, tail)) => {
            !tail.is_empty()
                && tail.chars().next().is_some_and(|c| c.is_ascii_digit())
                && tail.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        }
        None => false,
    }
}

/// "Some Title [abc123]" -> "Some Title"
pub fn clean_title(stem: &str) -> String {
    match stem.rfind(" [") {
        Some(i) if stem.ends_with(']') => stem[..i].to_string(),
        _ => stem.to_string(),
    }
}

/// Layout on disk: `<library>/<creator>/<title> [<id>].<ext>`
pub fn scan_library(root: &Path) -> Vec<Video> {
    let mut out = Vec::new();
    let Ok(creators) = fs::read_dir(root) else {
        return out;
    };

    for entry in creators.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let creator = entry.file_name().to_string_lossy().to_string();
        if creator.starts_with('.') {
            continue;
        }
        let Ok(files) = fs::read_dir(&dir) else { continue };

        for f in files.flatten() {
            let path = f.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !MEDIA_EXT.contains(&ext.as_str()) {
                continue;
            }
            let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().to_string()) else {
                continue;
            };
            if is_fragment(&stem) {
                continue;
            }

            let thumb = THUMB_EXT
                .iter()
                .map(|e| path.with_extension(e))
                .find(|p| p.exists());
            let info_path = dir.join(format!("{stem}.info.json"));
            let info_path = info_path.exists().then_some(info_path);

            let (mut title, mut duration) = (None, None);
            if let Some(ip) = &info_path {
                if let Ok(file) = fs::File::open(ip) {
                    if let Ok(info) = serde_json::from_reader::<_, Info>(BufReader::new(file)) {
                        title = info.title;
                        duration = info.duration;
                    }
                }
            }

            let meta = f.metadata().ok();
            out.push(Video {
                title: title.unwrap_or_else(|| clean_title(&stem)),
                creator: creator.clone(),
                thumb,
                info: info_path,
                duration,
                size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                modified: meta
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(SystemTime::UNIX_EPOCH),
                path,
            });
        }
    }
    out
}

/// Delete a video and its sidecar files; remove the creator folder if it ends up empty.
pub fn delete_video(v: &Video) -> std::io::Result<()> {
    for f in v.all_files() {
        if f.exists() {
            fs::remove_file(f)?;
        }
    }
    if let Some(dir) = v.path.parent() {
        if fs::read_dir(dir).map(|mut d| d.next().is_none()).unwrap_or(false) {
            let _ = fs::remove_dir(dir);
        }
    }
    Ok(())
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

pub fn human_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_by_creator_and_skips_fragments() {
        let root = std::env::temp_dir().join(format!("ytlib-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let a = root.join("Some Creator");
        fs::create_dir_all(&a).unwrap();
        fs::write(a.join("Cool Video [abc123].mp4"), vec![0u8; 2048]).unwrap();
        fs::write(a.join("Cool Video [abc123].jpg"), b"x").unwrap();
        fs::write(a.join("Cool Video [abc123].info.json"), r#"{"title":"Cool Video!","duration":125.0,"formats":[]}"#).unwrap();
        fs::write(a.join("Cool Video [abc123].f137.mp4"), b"frag").unwrap();
        fs::write(a.join("Other [zzz].mp4.part"), b"partial").unwrap();

        let v = scan_library(&root);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].creator, "Some Creator");
        assert_eq!(v[0].title, "Cool Video!");
        assert_eq!(v[0].duration, Some(125.0));
        assert!(v[0].thumb.is_some());
        assert_eq!(human_duration(125.0), "2:05");

        fs::remove_file(a.join("Cool Video [abc123].f137.mp4")).unwrap();
        fs::remove_file(a.join("Other [zzz].mp4.part")).unwrap();
        delete_video(&v[0]).unwrap();
        assert!(!a.exists(), "empty creator folder should be removed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn title_cleaning() {
        assert_eq!(clean_title("Hello World [dQw4w9WgXcQ]"), "Hello World");
        assert_eq!(clean_title("No id here"), "No id here");
    }
}
