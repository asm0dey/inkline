//! Finds the AsciiDoc elements of a document, as the kinds the page already draws for Markdown.
//! Covers headings, bold, italic, code, links, pictures, passthroughs, lists, code blocks, tables and
//! dividers; admonitions are left as text. Attribute lines, block attributes and comments are faint,
//! like Markdown front matter.

use crate::markdown::{Element, Kind, Room, Span};

pub fn parse(text: &str) -> Vec<Element> {
    let mut out = vec![];
    // An open delimited block: its first line, its delimiter, and the block attributes above it.
    let mut block: Option<(Span, &str, String)> = None;
    let mut attributes = String::new();
    // Running text since the last blank line or block: bold, links and pictures may cross its line breaks.
    let mut run: Option<Span> = None;
    for line in lines(text) {
        let body = text[line.clone()].trim_end();
        if block.as_ref().is_some_and(|(_, delimiter, _)| body != *delimiter) { continue }
        if let Some((first, delimiter, lang)) = block.take() {
            let span = first.start..line.start + body.len();
            let kind = closed(text, &first, delimiter, &lang, Some(line.start..span.end), &mut out);
            out.push(Element { kind, span });
            continue;
        }
        let quiet = body.trim().is_empty() || is_delimiter(body) || is_meta(body);
        if quiet || is_block(body) || item_at(body).is_some() { flush(text, &mut run, &mut out) }
        if body.trim().is_empty() { attributes.clear(); continue }
        if is_delimiter(body) {
            block = Some((line.clone(), body, std::mem::take(&mut attributes)));
            continue;
        }
        if quiet {
            if body.starts_with('[') && !body.starts_with("[[") { attributes = body.to_string() }
            out.push(Element { span: line.start..line.start + body.len(), kind: Kind::Frontmatter });
            continue;
        }
        attributes.clear();
        let line = line.start..line.start + body.len();
        if !block_line(text, &line, &mut out) {
            let words = item(text, &line, &mut out).unwrap_or(line.start);
            run = Some(run.map_or(words, |r| r.start)..line.end);
        }
    }
    flush(text, &mut run, &mut out);
    if let Some((first, delimiter, lang)) = block {
        let kind = closed(text, &first, delimiter, &lang, None, &mut out);
        out.push(Element { kind, span: first.start..text.len() });
    }
    out.sort_by_key(|e| (e.span.start, std::cmp::Reverse(e.span.end)));
    out
}

/// Every line with its position, without its line break.
fn lines(text: &str) -> impl Iterator<Item = Span> + '_ {
    let mut at = 0;
    text.split_inclusive('\n').map(move |piece| {
        let line = at..at + piece.trim_end_matches(['\n', '\r']).len();
        at += piece.len();
        line
    })
}

/// `----` listing, `....` literal, `++++` passthrough and `////` comment blocks, and `|===` tables.
fn is_delimiter(body: &str) -> bool {
    body.len() >= 4 && [b'-', b'.', b'+', b'/'].iter().any(|&c| body.bytes().all(|b| b == c)) || body == "|==="
}

/// `:name: value`, `[source,rust]` and `// a comment`.
fn is_meta(body: &str) -> bool {
    let attribute = body.starts_with(':') && body[1..].find(':').is_some_and(|i| i > 0 && !body[1..=i].contains(' '));
    let block = body.starts_with('[') && body.ends_with(']') && !body.starts_with("[[") || body.starts_with("[[") && body.ends_with("]]");
    attribute || block || body.starts_with("//")
}

/// A delimited block from its first line to `closing`, or to the end of the text when it isn't closed.
fn closed(text: &str, first: &Span, delimiter: &str, attributes: &str, closing: Option<Span>, out: &mut Vec<Element>) -> Kind {
    if delimiter.starts_with('/') { return Kind::Frontmatter }
    let start = (first.end + 1).min(text.len());
    let end = closing.as_ref().map_or(text.len(), |c| c.start.saturating_sub(1)).max(start);
    if delimiter.starts_with('|') { return table(text, first, start..end, attributes, out) }
    let language = attributes.strip_prefix("[source").and_then(|rest| rest.strip_suffix(']'))
        .map(|rest| rest.split(',').nth(1).unwrap_or_default().trim()).unwrap_or_default();
    Kind::Fence { language: language.to_string(), code: start..end, closing }
}

/// A `|===` table: each `|` starts a cell, and rows hold as many cells as the table has columns.
fn table(text: &str, first: &Span, body: Span, attributes: &str, out: &mut Vec<Element>) -> Kind {
    let bytes = text.as_bytes();
    let pipes: Vec<usize> = body.clone().filter(|&i| bytes[i] == b'|' && (i == 0 || bytes[i - 1] != b'\\')).collect();
    // shortcut: cell specifiers such as `2+|` or `a|` stay in the cell before them, until someone writes such tables.
    let cells: Vec<Span> = pipes.iter().enumerate().map(|(n, &pipe)| {
        let cell = pipe + 1..pipes.get(n + 1).copied().unwrap_or(body.end);
        let words = &text[cell.clone()];
        let start = cell.start + words.len() - words.trim_start().len();
        start..start + words.trim().len()
    }).collect();
    for cell in &cells { inline(text, cell.clone(), out) }
    let first_row = lines(&text[body.clone()]).find(|l| !text[body.start + l.start..body.start + l.end].trim().is_empty());
    let on_first = first_row.map_or(1, |l| pipes.iter().filter(|&&p| p >= body.start + l.start && p < body.start + l.end).count());
    let columns = columns(attributes).unwrap_or(on_first).max(1);
    // shortcut: the first row always looks like a header, as Markdown tables have one; tables without a header show it bold too.
    let rows = cells.chunks(columns).map(|row| crate::markdown::Row { span: row[0].start..row[row.len() - 1].end, cells: row.to_vec() }).collect();
    Kind::Table { align: vec![crate::markdown::Alignment::None; columns], divider: first.clone(), rows, asciidoc: true }
}

/// The number of columns `cols="1,2"` or `cols="3*"` asks for.
fn columns(attributes: &str) -> Option<usize> {
    let value = attributes.split("cols=").nth(1)?.trim_start_matches('"');
    let value = &value[..value.find(['"', ']']).unwrap_or(value.len())];
    match value.split_once('*') {
        Some((count, _)) => count.trim().parse().ok(),
        None => Some(value.split(',').count()),
    }
}

/// A cell's letters without AsciiDoc symbols, each with how it looks, and its pictures' addresses and descriptions.
pub fn plain(cell: &str) -> (Vec<(char, u8)>, Vec<(String, String)>) {
    use crate::style::{BOLD, CODE, LINK};
    let mut elements = vec![];
    inline(cell, 0..cell.len(), &mut elements);
    let (mut hidden, mut looks, mut pictures) = (vec![], vec![], vec![]);
    for element in &elements {
        let shown = match &element.kind {
            Kind::Bold { text } => { looks.push((text.clone(), BOLD)); text.clone() }
            Kind::Code { text, .. } => { looks.push((text.clone(), CODE)); text.clone() }
            Kind::Link { text, .. } => { looks.push((text.clone(), LINK)); text.clone() }
            Kind::Italic { text } | Kind::Html { text, .. } => text.clone(),
            Kind::Image { url, alt, .. } => { pictures.push((url.clone(), alt.clone())); element.span.end..element.span.end }
            _ => element.span.clone(),
        };
        hidden.extend([element.span.start..shown.start, shown.end..element.span.end]);
    }
    let mut out: Vec<(char, u8)> = vec![];
    for (at, c) in cell.char_indices().filter(|(at, _)| !hidden.iter().any(|h| h.contains(at))) {
        let space = c.is_whitespace();
        if space && out.last().is_none_or(|(l, _)| *l == ' ') { continue }
        let look = looks.iter().filter(|(span, _)| span.contains(&at)).fold(0, |all, (_, look)| all | look);
        out.push((if space { ' ' } else { c }, look));
    }
    while out.last().is_some_and(|(c, _)| *c == ' ') { out.pop(); }
    (out, pictures)
}

fn flush(text: &str, run: &mut Option<Span>, out: &mut Vec<Element>) {
    if let Some(span) = run.take() { inline(text, span, out) }
}

fn is_rule(body: &str) -> bool { matches!(body, "'''" | "---" | "***") }

/// How many `=` open a heading on this line.
fn heading_marks(body: &str) -> Option<usize> {
    let marks = body.bytes().take_while(|&b| b == b'=').count();
    ((1..=6).contains(&marks) && body[marks..].starts_with(' ') && !body[marks..].trim().is_empty()).then_some(marks)
}

fn is_block(body: &str) -> bool { is_rule(body) || heading_marks(body).is_some() }

/// A divider or a heading; false for anything else.
fn block_line(text: &str, line: &Span, out: &mut Vec<Element>) -> bool {
    let body = &text[line.clone()];
    if is_rule(body) {
        out.push(Element { span: line.clone(), kind: Kind::Rule });
        return true;
    }
    let Some(marks) = heading_marks(body) else { return false };
    let title = body[marks..].trim().trim_end_matches('=').trim_end();
    let start = line.start + body.find(title).unwrap_or(marks + 1);
    let title = start..start + title.len();
    inline(text, title.clone(), out);
    out.push(Element { span: line.clone(), kind: Kind::Heading { level: marks as u8, text: title } });
    true
}

/// A list item's sign and how many times it repeats, after the indent.
fn item_at(body: &str) -> Option<(u8, usize)> {
    let rest = body.trim_start();
    let sign = rest.bytes().next().filter(|b| b"*-.".contains(b))?;
    let count = rest.bytes().take_while(|&b| b == sign).count();
    (count <= 5 && !(sign == b'-' && count > 1) && rest[count..].starts_with(' ') && !rest[count..].trim().is_empty()).then_some((sign, count))
}

/// A list item at the start of `line`: `*`, `**`, `-`, `.`, `..`, maybe with `[ ]` or `[x]`. Gives where its words start.
fn item(text: &str, line: &Span, out: &mut Vec<Element>) -> Option<usize> {
    let body = &text[line.clone()];
    let (sign, count) = item_at(body)?;
    let indent = body.len() - body.trim_start().len();
    let marker = line.start + indent..line.start + indent + count;
    let after = marker.end + 1;
    let task = ["[ ]", "[x]", "[*]"].iter().find(|box_| text[after..line.end].starts_with(*box_)).map(|box_| (after..after + 3, *box_ != "[ ]"));
    let words = task.as_ref().map_or(after, |(mark, _)| (mark.end + 1).min(line.end));
    out.push(Element { span: marker.start..line.end, kind: Kind::Item { marker, ordered: sign == b'.', task } });
    Some(words)
}

/// Bold, italic, code, links, pictures and passthroughs inside `span`.
fn inline(text: &str, span: Span, out: &mut Vec<Element>) {
    let mut at = span.start;
    while at < span.end {
        let rest = &text[at..span.end];
        let c = rest.chars().next().expect("not at the end");
        let found = quotes(text, at, &span, out).or_else(|| passthrough(text, at, &span)).or_else(|| code(text, at, &span, out))
            .or_else(|| image(text, at, &span)).or_else(|| link(text, at, &span, out)).or_else(|| emphasis(text, at, &span, out));
        if let Some((element, end)) = found {
            out.push(element);
            at = end;
        } else {
            at += c.len_utf8();
        }
    }
}

fn word(c: Option<char>) -> bool { c.is_some_and(|c| c.is_alphanumeric() || c == '_') }
fn before(text: &str, at: usize) -> Option<char> { text[..at].chars().next_back() }
fn after(text: &str, at: usize) -> Option<char> { text[at..].chars().next() }

/// Where a pair of `mark` around `at` closes inside `span`: doubled marks close anywhere, single ones only
/// at the end of a word, and only when they open at the start of one.
fn pair(text: &str, at: usize, span: &Span, mark: char) -> Option<(usize, Span)> {
    let double: String = [mark, mark].iter().collect();
    if text[at..span.end].starts_with(&double) {
        let inner = at + 2;
        let close = text[inner..span.end].find(&double)? + inner;
        return (close > inner).then_some((close + 2, inner..close));
    }
    if word(before(text, at)) || after(text, at + 1).is_none_or(char::is_whitespace) { return None }
    let inner = at + 1;
    let mut from = inner;
    loop {
        let close = text[from..span.end].find(mark)? + from;
        let ends_word = !before(text, close).is_some_and(char::is_whitespace) && !word(after(text, close + 1).filter(|_| close + 1 < span.end));
        if close > inner && ends_word { return Some((close + 1, inner..close)) }
        from = close + 1;
    }
}

/// Only the passthroughs inside `span`, such as in code.
fn passthroughs(text: &str, span: &Span, out: &mut Vec<Element>) {
    let mut at = span.start;
    while at < span.end {
        match passthrough(text, at, span) {
            Some((element, end)) => { out.push(element); at = end }
            None => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
}

/// `++<b>++` shows its words as they are; the `++` hide.
fn passthrough(text: &str, at: usize, span: &Span) -> Option<(Element, usize)> {
    if !text[at..span.end].starts_with("++") { return None }
    let inner = at + 2;
    let close = text[inner..span.end].find("++")? + inner;
    (close > inner).then(|| (Element { span: at..close + 2, kind: Kind::Html { text: inner..close, side: 0.0 } }, close + 2))
}

/// `"`curly`"` and `'`curly`'` quotes: the backticks hide and the quotes stay.
fn quotes(text: &str, at: usize, span: &Span, out: &mut Vec<Element>) -> Option<(Element, usize)> {
    let quote = after(text, at).filter(|c| matches!(c, '"' | '\''))?;
    if !text[at + 1..span.end].starts_with('`') { return None }
    let closing = format!("`{quote}");
    let inner = at + 2;
    let close = text[inner..span.end].find(&closing)? + inner;
    inline(text, inner..close, out);
    Some((Element { span: at + 1..close + 1, kind: Kind::Html { text: inner..close, side: 0.0 } }, close + 2))
}

fn code(text: &str, at: usize, span: &Span, out: &mut Vec<Element>) -> Option<(Element, usize)> {
    if !text[at..].starts_with('`') { return None }
    let (end, inner) = pair(text, at, span, '`')?;
    passthroughs(text, &inner, out);
    Some((Element { span: at..end, kind: Kind::Code { text: inner.clone(), code: inner } }, end))
}

/// Where the `]` that closes the `[` at `open` is, counting the pairs inside it.
fn closing_bracket(text: &str, open: usize, end: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, b) in text.as_bytes()[open..end].iter().enumerate() {
        match b {
            b'[' => depth += 1,
            b']' if depth == 1 => return Some(open + i),
            b']' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// `image:badge.svg[CI]` in a sentence, or `image::photo.png[A photo]` on a line of its own.
fn image(text: &str, at: usize, span: &Span) -> Option<(Element, usize)> {
    if word(before(text, at)) || !text[at..span.end].starts_with("image:") { return None }
    let block = text[at..span.end].starts_with("image::");
    let target = at + if block { 7 } else { 6 };
    let open = target + text[target..span.end].find(|c: char| c.is_whitespace() || c == '[')?;
    if open == target || !text[open..].starts_with('[') { return None }
    let close = closing_bracket(text, open, span.end)?;
    let alt = text[open + 1..close].split(',').next().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    let room = if block { Room::Natural } else { Room::Small };
    Some((Element { span: at..close + 1, kind: Kind::Image { url: text[target..open].to_string(), alt, room } }, close + 1))
}

fn emphasis(text: &str, at: usize, span: &Span, out: &mut Vec<Element>) -> Option<(Element, usize)> {
    let mark = after(text, at).filter(|c| matches!(c, '*' | '_'))?;
    let (end, inner) = pair(text, at, span, mark)?;
    inline(text, inner.clone(), out);
    let kind = if mark == '*' { Kind::Bold { text: inner } } else { Kind::Italic { text: inner } };
    Some((Element { span: at..end, kind }, end))
}

/// `https://site[words]`, `link:page.adoc[words]`, `mailto:a@b[words]` and bare web addresses.
fn link(text: &str, at: usize, span: &Span, out: &mut Vec<Element>) -> Option<(Element, usize)> {
    if word(before(text, at)) { return None }
    let rest = &text[at..span.end];
    let skip = if rest.starts_with("link:") { 5 } else if ["https://", "http://", "mailto:"].iter().any(|p| rest.starts_with(p)) { 0 } else { return None };
    let url_len = rest[skip..].find(|c: char| c.is_whitespace() || c == '[').unwrap_or(rest.len() - skip);
    let url = at + skip..at + skip + url_len;
    if url.is_empty() { return None }
    let bracket = url.end;
    let closing = text[bracket..span.end].starts_with('[').then(|| closing_bracket(text, bracket, span.end)).flatten().map(|c| c - bracket);
    let Some(close) = closing else {
        if skip > 0 { return None }
        // A bare address ends before the punctuation that ends its sentence.
        let bare = url.start..url.end - text[url.clone()].len() + text[url.clone()].trim_end_matches(['.', ',', ';', ':', ')', '!', '?']).len();
        return Some((Element { span: bare.clone(), kind: Kind::Link { text: bare.clone(), url: text[bare.clone()].to_string(), note: false } }, bare.end));
    };
    let end = bracket + close + 1;
    let label = if close > 1 { bracket + 1..bracket + close } else { url.clone() };
    if close > 1 { inline(text, label.clone(), out) }
    Some((Element { span: at..end, kind: Kind::Link { text: label, url: text[url].to_string(), note: false } }, end))
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::markdown::Kind;

    fn kinds(text: &str) -> Vec<(String, String)> {
        parse(text).iter().map(|e| {
            let name = match &e.kind {
                Kind::Heading { level, text: t } => format!("h{level} {}", &text[t.clone()]),
                Kind::Bold { text: t } => format!("bold {}", &text[t.clone()]),
                Kind::Italic { text: t } => format!("italic {}", &text[t.clone()]),
                Kind::Code { text: t, .. } => format!("code {}", &text[t.clone()]),
                Kind::Link { text: t, url, .. } => format!("link {} {url}", &text[t.clone()]),
                Kind::Item { marker, ordered, task } => format!("item {} {ordered} {:?}", &text[marker.clone()], task.as_ref().map(|t| t.1)),
                Kind::Fence { language, code, closing } => format!("fence {language} {:?} {}", &text[code.clone()], closing.is_some()),
                Kind::Rule => "rule".into(),
                Kind::Frontmatter => "meta".into(),
                Kind::Table { rows, .. } => format!("table {}", rows.len()),
                other => format!("{other:?}"),
            };
            (name, text[e.span.clone()].to_string())
        }).collect()
    }

    fn names(text: &str) -> Vec<String> { kinds(text).into_iter().map(|k| k.0).collect() }

    #[test]
    fn headings_and_emphasis() {
        assert_eq!(names("= Title\n\n== Part *one* ==\n"), ["h1 Title", "h2 Part *one*", "bold one"]);
        assert_eq!(names("a *b* c_d_e **x**y _i_ `c` * no*"), ["bold b", "bold x", "italic i", "code c"]);
        assert_eq!(names("*bold _and italic_*"), ["bold bold _and italic_", "italic and italic"]);
        assert_eq!(names("=NotAHeading and == x"), Vec::<String>::new());
    }

    #[test]
    fn links() {
        assert_eq!(kinds("See https://a.b/c[the site] and link:x.adoc[X]."), [
            ("link the site https://a.b/c".into(), "https://a.b/c[the site]".into()),
            ("link X x.adoc".into(), "link:x.adoc[X]".into()),
        ]);
        assert_eq!(names("Go to https://a.b/c. Or https://d.e[]"), ["link https://a.b/c https://a.b/c", "link https://d.e https://d.e"]);
    }

    #[test]
    fn pictures_passthroughs_and_paragraphs() {
        assert_eq!(names("https://a.b[image:https://c.d/x.svg?s=1[CI\nbadge]]"), [
            "link image:https://c.d/x.svg?s=1[CI\nbadge] https://a.b",
            "Image { url: \"https://c.d/x.svg?s=1\", alt: \"CI badge\", room: Small }",
        ]);
        assert_eq!(names("runs as *N\nstateless replicas* behind\n\n*not\n\nbold*"), ["bold N\nstateless replicas"]);
        assert_eq!(names("`/++<++u++>++` and \"`quoted`\""), [
            "code /++<++u++>++", "Html { text: 4..5, side: 0.0 }", "Html { text: 10..11, side: 0.0 }", "Html { text: 21..27, side: 0.0 }",
        ]);
        assert_eq!(names("* one\ncontinued *here*\n* two"), ["item * false None", "bold here", "item * false None"]);
    }

    #[test]
    fn tables() {
        let text = "[cols=\"1,1\",options=\"header\"]\n|===\n|Name |Picture\n|*one*\n|image:a.png[An\nA]\n|two |three\n|===\nafter";
        let table = parse(text).into_iter().find_map(|e| match e.kind { Kind::Table { rows, .. } => Some(rows), _ => None }).unwrap();
        let cells: Vec<Vec<&str>> = table.iter().map(|r| r.cells.iter().map(|c| &text[c.clone()]).collect()).collect();
        assert_eq!(cells, [vec!["Name", "Picture"], vec!["*one*", "image:a.png[An\nA]"], vec!["two", "three"]]);
        let (letters, pictures) = super::plain("*one* `x` and image:a.png[An\nA] link:b[B]");
        assert_eq!(letters.iter().map(|l| l.0).collect::<String>(), "one x and B");
        assert_eq!((letters[0].1, letters[4].1, letters[10].1), (crate::style::BOLD, crate::style::CODE, crate::style::LINK));
        assert_eq!(pictures, [("a.png".to_string(), "An A".to_string())]);
        assert_eq!(super::columns("[cols=\"3*\"]"), Some(3));
    }

    #[test]
    fn lists() {
        assert_eq!(names("* one\n** two\n- three\n. first\n.. second\n* [x] done\n* [ ] todo\n*not\n"), [
            "item * false None", "item ** false None", "item - false None", "item . true None", "item .. true None",
            "item * false Some(true)", "item * false Some(false)",
        ]);
    }

    #[test]
    fn blocks() {
        let text = ":toc:\n// note\n[source,rust]\n----\nlet a = *b*;\n----\n'''\n....\nopen";
        assert_eq!(names(text), ["meta", "meta", "meta", "fence rust \"let a = *b*;\" true", "rule", "fence  \"open\" false"]);
        assert_eq!(names("////\nhidden *x*\n////\nafter"), ["meta"]);
    }
}
