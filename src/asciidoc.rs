//! Finds the AsciiDoc elements of a document, as the kinds the page already draws for Markdown.
//! Covers headings, bold, italic, code, links, pictures, passthroughs, lists, code blocks, tables,
//! dividers and admonitions. Attribute lines, block attributes and comments are faint, like Markdown front matter.

use crate::markdown::{Alignment, Callout, CalloutKind, Element, Kind, Room, Row, Span};
use asciidoc_parser::{
    Document, HasSpan, Parser,
    blocks::{AdmonitionBlock, AdmonitionVariant, Block, BreakType, FindBlocks, IsBlock, TableBlock, TableCellContent},
    inlines::{InlineNode, Ref, RefVariant, StyleVariant, Styled},
};

pub fn parse(text: &str) -> Vec<Element> {
    let document = Parser::default().parse(text);
    let mut reader = Reader { text, starts: lines(text).map(|l| l.start).collect(), document: &document, depth: 0, out: vec![] };
    if let Some(title) = document.header().title_source() { reader.heading(title) }
    reader.inlines(document.header().title_inlines().unwrap_or_default());
    reader.blocks(document.child_blocks());
    let mut out = reader.out;
    faint(text, &mut out);
    out.sort_by_key(|e| (e.span.start, std::cmp::Reverse(e.span.end)));
    out
}

struct Reader<'a> { text: &'a str, starts: Vec<usize>, document: &'a Document, depth: usize, out: Vec<Element> }

impl Reader<'_> {
    /// Where a line and column of the parser are in the text; None on a line the parser rewrote, such as `include::`.
    /// Its byte offsets don't count the spaces it drops at the ends of lines.
    fn at(&self, line: usize, column: usize) -> Option<usize> {
        let origin = self.document.source_map().origin_at(line, column);
        let (start, column) = (*self.starts.get(origin.line.checked_sub(1)?)?, origin.col?);
        Some(self.text[start..].char_indices().nth(column - 1).map_or(self.text.len(), |(i, _)| start + i))
    }

    fn span(&self, span: asciidoc_parser::Span) -> Option<Span> {
        let words = span.data();
        let start = self.at(span.line(), span.col())?;
        let end = match words.rsplit_once('\n') {
            None => self.at(span.line(), span.col() + words.chars().count())?,
            Some((before, last)) => self.at(span.line() + before.matches('\n').count() + 1, last.chars().count() + 1)?,
        };
        (start <= end).then_some(start..end)
    }

    /// The line around `at`, without the spaces at its end.
    fn line(&self, at: usize) -> Span {
        let line = crate::markdown::line_at(self.text, at);
        line.start..line.start + self.text[line].trim_end().len()
    }

    fn blocks<'s>(&mut self, blocks: impl Iterator<Item = &'s Block<'s>>) {
        for block in blocks {
            if let Some(title) = block.title_content() { self.inlines(title.inlines()) }
            match block {
                Block::Section(section) => {
                    self.heading(section.section_title_source());
                    self.inlines(section.section_title_inlines());
                }
                Block::ListItem(item) => if let Some(marker) = self.span(item.list_item_marker().span()) { self.item(marker.start) },
                Block::RawDelimited(raw) => self.fence(raw.span()),
                Block::Table(table) => self.table(table),
                Block::Break(rule) if rule.kind() == BreakType::Thematic => if let Some(span) = self.span(rule.span()) {
                    // The span starts at the block attributes, if there are any.
                    let span = self.line(span.end);
                    self.out.push(Element { span, kind: Kind::Rule });
                },
                Block::Media(media) => if let Some(span) = self.span(media.span()) {
                    let line = self.line(span.end);
                    self.out.extend(image(self.text, line.start, &line));
                },
                Block::Admonition(note) => {
                    self.inlines(block.inlines().unwrap_or_default());
                    self.admonition(note);
                    self.depth += 1;
                    self.blocks(block.child_blocks());
                    self.depth -= 1;
                    continue;
                }
                _ => self.inlines(block.inlines().unwrap_or_default()),
            }
            if !matches!(block, Block::Table(_)) { self.blocks(block.child_blocks()) }
        }
    }

    fn heading(&mut self, title: asciidoc_parser::Span) {
        let Some(title) = self.span(title) else { return };
        let span = self.line(title.start);
        let level = self.text[span.clone()].bytes().take_while(|b| b"=#".contains(b)).count() as u8;
        // The sign may be repeated after the title.
        let end = title.start + self.text[title.start..span.end].trim_end_matches('=').trim_end().len();
        if (1..=6).contains(&level) { self.out.push(Element { span, kind: Kind::Heading { level, text: title.start..end } }) }
    }

    /// A list item: `*`, `**`, `-`, `.`, `..`, maybe with `[ ]` or `[x]`.
    fn item(&mut self, start: usize) {
        let span = start..self.line(start).end;
        let body = &self.text[span.clone()];
        let Some(sign) = body.bytes().next().filter(|b| b"*-.".contains(b)) else { return };
        let marker = start..start + body.bytes().take_while(|&b| b == sign).count();
        let after = marker.end + 1;
        let task = ["[ ]", "[x]", "[*]"].iter().find(|mark| self.text[marker.end..span.end].trim_start_matches(' ').starts_with(**mark) && self.text[after..].starts_with(**mark))
            .map(|mark| (after..after + 3, *mark != "[ ]"));
        self.out.push(Element { span, kind: Kind::Item { marker, ordered: sign == b'.', task } });
    }

    /// A block between two equal lines, such as `----`, `....`, `++++` or ` ``` `.
    fn fence(&mut self, block: asciidoc_parser::Span) {
        let Some((first, closing, attributes)) = self.delimiters(block, |body| is_delimiter(body) || body.starts_with("```")) else { return };
        let opening = &self.text[first.clone()];
        // Not `first.end`, which leaves out the spaces at the end of the line.
        let start = (crate::markdown::line_at(self.text, first.start).end + 1).min(self.text.len());
        let end = closing.as_ref().map_or(self.text.len(), |c| c.start.saturating_sub(1)).max(start);
        let language = match opening.strip_prefix("```") {
            Some(language) => language.trim(),
            None => attributes.split(',').nth(1).filter(|_| attributes.starts_with("source") || attributes.starts_with(',')).unwrap_or_default().trim(),
        };
        let span = first.start..closing.as_ref().map_or(self.text.len(), |c| c.end);
        self.out.push(Element { span, kind: Kind::Fence { language: language.to_string(), code: start..end, closing } });
    }

    /// The first and last lines of a delimited block, and what its `[attributes]` say. No last line when it isn't closed.
    fn delimiters(&self, block: asciidoc_parser::Span, opens: fn(&str) -> bool) -> Option<(Span, Option<Span>, &str)> {
        let block = self.span(block)?;
        let (mut at, mut attributes) = (block.start, "");
        let first = loop {
            let line = self.line(at);
            let body = &self.text[line.clone()];
            if opens(body) { break line }
            if let Some(inner) = body.strip_prefix('[').and_then(|b| b.strip_suffix(']')) { attributes = inner }
            at = crate::markdown::line_at(self.text, at).end + 1;
            if at > block.end { return None }
        };
        let opening = &self.text[first.clone()];
        let wanted = if opening.starts_with("```") { "```" } else { opening };
        let last = self.line(block.end);
        let closed = last.start > first.start && self.text[last.clone()] == *wanted;
        Some((first, closed.then_some(last), attributes))
    }

    /// `NOTE: words`, or `[NOTE]` above a paragraph or a block between `====` lines: drawn like a Markdown callout.
    fn admonition(&mut self, note: &AdmonitionBlock) {
        let Some(span) = self.span(note.span()) else { return };
        let (kind, name) = match note.variant() {
            AdmonitionVariant::Note => (CalloutKind::Note, "NOTE"),
            AdmonitionVariant::Tip => (CalloutKind::Tip, "TIP"),
            AdmonitionVariant::Important => (CalloutKind::Important, "IMPORTANT"),
            AdmonitionVariant::Warning => (CalloutKind::Warning, "WARNING"),
            AdmonitionVariant::Caution => (CalloutKind::Caution, "CAUTION"),
        };
        // Other attributes or a title may stand above the line that names the note.
        let named = crate::markdown::lines_in(self.text, &span).into_iter().map(|line| self.line(line.start))
            .find(|line| self.text[line.clone()].trim_start_matches('[').starts_with(name));
        let Some(line) = named else { return };
        let mark = if self.text[line.clone()].starts_with('[') { line } else { line.start..line.start + name.len() };
        // The title's dot and the lines around a block hide, as the box shows them.
        if let Some(title) = note.title_source().and_then(|title| self.span(title)).filter(|title| title.start > mark.end) {
            self.out.push(Element { span: title.start - 1..title.end, kind: Kind::Html { text: title, side: 0.0 } });
        }
        if let Some((first, last, _)) = self.delimiters(note.span(), |body| body == "--" || body.len() >= 4 && body.bytes().all(|b| b == b'=')) {
            self.out.extend([Some(first), last].into_iter().flatten().map(|line| Element { kind: Kind::Html { text: line.end..line.end, side: 0.0 }, span: line }));
        }
        let callout = Callout { kind, collapsed: false, title: mark.end..mark.end, mark };
        self.out.push(Element { span: callout.mark.start..span.end, kind: Kind::Quote { callout: Some(callout), depth: self.depth + 1 } });
    }

    fn table(&mut self, table: &TableBlock) {
        let Some((divider, closing, _)) = self.delimiters(table.span(), |body| body.len() >= 4 && body[1..].bytes().all(|b| b == b'=') && b"|,:!".contains(&body.as_bytes()[0])) else { return };
        let mut rows = vec![];
        for row in table.header_row().into_iter().chain(table.body_rows()).chain(table.footer_row()) {
            // shortcut: cells that hold whole blocks (`a|`) show their text with its signs, and joined cells take one column, until someone needs them.
            let cells: Vec<Span> = row.cells().iter().filter_map(|cell| match cell.content() {
                TableCellContent::Simple(content) => { self.inlines(content.inlines()); self.span(content.original()) }
                _ => self.span(cell.span()),
            }).collect();
            if let (Some(first), Some(last)) = (cells.first(), cells.last()) { rows.push(Row { span: first.start..last.end.max(first.start), cells }) }
        }
        // shortcut: the first row always looks like a header, as Markdown tables have one; tables without a header show it bold too.
        let span = divider.start..closing.map_or(self.text.len(), |c| c.end);
        self.out.push(Element { span, kind: Kind::Table { align: vec![Alignment::None; table.columns().len().max(1)], divider, rows, asciidoc: true } });
    }

    fn inlines(&mut self, nodes: &[InlineNode]) {
        for node in nodes {
            let Some(span) = self.span(node.span()) else { continue };
            match node {
                InlineNode::Styled(styled) => {
                    self.styled(styled, span);
                    self.inlines(&styled.children);
                }
                InlineNode::Ref(link) if link.variant == RefVariant::Link => {
                    self.link(link, span);
                    self.inlines(&link.children);
                }
                InlineNode::Image(_) => self.out.extend(image(self.text, span.start, &span)),
                InlineNode::Raw { .. } => self.passthrough(span),
                _ => {}
            }
        }
    }

    fn styled(&mut self, styled: &Styled, span: Span) {
        let text = self.text;
        let words = &text[span.clone()];
        let sign = match styled.variant {
            StyleVariant::Strong => "*",
            StyleVariant::Emphasis => "_",
            StyleVariant::Code => "`",
            // `"`curly`"` quotes: the backticks hide and the quotes stay.
            StyleVariant::DoubleQuote | StyleVariant::SingleQuote => {
                if words.len() < 4 || !words[1..].starts_with('`') || !words[..words.len() - 1].ends_with('`') { return }
                let inner = span.start + 2..span.end - 2;
                return self.out.push(Element { span: span.start + 1..span.end - 1, kind: Kind::Html { text: inner, side: 0.0 } });
            }
            _ => return,
        };
        // `[.role]*words*` keeps its role in front.
        let role = if words.starts_with('[') { words.find(']').map_or(0, |i| i + 1) } else { 0 };
        let marks = if words[role..].starts_with(&sign.repeat(2)) && words.ends_with(&sign.repeat(2)) && words.len() > role + 4 { 2 } else { 1 };
        // The parser gives a whole table cell or paragraph when it can't tell where a part of it is.
        if words.len() < role + 2 * marks || !words[role..].starts_with(sign) || !words.ends_with(sign) { return }
        let inner = span.start + role + marks..span.end - marks;
        let kind = match styled.variant {
            StyleVariant::Strong => Kind::Bold { text: inner },
            StyleVariant::Emphasis => Kind::Italic { text: inner },
            _ => Kind::Code { text: inner.clone(), code: inner },
        };
        self.out.push(Element { span, kind });
    }

    /// `https://site[words]`, `link:page.adoc[words]`, `mailto:a@b[words]`, `<https://site>` and bare web addresses.
    fn link(&mut self, link: &Ref, span: Span) {
        let words = &self.text[span.clone()];
        if words.starts_with("<http") && words.ends_with('>') {
            let url = span.start + 1..span.end - 1;
            return self.out.push(Element { span, kind: Kind::Link { text: url.clone(), url: self.text[url].to_string(), note: false } });
        }
        if !["http://", "https://", "link:", "mailto:"].iter().any(|start| words.starts_with(start)) { return }
        let skip = if words.starts_with("link:") { 5 } else { 0 };
        let open = words.find('[').filter(|_| words.ends_with(']'));
        let url = span.start + skip..open.map_or(span.end, |i| span.start + i);
        let label = match open {
            Some(open) if open + 2 < words.len() => {
                let inside = span.start + open + 1..span.end - 1;
                // Words may be followed by attributes, as in `[words,window=_blank]`.
                let end = match &link.children[..] {
                    [InlineNode::Text { value, .. }] if !value.is_empty() && self.text[inside.clone()].starts_with(&**value) => inside.start + value.len(),
                    _ => inside.end,
                };
                inside.start..end
            }
            _ => url.clone(),
        };
        self.out.push(Element { span, kind: Kind::Link { text: label, url: self.text[url].to_string(), note: false } });
    }

    /// `++<b>++` shows its words as they are; the `++` hide.
    fn passthrough(&mut self, span: Span) {
        let words = &self.text[span.clone()];
        let marks = words.bytes().take_while(|&b| b == b'+').count().min(3);
        if marks == 0 || words.len() <= 2 * marks || !words.ends_with(&"+".repeat(marks)) { return }
        self.out.push(Element { kind: Kind::Html { text: span.start + marks..span.end - marks, side: 0.0 }, span });
    }
}

/// Attribute lines, block attributes and comments, which the parser doesn't report; not the ones inside code or tables.
fn faint(text: &str, out: &mut Vec<Element>) {
    let mut solid: Vec<Span> = out.iter().filter(|e| matches!(e.kind, Kind::Fence { .. } | Kind::Table { .. })).map(|e| e.span.clone()).collect();
    solid.sort_by_key(|s| s.start);
    // The line that names a note is its heading.
    let notes: Vec<usize> = out.iter().filter(|e| matches!(e.kind, Kind::Quote { .. })).map(|e| e.span.start).collect();
    let mut solid = solid.into_iter().peekable();
    // An open `////` block: where it starts and its delimiter.
    let mut comment: Option<(usize, &str)> = None;
    for line in lines(text) {
        let body = text[line.clone()].trim_end();
        let span = line.start..line.start + body.len();
        if let Some((start, delimiter)) = comment {
            if body == delimiter {
                out.push(Element { span: start..span.end, kind: Kind::Frontmatter });
                comment = None;
            }
            continue;
        }
        while solid.next_if(|s| s.end < line.start).is_some() {}
        if solid.peek().is_some_and(|s| s.start <= line.start) { continue }
        if body.len() >= 4 && body.bytes().all(|b| b == b'/') { comment = Some((line.start, body)) }
        else if is_meta(body) && !notes.contains(&line.start) { out.push(Element { span, kind: Kind::Frontmatter }) }
    }
    if let Some((start, _)) = comment { out.push(Element { span: start..text.len(), kind: Kind::Frontmatter }) }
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

/// `----` listing, `....` literal and `++++` passthrough blocks.
fn is_delimiter(body: &str) -> bool {
    body.len() >= 4 && [b'-', b'.', b'+'].iter().any(|&c| body.bytes().all(|b| b == c))
}

/// `:name: value`, `[source,rust]` and `// a comment`.
fn is_meta(body: &str) -> bool {
    let attribute = body.starts_with(':') && body[1..].find(':').is_some_and(|i| i > 0 && !body[1..=i].contains(' '));
    let block = body.starts_with('[') && body.ends_with(']') && !body.starts_with("[[") || body.starts_with("[[") && body.ends_with("]]");
    attribute || block || body.starts_with("//")
}

/// A cell's letters without AsciiDoc symbols, each with how it looks, and its pictures' addresses and descriptions.
pub fn plain(cell: &str) -> (Vec<(char, u8)>, Vec<(String, String)>) {
    use crate::style::{BOLD, CODE, LINK};
    let elements = parse(cell);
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
fn image(text: &str, at: usize, span: &Span) -> Option<Element> {
    if !text[at..span.end].starts_with("image:") { return None }
    let block = text[at..span.end].starts_with("image::");
    let target = at + if block { 7 } else { 6 };
    let open = target + text[target..span.end].find(|c: char| c.is_whitespace() || c == '[')?;
    if open == target || !text[open..].starts_with('[') { return None }
    let close = closing_bracket(text, open, span.end)?;
    let alt = text[open + 1..close].split(',').next().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    let room = if block { Room::Natural } else { Room::Small };
    Some(Element { span: at..close + 1, kind: Kind::Image { url: text[target..open].to_string(), alt, room } })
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

    #[test]
    fn positions_survive_what_the_parser_rewrites() {
        // Spaces at line ends, comments in a paragraph, attribute values, includes and a block title.
        assert_eq!(kinds("one  \ntwo *b*   \n// note\n{x} `c`").iter().map(|k| k.1.as_str()).collect::<Vec<_>>(), ["*b*", "// note", "`c`"]);
        assert_eq!(names(":b: *strong*\n\nhi {b} then *bold*"), ["meta", "bold bold"]);
        assert_eq!(names("include::missing.adoc[]\n\nafter *bold*"), ["bold bold"]);
        assert_eq!(names(".A *title*\n----\ncode\n----"), ["bold title", "fence  \"code\" true"]);
        // The parser can't tell where the bold words are beside an escaped pipe, so they stay plain.
        assert_eq!(names("|===\n|a \\| *b* |`c`\n|==="), ["table 1", "code c"]);
    }

    #[test]
    fn signs_the_parser_knows() {
        assert_eq!(names("<https://a.b> \\*no* https://c.d[w,window=_blank]"), ["link https://a.b https://a.b", "link w https://c.d"]);
        assert_eq!(names("[source,rust]\n.T\n----\nx\n----\n\n```sh\ny\n```"), ["meta", "fence rust \"x\" true", "fence sh \"y\" true"]);
    }

    #[test]
    fn admonitions() {
        let quotes = |text: &str| parse(text).into_iter().filter_map(|e| match e.kind {
            Kind::Quote { callout: Some(c), depth } => Some((c.kind, text[c.mark].to_string(), text[e.span].to_string(), depth)), _ => None,
        }).collect::<Vec<_>>();
        use crate::markdown::CalloutKind::*;
        assert_eq!(quotes("NOTE: one *b*\ntwo\n\n[TIP]\nthree"), [(Note, "NOTE".into(), "NOTE: one *b*\ntwo".into(), 1), (Tip, "[TIP]".into(), "[TIP]\nthree".into(), 1)]);
        let block = "[WARNING]\n.Title\n====\none\n\n[CAUTION#x]\n=====\ntwo\n=====\n====";
        assert_eq!(quotes(block), [(Warning, "[WARNING]".into(), block.into(), 1), (Caution, "[CAUTION#x]".into(), "[CAUTION#x]\n=====\ntwo\n=====".into(), 2)]);
        // A half-typed block runs to the end, and the words of a note keep their looks.
        assert_eq!(quotes("[IMPORTANT]\n====\nopen")[0].0, Important);
        assert!(names("NOTE: one *b*").contains(&"bold b".to_string()));
        assert!(quotes("NOTE:no\n\nnote: no\n\n----\nTIP: code\n----").is_empty());
    }

    #[test]
    fn half_typed_text() {
        assert_eq!(names("a *b and\n\nnext *c*"), ["bold c"]);
        assert_eq!(names("https://a:b[x] *c*"), ["link x https://a:b", "bold c"]);
        assert_eq!(names("text *a*\n\n----\n*code*"), ["bold a", "fence  \"*code*\" false"]);
        assert_eq!(names("----\n:not: meta\n// code\n----\n////\nopen"), ["fence  \":not: meta\\n// code\" true", "meta"]);
        assert_eq!(names("```\u{a0}\nx"), ["fence  \"x\" false"]);
        for text in ["", "\n", "=", "= ", "* ", "|===", "----", "////", "[", "[]", "``", "**", "****", "++", "++++", "https://", "image:[", "\"``\"", "żółć *ą"] { parse(text); }
    }
}
