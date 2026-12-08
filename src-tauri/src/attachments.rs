//! Files attached to a message: images and PDFs go to the model as themselves,
//! text goes in as text, and anything else is named so the agent can open it
//! with its tools. Pasted images are kept in the data folder.

use std::path::{Path, PathBuf};

use base64::Engine;

use crate::providers::Media;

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
    let mut note = String::new();
    let mut media = Vec::new();
    for file in files {
        let path = Path::new(file);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file)
            .to_string();
        let Ok(meta) = std::fs::metadata(path) else {
            note.push_str(&format!("- {file} (no longer there)\n"));
            continue;
        };
        let kind = media_type(path);
        let limit = if kind == Some("application/pdf") { PDF_LIMIT } else { IMAGE_LIMIT };
        match kind {
            Some(mime) if meta.len() <= limit => match std::fs::read(path) {
                Ok(bytes) => {
                    note.push_str(&format!("- {file} (attached below)\n"));
                    media.push(Media {
                        name,
                        mime: mime.to_string(),
                        data: base64::engine::general_purpose::STANDARD.encode(bytes),
                    });
                }
                Err(_) => note.push_str(&format!("- {file} (could not be read)\n")),
            },
            Some(_) => note.push_str(&format!("- {file} (too large to attach; open it with your tools)\n")),
            None => match text_of(path, meta.len()) {
                Some(text) => {
                    let fence = if text.contains("```") { "````" } else { "```" };
                    note.push_str(&format!("- {file}:\n{fence}\n{text}\n{fence}\n"));
                }
                None => note.push_str(&format!("- {file} (open it with your tools)\n")),
            },
        }
    }
    if note.is_empty() {
        return (note, media);
    }
    (format!("[Attached files]\n{}", note.trim_end()), media)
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
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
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
        assert!(note.starts_with("[Attached files]"));
        assert!(note.contains("# Plan\nship it"));
        assert!(note.contains("data.bin (open it with your tools)"));
        assert!(note.contains("gone.txt (no longer there)"));
        assert_eq!(gather(&[]), (String::new(), Vec::new()));

        let saved = save(&dir, "image (1).png", b"x").unwrap();
        assert!(saved.starts_with(dir.join("attachments")));
        assert!(saved.to_string_lossy().ends_with("image--1-.png"));
        assert!(image_address(&png).unwrap().starts_with("data:image/png;base64,"));
        assert!(image_address(&notes).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
