//! Files attached to a message: images and PDFs go to the model as themselves,
//! text goes in as text, and anything else is named so the agent can open it
//! with its tools. Pasted images are kept in the data folder.

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::UNIX_EPOCH,
};

use base64::Engine;

use crate::providers::Media;

/// Cached base64-encoded media keyed by (path, byte_len, mtime_nanos) so multi-turn
/// conversations never re-read and re-encode multi-MB images/PDFs on every step.
const MEDIA_CACHE_MAX: usize = 24;
type MediaCacheKey = (PathBuf, u64, u128);
static MEDIA_CACHE: LazyLock<Mutex<HashMap<MediaCacheKey, (u64, Media)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static MEDIA_CACHE_TICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn cached_media(path: &Path, meta: &std::fs::Metadata) -> Option<Media> {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (path.to_path_buf(), meta.len(), mtime);
    let mut cache = MEDIA_CACHE.lock().ok()?;
    if let Some((used_at, media)) = cache.get_mut(&key) {
        *used_at = MEDIA_CACHE_TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return Some(media.clone());
    }
    None
}

fn cache_media(path: &Path, meta: &std::fs::Metadata, media: &Media) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (path.to_path_buf(), meta.len(), mtime);
    if let Ok(mut cache) = MEDIA_CACHE.lock() {
        if cache.len() >= MEDIA_CACHE_MAX && !cache.contains_key(&key) {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, (tick, _))| *tick)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest_key);
            }
        }
        let tick = MEDIA_CACHE_TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        cache.insert(key, (tick, media.clone()));
    }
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
                if let Some(hit) = cached_media(path, &meta) {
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
                                data: base64::engine::general_purpose::STANDARD.encode(bytes).into(),
                            };
                            cache_media(path, &meta, &item);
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
    std::fs::create_dir_all(&folder)?;
    let tidy: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' })
        .collect();
    let tidy = tidy.trim_matches(['-', '.']);
    let tidy = if tidy.is_empty() { "pasted" } else { tidy };
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut path = folder.join(format!("{stamp}-{tidy}"));
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = folder.join(format!("{stamp}-{n}-{tidy}"));
    }
    std::fs::write(&path, bytes)?;
    Ok(path)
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
