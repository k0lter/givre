use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use uuid::Uuid;

/// Namespace for message ids. Changing it moves every message on the next export.
const MESSAGE_NAMESPACE: Uuid = uuid::uuid!("1a351aef-be1a-4cfa-bc78-a9e83869635d");

pub struct MailFile {
    pub path: PathBuf,
    pub id: String,
    pub unread: bool,
    pub flagged: bool,
}

pub struct Mailbox {
    pub id: String,
    pub segments: Vec<String>,
    pub is_root: bool,
    pub files: Vec<MailFile>,
}

struct Found {
    rel: PathBuf,
    dir: PathBuf,
    segments: Vec<String>,
    is_root: bool,
}

/// Mailboxes under `root`, in path order so generated ids stay stable.
pub fn discover(root: &Path) -> Result<Vec<Mailbox>> {
    if !root.is_dir() {
        bail!("{} is not a directory", root.display());
    }

    let mut found = Vec::new();
    collect(root, root, &mut found)?;
    if found.is_empty() {
        bail!("{} is not a Maildir (no cur/ or new/)", root.display());
    }
    found.sort_by(|a, b| a.rel.cmp(&b.rel));

    let mut used = HashSet::new();
    let mut mailboxes = Vec::with_capacity(found.len());
    for item in found {
        let mut id = slug(&item.segments);
        let base = id.clone();
        let mut n = 2;
        while !used.insert(id.clone()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let files = list_files(&item.dir).with_context(|| item.dir.display().to_string())?;
        mailboxes.push(Mailbox {
            id,
            segments: item.segments,
            is_root: item.is_root,
            files,
        });
    }
    Ok(mailboxes)
}

fn collect(root: &Path, dir: &Path, found: &mut Vec<Found>) -> Result<()> {
    if is_mailbox(dir) {
        let rel = dir.strip_prefix(root).unwrap_or(dir);
        found.push(Found {
            rel: rel.to_path_buf(),
            dir: dir.to_path_buf(),
            segments: segments_from_rel(rel),
            is_root: rel.as_os_str().is_empty(),
        });
    }

    let entries = fs::read_dir(dir).with_context(|| dir.display().to_string())?;
    for entry in entries {
        let entry = entry.with_context(|| dir.display().to_string())?;
        let file_type = entry
            .file_type()
            .with_context(|| entry.path().display().to_string())?;
        // Symlinks can cycle. Real Maildir trees are plain directories.
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == "cur" || name == "new" || name == "tmp" {
            continue;
        }
        collect(root, &entry.path(), found)?;
    }
    Ok(())
}

fn is_mailbox(dir: &Path) -> bool {
    dir.join("cur").is_dir() || dir.join("new").is_dir()
}

/// Maildir++ stores the hierarchy in one directory name (`.Sent.2024`).
/// A leading dot marks that encoding; other names are real directories.
/// Each piece may be modified UTF-7, which is how Dovecot writes non-ASCII.
pub fn segments_from_rel(rel: &Path) -> Vec<String> {
    if rel.as_os_str().is_empty() {
        return vec!["Inbox".to_string()];
    }
    let mut segments = Vec::new();
    for component in rel.components() {
        let name = component.as_os_str().to_string_lossy();
        if let Some(rest) = name.strip_prefix('.') {
            for part in rest.split('.') {
                if !part.is_empty() {
                    segments.push(decode_utf7(part));
                }
            }
        } else {
            segments.push(decode_utf7(&name));
        }
    }
    if segments.is_empty() {
        segments.push("Inbox".to_string());
    }
    segments
}

fn list_files(dir: &Path) -> Result<Vec<MailFile>> {
    let mut files = Vec::new();
    for (subdir, in_new) in [("cur", false), ("new", true)] {
        let path = dir.join(subdir);
        if !path.is_dir() {
            continue;
        }
        let entries = fs::read_dir(&path).with_context(|| path.display().to_string())?;
        for entry in entries {
            let entry = entry.with_context(|| path.display().to_string())?;
            if !entry
                .file_type()
                .with_context(|| entry.path().display().to_string())?
                .is_file()
            {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let (seen, flagged) = parse_flags(&name, in_new);
            files.push(MailFile {
                path: entry.path(),
                id: message_key(&name),
                unread: !seen,
                flagged,
            });
        }
    }
    files.sort_by(|a, b| a.id.cmp(&b.id).then(a.path.cmp(&b.path)));
    assign_message_ids(&mut files);
    Ok(files)
}

/// UUID v5 of the unique name, the part before `:`. Flags change when a message
/// is read; including them would move the message on the next export.
/// A repeated unique name in one mailbox (the same file in `cur` and `new`) gets
/// a later occurrence mixed in, so the two copies do not share one directory.
fn assign_message_ids(files: &mut [MailFile]) {
    let mut used = HashSet::new();
    for file in files {
        let key = std::mem::take(&mut file.id);
        let mut occurrence = 1u32;
        loop {
            let name = if occurrence == 1 {
                key.clone()
            } else {
                format!("{key}\0{occurrence}")
            };
            let id = message_id(&name);
            if used.insert(id.clone()) {
                file.id = id;
                break;
            }
            occurrence += 1;
        }
    }
}

fn message_id(name: &str) -> String {
    Uuid::new_v5(&MESSAGE_NAMESPACE, name.as_bytes()).to_string()
}

/// `new/` is unseen. In `cur/`, `S` means seen and `F` means flagged.
pub fn parse_flags(name: &str, in_new: bool) -> (bool, bool) {
    let info = name.split_once(':').map(|(_, info)| info).unwrap_or("");
    let flags = info.split_once(',').map(|(_, flags)| flags).unwrap_or("");
    let seen = !in_new && flags.contains('S');
    let flagged = flags.contains('F');
    (seen, flagged)
}

fn message_key(name: &str) -> String {
    name.split(':').next().unwrap_or(name).to_string()
}

pub fn slug(parts: &[String]) -> String {
    let mut out = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        push_slug(&mut out, part);
    }
    trim_dashes(&mut out);
    if out.is_empty() {
        "folder".to_string()
    } else {
        out
    }
}

fn push_slug(out: &mut String, value: &str) {
    let mut dashed = out.ends_with('-') || out.is_empty();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dashed = false;
        } else if !dashed {
            out.push('-');
            dashed = true;
        }
    }
}

fn trim_dashes(value: &mut String) {
    while value.ends_with('-') {
        value.pop();
    }
}

/// IMAP modified UTF-7: `&` starts a base64 UTF-16BE run, `&-` is a literal `&`.
pub fn decode_utf7(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos + 1..];
        if let Some(stripped) = rest.strip_prefix('-') {
            out.push('&');
            rest = stripped;
            continue;
        }
        let end = rest.find('-').unwrap_or(rest.len());
        let encoded = &rest[..end];
        rest = if end < rest.len() {
            &rest[end + 1..]
        } else {
            ""
        };
        match decode_modified_b64(encoded) {
            Some(text) => out.push_str(&text),
            None => {
                out.push('&');
                out.push_str(encoded);
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_modified_b64(input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let standard = input.replace(',', "/");
    let bytes = b64_decode(&standard)?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_be_bytes(*chunk))
        .collect();
    String::from_utf16(&units).ok()
}

fn b64_decode(input: &str) -> Option<Vec<u8>> {
    let mut padded = input.to_string();
    while !padded.len().is_multiple_of(4) {
        padded.push('=');
    }
    let bytes = padded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        if chunk.len() < 4 {
            return None;
        }
        let vals = [
            b64_val(chunk[0])?,
            b64_val(chunk[1])?,
            b64_val(chunk[2])?,
            b64_val(chunk[3])?,
        ];
        out.push((vals[0] << 2) | (vals[1] >> 4));
        if chunk[2] != b'=' {
            out.push((vals[1] << 4) | (vals[2] >> 2));
        }
        if chunk[3] != b'=' {
            out.push((vals[2] << 6) | vals[3]);
        }
    }
    Some(out)
}

fn b64_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        b'=' => Some(0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf7_decodes_accent_and_ampersand() {
        assert_eq!(decode_utf7("Sent&AOk-"), "Senté");
        assert_eq!(decode_utf7("a&-b"), "a&b");
        assert_eq!(decode_utf7("plain"), "plain");
    }

    #[test]
    fn maildirpp_path_splits_on_dots() {
        let segments = segments_from_rel(Path::new(".Sent&AOk-.2024"));
        assert_eq!(segments, vec!["Senté".to_string(), "2024".to_string()]);
        assert_eq!(segments_from_rel(Path::new("")), vec!["Inbox".to_string()]);
    }

    #[test]
    fn message_id_ignores_flags() {
        let name = "1656949930.M704520P1115372.scruffy";
        let id = message_id(&message_key(&format!("{name}:2,S")));
        assert_eq!(id, "11a33764-3c77-5b67-b3d7-ac787c49c116");
        assert_eq!(id, message_id(&message_key(&format!("{name}:2,FS"))));
        assert_ne!(id, message_id("1700000000.older"));
    }

    #[test]
    fn repeated_unique_name_gets_another_id() {
        let mut files = vec![mail_file("same"), mail_file("same")];
        assign_message_ids(&mut files);
        assert_eq!(files[0].id, message_id("same"));
        assert_ne!(files[0].id, files[1].id);
    }

    fn mail_file(key: &str) -> MailFile {
        MailFile {
            path: PathBuf::from(key),
            id: key.to_string(),
            unread: false,
            flagged: false,
        }
    }

    #[test]
    fn cur_flags_and_new_is_unseen() {
        assert_eq!(parse_flags("1700.msg:2,FS", false), (true, true));
        assert_eq!(parse_flags("1700.msg:2,F", true), (false, true));
        assert_eq!(parse_flags("1700.msg", false), (false, false));
    }
}
