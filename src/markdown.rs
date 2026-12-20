//! Finds the Markdown elements of a document and where their symbols are. All positions are byte offsets.

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
pub use pulldown_cmark::Alignment;
use std::ops::Range;

pub type Span = Range<usize>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CalloutKind { Note, Tip, Important, Warning, Caution }

#[derive(Clone, Debug, PartialEq)]
pub struct Callout {
    pub kind: CalloutKind,
    /// `[!NOTE]-` asks to start folded.
    pub collapsed: bool,
    /// `[!NOTE]` with its fold sign and the space after it.
    pub mark: Span,
    pub title: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Heading { level: u8, text: Span },
    Bold { text: Span },
    Italic { text: Span },
    Strike { text: Span },
    /// `code` starts after a language prefix such as `ts:`.
    Code { text: Span, code: Span },
    Link { text: Span, url: String, note: bool },
    Image { url: String, alt: String, room: Room },
    Quote { callout: Option<Callout>, depth: usize },
    Rule,
    Fence { language: String, code: Span, closing: Option<Span> },
    Item { marker: Span, ordered: bool, task: Option<(Span, bool)> },
    Table { align: Vec<Alignment>, divider: Span, rows: Vec<Row> },
    Frontmatter,
    /// An HTML tag pair around `text`. `side` moves its lines: 0 is left, 0.5 the middle, 1 right.
    Html { text: Span, side: f32 },
    /// Running text, for splitting into sentences. `solid` parts must stay in one piece.
    Prose { solid: Vec<Span>, hard_break: bool },
}

/// How wide a picture is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Room { Small, Natural, Exact(f32) }

#[derive(Clone, Debug, PartialEq)]
pub struct Row { pub span: Span, pub cells: Vec<Span> }

#[derive(Clone, Debug, PartialEq)]
pub struct Element { pub span: Span, pub kind: Kind }

/// The line around `at`, without its line break.
pub fn line_at(text: &str, at: usize) -> Span {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

/// Every line touching `span`.
pub fn lines_in(text: &str, span: &Span) -> Vec<Span> {
    let mut lines = vec![line_at(text, span.start)];
    while let Some(last) = lines.last() && last.end < span.end && last.end < text.len() {
        lines.push(line_at(text, last.end + 1));
    }
    lines
}

/// Where a YAML (`---`) or TOML (`+++`) block at the very start ends, or 0 without one.
pub fn frontmatter_end(text: &str) -> usize {
    let first = line_at(text, 0);
    let mark = text[first.clone()].trim_end();
    if mark != "---" && mark != "+++" { return 0 }
    let mut at = first.end;
    while at < text.len() {
        let line = line_at(text, at + 1);
        if text[line.clone()].trim() == mark { return line.end }
        at = line.end;
    }
    0
}

/// Reads `[[note]]` or `[[note|Label]]`, giving the file it names and where the shown label is.
fn note_link(source: &str) -> Option<(String, Span)> {
    let inner = source.strip_prefix("[[")?.strip_suffix("]]")?;
    if inner.contains(['[', ']', '\n']) { return None }
    let (target, shown) = inner.split_once('|').unwrap_or((inner, inner));
    let (target, label) = (target.trim(), shown.trim());
    // Notes only: no web addresses, headings, block references or absolute paths.
    let odd = target.contains(|c: char| ":#?\\".contains(c) || c.is_control());
    if odd || shown.contains('|') || label.is_empty() || target.is_empty() || target.starts_with('/') || target.ends_with('/') { return None }
    let from = 2 + inner.len() - shown.len() + shown.find(label)?;
    let known = target.to_lowercase().ends_with(".md");
    Some((if known { target.into() } else { format!("{target}.md") }, from..from + label.len()))
}

/// Reads a callout's first line. `quote` starts at its `>`.
fn callout(text: &str, quote: usize) -> Option<Callout> {
    let line = quote..line_at(text, quote).end;
    let after = text[line.clone()].strip_prefix('>')?.trim_start_matches([' ', '\t']);
    let start = line.end - after.len();
    let (name, rest) = after.strip_prefix("[!")?.split_once(']')?;
    let kind = match name.to_ascii_lowercase().as_str() {
        "note" => CalloutKind::Note,
        "tip" => CalloutKind::Tip,
        "important" => CalloutKind::Important,
        "warning" => CalloutKind::Warning,
        "caution" => CalloutKind::Caution,
        _ => return None,
    };
    let collapsed = rest.starts_with('-');
    let rest = rest.strip_prefix(['-', '+']).unwrap_or(rest);
    let title = rest.trim_start_matches([' ', '\t']);
    if !rest.is_empty() && title.len() == rest.len() { return None }
    let title = line.end - title.len()..line.end;
    Some(Callout { kind, collapsed, mark: start..title.start, title })
}

/// The quote marks (`> > `) opening a line, starting no earlier than `from`.
pub fn quote_marks(text: &str, line: &Span, from: usize) -> Vec<Span> {
    let mut marks = vec![];
    let mut at = line.start.max(from);
    loop {
        let rest = &text[at..line.end];
        let gap = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if !rest[gap..].starts_with('>') { return marks }
        let end = at + gap + 1;
        let space = usize::from(text[end..line.end].starts_with([' ', '\t']));
        marks.push(at + gap..end + space);
        at = end + space;
    }
}

/// Positions of the `|` signs that separate cells. An escaped `\|` belongs to its cell.
pub fn pipes(text: &str, row: &Span) -> Vec<usize> {
    let bytes = &text.as_bytes()[row.clone()];
    (0..bytes.len()).filter(|&i| bytes[i] == b'|' && (i == 0 || bytes[i - 1] != b'\\')).map(|i| row.start + i).collect()
}

/// A bare web address at the start of `text`, without the punctuation that ends the sentence around it.
fn bare_url(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"))?;
    if !rest.starts_with(|c: char| c.is_alphanumeric()) { return None }
    let mut url = &text[..text.find(|c: char| c.is_whitespace() || "<>`|".contains(c)).unwrap_or(text.len())];
    loop {
        let open = url.matches('(').count() >= url.matches(')').count();
        let cut = url.trim_end_matches(|c: char| ".,;:!?'\"*_~]".contains(c) || (c == ')' && !open));
        if cut.len() == url.len() { return Some(url) }
        url = cut;
    }
}

struct HtmlTag<'a> { span: Span, name: String, closing: bool, attributes: Vec<(String, &'a str)> }

impl HtmlTag<'_> {
    fn get(&self, name: &str) -> Option<String> { self.attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.replace("&amp;", "&")) }
}

/// Reads the HTML tag starting at `start`, which is a `<`.
fn tag_at(text: &str, start: usize) -> Option<HtmlTag<'_>> {
    let mut rest = &text[start + 1..];
    let closing = rest.starts_with('/');
    if closing { rest = &rest[1..] }
    let (name, mut rest) = rest.split_at(rest.find(|c: char| !c.is_ascii_alphanumeric())?);
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) { return None }
    let mut attributes = vec![];
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') { return Some(HtmlTag { span: start..text.len() - after.len(), name: name.to_ascii_lowercase(), closing, attributes }) }
        let (key, after) = rest.split_at(rest.find(|c: char| c.is_whitespace() || "=>/".contains(c))?);
        if key.is_empty() { return None }
        rest = after;
        let Some(after) = after.trim_start().strip_prefix('=') else { attributes.push((key.to_ascii_lowercase(), "")); continue };
        let after = after.trim_start();
        let (value, after) = match after.chars().next()? {
            quote @ ('"' | '\'') => after[1..].split_once(quote)?,
            _ => after.split_at(after.find(|c: char| c.is_whitespace() || c == '>')?),
        };
        attributes.push((key.to_ascii_lowercase(), value));
        rest = after;
    }
}

/// The simple HTML that Markdown files use, as the same elements Markdown makes. Other tags stay visible.
fn html(text: &str, places: &[Span]) -> Vec<Element> {
    let mut out = vec![];
    let mut open: Vec<HtmlTag> = vec![];
    for place in places {
        let mut at = place.start;
        while let Some(found) = text[at..place.end].find('<') {
            let start = at + found;
            if text[start..].starts_with("<!--") { at = text[start..place.end].find("-->").map_or(place.end, |i| start + i + 3); continue }
            let Some(tag) = tag_at(&text[..place.end], start) else { at = start + 1; continue };
            let span = tag.span.clone();
            at = span.end;
            match tag.name.as_str() {
                "img" => if let Some(url) = tag.get("src") {
                    let room = tag.get("width").and_then(|w| w.trim_end_matches("px").parse().ok()).filter(|w| *w >= 1.0).map_or(Room::Natural, Room::Exact);
                    out.push(Element { span, kind: Kind::Image { url, alt: tag.get("alt").unwrap_or_default(), room } });
                },
                "br" | "source" => out.push(Element { span, kind: Kind::Html { text: at..at, side: 0.0 } }),
                "hr" => out.push(Element { span, kind: Kind::Rule }),
                _ if !tag.closing => open.push(tag),
                _ => {
                    let Some(index) = open.iter().rposition(|t| t.name == tag.name) else { continue };
                    let first = open.drain(index..).next().expect("just found");
                    let (inner, span) = (first.span.end..span.start, first.span.start..span.end);
                    let side = match first.get("align").map(|a| a.to_ascii_lowercase()).as_deref() { Some("center") => 0.5, Some("right") => 1.0, _ if tag.name == "center" => 0.5, _ => 0.0 };
                    let kind = match tag.name.as_str() {
                        "b" | "strong" | "summary" => Some(Kind::Bold { text: inner.clone() }),
                        "i" | "em" => Some(Kind::Italic { text: inner.clone() }),
                        "s" | "del" | "strike" => Some(Kind::Strike { text: inner.clone() }),
                        "code" | "kbd" => Some(Kind::Code { text: inner.clone(), code: inner.clone() }),
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some(Kind::Heading { level: tag.name.as_bytes()[1] - b'0', text: inner.clone() }),
                        "a" if first.get("href").is_some() => Some(Kind::Link { text: inner.clone(), url: first.get("href").unwrap_or_default(), note: false }),
                        "a" | "p" | "div" | "center" | "span" | "u" | "ins" | "small" | "sub" | "sup" | "details" | "picture" => Some(Kind::Html { text: inner.clone(), side }),
                        _ => None,
                    };
                    if side > 0.0 && matches!(kind, Some(Kind::Heading { .. })) { out.push(Element { span: span.clone(), kind: Kind::Html { text: inner, side } }) }
                    out.extend(kind.map(|kind| Element { span, kind }));
                }
            }
        }
    }
    // Outer tags first, so that what is inside them has the last word.
    out.sort_by_key(|e| (e.span.start, std::cmp::Reverse(e.span.end)));
    out
}

const CODE_PREFIXES: [&str; 6] = ["ts:", "typescript:", "js:", "javascript:", "py:", "python:"];

struct Run { span: Span, solid: Vec<Span>, hard_break: bool }

pub fn parse(text: &str) -> Vec<Element> {
    let skip = frontmatter_end(text);
    let mut out = vec![];
    if skip > 0 { out.push(Element { span: 0..skip, kind: Kind::Frontmatter }) }

    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_WIKILINKS;
    // Open inline elements: where their first and last child is, which is where their symbols stop.
    let mut open: Vec<(usize, Span)> = vec![];
    let mut quotes = 0;
    let mut run: Option<Run> = None;
    let mut no_prose = 0;
    let mut url_end = 0;
    let mut tags = vec![];

    for (event, span) in Parser::new_ext(&text[skip..], options).into_offset_iter() {
        let span = span.start + skip..span.end + skip;
        let source = &text[span.clone()];
        let trimmed = span.start..span.start + source.trim_end().len();

        let inline = match &event {
            Event::Text(_) | Event::Code(_) | Event::InlineHtml(_) | Event::SoftBreak | Event::HardBreak => true,
            Event::Start(tag) => matches!(tag, Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }),
            Event::End(tag) => matches!(tag, TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image),
            _ => false,
        };
        if inline && no_prose == 0 {
            let run = run.get_or_insert_with(|| Run { span: span.clone(), solid: vec![], hard_break: false });
            run.span.end = run.span.end.max(span.end);
            run.hard_break |= event == Event::HardBreak;
            if open.is_empty() && !matches!(event, Event::Text(_) | Event::SoftBreak | Event::HardBreak | Event::End(_)) { run.solid.push(span.clone()) }
        } else if !inline && let Some(Run { span, solid, hard_break }) = run.take() {
            out.push(Element { span, kind: Kind::Prose { solid, hard_break } });
        }
        if inline && !matches!(event, Event::End(_)) && let Some((_, inside)) = open.last_mut() {
            inside.start = inside.start.min(span.start);
            inside.end = inside.end.max(span.end);
        }

        let mut add = |span: Span, kind: Kind| { out.push(Element { span, kind }); out.len() - 1 };
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    no_prose += 1;
                    let hashes = source.len() - source.trim_start_matches('#').len();
                    let atx = (1..=6).contains(&hashes) && source[hashes..].chars().next().is_none_or(char::is_whitespace);
                    let heading = if atx {
                        let line = &text[span.start..line_at(text, span.start).end.min(span.end)];
                        let body = line[hashes..].trim_start_matches([' ', '\t']);
                        let start = line.len() - body.len();
                        let body = body.trim_end();
                        let bare = body.trim_end_matches('#');
                        let shown = if bare.is_empty() || bare.ends_with([' ', '\t']) { bare.trim_end() } else { body };
                        span.start + start..span.start + start + shown.len()
                    } else {
                        span.start..line_at(text, trimmed.end).start.saturating_sub(1).max(span.start)
                    };
                    add(trimmed, Kind::Heading { level: level as u8, text: heading });
                }
                Tag::Emphasis => { let i = add(span.clone(), Kind::Italic { text: span.start + 1..span.end - 1 }); open.push((i, span.end..span.start)) }
                Tag::Strong => { let i = add(span.clone(), Kind::Bold { text: span.start + 2..span.end - 2 }); open.push((i, span.end..span.start)) }
                Tag::Strikethrough => {
                    let n = if source.starts_with("~~") { 2 } else { 1 };
                    let i = add(span.clone(), Kind::Strike { text: span.start + n..span.end - n });
                    open.push((i, span.end..span.start));
                }
                Tag::Link { link_type, dest_url, .. } => {
                    let note = matches!(link_type, LinkType::WikiLink { .. }).then(|| note_link(source)).flatten()
                        .filter(|_| !text[..span.start].ends_with('[') && !text[span.end..].starts_with(']'));
                    let kind = match (link_type, note) {
                        (_, Some((url, label))) => Some(Kind::Link { text: span.start + label.start..span.start + label.end, url, note: true }),
                        (LinkType::Autolink, _) => Some(Kind::Link { text: span.start + 1..span.end - 1, url: dest_url.to_string(), note: false }),
                        (LinkType::Email, _) => Some(Kind::Link { text: span.start + 1..span.end - 1, url: format!("mailto:{dest_url}"), note: false }),
                        (LinkType::Inline, _) => Some(Kind::Link { text: span.start..span.start, url: dest_url.to_string(), note: false }),
                        // A lone `[word]` or a reference has no address of its own to show or hide.
                        _ => None,
                    };
                    let i = kind.map_or(usize::MAX, |kind| add(span.clone(), kind));
                    open.push((i, span.end..span.start));
                }
                Tag::Image { link_type, dest_url, .. } => {
                    let i = if link_type == LinkType::Inline { add(span.clone(), Kind::Image { url: dest_url.to_string(), alt: String::new(), room: Room::Small }) } else { usize::MAX };
                    open.push((i, span.end..span.start));
                }
                Tag::BlockQuote(_) => {
                    quotes += 1;
                    add(trimmed, Kind::Quote { callout: callout(text, span.start), depth: quotes });
                }
                Tag::CodeBlock(block) => {
                    no_prose += 1;
                    let CodeBlockKind::Fenced(info) = block else { continue };
                    let first = line_at(text, span.start);
                    let last = line_at(text, trimmed.end);
                    let fence = source.as_bytes()[0] as char;
                    let body = text[last.clone()].trim_start_matches([' ', '\t', '>']).trim_end();
                    let closing = (last.start > first.start && body.len() >= 3 && body.chars().all(|c| c == fence))
                        .then(|| trimmed.end - body.len()..trimmed.end);
                    let start = (first.end + 1).min(trimmed.end);
                    let end = if closing.is_some() { (last.start - 1).max(start) } else { trimmed.end.max(start) };
                    let language = info.split([' ', ',', '{']).next().unwrap_or_default().to_string();
                    add(trimmed, Kind::Fence { language, code: start..end, closing });
                }
                Tag::HtmlBlock => { no_prose += 1; tags.push(span) }
                Tag::Item => {
                    let digits = source.len() - source.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                    let marker = span.start..span.start + digits + 1;
                    add(trimmed, Kind::Item { marker, ordered: digits > 0, task: None });
                }
                Tag::Table(align) => {
                    no_prose += 1;
                    let lines = lines_in(text, &trimmed);
                    let line = lines.get(1).cloned().unwrap_or(trimmed.clone());
                    let body = text[line.clone()].trim_start_matches([' ', '\t', '>']);
                    let divider = line.end - body.len()..line.end - body.len() + body.trim_end().len();
                    add(trimmed, Kind::Table { align, divider, rows: vec![] });
                }
                Tag::TableHead | Tag::TableRow => {
                    if let Some(Kind::Table { rows, .. }) = out.iter_mut().rev().map(|e| &mut e.kind).find(|k| matches!(k, Kind::Table { .. })) {
                        let end = line_at(text, span.start).end;
                        rows.push(Row { span: span.start..span.start + text[span.start..end].trim_end().len(), cells: vec![] });
                    }
                }
                Tag::TableCell => {
                    if let Some(Kind::Table { rows, .. }) = out.iter_mut().rev().map(|e| &mut e.kind).find(|k| matches!(k, Kind::Table { .. }))
                        && let Some(row) = rows.last_mut() {
                        let lead = source.len() - source.trim_start_matches([' ', '\t', '|']).len();
                        let body = source[lead..].trim_end_matches([' ', '\t']);
                        let body = if body.ends_with("\\|") { body } else { body.trim_end_matches('|').trim_end() };
                        row.cells.push(span.start + lead..span.start + lead + body.len());
                    }
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::HtmlBlock | TagEnd::Table => no_prose -= 1,
                TagEnd::BlockQuote(_) => quotes -= 1,
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => { open.pop(); }
                TagEnd::Link | TagEnd::Image => {
                    let Some((i, inside)) = open.pop() else { continue };
                    let shift = if tag == TagEnd::Image { 2 } else { 1 };
                    let inside = if inside.start < inside.end { inside } else { span.start + shift..span.start + shift };
                    match out.get_mut(i).map(|e| &mut e.kind) {
                        Some(Kind::Link { text: label, .. }) if label.start == span.start => *label = inside,
                        Some(Kind::Image { alt, .. }) => *alt = text[inside].to_string(),
                        _ => {}
                    }
                }
                _ => {}
            },
            Event::TaskListMarker(checked) => {
                if let Some(Kind::Item { task, .. }) = out.iter_mut().rev().map(|e| &mut e.kind).find(|k| matches!(k, Kind::Item { .. })) {
                    *task = Some((span, checked));
                }
            }
            Event::Code(_) => {
                let ticks = source.len() - source.trim_start_matches('`').len();
                let inner = span.start + ticks..span.end - ticks;
                let shown = &text[inner.clone()];
                let prefix = CODE_PREFIXES.iter().find(|p| shown.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p))).map_or(0, |p| p.len());
                add(span, Kind::Code { text: inner.clone(), code: inner.start + prefix..inner.end });
            }
            Event::InlineHtml(_) => tags.push(span),
            Event::Rule => { add(trimmed, Kind::Rule); }
            Event::Text(_) if open.is_empty() && no_prose_allows_links(no_prose, &out) => {
                let mut at = span.start.max(url_end);
                while at < span.end && let Some(found) = text[at..span.end].find("http") {
                    let start = at + found;
                    at = start + 4;
                    if text[..start].ends_with(|c: char| c.is_alphanumeric()) { continue }
                    // Pulldown cuts text at symbols such as `_`, so read the address from the document itself.
                    let Some(url) = bare_url(&text[start..line_at(text, start).end]) else { continue };
                    url_end = start + url.len();
                    at = url_end;
                    out.push(Element { span: start..url_end, kind: Kind::Link { text: start..url_end, url: url.to_string(), note: false } });
                }
            }
            _ => {}
        }
    }
    if let Some(Run { span, solid, hard_break }) = run { out.push(Element { span, kind: Kind::Prose { solid, hard_break } }) }
    out.extend(html(text, &tags));
    out
}

/// Headings and tables hold no prose to reflow, but their addresses are still links; code and HTML hold neither.
fn no_prose_allows_links(no_prose: usize, out: &[Element]) -> bool {
    no_prose == 0 || out.iter().rev().find(|e| !matches!(e.kind, Kind::Link { .. } | Kind::Code { .. } | Kind::Bold { .. } | Kind::Italic { .. } | Kind::Strike { .. } | Kind::Image { .. }))
        .is_some_and(|e| matches!(e.kind, Kind::Heading { .. } | Kind::Table { .. }))
}
