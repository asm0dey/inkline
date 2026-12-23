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

/// How well `query` matches `path` with its letters in order but not necessarily together, as file finders do;
/// `None` when it doesn't. Letters are matched from the end, so the file's own name wins over its folders,
/// and letters that follow each other, start a word or sit in the file's name score more.
pub fn fuzzy(query: &str, path: &str) -> Option<i64> {
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let text: Vec<char> = path.chars().map(low).collect();
    let name = text.iter().rposition(|c| matches!(c, '/' | '\\')).map_or(0, |i| i + 1);
    let (mut score, mut end, mut next) = (0, text.len(), None);
    for wanted in query.chars().rev().filter(|c| !c.is_whitespace()).map(low) {
        let at = text[..end].iter().rposition(|&c| c == wanted)?;
        score += 1;
        if next == Some(at + 1) { score += 5 }
        if at == 0 || matches!(text[at - 1], '/' | '\\' | '_' | '-' | '.' | ' ') { score += 3 }
        if at >= name { score += 2 }
        (next, end) = (Some(at), at);
    }
    // Among equal matches, shorter paths first.
    Some(score * 1000 - text.len() as i64)
}

#[cfg(test)]
mod tests {
    use super::fuzzy;

    #[test]
    fn fuzzy_matches_letters_in_order() {
        assert!(fuzzy("rdm", "docs/README.md").is_some());
        assert!(fuzzy("mdr", "docs/README.md").is_none());
        assert!(fuzzy("", "a.md").is_some());
        // The file's own name beats the same letters spread over folders.
        assert!(fuzzy("readme", "docs/readme.md") > fuzzy("readme", "r/e/a/d/m/e.md"));
        // Letters together beat letters apart.
        assert!(fuzzy("plan", "notes/plan.md") > fuzzy("plan", "notes/pale-tan.md"));
        // Capitals don't matter.
        assert_eq!(fuzzy("README", "x/readme.md"), fuzzy("readme", "x/readme.md"));
    }
}
