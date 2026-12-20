//! Decides how every piece of a document looks: which symbols hide, and what is drawn in their place.
//! The text itself is never changed.

use std::{collections::BTreeSet, rc::Rc};
use eframe::egui::{
    Color32, CornerRadius, FontId, Margin, Stroke,
    text::{ByteIndex, LayoutJob, LayoutSection, TextFormat},
};
use crate::{
    code,
    diagrams::{self, Drawing},
    markdown::{Alignment, CalloutKind, Element, Kind, Room, Row, Span, line_at, lines_in, pipes, quote_marks},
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
    /// A table too wide for the page, drawn as a grid: each row's cells, each cell's wrapped lines.
    Grid { at: usize, cells: Vec<Vec<Vec<Line>>>, widths: Vec<usize>, sides: Vec<f32> },
}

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

/// A cell's letters without Markdown symbols, each with how it looks.
fn plain(cell: &str) -> Vec<(char, u8)> {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let (mut out, mut look) = (vec![], 0u8);
    let add = |out: &mut Vec<(char, u8)>, t: &str, look: u8| for c in t.chars() {
        let space = c.is_whitespace();
        if space && out.last().is_none_or(|(l, _): &(char, u8)| *l == ' ') { continue }
        out.push((if space { ' ' } else { c }, look));
    };
    for event in Parser::new(cell) {
        match event {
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
    out
}

/// Column widths in letters: narrow columns keep their width, wide ones share what is left.
fn column_widths(cells: &[Vec<Vec<(char, u8)>>], columns: usize, letters: usize) -> Vec<usize> {
    let natural: Vec<usize> = (0..columns).map(|i| cells.iter().filter_map(|r| r.get(i)).map(Vec::len).max().unwrap_or(0).max(1)).collect();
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

fn column_gaps(text: &str, rows: &[Row], divider: &Span, align: &[Alignment]) -> Vec<(usize, usize)> {
    // Every cell with the spaces around it: from one `|` to the next.
    let split = |row: &Span| {
        let mut edges = pipes(text, row);
        if edges.first() != Some(&row.start) { edges.insert(0, row.start) } else { edges[0] += 1 }
        for edge in edges.iter_mut().skip(1) { *edge += 1 }
        if *edges.last().expect("one was added") < row.end { edges.push(row.end + 1) }
        edges.windows(2).map(|w| w[0]..w[1] - 1).collect::<Vec<_>>()
    };
    let wide = |cell: &Span| text[cell.clone()].chars().count();
    let lines: Vec<Vec<Span>> = rows.iter().map(|r| &r.span).chain([divider]).map(split).collect();
    let widths: Vec<usize> = (0..align.len()).map(|i| lines.iter().filter_map(|l| l.get(i)).map(wide).max().unwrap_or(0)).collect();
    let mut gaps = vec![];
    for (index, line) in lines.iter().enumerate() {
        for ((cell, width), side) in line.iter().zip(&widths).zip(align) {
            let room = width - wide(cell);
            let body = &text[cell.clone()];
            let start = cell.end - body.trim_start().len();
            let before = match side { _ if index == rows.len() || start == cell.end => 0, Alignment::Right => room, Alignment::Center => room / 2, _ => 0 };
            gaps.extend([(start, before), (cell.end, room - before)].into_iter().filter(|(_, n)| *n > 0));
        }
    }
    gaps
}

pub fn style(text: &str, elements: &[Element], view: &View) -> Styled {
    let mut out = Styled::default();
    let (s, p) = (view.settings, view.palette);
    for span in view.found { out.ops.push((span.clone(), Op::Tint(p.found))) }
    if !s.enabled { return out }

    let letter = view.size * LETTER;
    let base = (view.size * LINE).round();
    let tables: Vec<&Span> = elements.iter().filter(|e| matches!(e.kind, Kind::Table { .. })).map(|e| &e.span).collect();
    let in_table = |at: usize| tables[..tables.partition_point(|t| t.start <= at)].last().is_some_and(|t| at < t.end);
    let mut quote_end = 0;
    // Room taken by quote bars, for every line of a quote. Inner quotes come later and win.
    let mut quoted: std::collections::BTreeMap<usize, f32> = Default::default();

    // Hidden text inside tables keeps its width so columns stay put.
    let syntax = |out: &mut Styled, span: Span, seen: Seen| {
        if span.start >= span.end { return }
        let op = match seen {
            Seen::Raw => return,
            Seen::Ghost => Op::Fade(s.ghost_opacity),
            Seen::Rendered if in_table(span.start) => Op::Blank,
            Seen::Rendered => Op::Hide,
        };
        out.ops.push((span, op));
    };
    // An element whose symbols stand on both sides of its text.
    let around = |out: &mut Styled, span: &Span, inner: &Span| {
        let seen = visibility(text, view.cursor, span, Some(inner));
        syntax(out, span.start..inner.start, seen);
        syntax(out, inner.end..span.end, seen);
    };

    for element in elements {
        let span = &element.span;
        match &element.kind {
            Kind::Prose { .. } => {}

            Kind::Frontmatter => {
                let content = line_at(text, span.start).end + 1..line_at(text, span.end).start.saturating_sub(1);
                if s.metadata && visibility(text, view.cursor, span, Some(&content)) != Seen::Raw { out.ops.push((span.clone(), Op::Fade(0.6))) }
            }

            Kind::Heading { level, text: title } => {
                if !s.headings { continue }
                let scale = [1.5, 1.35, 1.2, 1.1, 1.0, 1.0][usize::from(*level - 1)];
                let room = if *level < 4 { 1.8 } else { LINE };
                out.ops.extend([(span.clone(), Op::Size(scale)), (span.clone(), Op::Bold), (span.clone(), Op::Colour(p.heading)), (span.clone(), Op::Height((view.size * scale * room).round()))]);
                if *level == 6 { out.ops.push((span.clone(), Op::Fade(0.85))) }
                around(&mut out, span, title);
            }

            Kind::Bold { text: inner } | Kind::Italic { text: inner } | Kind::Strike { text: inner } => {
                if !s.emphasis { continue }
                out.ops.push((inner.clone(), match element.kind { Kind::Bold { .. } => Op::Bold, Kind::Italic { .. } => Op::Italic, _ => Op::Strike }));
                around(&mut out, span, inner);
            }

            Kind::Code { text: inner, code } => {
                if !s.inline_code { continue }
                out.ops.push((inner.clone(), Op::Tint(p.tint)));
                if code.start > inner.start {
                    out.ops.push((inner.start..code.start, Op::Fade(0.5)));
                    for (at, token) in code::tokens(&text[inner.start..code.start - 1], &text[code.clone()]).iter() {
                        out.ops.push((code.start + at.start..code.start + at.end, Op::Colour(token.colour(p))));
                    }
                }
                around(&mut out, span, inner);
            }

            Kind::Link { text: label, .. } => {
                if !s.links { continue }
                out.ops.extend([(label.clone(), Op::Colour(p.accent)), (label.clone(), Op::Underline)]);
                around(&mut out, span, label);
            }

            Kind::Html { text: inner, side } => {
                for tag in [span.start..inner.start, inner.end..span.end] {
                    let seen = visibility(text, view.cursor, &tag, Some(inner));
                    syntax(&mut out, tag, seen);
                }
                // shortcut: `<br>` shows as a gap, because the page can't break a line the file doesn't break.
                if inner.is_empty() { out.leads.push((span.end, letter)) }
                if *side > 0.0 { out.sides.extend(lines_in(text, span).iter().filter(|l| visibility(text, view.cursor, l, None) == Seen::Rendered).map(|l| (l.start, *side))) }
            }

            Kind::Image { url, alt, room } => {
                if !s.images { continue }
                let seen = visibility(text, view.cursor, span, Some(span));
                // Without its size yet, or without the picture at all, one line is enough for the message.
                let size = (view.picture)(url).map(|[w, h]| {
                    let shown = match room { Room::Small => w.min(THUMBNAIL), Room::Natural => w, Room::Exact(width) => *width }
                        // The hidden letters beside it need a little room too, or they wrap onto a line of their own.
                        .min(view.width - 16.0 - span.len() as f32 * TINY * LETTER);
                    [shown, h * shown / w]
                });
                let [w, h] = size.unwrap_or([letter * 14.0, base]);
                if seen == Seen::Rendered {
                    if in_table(span.start) { continue }
                    out.ops.extend([(span.clone(), Op::Hide), (span.start..span.start + 1, Op::Height(h + 8.0))]);
                    out.leads.push((span.start + 1, w + 8.0));
                    out.marks.push(Mark::Picture { at: span.start, url: url.clone(), alt: alt.clone(), size });
                } else { out.ops.push((span.clone(), Op::Fade(0.6))) }
            }

            Kind::Item { marker, ordered, task } => {
                let row = line_at(text, marker.start);
                let last = task.as_ref().map_or(marker.end, |(mark, _)| mark.end);
                let content = (last + 1).min(row.end)..row.end;
                let seen = visibility(text, view.cursor, marker, Some(&content));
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
                        if *ordered { out.ops.push((marker.clone(), Op::Colour(p.accent))) }
                        else if seen == Seen::Ghost { out.ops.push((marker.clone(), Op::Fade(s.ghost_opacity))) }
                        else {
                            out.ops.push((marker.clone(), Op::Blank));
                            out.marks.push(Mark::Bullet { at: marker.clone() });
                        }
                    },
                }
                if s.lists { out.hangs.push((row.start, room * letter)) }
            }

            Kind::Quote { callout, depth } => {
                if !s.quotes { continue }
                quote_end = quote_end.max(span.end);
                let callout = callout.as_ref().filter(|_| s.callouts);
                let colour = callout.map_or(p.bar, |c| p.callout(c.kind));
                let indent = view.size * 1.2 * *depth as f32;
                for line in lines_in(text, span) {
                    quoted.insert(line.start, indent);
                    if *depth > 1 { continue }
                    // Only the line being edited shows its marks; the rest of the quote stays drawn.
                    let seen = visibility(text, view.cursor, &line, None);
                    for mark in quote_marks(text, &line, line.start) {
                        out.ops.push((mark, if seen == Seen::Rendered { Op::Hide } else { Op::Fade(0.4) }));
                    }
                }
                out.marks.push(Mark::Quote { span: span.clone(), depth: *depth, colour, tint: match callout { Some(c) => Some(p.callout(c.kind).gamma_multiply(0.08)), None => (p.quote != p.page).then_some(p.quote) } });
                let Some(callout) = callout else {
                    if s.italic_quotes { out.ops.push((span.clone(), Op::Italic)) }
                    continue;
                };
                out.ops.extend([(callout.title.clone(), Op::Bold), (callout.title.clone(), Op::Colour(colour))]);
                let body = callout_body(text, element);
                let folded = body.is_some() && view.folds.contains(&span.start);
                let first = line_at(text, span.start);
                if visibility(text, view.cursor, &(span.start..span.start), None) == Seen::Rendered {
                    if callout.title.is_empty() {
                        // `[!NOTE]` without a title of its own: the typed name becomes the title.
                        let name = callout.mark.start + 2..callout.mark.start + 2 + callout_name(callout.kind).len();
                        out.ops.extend([(callout.mark.start..name.start, Op::Hide), (name.end..callout.mark.end, Op::Hide), (name.clone(), Op::Bold), (name, Op::Colour(colour))]);
                    } else { out.ops.push((callout.mark.clone(), Op::Hide)) }
                    quoted.insert(first.start, indent + view.size * 1.5);
                    out.marks.push(Mark::Callout { at: span.start, kind: callout.kind, title_end: first.end, body: body.clone(), folded });
                }
                if folded && let Some(body) = body { out.ops.extend([(body.clone(), Op::Hide), (body, Op::Height(0.0))]) }
            }

            Kind::Rule => {
                if !s.rules { continue }
                let seen = visibility(text, view.cursor, span, None);
                syntax(&mut out, span.clone(), seen);
                if seen == Seen::Rendered { out.marks.push(Mark::Rule { at: span.clone() }) }
            }

            Kind::Fence { language, code, closing } => {
                if !s.code_blocks { continue }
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
                        out.ops.extend([(lines.clone(), Op::Hide), (lines, Op::Height(0.0)), (span.start..span.start + 1, Op::Height(size[1] + 16.0))]);
                        out.marks.push(Mark::Diagram { at: span.start, code: code.start, drawing, size });
                        continue;
                    }
                }
                if seen != Seen::Raw {
                    out.ops.push((span.start..first.end, Op::Fade(s.ghost_opacity)));
                    if let Some(closing) = closing { out.ops.push((closing.clone(), Op::Fade(s.ghost_opacity))) }
                }
                // Code inside a quote has quote marks between its lines, which the colouring can't read.
                if span.start >= quote_end {
                    for (at, token) in code::tokens(language, &text[code.clone()]).iter() {
                        out.ops.push((code.start + at.start..code.start + at.end, Op::Colour(token.colour(p))));
                    }
                }
                for line in lines_in(text, span) {
                    let column = text[line.clone()].bytes().take(span.start - first.start).take_while(|b| b" \t>".contains(b)).count();
                    if column < line.len() { out.leads.push((line.start + column, BLOCK_PAD)) }
                }
                let copy = (s.copy_button && !diagram && !source.is_empty()).then_some(source);
                out.marks.push(Mark::Code { span: span.clone(), copy, problem });
            }

            Kind::Table { align, divider, rows } => {
                if !s.tables { continue }
                let lines = lines_in(text, span);
                // A table wider than the page gets smaller letters, because wrapped rows can't be read.
                let mut gaps = column_gaps(text, rows, divider, align);
                // Where each letter of a line lands, in letters, once the columns are lined up.
                let column = |line: &Span, at: usize| text[line.start..at].chars().count() + gaps.iter().filter(|(g, _)| *g >= line.start && *g <= at).map(|(_, n)| n).sum::<usize>();
                let widest = lines.iter().map(|l| column(l, l.end)).max().unwrap_or(0) as f32 * letter;
                // A table a little too wide gets smaller letters; a much wider one keeps them readable and wraps.
                let fit = view.width / widest * 0.98;
                let scale = if fit < 1.0 && fit >= 0.85 { fit } else { 1.0 };
                if scale < 1.0 { out.ops.push((span.clone(), Op::Size(scale))) }
                let wide = letter * scale;
                if widest * scale > view.width && visibility(text, view.cursor, span, None) == Seen::Rendered {
                    // Too wide to line up as text: hide it and draw a grid whose cells wrap inside their column.
                    let cells: Vec<Vec<Vec<(char, u8)>>> = rows.iter().map(|r| r.cells.iter().map(|c| plain(&text[c.clone()])).collect()).collect();
                    let widths = column_widths(&cells, align.len(), (view.width / letter) as usize);
                    let cells: Vec<Vec<Vec<Line>>> = cells.iter().map(|r| r.iter().zip(&widths).map(|(c, w)| wrap(c, *w)).collect()).collect();
                    let height = cells.iter().map(|r| r.iter().map(Vec::len).max().unwrap_or(1).max(1)).sum::<usize>() as f32 * base + base * 0.5;
                    let lines = line_at(text, span.start).start..line_at(text, span.end).end;
                    out.ops.extend([(lines.clone(), Op::Hide), (lines, Op::Height(0.0)), (span.start..span.start + 1, Op::Height(height))]);
                    let sides = align.iter().map(|a| match a { Alignment::Center => 0.5, Alignment::Right => 1.0, _ => 0.0 }).collect();
                    out.marks.push(Mark::Grid { at: span.start, cells, widths, sides });
                    continue;
                }
                let wrapped = widest * scale > view.width;
                if wrapped && let Some(head) = rows.first() {
                    // The lined-up columns that fit stay lined up; a row wraps under the first column that doesn't fit.
                    let fits = pipes(text, &head.span).into_iter().map(|p| column(&head.span, p)).take_while(|c| *c as f32 * wide < view.width * 0.6).last().unwrap_or(0);
                    let line_of = |at: usize| lines.iter().find(|l| l.start <= at && at <= l.end).cloned().unwrap_or(at..at);
                    let keep: Vec<bool> = gaps.iter().map(|(at, _)| column(&line_of(*at), *at) <= fits).collect();
                    let mut keep = keep.into_iter();
                    gaps.retain(|_| keep.next().unwrap_or(false));
                    for row in rows { out.hangs.push((row.span.start, (fits + 2) as f32 * wide)) }
                }
                out.leads.extend(gaps.into_iter().map(|(at, n)| (at, n as f32 * wide)));
                let editing = visibility(text, view.cursor, span, None) != Seen::Rendered;
                if visibility(text, view.cursor, divider, None) == Seen::Rendered {
                    out.ops.push((divider.clone(), if editing { Op::Fade(s.ghost_opacity) } else { Op::Blank }));
                }
                let mut signs = vec![];
                for (index, row) in rows.iter().enumerate() {
                    if index == 0 { out.ops.push((row.span.clone(), Op::Bold)) }
                    if visibility(text, view.cursor, &row.span, None) != Seen::Rendered { continue }
                    // Wrapped rows need their `|` signs to tell the columns apart.
                    for pipe in pipes(text, &row.span) { out.ops.push((pipe..pipe + 1, if wrapped { Op::Fade(s.ghost_opacity) } else { Op::Blank })) }
                    if index > 0 { continue }
                    signs.extend(row.cells.iter().zip(align).filter_map(|(cell, side)| match side {
                        Alignment::Left => Some((cell.end, -1.0)),
                        Alignment::Center => Some((cell.end, 0.0)),
                        Alignment::Right => Some((cell.end, 1.0)),
                        Alignment::None => None,
                    }));
                }
                let first = line_at(text, span.start);
                let above = (first.start > 0).then(|| line_at(text, first.start - 1)).filter(|l| text[l.clone()].trim().is_empty());
                let label = above.filter(|_| !editing).map(|l| (l.start, format!("Table  {} × {}", align.len(), rows.len())));
                if let Some(head) = rows.first() {
                    let whole = |span: &Span| span.start..span.end;
                    out.marks.push(Mark::Table { head: whole(&head.span), divider: if editing { 0..0 } else { divider.clone() }, rows: rows.iter().map(|r| r.span.clone()).collect(), label, align: signs });
                }
            }
        }
    }

    for (line, room) in &mut out.hangs { *room += quoted.get(line).unwrap_or(&0.0) }
    out.leads.extend(quoted.clone());
    // Items come last, so that their own hanging wins over the plain one of their quote.
    out.hangs = quoted.into_iter().chain(std::mem::take(&mut out.hangs)).collect();
    out
}

#[derive(Clone, Debug)]
struct Look {
    size: f32, bold: bool, italic: bool, strike: bool, underline: bool, colour: Color32, fade: f32,
    hide: bool, blank: bool, tint: Option<Color32>, height: Option<f32>,
}

/// Turns the decisions into something that can be laid out on the page.
pub fn job(text: &str, styled: &Styled, view: &View) -> LayoutJob {
    let ops: Vec<&(Span, Op)> = styled.ops.iter().filter(|(span, _)| span.start < span.end).collect();
    let leads: std::collections::BTreeMap<usize, f32> = styled.leads.iter().copied().collect();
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
