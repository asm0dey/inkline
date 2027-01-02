//! The commands that change text: tidy tables, one sentence per line, and task boxes.

use crate::markdown::{Alignment, Element, Kind, Span, line_at, lines_in, pipes, quote_marks};

pub type Edit = (Span, String);

pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|(span, _)| span.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (span, insert) in sorted {
        out.push_str(&text[at..span.start]);
        out.push_str(insert);
        at = span.end;
    }
    out + &text[at..]
}

const ABBREVIATIONS: &str = " mr mrs ms dr prof sr jr st rev gen gov sgt cpl pvt capt lt col maj vs etc approx dept est vol govt inc corp ltd co no fig eq ref sec ch pp ed trans ";
const DOTTED: [&str; 13] = ["e.g.", "i.e.", "a.m.", "p.m.", "ph.d.", "m.d.", "b.a.", "m.a.", "b.s.", "m.s.", "u.s.", "u.k.", "u.n."];

/// Whether `before`, which ends in a full stop, ends in an abbreviation or an ellipsis rather than a sentence.
fn ends_in_abbreviation(before: &str) -> bool {
    let word = &before[..before.len() - 1];
    if word.ends_with('.') { return true }
    let tail: String = before.chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<String>().to_lowercase();
    if DOTTED.iter().any(|d| tail.strip_suffix(d).is_some_and(|rest| !rest.ends_with(char::is_alphanumeric))) { return true }
    let letters = word.len() - word.trim_end_matches(|c: char| c.is_ascii_alphabetic()).len();
    let last = word[word.len() - letters..].to_lowercase();
    last.len() == 1 || (!last.is_empty() && ABBREVIATIONS.contains(&format!(" {last} ")))
}

/// "3. Next" on a line of its own would turn into a numbered list.
fn starts_a_list(text: &str) -> bool {
    let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.len() < text.len() && rest.starts_with(['.', ')']) && rest[1..].starts_with(char::is_whitespace)
}

/// Splits prose into sentences, never cutting through a `solid` part such as a link or code.
pub fn split_sentences<'a>(text: &'a str, solid: &[Span]) -> Vec<&'a str> {
    let mut sentences = vec![];
    let mut start = 0;
    for (mark, c) in text.char_indices() {
        if mark < start || !matches!(c, '.' | '!' | '?') { continue }
        let after = text[mark + 1..].trim_start_matches(['\'', '"', '”', '’', '»', ')', '}', ']']);
        let end = text.len() - after.len();
        let rest = after.trim_start();
        let new_sentence = rest.len() < after.len()
            && rest.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit() || "\"'“‘«([".contains(c));
        if !new_sentence || starts_a_list(rest) { continue }
        if c == '.' && ends_in_abbreviation(&text[..=mark]) { continue }
        if solid.iter().any(|s| s.start < end && s.end > end) { continue }
        sentences.push(&text[start..end]);
        start = text.len() - rest.len();
    }
    sentences.push(&text[start..]);
    sentences
}

/// One sentence per line in Markdown, keeping quote marks and list indents.
pub fn sentence_edits(text: &str, elements: &[Element]) -> Vec<Edit> {
    let headers: Vec<&crate::markdown::Callout> = elements.iter()
        .filter_map(|e| match &e.kind { Kind::Quote { callout, .. } => callout.as_ref(), _ => None }).collect();
    elements.iter().filter_map(|element| {
        let Kind::Prose { solid, hard_break: false } = &element.kind else { return None };
        // A callout's title shares a paragraph with its text; leave the title alone.
        let from = match headers.iter().find(|c| c.mark.start == element.span.start) {
            Some(c) if c.title.end >= element.span.end => return None,
            Some(c) => content_start(text, &line_at(text, c.title.end + 1)),
            None => element.span.start + text[element.span.clone()].len() - text[element.span.clone()].trim_start().len(),
        };
        let to = element.span.end.max(from);

        // Join the paragraph into one line, remembering where each kept piece came from.
        let mut joined = String::new();
        let mut pieces = vec![];
        for line in lines_in(text, &(from..to)) {
            let start = if line.start > from { content_start(text, &line) } else { from };
            if line.start > from { joined.truncate(joined.trim_end().len()); joined.push(' ') }
            pieces.push((joined.len(), start));
            joined.push_str(&text[start..line.end.min(to).max(start)]);
        }
        let locate = |at: usize| {
            let (base, start) = pieces.iter().rev().find(|(_, start)| *start <= at).unwrap_or(&pieces[0]);
            base + at.saturating_sub(*start)
        };
        let solid: Vec<Span> = solid.iter().map(|s| locate(s.start)..locate(s.end)).collect();
        let sentences = split_sentences(&joined, &solid);
        if sentences.len() < 2 { return None }

        // Later lines repeat the quote marks; a list marker or task box becomes spaces of the same width.
        let line = line_at(text, from);
        let quoted = quote_marks(text, &line, 0).last().map_or(line.start, |m| m.end);
        let prefix = format!("{}{}", &text[line.start..quoted], text[quoted..from].chars()
            .map(|c| if c == '>' || c.is_whitespace() { c } else { ' ' }).collect::<String>());
        let insert = sentences.join(&format!("\n{prefix}"));
        (insert != text[from..to]).then_some((from..to, insert))
    }).collect()
}

fn content_start(text: &str, line: &Span) -> usize {
    let at = quote_marks(text, line, 0).last().map_or(line.start, |m| m.end);
    let rest = &text[at..line.end];
    line.end - rest.trim_start_matches([' ', '\t']).len()
}

/// Lines that open and close an AsciiDoc block; nothing between a matching pair is touched.
fn is_fence(line: &str) -> bool {
    let only = |c: char, least: usize| line.len() >= least && line.chars().all(|x| x == c);
    line == "--" || "-.=*_+/".chars().any(|c| only(c, 4))
        || (line.starts_with(['|', '!']) && line.len() >= 4 && line[1..].chars().all(|c| c == '='))
}

/// Titles, attributes, anchors, macros, comments and term lists are structure, not prose.
fn is_structure(line: &str) -> bool {
    let marker = |c: char, most: usize| {
        let n = line.len() - line.trim_start_matches(c).len();
        (1..=most).contains(&n) && line[n..].starts_with(char::is_whitespace)
    };
    let attribute = line.strip_prefix(':').and_then(|r| r.split_once(':')).is_some_and(|(name, _)| !name.is_empty() && !name.contains(char::is_whitespace));
    let callout = line.strip_prefix('<').and_then(|r| r.split_once('>'))
        .is_some_and(|(n, r)| (n == "." || (!n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))) && r.starts_with(char::is_whitespace));
    let term = line.match_indices("::").chain(line.match_indices(";;")).any(|(i, m)| {
        let rest = line[i + m.len()..].trim_start_matches(':');
        !line[..i].ends_with([':', '/']) && (rest.is_empty() || rest.starts_with(char::is_whitespace))
    });
    line.is_empty() || marker('=', usize::MAX) || marker('#', 6) || attribute || callout || term
        || (line.starts_with('[') && line.ends_with(']')) || line.starts_with("//")
        || (line.starts_with('.') && line[1..].starts_with(|c: char| c != '.' && !c.is_whitespace()))
        || ["image::", "video::", "audio::", "include::", "toc::"].iter().any(|m| line.starts_with(m))
}

/// The length of a list marker with the spaces around it, or of the plain indent.
fn lead(line: &str) -> (usize, bool) {
    let indent = line.len() - line.trim_start().len();
    let body = &line[indent..];
    let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let marker = if (1..=3).contains(&digits) && body[digits..].starts_with('.') { digits + 1 }
        else if body.starts_with('.') { body.len() - body.trim_start_matches('.').len() }
        else { body.len() - body.trim_start_matches(['*', '-']).len() };
    let gap = body[marker..].len() - body[marker..].trim_start().len();
    if marker > 0 && gap > 0 { (indent + marker + gap, true) } else { (indent, false) }
}

/// `code`, web addresses and AsciiDoc macros such as `link:page[text]`.
fn plain_solids(text: &str) -> Vec<Span> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let length = if let Some(inner) = rest.strip_prefix('`') {
            inner.find('`').filter(|&n| n > 0).map(|n| n + 2)
        } else if rest.starts_with("http://") || rest.starts_with("https://") {
            let url = rest.split(|c: char| c.is_whitespace() || c == '[' || c == ']').next().unwrap_or_default();
            let macro_end = rest[url.len()..].strip_prefix('[').and_then(|r| r.find(']')).map(|n| url.len() + n + 2);
            macro_end.or(Some(url.trim_end_matches(['.', ',', ';', ':', '!', '?']).len()))
        } else if c.is_ascii_alphabetic() {
            let name = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric()).len();
            let target = rest[name..].strip_prefix(':').and_then(|r| r.find(['[', ']', ' ', '\t'])).map(|n| name + 1 + n);
            let found = target.filter(|&t| rest[t..].starts_with('[')).and_then(|t| rest[t..].find(']').map(|n| t + n + 1));
            found.or_else(|| { at += name; None })
        } else { None };
        match length {
            Some(n) => { out.push(at..at + n); at += n }
            None if c.is_ascii_alphabetic() => {}
            None => at += c.len_utf8(),
        }
    }
    out
}

/// One sentence per line for AsciiDoc and plain text.
pub fn format_plain(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let last_at: std::collections::HashMap<&str, usize> = lines.iter().enumerate().map(|(i, l)| (l.trim_end(), i)).collect();
    let mut open: Option<&str> = None;
    lines.iter().enumerate().map(|(i, line)| {
        let trimmed = line.trim_end();
        if let Some(fence) = open {
            if trimmed == fence { open = None }
            return line.to_string();
        }
        if is_fence(trimmed) {
            // Without a partner further down it is an underline or a signature, not a block.
            if last_at[trimmed] > i { open = Some(trimmed) }
            return line.to_string();
        }
        if is_structure(trimmed.trim_start()) { return line.to_string() }
        let (cut, is_list) = lead(line);
        let indent = if is_list { " ".repeat(cut) } else { line[..cut].to_string() };
        format!("{}{}", &line[..cut], split_sentences(&line[cut..], &plain_solids(&line[cut..])).join(&format!("\n{indent}")))
    }).collect::<Vec<_>>().join("\n")
}

fn cells(text: &str, row: &Span) -> Vec<String> {
    let mut cuts = pipes(text, row);
    if cuts.first() != Some(&row.start) { cuts.insert(0, row.start.wrapping_sub(1)) }
    if cuts.last() != Some(&(row.end - 1)) || cuts.len() == 1 { cuts.push(row.end) }
    cuts.windows(2).map(|w| text[w[0].wrapping_add(1)..w[1]].trim().to_string()).collect()
}

fn pad(text: &str, width: usize, align: Alignment) -> String {
    match align {
        Alignment::Right => format!("{text:>width$}"),
        Alignment::Center => format!("{text:^width$}"),
        _ => format!("{text:<width$}"),
    }
}

/// Pads every table so its columns line up. Only spaces and divider dashes change.
pub fn table_edits(text: &str, elements: &[Element]) -> Vec<Edit> {
    let mut edits = vec![];
    for element in elements {
        let Kind::Table { align, divider, rows, .. } = &element.kind else { continue };
        let content: Vec<(Span, Vec<String>)> = rows.iter().map(|r| (r.span.clone(), cells(text, &r.span))).collect();
        let widths: Vec<usize> = (0..align.len())
            .map(|i| content.iter().filter_map(|(_, c)| c.get(i)).map(|c| c.chars().count()).max().unwrap_or(0).max(3)).collect();
        let dashes = align.iter().zip(&widths).map(|(a, w)| {
            let (left, right) = match a { Alignment::None => ("-", "-"), Alignment::Left => (":", "-"), Alignment::Right => ("-", ":"), Alignment::Center => (":", ":") };
            format!("{left}{}{right}|", "-".repeat(*w))
        }).collect::<String>();
        let mut lines = vec![(divider.clone(), format!("|{dashes}"))];
        for (span, row) in content {
            let shown = (0..align.len()).map(|i| format!(" {} |", pad(row.get(i).map_or("", String::as_str), widths[i], align[i]))).collect::<String>();
            // Cells past the header's last column are invisible in Markdown; keep them as they are.
            let extra = row.iter().skip(align.len()).map(|c| format!(" {c} |")).collect::<String>();
            lines.push((span, format!("|{shown}{extra}")));
        }
        edits.extend(lines.into_iter().filter(|(span, line)| text[span.clone()] != *line));
    }
    edits
}

/// Switches the task box on the line holding `at`.
pub fn toggle_task(text: &str, elements: &[Element], at: usize) -> Option<Edit> {
    let line = line_at(text, at);
    elements.iter().find_map(|e| match &e.kind {
        Kind::Item { task: Some((mark, checked)), .. } if mark.start >= line.start && mark.end <= line.end =>
            Some((mark.start + 1..mark.end - 1, if *checked { " " } else { "x" }.to_string())),
        _ => None,
    })
}
