//! Finds the AsciiDoc elements of a document, as the kinds the page already draws for Markdown.
//! Covers headings, bold, italic, code, links, lists, code blocks and dividers; tables and admonitions
//! are left as text. Attribute lines, block attributes and comments are faint, like Markdown front matter.

use crate::markdown::{Element, Kind, Span};

pub fn parse(text: &str) -> Vec<Element> {
    let mut out = vec![];
    // An open delimited block: its first line, its delimiter, and the language named above it.
    let mut block: Option<(Span, &str, String)> = None;
    let mut language = String::new();
    for line in lines(text) {
        let body = text[line.clone()].trim_end();
        if block.as_ref().is_some_and(|(_, delimiter, _)| body != *delimiter) { continue }
        if let Some((first, delimiter, lang)) = block.take() {
            let span = first.start..line.start + body.len();
            out.push(Element { kind: closed(text, &first, delimiter, &lang, Some(line.start..span.end)), span });
            continue;
        }
        if is_delimiter(body) {
            block = Some((line.clone(), body, std::mem::take(&mut language)));
            continue;
        }
        if is_meta(body) {
            if let Some(attributes) = body.strip_prefix("[source").and_then(|rest| rest.strip_suffix(']')) {
                language = attributes.split(',').nth(1).unwrap_or_default().trim().to_string();
            }
            out.push(Element { span: line.start..line.start + body.len(), kind: Kind::Frontmatter });
            continue;
        }
        language.clear();
        block_line(text, line.start..line.start + body.len(), &mut out);
    }
    if let Some((first, delimiter, lang)) = block {
        out.push(Element { kind: closed(text, &first, delimiter, &lang, None), span: first.start..text.len() });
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

/// `----` listing, `....` literal, `++++` passthrough and `////` comment blocks.
fn is_delimiter(body: &str) -> bool {
    body.len() >= 4 && [b'-', b'.', b'+', b'/'].iter().any(|&c| body.bytes().all(|b| b == c))
}

/// `:name: value`, `[source,rust]` and `// a comment`.
fn is_meta(body: &str) -> bool {
    let attribute = body.starts_with(':') && body[1..].find(':').is_some_and(|i| i > 0 && !body[1..=i].contains(' '));
    let block = body.starts_with('[') && body.ends_with(']') && !body.starts_with("[[") || body.starts_with("[[") && body.ends_with("]]");
    attribute || block || body.starts_with("//")
}

/// A delimited block from its first line to `closing`, or to the end of the text when it isn't closed.
fn closed(text: &str, first: &Span, delimiter: &str, language: &str, closing: Option<Span>) -> Kind {
    if delimiter.starts_with('/') { return Kind::Frontmatter }
    let start = (first.end + 1).min(text.len());
    let end = closing.as_ref().map_or(text.len(), |c| c.start.saturating_sub(1)).max(start);
    Kind::Fence { language: language.to_string(), code: start..end, closing }
}

/// A line outside any block: a heading, a divider, a list item, or running text.
fn block_line(text: &str, line: Span, out: &mut Vec<Element>) {
    let body = &text[line.clone()];
    if matches!(body, "'''" | "---" | "***") {
        out.push(Element { span: line, kind: Kind::Rule });
        return;
    }
    let marks = body.bytes().take_while(|&b| b == b'=').count();
    if (1..=6).contains(&marks) && body[marks..].starts_with(' ') && !body[marks..].trim().is_empty() {
        let title = body[marks..].trim().trim_end_matches('=').trim_end();
        let start = line.start + body.find(title).unwrap_or(marks + 1);
        let title = start..start + title.len();
        inline(text, title.clone(), out);
        out.push(Element { span: line, kind: Kind::Heading { level: marks as u8, text: title } });
        return;
    }
    let content = item(text, &line, out).unwrap_or(line.start);
    inline(text, content..line.end, out);
}

/// A list item at the start of `line`: `*`, `**`, `-`, `.`, `..`, maybe with `[ ]` or `[x]`. Gives where its words start.
fn item(text: &str, line: &Span, out: &mut Vec<Element>) -> Option<usize> {
    let body = &text[line.clone()];
    let indent = body.len() - body.trim_start().len();
    let rest = &body[indent..];
    let sign = rest.bytes().next().filter(|b| b"*-.".contains(b))?;
    let count = rest.bytes().take_while(|&b| b == sign).count();
    if count > 5 || (sign == b'-' && count > 1) || !rest[count..].starts_with(' ') || rest[count..].trim().is_empty() { return None }
    let marker = line.start + indent..line.start + indent + count;
    let after = marker.end + 1;
    let task = ["[ ]", "[x]", "[*]"].iter().find(|box_| text[after..line.end].starts_with(*box_)).map(|box_| (after..after + 3, *box_ != "[ ]"));
    let words = task.as_ref().map_or(after, |(mark, _)| (mark.end + 1).min(line.end));
    out.push(Element { span: marker.start..line.end, kind: Kind::Item { marker, ordered: sign == b'.', task } });
    Some(words)
}

/// Bold, italic, code and links inside `span`.
fn inline(text: &str, span: Span, out: &mut Vec<Element>) {
    let mut at = span.start;
    while at < span.end {
        let rest = &text[at..span.end];
        let c = rest.chars().next().expect("not at the end");
        if let Some((element, end)) = code(text, at, &span).or_else(|| link(text, at, &span)).or_else(|| emphasis(text, at, &span, out)) {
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

fn code(text: &str, at: usize, span: &Span) -> Option<(Element, usize)> {
    if !text[at..].starts_with('`') { return None }
    let (end, inner) = pair(text, at, span, '`')?;
    Some((Element { span: at..end, kind: Kind::Code { text: inner.clone(), code: inner } }, end))
}

fn emphasis(text: &str, at: usize, span: &Span, out: &mut Vec<Element>) -> Option<(Element, usize)> {
    let mark = after(text, at).filter(|c| matches!(c, '*' | '_'))?;
    let (end, inner) = pair(text, at, span, mark)?;
    inline(text, inner.clone(), out);
    let kind = if mark == '*' { Kind::Bold { text: inner } } else { Kind::Italic { text: inner } };
    Some((Element { span: at..end, kind }, end))
}

/// `https://site[words]`, `link:page.adoc[words]`, `mailto:a@b[words]` and bare web addresses.
fn link(text: &str, at: usize, span: &Span) -> Option<(Element, usize)> {
    if word(before(text, at)) { return None }
    let rest = &text[at..span.end];
    let skip = if rest.starts_with("link:") { 5 } else if ["https://", "http://", "mailto:"].iter().any(|p| rest.starts_with(p)) { 0 } else { return None };
    let url_len = rest[skip..].find(|c: char| c.is_whitespace() || c == '[').unwrap_or(rest.len() - skip);
    let url = at + skip..at + skip + url_len;
    if url.is_empty() { return None }
    let bracket = url.end;
    let closing = text[bracket..span.end].starts_with('[').then(|| text[bracket..span.end].find(']')).flatten();
    let Some(close) = closing else {
        if skip > 0 { return None }
        // A bare address ends before the punctuation that ends its sentence.
        let bare = url.start..url.end - text[url.clone()].len() + text[url.clone()].trim_end_matches(['.', ',', ';', ':', ')', '!', '?']).len();
        return Some((Element { span: bare.clone(), kind: Kind::Link { text: bare.clone(), url: text[bare.clone()].to_string(), note: false } }, bare.end));
    };
    let end = bracket + close + 1;
    let label = if close > 1 { bracket + 1..bracket + close } else { url.clone() };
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
