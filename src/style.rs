//! Decides how every piece of a document looks: which symbols hide, and what is drawn in their place.
//! The text itself is never changed.

use std::{collections::BTreeSet, rc::Rc};
use unicode_width::UnicodeWidthChar;
use eframe::egui::{
    Color32, CornerRadius, FontId, Margin, Stroke,
    text::{ByteIndex, LayoutJob, LayoutSection, TextFormat},
};
use crate::{
    code,
    diagrams::{self, Drawing},
    markdown::{Alignment, Callout, CalloutKind, Element, Kind, Room, Row, Span, line_at, lines_in, pipes, quote_marks},
    settings::Settings,
    theme::{Palette, writing},
};

/// The width of one letter of the writing font, as a share of its size.
pub const LETTER: f32 = 0.6;
pub const LINE: f32 = 1.6;
const TINY: f32 = 0.1;
const THUMBNAIL: f32 = 200.0;
const BLOCK_PAD: f32 = 12.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Size(f32),
    Bold,
    Italic,
    Strike,
    Underline,
    Colour(Color32),
    Fade(f32),
    /// Takes no room.
    Hide,
    /// Keeps its room, so columns stay lined up.
    Blank,
    Tint(Color32),
    Height(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Task { at: Span, done: bool },
    Bullet { at: Span },
    Rule { at: Span },
    Quote { span: Span, depth: usize, colour: Color32, tint: Option<Color32> },
    Callout { at: usize, kind: CalloutKind, title_end: usize, body: Option<Span>, folded: bool },
    Code { span: Span, copy: Option<String>, problem: Option<String> },
    Picture { at: usize, url: String, alt: String, size: Option<[f32; 2]> },
    Diagram { at: usize, code: usize, drawing: Rc<Drawing>, size: [f32; 2] },
    Table { head: Span, divider: Span, rows: Vec<Span>, label: Option<(usize, String)>, /// Where each sign goes, and the side it points to.
        align: Vec<(usize, f32)> },
    /// A table too wide for the page, or with pictures, drawn as a grid: each row's cells, each cell's wrapped lines,
    /// the pictures above each cell's text, and each row's height.
    Grid { at: usize, header: bool, cells: Vec<Vec<Vec<Line>>>, widths: Vec<usize>, sides: Vec<f32>, pictures: Vec<Vec<Vec<CellPicture>>>, heights: Vec<f32> },
}

/// A picture in a grid cell, placed from the cell's top left corner; `size` is `None` until it has loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct CellPicture { pub url: String, pub alt: String, pub at: [f32; 2], pub size: Option<[f32; 2]> }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    /// The cursor is on another line: only the result shows.
    Rendered,
    /// The cursor is on this line: symbols are faint.
    Ghost,
    /// The cursor is inside the text: plain Markdown.
    Raw,
}

#[derive(Clone, Copy)]
pub struct View<'a> {
    pub settings: &'a Settings,
    pub palette: &'a Palette,
    /// Text size in points.
    pub size: f32,
    /// Width of the text column in points.
    pub width: f32,
    pub cursor: Option<usize>,
    /// Where the folded callouts start.
    pub folds: &'a BTreeSet<usize>,
    /// How large a picture is, once that is known.
    pub picture: &'a dyn Fn(&str) -> Option<[f32; 2]>,
    /// How many letters wide a piece of text is drawn: emoji and joining marks aren't one letter each.
    pub letters: &'a dyn Fn(&str) -> f32,
    /// Pieces to highlight, such as search results.
    pub found: &'a [Span],
}

#[derive(Debug, Default)]
pub struct Styled {
    pub ops: Vec<(Span, Op)>,
    pub marks: Vec<Mark>,
    /// Extra room before a piece of text.
    leads: Vec<(usize, f32)>,
    /// Where the wrapped part of a line starts.
    hangs: Vec<(usize, f32)>,
    /// Lines that don't start at the left, and how far they move: 0.5 is the middle, 1 the right.
    pub sides: Vec<(usize, f32)>,
}

pub fn visibility(text: &str, cursor: Option<usize>, span: &Span, inside: Option<&Span>) -> Seen {
    let Some(at) = cursor else { return Seen::Rendered };
    if at < line_at(text, span.start).start || at > line_at(text, span.end).end { return Seen::Rendered }
    match inside {
        Some(inside) if at >= inside.start && at <= inside.end => Seen::Raw,
        _ => Seen::Ghost,
    }
}

pub fn callout_name(kind: CalloutKind) -> &'static str {
    match kind {
        CalloutKind::Note => "Note",
        CalloutKind::Tip => "Tip",
        CalloutKind::Important => "Important",
        CalloutKind::Warning => "Warning",
        CalloutKind::Caution => "Caution",
    }
}

/// The lines of a callout under its title, which is what folding hides.
pub fn callout_body(text: &str, element: &Element) -> Option<Span> {
    let Kind::Quote { callout: Some(_), .. } = &element.kind else { return None };
    let first = line_at(text, element.span.start).end;
    (element.span.end > first).then_some(first..element.span.end)
}

/// The program code of a block, without the quote marks or list spacing in front of its lines.
pub fn code_text(text: &str, fence: &Span, code: &Span) -> String {
    let column = fence.start - line_at(text, fence.start).start;
    text[code.clone()].split('\n').map(|line| {
        let lead = line.bytes().take(column).take_while(|b| b" \t>".contains(b)).count();
        &line[lead..]
    }).collect::<Vec<_>>().join("\n")
}

/// The room, in letters, that lines up the columns of a table whose text isn't padded.
/// Letters between grid columns.
pub const GRID_GAP: usize = 3;

/// How a piece of a grid cell looks.
pub const BOLD: u8 = 1;
pub const CODE: u8 = 2;
pub const LINK: u8 = 4;
/// One wrapped line of a grid cell, in pieces that each look one way.
pub type Line = Vec<(String, u8)>;

/// A cell's letters without Markdown symbols, each with how it looks, and its pictures' addresses and descriptions.
fn plain(cell: &str) -> (Vec<(char, u8)>, Vec<(String, String)>) {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let (mut out, mut look, mut pictures) = (vec![], 0u8, vec![]);
    // Inside a picture, the text is its description, not part of the cell's words.
    let mut alt: Option<String> = None;
    let add = |out: &mut Vec<(char, u8)>, t: &str, look: u8| for c in t.chars() {
        let space = c.is_whitespace();
        if space && out.last().is_none_or(|(l, _): &(char, u8)| *l == ' ') { continue }
        out.push((if space { ' ' } else { c }, look));
    };
    for event in Parser::new(cell) {
        if let Some(words) = &mut alt {
            match event {
                Event::End(TagEnd::Image) => if let (Some((_, said)), Some(words)) = (pictures.last_mut(), alt.take()) { *said = words },
                Event::Text(t) | Event::Code(t) => words.push_str(&t),
                _ => {}
            }
            continue
        }
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => { pictures.push((dest_url.to_string(), String::new())); alt = Some(String::new()) }
            Event::Text(t) => add(&mut out, &t, look),
            Event::Code(t) => add(&mut out, &t, look | CODE),
            Event::SoftBreak | Event::HardBreak | Event::InlineHtml(_) => add(&mut out, " ", look),
            Event::Start(Tag::Strong) => look |= BOLD,
            Event::End(TagEnd::Strong) => look &= !BOLD,
            Event::Start(Tag::Link { .. }) => look |= LINK,
            Event::End(TagEnd::Link) => look &= !LINK,
            _ => {}
        }
    }
    while out.last().is_some_and(|(c, _)| *c == ' ') { out.pop(); }
    (out, pictures)
}

/// Column widths in letters: narrow columns keep their width, wide ones share what is left.
/// `cells` holds how many letters each cell would like.
fn column_widths(cells: &[Vec<usize>], columns: usize, letters: usize) -> Vec<usize> {
    let natural: Vec<usize> = (0..columns).map(|i| cells.iter().filter_map(|r| r.get(i)).copied().max().unwrap_or(0).max(1)).collect();
    let mut room = letters.saturating_sub(GRID_GAP * columns.saturating_sub(1));
    let mut widths = natural.clone();
    let mut left: Vec<usize> = (0..columns).collect();
    while !left.is_empty() {
        let share = room / left.len();
        let (small, big): (Vec<usize>, Vec<usize>) = left.iter().partition(|&&i| natural[i] <= share);
        if small.is_empty() { for i in big { widths[i] = share.max(4) } break }
        for i in small { room -= natural[i] }
        left = big;
    }
    widths
}

/// Breaks a cell into lines of at most `width` letters, at spaces where it can.
fn wrap(cell: &[(char, u8)], width: usize) -> Vec<Line> {
    let mut lines: Vec<Vec<(char, u8)>> = vec![vec![]];
    for word in cell.split(|(c, _)| *c == ' ').filter(|w| !w.is_empty()) {
        let mut word = word.to_vec();
        let used = lines.last().map_or(0, Vec::len);
        if used > 0 && used + 1 + word.len() <= width { let line = lines.last_mut().expect("one at least"); line.push((' ', word[0].1)); line.extend(word); continue }
        if used > 0 { lines.push(vec![]) }
        while word.len() > width { lines.last_mut().expect("one at least").extend(word.drain(..width)); lines.push(vec![]) }
        lines.last_mut().expect("one at least").extend(word);
    }
    lines.into_iter().map(|line| {
        let mut pieces: Line = vec![];
        for (c, look) in line {
            match pieces.last_mut() { Some((t, l)) if *l == look => t.push(c), _ => pieces.push((c.to_string(), look)) }
        }
        pieces
    }).collect()
}

fn column_gaps(text: &str, rows: &[Row], divider: &Span, align: &[Alignment], letters: &dyn Fn(&str) -> f32) -> Vec<(usize, f32)> {
    // Every cell with the spaces around it: from one `|` to the next.
    let split = |row: &Span| {
        let mut edges = pipes(text, row);
        if edges.first() != Some(&row.start) { edges.insert(0, row.start) } else { edges[0] += 1 }
        for edge in edges.iter_mut().skip(1) { *edge += 1 }
        if *edges.last().expect("one was added") < row.end { edges.push(row.end + 1) }
        edges.windows(2).map(|w| w[0]..w[1] - 1).collect::<Vec<_>>()
    };
    let pads = pads(text, rows.iter().map(|r| &r.span).chain([divider]), letters);
    let wide = |cell: &Span| letters(&text[cell.clone()]) + pads.iter().filter(|(at, _)| *at > cell.start && *at <= cell.end).map(|(_, n)| n).sum::<f32>();
    let lines: Vec<Vec<Span>> = rows.iter().map(|r| &r.span).chain([divider]).map(split).collect();
    let widths: Vec<f32> = (0..align.len()).map(|i| lines.iter().filter_map(|l| l.get(i)).map(wide).fold(0.0, f32::max)).collect();
    let mut gaps = pads.clone();
    for (index, line) in lines.iter().enumerate() {
        for ((cell, width), side) in line.iter().zip(&widths).zip(align) {
            let room = width - wide(cell);
            let body = &text[cell.clone()];
            let start = cell.end - body.trim_start().len();
            let before = match side { _ if index == rows.len() || start == cell.end => 0.0, Alignment::Right => room, Alignment::Center => room / 2.0, _ => 0.0 };
            gaps.extend([(start, before), (cell.end, room - before)].into_iter().filter(|(_, n)| *n > 0.01));
        }
    }
    // A sign's room and a cell's padding can fall on one spot: they add up.
    gaps.sort_by_key(|(at, _)| *at);
    gaps.dedup_by(|later, kept| if later.0 == kept.0 { kept.1 += later.1; true } else { false });
    gaps
}

/// Room after each sign a font draws narrower than a terminal would, such as ✅ drawn one letter wide:
/// tables written for terminals count those as two letters and line up the text after them.
fn pads<'a>(text: &str, lines: impl Iterator<Item = &'a Span>, letters: &dyn Fn(&str) -> f32) -> Vec<(usize, f32)> {
    lines.flat_map(|line| text[line.clone()].char_indices().map(move |(i, c)| (line.start + i, c)))
        .filter(|(_, c)| !c.is_ascii())
        .filter_map(|(at, c)| {
            let after = at + c.len_utf8();
            let room = UnicodeWidthChar::width(c).unwrap_or(0) as f32 - letters(&text[at..after]);
            (room > 0.01).then_some((after, room))
        })
        .collect()
}

/// Where each letter of a line lands, in letters, once the columns are lined up.
fn column(text: &str, gaps: &[(usize, f32)], line: &Span, at: usize, letters: &dyn Fn(&str) -> f32) -> f32 {
    letters(&text[line.start..at]) + gaps.iter().filter(|(g, _)| *g >= line.start && *g <= at).map(|(_, n)| n).sum::<f32>()
}

pub fn style(text: &str, elements: &[Element], view: &View) -> Styled {
    let mut out = Styled::default();
    for span in view.found { out.ops.push((span.clone(), Op::Tint(view.palette.found))) }
    if !view.settings.enabled { return out }

    let tables: Vec<_> = elements.iter().filter(|e| matches!(e.kind, Kind::Table { .. })).map(|e| &e.span).collect();
    let lined_up = vec![None; tables.len()];
    let mut styler = Styler { text, view: *view, letter: view.size * LETTER, base: (view.size * LINE).round(), tables, lined_up, out, quote_end: 0, quoted: Default::default() };
    for element in elements {
        let span = &element.span;
        match &element.kind {
            Kind::Prose { .. } => {}
            Kind::Frontmatter => styler.frontmatter(span),
            Kind::Heading { level, text: title } => styler.heading(span, *level, title),
            Kind::Bold { text: inner } | Kind::Italic { text: inner } | Kind::Strike { text: inner } => styler.emphasis(element, inner),
            Kind::Code { text: inner, code } => styler.inline_code(span, inner, code),
            Kind::Link { text: label, .. } => styler.link(span, label),
            Kind::Html { text: inner, side } => styler.html(span, inner, *side),
            Kind::Image { url, alt, room } => styler.image(span, url, alt, room),
            Kind::Item { marker, ordered, task } => styler.item(marker, *ordered, task),
            Kind::Quote { callout, depth } => styler.quote(element, callout, *depth),
            Kind::Rule => styler.rule(span),
            Kind::Fence { language, code, closing } => styler.fence(span, language, code, closing),
            Kind::Table { align, divider, rows, header, asciidoc } => styler.table(span, align, divider, rows, *header, *asciidoc),
        }
    }
    styler.finish()
}

/// What styling every element reads, and what has been decided so far.
struct Styler<'a> {
    text: &'a str,
    view: View<'a>,
    letter: f32,
    base: f32,
    tables: Vec<&'a Span>,
    /// For each table lined up as text, the width of one of its letters and the side each column leans to.
    lined_up: Vec<Option<(f32, Vec<Alignment>)>>,
    out: Styled,
    quote_end: usize,
    /// Room taken by quote bars, for every line of a quote. Inner quotes come later and win.
    quoted: std::collections::BTreeMap<usize, f32>,
}

impl Styler<'_> {
    fn in_table(&self, at: usize) -> bool { self.table_at(at).is_some() }

    fn table_at(&self, at: usize) -> Option<usize> {
        let index = self.tables.partition_point(|t| t.start <= at).checked_sub(1)?;
        (at < self.tables[index].end).then_some(index)
    }

    /// Hidden text inside tables keeps its width so columns stay put: at the end of its cell when the table
    /// is lined up as text, so the cell's words still start where the column does; else where it was.
    fn syntax(&mut self, span: Span, seen: Seen) {
        if span.start >= span.end { return }
        let op = match seen {
            Seen::Raw => return,
            Seen::Ghost => Op::Fade(self.view.settings.ghost_opacity),
            Seen::Rendered => match self.table_at(span.start) {
                None => Op::Hide,
                Some(table) if self.lined_up[table].is_some() => { self.hidden_in_cell(&span, table); Op::Hide }
                Some(_) => Op::Blank,
            },
        };
        self.out.ops.push((span, op));
    }

    /// Gives the room of symbols hidden in a table cell to the cell's ends, on the side its column leans away from.
    fn hidden_in_cell(&mut self, span: &Span, table: usize) {
        let Some((wide, align)) = &self.lined_up[table] else { return };
        let (text, line) = (self.text, line_at(self.text, span.start));
        let signs = pipes(text, &line);
        let edge = signs.iter().rev().find(|&&p| p < span.start).map_or(line.start, |p| p + 1);
        let start = edge + text[edge..span.start].len() - text[edge..span.start].trim_start().len();
        let end = signs.iter().copied().find(|&p| p >= span.end).unwrap_or(line.end);
        // A `|` opening the line stands before the first column.
        let opened = text[line.clone()].trim_start().starts_with('|');
        let column = signs.iter().filter(|&&p| p < span.start).count() - usize::from(opened);
        let before = match align.get(column) { Some(Alignment::Right) => 1.0, Some(Alignment::Center) => 0.5, _ => 0.0 };
        let room = (self.view.letters)(&text[span.clone()]) * wide;
        self.out.leads.extend([(start, room * before), (end, room * (1.0 - before))].into_iter().filter(|(_, n)| *n > 0.01));
    }

    /// An element whose symbols stand on both sides of its text.
    fn around(&mut self, span: &Span, inner: &Span) {
        let seen = visibility(self.text, self.view.cursor, span, Some(inner));
        self.syntax(span.start..inner.start, seen);
        self.syntax(inner.end..span.end, seen);
    }

    fn finish(self) -> Styled {
        let Styler { mut out, quoted, .. } = self;
        for (line, room) in &mut out.hangs { *room += quoted.get(line).unwrap_or(&0.0) }
        out.leads.extend(quoted.clone());
        // Items come last, so that their own hanging wins over the plain one of their quote.
        out.hangs = quoted.into_iter().chain(std::mem::take(&mut out.hangs)).collect();
        out
    }

    fn frontmatter(&mut self, span: &Span) {
        let text = self.text;
        let content = line_at(text, span.start).end + 1..line_at(text, span.end).start.saturating_sub(1);
        if self.view.settings.metadata && visibility(text, self.view.cursor, span, Some(&content)) != Seen::Raw { self.out.ops.push((span.clone(), Op::Fade(0.6))) }
    }

    fn heading(&mut self, span: &Span, level: u8, title: &Span) {
        let view = self.view;
        if !view.settings.headings { return }
        let scale = [1.5, 1.35, 1.2, 1.1, 1.0, 1.0][usize::from(level - 1)];
        let room = if level < 4 { 1.8 } else { LINE };
        self.out.ops.extend([(span.clone(), Op::Size(scale)), (span.clone(), Op::Bold), (span.clone(), Op::Colour(view.palette.heading)), (span.clone(), Op::Height((view.size * scale * room).round()))]);
        if level == 6 { self.out.ops.push((span.clone(), Op::Fade(0.85))) }
        self.around(span, title);
    }

    fn emphasis(&mut self, element: &Element, inner: &Span) {
        if !self.view.settings.emphasis { return }
        self.out.ops.push((inner.clone(), match element.kind { Kind::Bold { .. } => Op::Bold, Kind::Italic { .. } => Op::Italic, _ => Op::Strike }));
        self.around(&element.span, inner);
    }

    fn inline_code(&mut self, span: &Span, inner: &Span, code: &Span) {
        let (text, p) = (self.text, self.view.palette);
        if !self.view.settings.inline_code { return }
        self.out.ops.push((inner.clone(), Op::Tint(p.tint)));
        if code.start > inner.start {
            self.out.ops.push((inner.start..code.start, Op::Fade(0.5)));
            for (at, token) in code::tokens(&text[inner.start..code.start - 1], &text[code.clone()]).iter() {
                self.out.ops.push((code.start + at.start..code.start + at.end, Op::Colour(token.colour(p))));
            }
        }
        self.around(span, inner);
    }

    fn link(&mut self, span: &Span, label: &Span) {
        if !self.view.settings.links { return }
        self.out.ops.extend([(label.clone(), Op::Colour(self.view.palette.accent)), (label.clone(), Op::Underline)]);
        self.around(span, label);
    }

    fn html(&mut self, span: &Span, inner: &Span, side: f32) {
        let (text, cursor) = (self.text, self.view.cursor);
        for tag in [span.start..inner.start, inner.end..span.end] {
            let seen = visibility(text, cursor, &tag, Some(inner));
            self.syntax(tag, seen);
        }
        // shortcut: `<br>` shows as a gap, because the page can't break a line the file doesn't break.
        if inner.is_empty() { self.out.leads.push((span.end, self.letter)) }
        if side > 0.0 { self.out.sides.extend(lines_in(text, span).iter().filter(|l| visibility(text, cursor, l, None) == Seen::Rendered).map(|l| (l.start, side))) }
    }

    fn image(&mut self, span: &Span, url: &str, alt: &str, room: &Room) {
        let (view, letter) = (self.view, self.letter);
        if !view.settings.images { return }
        let seen = visibility(self.text, view.cursor, span, Some(span));
        // Without its size yet, or without the picture at all, one line is enough for the message.
        let size = (view.picture)(url).map(|[w, h]| {
            let shown = match room { Room::Small => w.min(THUMBNAIL), Room::Natural => w, Room::Exact(width) => *width }
                // The hidden letters beside it need a little room too, or they wrap onto a line of their own.
                .min(view.width - 16.0 - span.len() as f32 * TINY * LETTER);
            [shown, h * shown / w]
        });
        let [w, h] = size.unwrap_or([letter * 14.0, self.base]);
        if seen == Seen::Rendered {
            if self.in_table(span.start) { return }
            self.out.ops.extend([(span.clone(), Op::Hide), (span.start..span.start + 1, Op::Height(h + 8.0))]);
            self.out.leads.push((span.start + 1, w + 8.0));
            self.out.marks.push(Mark::Picture { at: span.start, url: url.to_owned(), alt: alt.to_owned(), size });
        } else { self.out.ops.push((span.clone(), Op::Fade(0.6))) }
    }

    fn item(&mut self, marker: &Span, ordered: bool, task: &Option<(Span, bool)>) {
        let (text, s, p) = (self.text, self.view.settings, self.view.palette);
        let out = &mut self.out;
        let row = line_at(text, marker.start);
        let last = task.as_ref().map_or(marker.end, |(mark, _)| mark.end);
        let content = (last + 1).min(row.end)..row.end;
        let seen = visibility(text, self.view.cursor, marker, Some(&content));
        let before = quote_marks(text, &row, row.start).last().map_or(row.start, |m| m.end);
        let mut room = text[before..content.start].chars().count() as f32;
        match task {
            Some((mark, done)) => if s.tasks && seen != Seen::Raw {
                if *done { out.ops.extend([(content.clone(), Op::Strike), (content.clone(), Op::Fade(0.6))]) }
                if seen == Seen::Ghost { out.ops.push((marker.start..mark.end, Op::Fade(s.ghost_opacity))) }
                else {
                    room -= (mark.start - marker.start) as f32;
                    out.ops.extend([(marker.start..mark.start, Op::Hide), (mark.clone(), Op::Blank)]);
                    out.marks.push(Mark::Task { at: mark.clone(), done: *done });
                }
            },
            None => if s.lists && seen != Seen::Raw {
                if ordered { out.ops.push((marker.clone(), Op::Colour(p.accent))) }
                else if seen == Seen::Ghost { out.ops.push((marker.clone(), Op::Fade(s.ghost_opacity))) }
                else {
                    out.ops.push((marker.clone(), Op::Blank));
                    out.marks.push(Mark::Bullet { at: marker.clone() });
                }
            },
        }
        if s.lists { out.hangs.push((row.start, room * self.letter)) }
    }

    fn quote(&mut self, element: &Element, callout: &Option<Callout>, depth: usize) {
        let (text, view, s, p) = (self.text, self.view, self.view.settings, self.view.palette);
        let span = &element.span;
        if !s.quotes { return }
        // AsciiDoc notes have no quote marks.
        if text[span.start..].starts_with('>') { self.quote_end = self.quote_end.max(span.end) }
        let callout = callout.as_ref().filter(|_| s.callouts);
        let colour = callout.map_or(p.bar, |c| p.callout(c.kind));
        let indent = view.size * 1.2 * depth as f32;
        for line in lines_in(text, span) {
            self.quoted.insert(line.start, indent);
            if depth > 1 { continue }
            // Only the line being edited shows its marks; the rest of the quote stays drawn.
            let seen = visibility(text, view.cursor, &line, None);
            for mark in quote_marks(text, &line, line.start) {
                self.out.ops.push((mark, if seen == Seen::Rendered { Op::Hide } else { Op::Fade(0.4) }));
            }
        }
        self.out.marks.push(Mark::Quote { span: span.clone(), depth, colour, tint: match callout { Some(c) => Some(p.callout(c.kind).gamma_multiply(0.08)), None => (p.quote != p.page).then_some(p.quote) } });
        let Some(callout) = callout else {
            if s.italic_quotes { self.out.ops.push((span.clone(), Op::Italic)) }
            return;
        };
        self.callout(element, callout, colour, indent);
    }

    /// The title line of a callout, and its body when folded.
    fn callout(&mut self, element: &Element, callout: &Callout, colour: Color32, indent: f32) {
        let (text, view) = (self.text, self.view);
        let span = &element.span;
        self.out.ops.extend([(callout.title.clone(), Op::Bold), (callout.title.clone(), Op::Colour(colour))]);
        let body = callout_body(text, element);
        let folded = body.is_some() && view.folds.contains(&span.start);
        let first = line_at(text, span.start);
        if visibility(text, view.cursor, &(span.start..span.start), None) == Seen::Rendered {
            if callout.title.is_empty() {
                // `[!NOTE]` without a title of its own, or AsciiDoc's `[NOTE]` and `NOTE:`: the typed name becomes the title.
                let start = callout.mark.start + text[callout.mark.clone()].find(char::is_alphabetic).unwrap_or(0);
                let name = start..start + callout_name(callout.kind).len();
                self.out.ops.extend([(callout.mark.start..name.start, Op::Hide), (name.end..callout.mark.end, Op::Hide), (name.clone(), Op::Bold), (name, Op::Colour(colour))]);
            } else { self.out.ops.push((callout.mark.clone(), Op::Hide)) }
            self.quoted.insert(first.start, indent + view.size * 1.5);
            self.out.marks.push(Mark::Callout { at: span.start, kind: callout.kind, title_end: first.end, body: body.clone(), folded });
        }
        if folded && let Some(body) = body { self.out.ops.extend([(body.clone(), Op::Hide), (body, Op::Height(0.0))]) }
    }

    fn rule(&mut self, span: &Span) {
        if !self.view.settings.rules { return }
        let seen = visibility(self.text, self.view.cursor, span, None);
        self.syntax(span.clone(), seen);
        if seen == Seen::Rendered { self.out.marks.push(Mark::Rule { at: span.clone() }) }
    }

    fn fence(&mut self, span: &Span, language: &str, code: &Span, closing: &Option<Span>) {
        let (text, view, s, p, letter) = (self.text, self.view, self.view.settings, self.view.palette, self.letter);
        if !s.code_blocks { return }
        let first = line_at(text, span.start);
        let last = line_at(text, span.end);
        let inside = first.end + 1..if closing.is_some() { last.start - 1 } else { last.end };
        let seen = visibility(text, view.cursor, span, Some(&inside));
        let diagram = language == "mermaid" && s.diagrams;
        let source = code_text(text, span, code);
        let mut problem = None;
        if diagram && !source.trim().is_empty() && seen != Seen::Raw {
            let drawing = diagrams::draw(&source, s.diagram_style, p);
            let size = match &*drawing {
                Drawing::Failed(message) => { problem = Some(format!("This diagram can't be drawn: {message}")); None }
                Drawing::Picture { size: [w, h], .. } => {
                    let scale = (view.size / 16.0).min(view.width / w);
                    Some([w * scale, h * scale])
                }
                Drawing::Text(lines) => Some([lines.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * letter, lines.lines().count() as f32 * view.size * 1.3]),
            };
            if let Some(size) = size.filter(|_| seen == Seen::Rendered) {
                let lines = first.start..last.end;
                self.out.ops.extend([(lines.clone(), Op::Hide), (lines, Op::Height(0.0)), (span.start..span.start + 1, Op::Height(size[1] + 16.0))]);
                self.out.marks.push(Mark::Diagram { at: span.start, code: code.start, drawing, size });
                return;
            }
        }
        if seen != Seen::Raw {
            self.out.ops.push((span.start..first.end, Op::Fade(s.ghost_opacity)));
            if let Some(closing) = closing { self.out.ops.push((closing.clone(), Op::Fade(s.ghost_opacity))) }
        }
        // Code inside a quote has quote marks between its lines, which the colouring can't read.
        if span.start >= self.quote_end {
            for (at, token) in code::tokens(language, &text[code.clone()]).iter() {
                self.out.ops.push((code.start + at.start..code.start + at.end, Op::Colour(token.colour(p))));
            }
        }
        for line in lines_in(text, span) {
            let column = text[line.clone()].bytes().take(span.start - first.start).take_while(|b| b" \t>".contains(b)).count();
            if column < line.len() { self.out.leads.push((line.start + column, BLOCK_PAD)) }
        }
        let copy = (s.copy_button && !diagram && !source.is_empty()).then_some(source);
        self.out.marks.push(Mark::Code { span: span.clone(), copy, problem });
    }

    fn table(&mut self, span: &Span, align: &[Alignment], divider: &Span, rows: &[Row], header: bool, asciidoc: bool) {
        let (text, view, s) = (self.text, self.view, self.view.settings);
        if !s.tables { return }
        if asciidoc {
            if visibility(text, view.cursor, span, None) == Seen::Rendered { self.grid(span, align, rows, header, crate::asciidoc::plain) }
            return;
        }
        let lines = lines_in(text, span);
        // A table wider than the page gets smaller letters, because wrapped rows can't be read.
        let mut gaps = column_gaps(text, rows, divider, align, view.letters);
        let widest = lines.iter().map(|l| column(text, &gaps, l, l.end, view.letters)).fold(0.0, f32::max) * self.letter;
        // A table a little too wide gets smaller letters; a much wider one keeps them readable and wraps.
        let fit = view.width / widest * 0.98;
        let scale = if fit < 1.0 && fit >= 0.85 { fit } else { 1.0 };
        if scale < 1.0 { self.out.ops.push((span.clone(), Op::Size(scale))) }
        let wide = self.letter * scale;
        // Pictures can only show in a grid.
        let pictures = s.images && rows.iter().any(|r| r.cells.iter().any(|c| text[c.clone()].contains("![")));
        if (widest * scale > view.width || pictures) && visibility(text, view.cursor, span, None) == Seen::Rendered { self.grid(span, align, rows, header, plain); return }
        let wrapped = widest * scale > view.width;
        if let Some(table) = self.table_at(span.start) && !wrapped { self.lined_up[table] = Some((wide, align.to_vec())) }
        if wrapped && let Some(head) = rows.first() { self.wrap_columns(&lines, &mut gaps, head, rows, wide) }
        self.out.leads.extend(gaps.into_iter().map(|(at, n)| (at, n * wide)));
        let editing = visibility(text, view.cursor, span, None) != Seen::Rendered;
        if visibility(text, view.cursor, divider, None) == Seen::Rendered {
            self.out.ops.push((divider.clone(), if editing { Op::Fade(s.ghost_opacity) } else { Op::Blank }));
        }
        let signs = self.table_rows(rows, align, wrapped);
        let first = line_at(text, span.start);
        let above = (first.start > 0).then(|| line_at(text, first.start - 1)).filter(|l| text[l.clone()].trim().is_empty());
        let label = above.filter(|_| !editing).map(|l| (l.start, format!("Table  {} × {}", align.len(), rows.len())));
        if let Some(head) = rows.first() {
            let whole = |span: &Span| span.start..span.end;
            self.out.marks.push(Mark::Table { head: whole(&head.span), divider: if editing { 0..0 } else { divider.clone() }, rows: rows.iter().map(|r| r.span.clone()).collect(), label, align: signs });
        }
    }

    /// Too wide to line up as text, or holding pictures: hide it and draw a grid whose cells wrap inside their column.
    fn grid(&mut self, span: &Span, align: &[Alignment], rows: &[Row], header: bool, plain: fn(&str) -> (Vec<(char, u8)>, Vec<(String, String)>)) {
        let (text, view, letter, base) = (self.text, self.view, self.letter, self.base);
        let cells: Vec<Vec<(Vec<(char, u8)>, Vec<(String, String)>)>> = rows.iter().map(|r| r.cells.iter().map(|c| plain(&text[c.clone()])).collect()).collect();
        let natural = |url: &str| (view.picture)(url).unwrap_or([letter * 14.0, base]);
        let wanted: Vec<Vec<usize>> = cells.iter().map(|r| r.iter().map(|(letters, pictures)| {
            let widest = pictures.iter().map(|(url, _)| natural(url)[0].min(view.width)).fold(0.0, f32::max);
            letters.len().max((widest / letter).ceil() as usize)
        }).collect()).collect();
        let widths = column_widths(&wanted, align.len(), (view.width / letter) as usize);
        let placed: Vec<Vec<(Vec<CellPicture>, f32)>> = cells.iter().map(|r| r.iter().zip(&widths).map(|((_, pictures), w)| self.place(pictures, *w as f32 * letter)).collect()).collect();
        let cells: Vec<Vec<Vec<Line>>> = cells.iter().map(|r| r.iter().zip(&widths).map(|((letters, pictures), w)| {
            // A cell with only pictures needs no empty line under them.
            if letters.is_empty() && !pictures.is_empty() { vec![] } else { wrap(letters, *w) }
        }).collect()).collect();
        let heights: Vec<f32> = cells.iter().zip(&placed).map(|(r, p)| r.iter().zip(p).map(|(lines, (_, top))| top + lines.len() as f32 * base).fold(base, f32::max)).collect();
        let height = heights.iter().sum::<f32>() + base * 0.5;
        let lines = line_at(text, span.start).start..line_at(text, span.end).end;
        self.out.ops.extend([(lines.clone(), Op::Hide), (lines, Op::Height(0.0)), (span.start..span.start + 1, Op::Height(height))]);
        let sides = align.iter().map(|a| match a { Alignment::Center => 0.5, Alignment::Right => 1.0, _ => 0.0 }).collect();
        let pictures = placed.into_iter().map(|r| r.into_iter().map(|(p, _)| p).collect()).collect();
        self.out.marks.push(Mark::Grid { at: span.start, header, cells, widths, sides, pictures, heights });
    }

    /// Lays a cell's pictures out left to right inside `room`, each no wider than the column. Gives them and the height they take.
    fn place(&self, pictures: &[(String, String)], room: f32) -> (Vec<CellPicture>, f32) {
        const GAP: f32 = 4.0;
        let (mut out, mut x, mut y, mut tallest) = (vec![], 0.0, 0.0, 0.0_f32);
        for (url, alt) in pictures {
            let known = (self.view.picture)(url);
            let [w, h] = known.unwrap_or([self.letter * 14.0, self.base]);
            let shown = [w.min(room), h * w.min(room) / w.max(1.0)];
            if x > 0.0 && x + shown[0] > room { (x, y, tallest) = (0.0, y + tallest + GAP, 0.0) }
            out.push(CellPicture { url: url.clone(), alt: alt.clone(), at: [x, y], size: known.map(|_| shown) });
            (x, tallest) = (x + shown[0] + GAP, tallest.max(shown[1]));
        }
        let top = if out.is_empty() { 0.0 } else { y + tallest + GAP };
        (out, top)
    }

    /// The lined-up columns that fit stay lined up; a row wraps under the first column that doesn't fit.
    fn wrap_columns(&mut self, lines: &[Span], gaps: &mut Vec<(usize, f32)>, head: &Row, rows: &[Row], wide: f32) {
        let (text, letters) = (self.text, self.view.letters);
        let fits = pipes(text, &head.span).into_iter().map(|p| column(text, gaps, &head.span, p, letters)).take_while(|c| c * wide < self.view.width * 0.6).last().unwrap_or(0.0);
        let line_of = |at: usize| lines.iter().find(|l| l.start <= at && at <= l.end).cloned().unwrap_or(at..at);
        let keep: Vec<bool> = gaps.iter().map(|(at, _)| column(text, gaps, &line_of(*at), *at, letters) <= fits).collect();
        let mut keep = keep.into_iter();
        gaps.retain(|_| keep.next().unwrap_or(false));
        for row in rows { self.out.hangs.push((row.span.start, (fits + 2.0) * wide)) }
    }

    /// Makes the head bold and hides the `|` signs, and finds where the head's alignment signs go.
    fn table_rows(&mut self, rows: &[Row], align: &[Alignment], wrapped: bool) -> Vec<(usize, f32)> {
        let (text, view) = (self.text, self.view);
        let mut signs = vec![];
        for (index, row) in rows.iter().enumerate() {
            if index == 0 { self.out.ops.push((row.span.clone(), Op::Bold)) }
            if visibility(text, view.cursor, &row.span, None) != Seen::Rendered { continue }
            // Wrapped rows need their `|` signs to tell the columns apart.
            for pipe in pipes(text, &row.span) { self.out.ops.push((pipe..pipe + 1, if wrapped { Op::Fade(view.settings.ghost_opacity) } else { Op::Blank })) }
            if index > 0 { continue }
            signs.extend(row.cells.iter().zip(align).filter_map(|(cell, side)| match side {
                Alignment::Left => Some((cell.end, -1.0)),
                Alignment::Center => Some((cell.end, 0.0)),
                Alignment::Right => Some((cell.end, 1.0)),
                Alignment::None => None,
            }));
        }
        signs
    }
}

#[derive(Clone, Debug)]
struct Look {
    size: f32, bold: bool, italic: bool, strike: bool, underline: bool, colour: Color32, fade: f32,
    hide: bool, blank: bool, tint: Option<Color32>, height: Option<f32>,
}

/// Turns the decisions into something that can be laid out on the page.
pub fn job(text: &str, styled: &Styled, view: &View) -> LayoutJob {
    let ops: Vec<&(Span, Op)> = styled.ops.iter().filter(|(span, _)| span.start < span.end).collect();
    // Room given at one spot adds up: a table cell's padding and the symbols hidden inside it.
    let mut leads = std::collections::BTreeMap::<usize, f32>::new();
    for (at, room) in &styled.leads { *leads.entry(*at).or_default() += room }
    // An item inside an item on the same line (`- - a`) appears twice; the inner one wins.
    let hangs: std::collections::BTreeMap<usize, f32> = styled.hangs.iter().copied().collect();

    let mut cuts: Vec<usize> = vec![0, text.len()];
    cuts.extend(ops.iter().flat_map(|(span, _)| [span.start, span.end]));
    cuts.extend(leads.keys());
    for line in hangs.keys() { cuts.extend([*line, (line_at(text, *line).end + 1).min(text.len())]) }
    cuts.sort_unstable();
    cuts.dedup();

    let mut starts: Vec<usize> = (0..ops.len()).collect();
    starts.sort_by_key(|&i| ops[i].0.start);
    let mut next = 0;
    let mut active: Vec<usize> = vec![];
    let mut sections = Vec::with_capacity(cuts.len());
    let mut hang = 0.0;
    let base = (view.size * LINE).round();

    for cut in cuts.windows(2) {
        let (from, to) = (cut[0], cut[1]);
        active.retain(|&i| ops[i].0.end > from);
        while next < starts.len() && ops[starts[next]].0.start <= from { active.push(starts[next]); next += 1 }
        active.sort_unstable();
        if from == 0 || text.as_bytes()[from - 1] == b'\n' { hang = hangs.get(&from).copied().unwrap_or(0.0) }

        let mut look = Look { size: 1.0, bold: false, italic: false, strike: false, underline: false, colour: view.palette.ink, fade: 1.0, hide: false, blank: false, tint: None, height: None };
        for &i in &active {
            match ops[i].1 {
                Op::Size(size) => look.size = size,
                Op::Bold => look.bold = true,
                Op::Italic => look.italic = true,
                Op::Strike => look.strike = true,
                Op::Underline => look.underline = true,
                Op::Colour(colour) => look.colour = colour,
                Op::Fade(fade) => look.fade = look.fade.min(fade),
                Op::Hide => look.hide = true,
                Op::Blank => look.blank = true,
                Op::Tint(tint) => look.tint = look.tint.filter(|t| *t == view.palette.found).or(Some(tint)),
                Op::Height(height) => look.height = Some(height),
            }
        }
        let gone = look.hide || look.blank;
        let colour = if gone { Color32::TRANSPARENT } else { look.colour.gamma_multiply(look.fade) };
        let line = |on: bool| if on && !gone { Stroke::new(1.0, colour.gamma_multiply(0.7)) } else { Stroke::NONE };
        sections.push(LayoutSection {
            leading_space: leads.get(&from).copied().unwrap_or(0.0),
            wrap_indent: hang,
            byte_range: ByteIndex(from)..ByteIndex(to),
            format: TextFormat {
                font_id: FontId::new(if look.hide { TINY } else { view.size * look.size }, writing(look.bold, look.italic)),
                line_height: Some(look.height.unwrap_or(base)),
                color: colour,
                background: look.tint.filter(|_| !gone).unwrap_or(Color32::TRANSPARENT),
                background_margin: Margin::ZERO,
                background_corner_radius: CornerRadius::same(3),
                underline: line(look.underline),
                strikethrough: line(look.strike),
                valign: eframe::egui::Align::Center,
                ..Default::default()
            },
        });
    }
    let mut job = LayoutJob { text: text.to_string(), sections, keep_trailing_whitespace: true, break_on_newline: true, ..Default::default() };
    job.wrap.max_width = view.width;
    job
}
