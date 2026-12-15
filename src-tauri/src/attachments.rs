//! Files attached to a message: images and PDFs go to the model as themselves,
//! text goes in as text, and anything else is named so the agent can open it
//! with its tools. Pasted images are kept in the data folder.

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::UNIX_EPOCH,
};

use base64::Engine;

use crate::providers::Media;

// A count alone would let 24 PDFs pin a GiB of base64 between turns.
// This limits only idle reuse. It never limits what a request may include.
const MEDIA_CACHE_MAX: usize = 24;
const MEDIA_CACHE_BYTES: usize = 128 * 1024 * 1024;
type MediaCacheKey = (PathBuf, u64, u128);
static MEDIA_CACHE: LazyLock<Mutex<MediaCache>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct MediaCache {
    entries: HashMap<MediaCacheKey, (u64, Media)>,
    tick: u64,
}

impl MediaCache {
    fn get(&mut self, key: &MediaCacheKey) -> Option<Media> {
        let (used_at, media) = self.entries.get_mut(key)?;
        self.tick = self.tick.wrapping_add(1);
        *used_at = self.tick;
        Some(media.clone())
    }

    fn insert(&mut self, key: MediaCacheKey, media: &Media, budget: usize) {
        // Don't leave superseded versions consuming space after a file changes.
        self.entries.retain(|k, _| k.0 != key.0);
        if media.data.capacity() > budget {
            return;
        }
        let mut bytes = media.data.capacity()
            + self.entries.values().map(|(_, m)| m.data.capacity()).sum::<usize>();
        while self.entries.len() >= MEDIA_CACHE_MAX || bytes > budget {
            // Keep the files already being replayed. Rotating those out here
            // would cause a full re-encode on every pass over a large chat.
            let Some(oldest) = self.entries.iter()
                .filter(|(_, (_, m))| Arc::strong_count(&m.data) == 1)
                .min_by_key(|(_, (used_at, _))| *used_at)
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            if let Some((_, removed)) = self.entries.remove(&oldest) {
                bytes -= removed.data.capacity();
            }
        }
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(key, (self.tick, media.clone()));
    }
}

fn media_key(path: &Path, meta: &std::fs::Metadata) -> MediaCacheKey {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (path.to_path_buf(), meta.len(), mtime)
}

/// The largest image sent as itself; providers refuse larger ones.
const IMAGE_LIMIT: u64 = 20 * 1024 * 1024;
/// The largest PDF sent as itself.
const PDF_LIMIT: u64 = 32 * 1024 * 1024;
/// The largest text file written into the message.
const TEXT_LIMIT: u64 = 256 * 1024;
/// The largest file kept from a paste or drop.
pub const SAVE_LIMIT: usize = 64 * 1024 * 1024;

/// What a file's name says it holds, if it is one a model can see.
pub fn media_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

/// The attachments of one message: a note naming each, with text files written
/// out, and the images and PDFs to send as they are.
pub fn gather(files: &[String]) -> (String, Vec<Media>) {
    if files.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut note = String::from("[Attached files]\n");
    let mut media = Vec::new();
    for file in files {
        let path = Path::new(file);
        let Ok(meta) = std::fs::metadata(path) else {
            note.push_str(&format!("- {file} (no longer there)\n"));
            continue;
        };
        let kind = media_type(path);
        let limit = if kind == Some("application/pdf") { PDF_LIMIT } else { IMAGE_LIMIT };
        match kind {
            Some(mime) if meta.len() <= limit => {
                let key = media_key(path, &meta);
                let cached = MEDIA_CACHE.lock().ok().and_then(|mut cache| cache.get(&key));
                if let Some(hit) = cached {
                    note.push_str(&format!("- {file} (attached below)\n"));
                    media.push(hit);
                } else {
                    match std::fs::read(path) {
                        Ok(bytes) => {
                            let item = Media {
                                name: path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(file)
                                    .to_owned(),
                                mime: mime.to_string(),
                                data: Arc::new(base64::engine::general_purpose::STANDARD.encode(bytes)),
                            };
                            if let Ok(mut cache) = MEDIA_CACHE.lock() {
                                cache.insert(key, &item, MEDIA_CACHE_BYTES);
                            }
                            note.push_str(&format!("- {file} (attached below)\n"));
                            media.push(item);
                        }
                        Err(_) => note.push_str(&format!("- {file} (could not be read)\n")),
                    }
                }
            }
            Some(_) => note.push_str(&format!("- {file} (too large to attach; open it with your tools)\n")),
            None => match text_of(path, meta.len()) {
                Some(text) => {
                    let fence = if text.contains("```") { "````" } else { "```" };
                    // Write directly to the combined note; text can be up to 256 KiB per file.
                    writeln!(note, "- {file}:\n{fence}\n{text}\n{fence}").unwrap();
                }
                None => note.push_str(&format!("- {file} (open it with your tools)\n")),
            },
        }
    }
    note.truncate(note.trim_end().len());
    (note, media)
}

/// A file's text, if it is a small text file.
fn text_of(path: &Path, size: u64) -> Option<String> {
    if size > TEXT_LIMIT {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Keeps a pasted or dropped file in the data folder, under a name of its own,
/// and says where.
pub fn save(data_dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let folder = data_dir.join("attachments");
    crate::os::create_private_dir(&folder)?;
    let tidy: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' })
        .collect();
    let tidy = tidy.trim_matches(['-', '.']);
    let tidy = if tidy.is_empty() { "pasted" } else { tidy };
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut path = folder.join(format!("{stamp}-{tidy}"));
    let mut n = 1;
    loop {
        match crate::os::write_private_new(&path, bytes) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                n += 1;
                path = folder.join(format!("{stamp}-{n}-{tidy}"));
            }
            Err(e) => return Err(e),
        }
    }
}

/// An image on disk as a `data:` address the interface can draw.
pub fn image_address(path: &Path) -> Result<String, String> {
    let mime = media_type(path)
        .filter(|m| m.starts_with("image/"))
        .ok_or("Not an image.")?;
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > IMAGE_LIMIT {
        return Err("The image is too large to show.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    // Encode into the final address rather than building a second image-sized String.
    let prefix = format!("data:{mime};base64,");
    let mut address = String::with_capacity(prefix.len() + bytes.len().div_ceil(3) * 4);
    address.push_str(&prefix);
    base64::engine::general_purpose::STANDARD.encode_string(bytes, &mut address);
    Ok(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_pastes_keep_every_file_private_and_distinct() {
        let dir = std::env::temp_dir().join(format!("nil-paste-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let paths = std::thread::scope(|scope| {
            let dir = &dir;
            let jobs: Vec<_> = (0..12u8)
                .map(|i| scope.spawn(move || save(dir, "report.txt", &[i]).unwrap()))
                .collect();
            jobs.into_iter()
                .map(|job| job.join().unwrap())
                .collect::<Vec<_>>()
        });
        for (i, path) in paths.iter().enumerate() {
            assert_eq!(std::fs::read(path).unwrap(), [i as u8]);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(path).unwrap().permissions().mode();
                assert_eq!(mode & 0o077, 0);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cache_limits_only_retention_not_active_media() {
        let key = |id: usize| (PathBuf::from(format!("{id}.png")), 3, 1);
        let media = || Media {
            name: "sample.png".into(),
            mime: "image/png".into(),
            data: Arc::new("Kioq".to_string()),
        };
        let mut cache = MediaCache::default();
        let budget = media().data.capacity() * 2;
        cache.insert(key(0), &media(), budget);
        cache.insert(key(1), &media(), budget);
        let active = cache.get(&key(0)).unwrap();
        cache.insert(key(2), &media(), budget);
        assert!(cache.get(&key(1)).is_none());
        let next = cache.get(&key(2)).unwrap();
        cache.insert(key(3), &media(), budget);
        assert!(cache.get(&key(3)).is_none());
        assert_eq!(cache.entries.len(), 2);
        let mut changed = key(0);
        changed.2 += 1;
        cache.insert(changed, &media(), budget);
        assert!(cache.get(&key(0)).is_none());
        assert_eq!(active.data.as_str(), "Kioq");
        assert_eq!(next.data.as_str(), "Kioq");
        drop((active, next));

        for id in 0..=MEDIA_CACHE_MAX {
            cache.insert(key(id), &media(), MEDIA_CACHE_BYTES);
        }
        assert_eq!(cache.entries.len(), MEDIA_CACHE_MAX);
        assert!(cache.get(&key(0)).is_none());
    }

    #[test]
    fn attachments_go_as_media_text_or_names() {
        let dir = std::env::temp_dir().join(format!("nil-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("shot.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G']).unwrap();
        let notes = dir.join("notes.md");
        std::fs::write(&notes, "# Plan\nship it").unwrap();
        let blob = dir.join("data.bin");
        std::fs::write(&blob, [0u8, 1, 2]).unwrap();
        let gone = dir.join("gone.txt");

        let files: Vec<String> = [&png, &notes, &blob, &gone]
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        let (note, media) = gather(&files);
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].mime, "image/png");
        assert_eq!(media[0].name, "shot.png");
        let (_, cached) = gather(&files[..1]);
        assert!(std::sync::Arc::ptr_eq(&media[0].data, &cached[0].data));
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 0]).unwrap();
        let (_, changed) = gather(&files[..1]);
        assert_ne!(media[0].data, changed[0].data);
        assert_eq!(
            note,
            format!(
                "[Attached files]\n- {} (attached below)\n- {}:\n```\n# Plan\nship it\n```\n- {} (open it with your tools)\n- {} (no longer there)",
                files[0], files[1], files[2], files[3],
            )
        );
        assert_eq!(gather(&[]), (String::new(), Vec::new()));

        let saved = save(&dir, "image (1).png", b"x").unwrap();
        assert!(saved.starts_with(dir.join("attachments")));
        assert!(saved.to_string_lossy().ends_with("image--1-.png"));
        assert_eq!(image_address(&png).unwrap(), "data:image/png;base64,iVBORwA=");
        assert!(image_address(&notes).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
