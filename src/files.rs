//! Reading, writing and finding files without damaging them.

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

pub const TEXT_TYPES: [&str; 9] = ["md", "markdown", "mdown", "mkd", "adoc", "asciidoc", "asc", "txt", "text"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Encoding { pub windows_lines: bool, pub bom: bool }

/// Reads bytes as text, or `None` when they aren't UTF-8 text: saving would damage such a file.
pub fn decode(bytes: &[u8]) -> Option<(String, Encoding)> {
    let raw = std::str::from_utf8(bytes).ok()?;
    if raw.contains('\0') { return None }
    let text = raw.strip_prefix('\u{feff}');
    let windows = raw.matches("\r\n").count();
    // shortcut: a file mixing both line endings is saved with the commoner one, keep them per line if that matters.
    let encoding = Encoding { windows_lines: windows * 2 > raw.matches('\n').count(), bom: text.is_some() };
    Some((text.unwrap_or(raw).replace("\r\n", "\n").replace('\r', "\n"), encoding))
}

pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    let body = if encoding.windows_lines { text.replace('\n', "\r\n") } else { text.to_string() };
    [if encoding.bom { "\u{feff}" } else { "" }, &body].concat().into_bytes()
}

pub fn modified(path: &Path) -> Option<SystemTime> { fs::metadata(path).and_then(|m| m.modified()).ok() }

pub fn is_text(path: &Path) -> bool {
    path.extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| TEXT_TYPES.contains(&e.to_lowercase().as_str()))
}

/// Finds `target` under `base`: the exact name first, then a single match ignoring capitals.
fn find_under(base: &Path, target: &str) -> Option<PathBuf> {
    let exact = base.join(target);
    if exact.is_file() { return Some(exact) }
    let mut current = base.to_path_buf();
    for part in target.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." { current.pop(); continue }
        let names: Vec<String> = fs::read_dir(&current).ok()?.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
        let same: Vec<&String> = if names.iter().any(|n| n == part) { names.iter().filter(|n| *n == part).collect() }
            else { names.iter().filter(|n| n.to_lowercase() == part.to_lowercase()).collect() };
        let [name] = same[..] else { return None };
        current.push(name);
    }
    current.is_file().then_some(current)
}

/// Looks beside the document, then in the open folder.
pub fn find(document: &Path, folder: Option<&Path>, target: &str) -> Option<PathBuf> {
    [document.parent(), folder].into_iter().flatten().find_map(|base| find_under(base, target))
}

/// The text files in a folder and its subfolders. Only an unreadable top folder is an error.
pub fn list(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = vec![];
    for entry in fs::read_dir(folder)?.flatten() {
        let name = entry.file_name();
        let Ok(kind) = entry.file_type() else { continue };
        if name.to_string_lossy().starts_with('.') || name == "node_modules" { continue }
        if kind.is_dir() { found.extend(list(&entry.path()).unwrap_or_default()) }
        else if is_text(&entry.path()) { found.push(entry.path()) }
    }
    found.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    Ok(found)
}

/// `a%20b` as in web addresses.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}
