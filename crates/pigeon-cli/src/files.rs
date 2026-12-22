// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Sending a file from disk and saving a received attachment to disk.

use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tempfile::NamedTempFile;

use pigeon_client::attachment::{Attachment, AttachmentError, AttachmentMetadata, Attachments};
use pigeon_client::card::rewrites_display;
use pigeon_client::client::{Client, Draft};
use pigeon_client::directory::Contact;

use crate::Result;

/// Room under the usual 255-byte file name limit for a ` (n)` suffix.
const MAX_NAME_BYTES: usize = 200;
const FALLBACK_NAME: &str = "attachment";
const MAX_COLLISIONS: usize = 10_000;

const MEDIA_TYPES: &[(&str, &str)] = &[
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("png", "image/png"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("tif", "image/tiff"),
    ("tiff", "image/tiff"),
    ("mp4", "video/mp4"),
    ("m4v", "video/x-m4v"),
    ("mov", "video/quicktime"),
    ("webm", "video/webm"),
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("wav", "audio/wav"),
    ("ogg", "audio/ogg"),
    ("pdf", "application/pdf"),
    ("txt", "text/plain"),
    ("md", "text/markdown"),
    ("csv", "text/csv"),
    ("json", "application/json"),
    ("zip", "application/zip"),
    ("gz", "application/gzip"),
    ("tar", "application/x-tar"),
];

/// The MIME type for a file name's extension, or `application/octet-stream`.
pub fn media_type_for(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    MEDIA_TYPES
        .iter()
        .find(|(known, _)| Some(*known) == extension.as_deref())
        .map_or("application/octet-stream", |(_, media_type)| media_type)
}

/// A name that is safe to create in a directory: no path separators,
/// control or bidi characters, or leading dots, never `.` or `..`, and at
/// most 200 bytes.
pub fn safe_file_name(name: Option<&str>) -> String {
    let replaced: String = name
        .unwrap_or_default()
        .chars()
        .filter(|c| !rewrites_display(*c))
        .map(|c| match c {
            '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' => '_',
            c => c,
        })
        .collect();
    let trimmed = replaced
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    let mut end = trimmed.len().min(MAX_NAME_BYTES);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    match trimmed[..end].trim_end_matches(['.', ' ']) {
        "" => FALLBACK_NAME.into(),
        name => name.into(),
    }
}

/// `name` for the first try, then `stem (1).ext`, `stem (2).ext`, ...
pub fn numbered_name(name: &str, attempt: usize) -> String {
    if attempt == 0 {
        return name.into();
    }
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({attempt}).{extension}"),
        _ => format!("{name} ({attempt})"),
    }
}

/// Bytes as `512 B`, `1.5 KiB`, `2.0 MiB`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KiB", "MiB", "GiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Uploads the file at `path` to `contact`'s relays and queues a message
/// carrying it. Returns the message id and the attachment.
pub async fn send_file(
    attachments: &Attachments,
    client: &Mutex<Client>,
    contact: &Contact,
    path: &Path,
) -> Result<(String, Attachment)> {
    let (mut file, size) = open_regular(path)?;
    let name = safe_file_name(path.file_name().and_then(|name| name.to_str()));
    let metadata = AttachmentMetadata {
        media_type: media_type_for(&name).into(),
        file_name: Some(name.clone()),
        ..AttachmentMetadata::default()
    };
    let attachment = attachments
        .upload_to_contact(contact, &mut file, &metadata)
        .await
        .map_err(|error| match error {
            AttachmentError::TooLarge => {
                format!("{name} is {}; {error}", human_size(size))
            }
            error => format!("could not send {name}: {error}"),
        })?;
    let id = client.lock().unwrap().send_message(
        contact,
        &Draft::default().attaching(vec![attachment.clone()]),
        None,
        None,
    )?;
    Ok((id, attachment))
}

fn open_regular(path: &Path) -> Result<(File, u64)> {
    let file = File::open(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound => format!("no file at {}", path.display()),
        _ => format!("could not open {}: {error}", path.display()),
    })?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()).into());
    }
    Ok((file, metadata.len()))
}

/// Fetches and verifies `attachment` into a temporary file in `dir`, then
/// moves it to a new name there. Nothing is left behind on an error, and
/// no existing file is replaced.
pub async fn save_attachment(
    attachments: &Attachments,
    attachment: &Attachment,
    dir: &Path,
) -> Result<PathBuf> {
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()).into());
    }
    let mut temp = tempfile::Builder::new()
        .prefix(".pigeon-")
        .suffix(".part")
        .tempfile_in(dir)?;
    attachments.fetch(attachment, temp.as_file_mut()).await?;
    temp.as_file().sync_all()?;
    Ok(persist_new(
        temp,
        dir,
        &safe_file_name(attachment.file_name()),
    )?)
}

fn persist_new(mut temp: NamedTempFile, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    for attempt in 0..MAX_COLLISIONS {
        let path = dir.join(numbered_name(name, attempt));
        match temp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => temp = error.file,
            Err(error) => return Err(error.error),
        }
    }
    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        format!("{MAX_COLLISIONS} files named like {name} already exist; save elsewhere"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_only_its_last_component_and_never_a_path() {
        assert_eq!(safe_file_name(Some("../../etc/passwd")), "_.._etc_passwd");
        assert_eq!(safe_file_name(Some("a\\b.txt")), "a_b.txt");
        assert_eq!(safe_file_name(Some("C:report.pdf")), "C_report.pdf");
    }

    #[test]
    fn dot_names_and_empty_names_become_the_fallback() {
        for name in [
            None,
            Some(""),
            Some("."),
            Some(".."),
            Some("  "),
            Some("..."),
        ] {
            assert_eq!(safe_file_name(name), "attachment", "{name:?}");
        }
    }

    #[test]
    fn a_name_cannot_create_a_hidden_file() {
        assert_eq!(safe_file_name(Some(".bashrc")), "bashrc");
    }

    #[test]
    fn control_and_bidi_characters_are_removed() {
        assert_eq!(
            safe_file_name(Some("in\u{1b}[31mvoice\u{202E}fdp.exe\n")),
            "in[31mvoicefdp.exe"
        );
    }

    #[test]
    fn a_long_name_is_cut_on_a_character_boundary() {
        let name = safe_file_name(Some(&"é".repeat(150)));
        assert!(name.len() <= 200);
        assert_eq!(name, "é".repeat(100));
    }

    #[test]
    fn a_taken_name_gets_a_number_before_its_extension() {
        assert_eq!(numbered_name("photo.jpg", 0), "photo.jpg");
        assert_eq!(numbered_name("photo.jpg", 2), "photo (2).jpg");
        assert_eq!(numbered_name("README", 1), "README (1)");
    }

    #[test]
    fn saving_never_replaces_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "first").unwrap();
        std::fs::write(dir.path().join("a (1).txt"), "second").unwrap();
        let mut temp = NamedTempFile::new_in(dir.path()).unwrap();
        std::io::Write::write_all(&mut temp, b"third").unwrap();

        let path = persist_new(temp, dir.path(), "a.txt").unwrap();

        assert_eq!(path, dir.path().join("a (2).txt"));
        assert_eq!(std::fs::read(&path).unwrap(), b"third");
        assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), b"first");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn media_types_come_from_the_extension_in_any_case() {
        assert_eq!(media_type_for("IMG_0001.JPG"), "image/jpeg");
        assert_eq!(media_type_for("clip.mov"), "video/quicktime");
        assert_eq!(media_type_for("notes.pdf"), "application/pdf");
        assert_eq!(media_type_for("data.bin"), "application/octet-stream");
        assert_eq!(media_type_for("Makefile"), "application/octet-stream");
    }

    #[test]
    fn sizes_print_in_binary_units() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(2 * 1024 * 1024), "2.0 MiB");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3.0 GiB");
    }

    #[test]
    fn a_missing_file_says_so() {
        let error = open_regular(Path::new("/no/such/file.jpg")).unwrap_err();
        assert_eq!(error.to_string(), "no file at /no/such/file.jpg");
    }

    #[test]
    fn a_directory_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let error = open_regular(dir.path()).unwrap_err();
        assert!(error.to_string().ends_with("is not a regular file"));
    }
}
