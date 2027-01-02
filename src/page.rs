//! One open document on the page: typing, clicking, folding and everything drawn around the text.

use std::{collections::{BTreeMap, BTreeSet}, ops::Range, path::PathBuf, rc::Rc, sync::Arc};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Galley, Id, Pos2, Rect, Response, Sense, Shape, Stroke, TextBuffer, TextEdit, Ui, Vec2, WidgetInfo, Role,
    load::{SizedTexture, TexturePoll}, pos2, text::{CCursor, CCursorRange, CharIndex, LayoutJob, TextWrapping}, text_edit::{TextEditOutput, TextEditState}, vec2,
};
use crate::{
    diagrams::Drawing,
    files::percent_decode,
    format::toggle_task,
    asciidoc,
    markdown::{CalloutKind, Element, Kind, Span, line_at, parse},
    settings::Settings,
    style::{BOLD, CODE, CellPicture, GRID_GAP, LETTER, LINK, LINE, Mark, Styled, View, callout_body, callout_name, job, style},
    theme::{Palette, writing},
};

pub struct Setup<'a> {
    pub settings: &'a Settings,
    pub palette: &'a Palette,
    pub size: f32,
    pub width: f32,
    /// How tall the page must be at least, so a click under the text still lands in it.
    pub height: f32,
    pub markdown: bool,
    pub numbers: bool,
    /// Where pictures are looked for.
    pub folder: Option<PathBuf>,
    pub found: &'a [Span],
}

pub struct Link { pub url: String, pub note: bool }

#[derive(Clone)]
enum Picture { Loading, Missing, Ready(SizedTexture) }

#[derive(PartialEq)]
struct Key { text: String, cursor: Option<usize>, settings: Settings, palette: Palette, size: f32, width: f32, folds: BTreeSet<usize>, found: Vec<Span>, pictures: Vec<Option<[f32; 2]>>, markdown: bool, asciidoc: bool }

pub struct Page {
    pub text: String,
    pub id: Id,
    pub cursor: usize,
    folds: BTreeSet<usize>,
    folded_once: bool,
    /// The cursor as of the last time no mouse button was held: the text must not shift under a drag.
    /// Nothing until someone clicks or types here, so a document opens without any symbols.
    settled: Option<usize>,
    parsed: (String, Rc<Vec<Element>>),
    cache: Option<(Key, LayoutJob, Rc<Styled>)>,
    jump: Option<Span>,
    /// Read as AsciiDoc rather than Markdown.
    asciidoc: bool,
    /// While paging: how far below the top of the view the cursor stays.
    kept: Option<f32>,
    moved_at: f64,
    copied: Option<(usize, f64)>,
}

struct Row { start: usize, line: Option<usize> }

impl Page {
    pub fn new(text: String, id: Id) -> Self {
        let parsed = (text.clone(), Rc::new(parse(&text)));
        Self { text, id, cursor: 0, folds: BTreeSet::new(), folded_once: false, settled: None, parsed, cache: None, jump: None, asciidoc: false, kept: None, moved_at: 0.0, copied: None }
    }

    pub fn elements(&mut self) -> Rc<Vec<Element>> {
        if self.parsed.0 != self.text { self.parsed = (self.text.clone(), Rc::new(read(self.asciidoc, &self.text))) }
        self.parsed.1.clone()
    }

    /// Reads the text as AsciiDoc, or as Markdown.
    pub fn set_asciidoc(&mut self, on: bool) {
        self.asciidoc = on;
        self.parsed = (self.text.clone(), Rc::new(read(on, &self.text)));
    }

    /// Replaces the text. Undo goes back to the version before it.
    pub fn replace(&mut self, text: String) {
        let before = std::mem::replace(&mut self.text, text);
        self.follow(&before);
        self.cursor = floor(&self.text, shifted(&before, &self.text, self.cursor));
        self.jump = Some(self.cursor..self.cursor);
    }

    /// Every heading: its level, where it starts, and its words.
    pub fn headings(&mut self) -> Vec<(u8, usize, String)> {
        let mut heads = self.elements().iter().filter_map(|e| match &e.kind {
            Kind::Heading { level, text } => Some((*level, e.span.start, self.text[text.clone()].trim().to_string())).filter(|h| !h.2.is_empty()),
            _ => None,
        }).collect::<Vec<_>>();
        // HTML headings come from another pass over the text.
        heads.sort_by_key(|h| h.1);
        heads
    }

    /// Puts the cursor at `at` and scrolls it near the top of the view.
    pub fn reveal(&mut self, at: usize) {
        self.select(at..at);
        self.kept = Some(40.0);
    }

    /// Selects `span` and scrolls to it, opening a folded callout that hides it.
    pub fn select(&mut self, span: Span) {
        for element in self.elements().iter() {
            if callout_body(&self.text, element).is_some_and(|body| span.end > body.start && span.start <= body.end) { self.folds.remove(&element.span.start); }
        }
        self.jump = Some(span);
    }

    pub fn fold_all(&mut self, fold: bool) {
        let text = &self.text;
        let callouts = if fold { self.parsed.1.iter().filter(|e| callout_body(text, e).is_some()).map(|e| e.span.start).collect() } else { BTreeSet::new() };
        self.folds = callouts;
    }

    /// Keeps folds with their callouts when text before them changes.
    fn follow(&mut self, before: &str) {
        self.folds = self.folds.iter().map(|&at| shifted(before, &self.text, at)).collect();
        let elements = self.elements();
        self.folds.retain(|at| elements.iter().any(|e| e.span.start == *at && callout_body(&self.text, e).is_some()));
    }

    pub fn show(&mut self, ui: &mut Ui, setup: &Setup) -> Option<Link> {
        let ctx = ui.ctx().clone();
        let elements = self.elements();
        if !std::mem::replace(&mut self.folded_once, true) && setup.markdown { self.fold_collapsed(&elements) }
        let pictures = pictures(&ctx, &elements, setup);
        self.apply_jump(ui);

        let background = ui.painter().add(Shape::Noop);
        let before = self.text.clone();
        let output = self.edit(ui, setup, &pictures, &elements, &before);
        let response: &Response = &output.response.response;
        let galley = &output.galley;
        let now = ui.input(|i| i.time);

        if self.text != before { self.follow(&before) }
        let cursor = output.state.cursor.char_range().map_or(self.cursor, |range| byte_at(&self.text, range.primary.index.0));
        let cursor = self.step_over_folds(&ctx, &before, cursor);
        if cursor != self.cursor || self.text != before { self.cursor = cursor; self.moved_at = now }
        let begun = self.settled.is_some() || self.cursor != 0 || self.text != before || response.clicked();
        if begun && !ui.input(|i| i.pointer.any_down()) && self.settled != Some(self.cursor) {
            self.settled = Some(self.cursor);
            ctx.request_discard("symbols follow the cursor");
        }

        let styled = self.cache.as_ref().map(|c| c.2.clone()).unwrap_or_default();
        let canvas = Canvas { galley, at: output.galley_pos, rows: rows(galley, &self.text), text: &self.text, setup, clip: ui.clip_rect() };

        let paged = self.page_keys(ui, &canvas, &output, cursor);
        let rect = canvas.cursor(cursor);
        if self.jump.take().is_some() {
            match self.kept.take() {
                Some(below) => ui.scroll_to_rect_animation(Rect::from_min_size(pos2(rect.left(), rect.top() - below), vec2(0.0, 1.0)), Some(egui::Align::Min), egui::style::ScrollAnimation::none()),
                None => ui.scroll_to_rect(rect.expand2(vec2(0.0, setup.size * 4.0)), None),
            }
        }
        if let Some((span, below)) = paged { (self.jump, self.kept) = (Some(span), Some(below)) }
        if response.has_focus() && ui.input(|i| i.focused) {
            egui::text_selection::visuals::paint_text_cursor(ui, &ui.painter_at(response.rect.expand(2.0)), rect, now - self.moved_at);
        }

        if setup.numbers { canvas.numbers(ui, cursor) }
        let mut back = vec![];
        let mut action = None;
        for (index, mark) in styled.marks.iter().enumerate() {
            // Not `self.id.with(index)`: egui names the text box's hover hints that way, on another layer.
            let id = self.id.with(("mark", index));
            if let Some(found) = canvas.draw(ui, id, mark, &pictures, &mut back, self.copied) { action = Some(found) }
        }
        ui.painter().set(background, Shape::Vec(back));
        if setup.settings.sticky_headings && setup.markdown && let Some(go) = canvas.sticky(ui, self.id.with("sticky"), &elements) { action = Some(go) }

        let command = ui.input(|i| i.modifiers.command);
        let mut link = None;
        if let Some(Action::Go(at)) = action && command && let Some((url, note)) = self.link_at(setup, at) { link = Some(Link { url: url.clone(), note }); action = None }
        if let Some(found) = self.hover_link(ui, response, &canvas, setup, command) { link = Some(found) }

        let Some(action) = action else { return link };
        self.act(&ctx, action, now);
        ctx.request_repaint();
        link
    }

    /// `[!NOTE]-` starts folded, unless the cursor is already inside it.
    fn fold_collapsed(&mut self, elements: &[Element]) {
        self.folds = elements.iter().filter(|e| matches!(&e.kind, Kind::Quote { callout: Some(c), .. } if c.collapsed)
            && callout_body(&self.text, e).is_some_and(|body| !(self.cursor > body.start && self.cursor <= body.end))).map(|e| e.span.start).collect();
    }

    /// PageUp and PageDown scroll a screen, carrying the cursor along when the text has it; Shift selects.
    fn page_keys(&self, ui: &mut Ui, canvas: &Canvas, output: &TextEditOutput, cursor: usize) -> Option<(Span, f32)> {
        // Not while another field (find, a list) has the keys.
        if !ui.ctx().memory(|m| m.focused().is_none_or(|f| f == self.id)) { return None }
        let (pages, shift) = ui.input_mut(|i| {
            let mut count = |key| i.count_and_consume_key(egui::Modifiers::NONE, key) as f32;
            (count(egui::Key::PageDown) - count(egui::Key::PageUp), i.modifiers.shift)
        });
        if pages == 0.0 { return None }
        let step = pages * (ui.clip_rect().height() - canvas.setup.size * 3.0).max(canvas.setup.size);
        let spot = canvas.cursor(cursor).center() + vec2(0.0, step) - output.galley_pos;
        if !output.response.response.has_focus() {
            ui.scroll_with_delta_animation(vec2(0.0, -step), egui::style::ScrollAnimation::none());
            return None;
        }
        let to = byte_at(&self.text, output.galley.cursor_from_pos(spot).index.0);
        let from = if shift { output.state.cursor.char_range().map_or(cursor, |r| byte_at(&self.text, r.secondary.index.0)) } else { to };
        ui.ctx().request_repaint();
        Some((from..to, canvas.cursor(cursor).top() - canvas.clip.top()))
    }

    /// Puts the selection where `select` or `replace` asked for it.
    fn apply_jump(&mut self, ui: &Ui) {
        let Some(span) = &self.jump else { return };
        let ctx = ui.ctx();
        let mut state = TextEditState::load(ctx, self.id).unwrap_or_default();
        let at = |byte: usize| CCursor::new(self.text[..floor(&self.text, byte)].chars().count());
        state.cursor.set_char_range(Some(CCursorRange::two(at(span.start), at(span.end))));
        state.store(ctx, self.id);
        self.cursor = floor(&self.text, span.end);
        self.settled = Some(self.cursor);
        self.moved_at = ui.input(|i| i.time);
    }

    /// The text box itself, laid out by the page's own styling, which is kept until something it depends on changes.
    fn edit(&mut self, ui: &mut Ui, setup: &Setup, pictures: &BTreeMap<String, Picture>, elements: &[Element], before: &str) -> TextEditOutput {
        let palette = setup.palette;
        let (cursor, folds, cache, asciidoc) = (self.settled, &self.folds, &mut self.cache, self.asciidoc);
        let mut layouter = |ui: &Ui, buffer: &dyn TextBuffer, width: f32| {
            let text = buffer.as_str();
            let key = Key {
                text: text.to_string(), cursor, settings: setup.settings.clone(), palette: *palette, size: setup.size, width, folds: folds.clone(), found: setup.found.to_vec(),
                pictures: pictures.values().map(|p| match p { Picture::Ready(texture) => Some(texture.size.into()), _ => None }).collect(), markdown: setup.markdown, asciidoc,
            };
            if cache.as_ref().is_none_or(|(old, ..)| *old != key) {
                let size = |url: &str| match pictures.get(url) { Some(Picture::Ready(texture)) => Some(texture.size.into()), _ => None };
                let font = FontId::new(setup.size, writing(false, false));
                let letters = |piece: &str| ui.fonts_mut(|f| f.layout_no_wrap(piece.to_string(), font.clone(), Color32::WHITE).size().x) / (setup.size * LETTER);
                let view = View { settings: setup.settings, palette, size: setup.size, width, cursor, folds, picture: &size, letters: &letters, found: setup.found };
                let parsed = if !setup.markdown { vec![] } else if text == before { elements.to_vec() } else { read(asciidoc, text) };
                let styled = style(text, &parsed, &view);
                let job = job(text, &styled, &view);
                *cache = Some((key, job, Rc::new(styled)));
            }
            let (_, job, styled) = cache.as_ref().expect("just filled");
            let galley = ui.fonts_mut(|f| f.layout_job(job.clone()));
            if styled.sides.is_empty() { galley } else { move_sideways(&galley, text, &styled.sides, width) }
        };

        // The page draws its own cursor: the built-in one is as tall as the line, which looks wrong beside a picture.
        let stroke = std::mem::replace(&mut ui.visuals_mut().text_cursor.stroke.color, Color32::TRANSPARENT);
        let output = TextEdit::multiline(&mut self.text).id(self.id).frame(egui::Frame::NONE).desired_width(setup.width)
            .min_size(vec2(setup.width, setup.height)).lock_focus(true).cursor_at_end(false).font(FontId::monospace(setup.size)).layouter(&mut layouter).show(ui);
        ui.visuals_mut().text_cursor.stroke.color = stroke;
        output
    }

    /// Arrow keys step over what is folded away.
    fn step_over_folds(&mut self, ctx: &egui::Context, before: &str, mut cursor: usize) -> usize {
        if self.text != before || self.jump.is_some() || self.folds.is_empty() { return cursor }
        for element in self.elements().iter().filter(|e| self.folds.contains(&e.span.start)) {
            let Some(body) = callout_body(&self.text, element) else { continue };
            if cursor <= body.start || cursor > body.end { continue }
            cursor = if self.cursor <= body.start && body.end < self.text.len() { body.end + 1 } else { body.start };
            self.jump = Some(cursor..cursor);
            ctx.request_discard("the cursor steps over a fold");
        }
        cursor
    }

    /// The link at byte `at`, when links are shown.
    fn link_at(&self, setup: &Setup, at: usize) -> Option<(&String, bool)> {
        self.parsed.1.iter().filter(|e| setup.markdown && setup.settings.links && e.span.contains(&at))
            .find_map(|e| match &e.kind { Kind::Link { url, note, .. } => Some((url, *note)), _ => None })
    }

    /// Shows where the link under the pointer goes, and follows it on a command-click.
    fn hover_link(&self, ui: &Ui, response: &Response, canvas: &Canvas, setup: &Setup, command: bool) -> Option<Link> {
        if !response.hovered() { return None }
        let pointer = ui.input(|i| i.pointer.hover_pos())?;
        let (url, note) = self.link_at(setup, canvas.byte_under(pointer)?)?;
        let mut link = None;
        if command {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            if response.clicked() { link = Some(Link { url: url.clone(), note }) }
        }
        let key = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        response.clone().on_hover_text_at_pointer(format!("{url}\n{key} and click to open"));
        link
    }

    fn act(&mut self, ctx: &egui::Context, action: Action, now: f64) {
        match action {
            Action::Toggle(at) => {
                let elements = self.elements();
                if let Some((span, with)) = toggle_task(&self.text, &elements, at) { self.text.replace_range(span, &with) }
            }
            Action::Fold(at) => { if !self.folds.remove(&at) { self.folds.insert(at); } }
            Action::Go(at) => { self.jump = Some(at..at); ctx.memory_mut(|m| m.request_focus(self.id)) }
            Action::Copy(at, code) => { ctx.copy_text(code); self.copied = Some((at, now)) }
        }
    }
}

enum Action { Toggle(usize), Fold(usize), Go(usize), Copy(usize, String) }

struct Canvas<'a> { galley: &'a Galley, at: Pos2, rows: Vec<Row>, text: &'a str, setup: &'a Setup<'a>, clip: Rect }

impl Canvas<'_> {
    fn row(&self, byte: usize) -> usize { self.rows.partition_point(|r| r.start <= byte).saturating_sub(1) }
    fn top(&self, row: usize) -> f32 { self.at.y + self.galley.rows[row].min_y() }
    fn bottom(&self, row: usize) -> f32 { self.at.y + self.galley.rows[row].max_y() }
    fn x(&self, byte: usize) -> f32 {
        let row = self.row(byte);
        let column = self.text[self.rows[row].start..byte].chars().count();
        let placed = &self.galley.rows[row];
        self.at.x + placed.pos.x + placed.x_offset(CharIndex(column))
    }
    /// The full width of the page beside every line of `span`.
    fn band(&self, span: &Span) -> Rect {
        Rect::from_min_max(pos2(self.at.x, self.top(self.row(span.start))), pos2(self.at.x + self.setup.width, self.bottom(self.row(span.end))))
    }

    fn cursor(&self, byte: usize) -> Rect {
        let row = self.row(byte);
        let column = self.text[self.rows[row].start..byte].chars().count();
        let placed = &self.galley.rows[row];
        let height = |g: &&egui::epaint::text::Glyph| g.font_height > 2.0;
        let glyph = placed.glyphs.iter().skip(column).find(height).or_else(|| placed.glyphs[..column.min(placed.glyphs.len())].iter().rev().find(height));
        let (middle, tall) = glyph.map_or(((self.top(row) + self.bottom(row)) / 2.0, self.setup.size * 1.3), |g| (self.top(row) + g.font_rect().center().y, g.font_height));
        Rect::from_center_size(pos2(self.x(byte), middle), vec2(0.0, tall))
    }

    fn byte_under(&self, pointer: Pos2) -> Option<usize> {
        let y = pointer.y - self.at.y;
        let row = self.galley.rows.partition_point(|r| r.max_y() < y);
        let placed = self.galley.rows.get(row)?;
        let x = pointer.x - self.at.x - placed.pos.x;
        let column = placed.glyphs.iter().position(|g| x >= g.pos.x && x < g.max_x())?;
        Some(self.rows[row].start + self.text[self.rows[row].start..].chars().take(column).map(char::len_utf8).sum::<usize>())
    }

    /// A bar over the top of the view with the headings scrolled past, each one a way back to it.
    fn sticky(&self, ui: &Ui, id: Id, elements: &[Element]) -> Option<Action> {
        let heads: Vec<(u8, f32, &Span)> = elements.iter().filter_map(|e| match &e.kind {
            Kind::Heading { level, text } => Some((*level, self.top(self.row(e.span.start)), text)),
            _ => None,
        }).collect();
        let path = sticky_path(&heads.iter().map(|(level, y, _)| (*level, *y)).collect::<Vec<_>>(), self.clip.top() + 1.0);
        if path.is_empty() { return None }
        let (p, size) = (self.setup.palette, self.setup.size);
        let bar = Rect::from_x_y_ranges(self.clip.x_range(), self.clip.top()..=self.clip.top() + (size * LINE).round() + 8.0);
        // Clicks on the bar must not reach the text under it.
        ui.interact(bar, id, Sense::click());
        let painter = ui.painter_at(bar);
        painter.rect_filled(bar, 0.0, p.page);
        painter.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, p.line));
        let font = FontId::new(size, writing(true, false));
        let line = |words: &str, colour: Color32, width: f32| {
            let mut job = LayoutJob::simple_singleline(words.to_string(), font.clone(), colour);
            job.wrap = TextWrapping::truncate_at_width(width);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let title = |index: usize| self.text[heads[index].2.clone()].trim();
        let between = line(" › ", p.soft, f32::INFINITY).size().x;
        let wide: Vec<f32> = path.iter().map(|&index| line(title(index), p.heading, f32::INFINITY).size().x).collect();
        let first = sticky_fit(&wide, between, line("…", p.soft, f32::INFINITY).size().x, self.setup.width);
        let (mut x, mut go) = (self.at.x, None);
        let mut piece = |galley: Arc<Galley>, colour: Color32, x: f32, salt: usize, hint: String, to: usize| {
            let place = Rect::from_min_size(pos2(x, bar.center().y - galley.size().y / 2.0), galley.size());
            let response = ui.interact(place, id.with(salt), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if response.on_hover_text(hint).clicked() { go = Some(Action::Go(to)) }
            painter.galley(place.min, galley, colour);
            place.right()
        };
        // The deepest headings matter most: the first ones give way to "…", which still names them and leads to them.
        if first > 0 {
            let hidden: Vec<&str> = path[..first].iter().map(|&index| title(index)).collect();
            x = piece(line("…", p.soft, f32::INFINITY), p.soft, x, usize::MAX, hidden.join(" › "), heads[path[first - 1]].2.start);
        }
        for (k, &index) in path.iter().enumerate().skip(first) {
            if k > 0 { x += painter.text(pos2(x, bar.center().y), Align2::LEFT_CENTER, " › ", font.clone(), p.soft).width() }
            let room = self.at.x + self.setup.width - x;
            x = piece(line(title(index), p.heading, room), p.heading, x, index, title(index).to_string(), heads[index].2.start);
        }
        go
    }

    fn numbers(&self, ui: &Ui, cursor: usize) {
        let here = self.row(cursor);
        let here = self.rows[..=here].iter().rev().find_map(|r| r.line);
        let from = self.galley.rows.partition_point(|r| self.at.y + r.max_y() < self.clip.top());
        for (index, row) in self.rows.iter().enumerate().skip(from) {
            if self.top(index) > self.clip.bottom() { break }
            let Some(line) = row.line.filter(|_| self.bottom(index) - self.top(index) > 4.0) else { continue };
            let p = self.setup.palette;
            let y = (self.top(index) + self.bottom(index)) / 2.0;
            ui.painter().text(pos2(self.at.x - 22.0, y), Align2::RIGHT_CENTER, line, FontId::monospace(12.0), if Some(line) == here { p.ink } else { p.soft.gamma_multiply(0.7) });
        }
    }

    fn draw(&self, ui: &Ui, id: Id, mark: &Mark, pictures: &BTreeMap<String, Picture>, back: &mut Vec<Shape>, copied: Option<(usize, f64)>) -> Option<Action> {
        let p = self.setup.palette;
        let size = self.setup.size;
        // The text can be one step ahead of the marks while typing; those marks are drawn again right away.
        let span = match mark {
            Mark::Task { at, .. } | Mark::Bullet { at } | Mark::Rule { at } => at.clone(),
            Mark::Quote { span, .. } | Mark::Code { span, .. } => span.clone(),
            Mark::Callout { at, title_end, .. } => *at..*title_end,
            Mark::Picture { at, .. } | Mark::Diagram { at, .. } | Mark::Grid { at, .. } => *at..*at,
            Mark::Table { head, rows, .. } => head.start..rows.last().map_or(head.end, |r| r.end),
        };
        if span.end > self.text.len() || !self.text.is_char_boundary(span.start) || !self.text.is_char_boundary(span.end) { return None }
        let band = self.band(&span);
        if band.bottom() + size * 2.0 < self.clip.top() || band.top() - size * 2.0 > self.clip.bottom() { return None }
        let painter = ui.painter();

        match mark {
            Mark::Task { at, done } => self.task(ui, id, band, at, *done),
            Mark::Bullet { at } => {
                painter.circle_filled(pos2((self.x(at.start) + self.x(at.end)) / 2.0, band.center().y), size * 0.16, p.accent);
                None
            }
            Mark::Rule { .. } => { painter.hline(band.x_range(), band.center().y, Stroke::new(1.5, p.line)); None }
            Mark::Quote { depth, colour, tint, .. } => {
                let left = self.at.x + (*depth as f32 - 1.0) * size * 1.2;
                let area = Rect::from_min_max(pos2(left, band.top()), band.max);
                if let Some(tint) = tint { back.push(Shape::rect_filled(area, 4.0, *tint)) }
                back.push(Shape::rect_filled(area.with_max_x(left + 3.5), 2.0, *colour));
                None
            }
            Mark::Callout { at, kind, title_end, body, folded } => {
                let row = self.row(*at);
                let middle = (self.top(row) + self.bottom(row)) / 2.0;
                let first = line_at(self.text, *at).start;
                icon(painter, pos2(self.x(first) - size * 0.85, middle), size * 0.42, *kind, p.callout(*kind));
                body.as_ref()?;
                self.fold_button(ui, id, *at, *kind, *title_end, *folded)
            }
            Mark::Code { span, copy, problem } => {
                back.push(Shape::rect_filled(band, 6.0, p.tint));
                let first = line_at(self.text, span.start);
                let middle = band.top() + (self.bottom(self.row(span.start)) - self.top(self.row(span.start))) / 2.0;
                if let Some(problem) = problem { painter.text(pos2(self.x(first.end) + size, middle), Align2::LEFT_CENTER, problem, FontId::proportional(size * 0.8), p.caution); }
                self.copy_button(ui, id, pos2(band.right() - 36.0, middle), span.start, copy.as_ref()?, copied)
            }
            Mark::Picture { at, url, alt, size: shown } => {
                let corner = pos2(self.x(*at), band.center().y);
                match (pictures.get(url), shown) {
                    (Some(Picture::Ready(texture)), Some(shown)) => self.picture(ui, id, corner, texture, Vec2::from(*shown), alt).then_some(Action::Go(*at)),
                    (other, _) => { self.no_picture(painter, corner, matches!(other, Some(Picture::Loading))); None }
                }
            }
            Mark::Diagram { code, drawing, size, .. } => self.diagram(ui, id, band, drawing, *size).then_some(Action::Go((*code).min(self.text.len()))),
            Mark::Grid { at, .. } => self.grid(ui, id, band, mark, pictures).then_some(Action::Go(*at)),
            Mark::Table { divider, rows, label, align, .. } => { self.table(painter, &span, divider, rows, label.as_ref(), align); None }
        }
    }

    fn task(&self, ui: &Ui, id: Id, band: Rect, at: &Span, done: bool) -> Option<Action> {
        let (p, size, painter) = (self.setup.palette, self.setup.size, ui.painter());
        let spot = Rect::from_min_max(pos2(self.x(at.start), band.top()), pos2(self.x(at.end), band.bottom()));
        let square = Rect::from_center_size(spot.center(), Vec2::splat(size));
        let label = if done { "Mark task as not done" } else { "Mark task as done" };
        let response = ui.interact(spot, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, done, label));
        let edge = if response.hovered() || done { p.accent } else { p.soft };
        painter.rect(square, size * 0.2, if done { p.accent } else { p.page }, Stroke::new(1.5, edge), egui::StrokeKind::Inside);
        if done {
            let point = |x: f32, y: f32| square.min + square.size() * vec2(x, y);
            painter.line(vec![point(0.25, 0.52), point(0.43, 0.7), point(0.76, 0.32)], Stroke::new(size / 8.0, p.page));
        }
        response.clicked().then_some(Action::Toggle(at.start))
    }

    /// The arrow after a callout's title that folds its body away.
    fn fold_button(&self, ui: &Ui, id: Id, at: usize, kind: CalloutKind, title_end: usize, folded: bool) -> Option<Action> {
        let (p, size, painter) = (self.setup.palette, self.setup.size, ui.painter());
        let end = self.row(title_end);
        let spot = Rect::from_center_size(pos2(self.x(title_end) + size, (self.top(end) + self.bottom(end)) / 2.0), Vec2::splat(size * 1.5));
        let response = ui.interact(spot, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(if folded { "Unfold" } else { "Fold" });
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}", if folded { "Unfold" } else { "Fold" }, callout_name(kind))));
        let (c, r) = (spot.center(), size * 0.28);
        let points = if folded { [vec2(-r * 0.6, -r), vec2(r * 0.8, 0.0), vec2(-r * 0.6, r)] } else { [vec2(-r, -r * 0.6), vec2(r, -r * 0.6), vec2(0.0, r * 0.8)] };
        painter.add(Shape::convex_polygon(points.map(|v| c + v).to_vec(), if response.hovered() { p.ink } else { p.callout(kind) }, Stroke::NONE));
        response.clicked().then_some(Action::Fold(at))
    }

    /// The button at the end of a code block's first line that copies the code starting at `at`.
    fn copy_button(&self, ui: &Ui, id: Id, centre: Pos2, at: usize, copy: &str, copied: Option<(usize, f64)>) -> Option<Action> {
        let (p, painter) = (self.setup.palette, ui.painter());
        let fresh = copied.is_some_and(|(block, when)| block == at && ui.input(|i| i.time) < when + 1.5);
        if fresh { ui.ctx().request_repaint_after_secs(0.5) }
        let spot = Rect::from_center_size(centre, vec2(60.0, 22.0));
        let response = ui.interact(spot, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Copy this code block"));
        if response.hovered() { painter.rect_filled(spot, 5.0, p.line); }
        painter.text(spot.center(), Align2::CENTER_CENTER, if fresh { "Copied" } else { "Copy" }, FontId::proportional(13.0), p.soft);
        response.clicked().then(|| Action::Copy(at, copy.to_owned()))
    }

    /// A loaded picture, shown larger on hover when it was made smaller to fit. True when clicked.
    fn picture(&self, ui: &Ui, id: Id, corner: Pos2, texture: &SizedTexture, shown: Vec2, alt: &str) -> bool {
        let rect = Rect::from_min_size(corner - vec2(0.0, shown.y / 2.0), shown);
        ui.painter().add(egui::epaint::RectShape::filled(rect, 4.0, Color32::WHITE).with_texture(texture.id, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))));
        let response = ui.interact(rect, id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, alt));
        let clicked = response.clicked();
        let large = texture.size * (600.0 / texture.size.x).min(450.0 / texture.size.y).min(1.0);
        if large.x > shown.x { response.on_hover_ui(|ui| {
            ui.image(SizedTexture::new(texture.id, large));
            if !alt.is_empty() { ui.label(alt); }
        }); }
        clicked
    }

    /// What stands in for a picture that is still loading or cannot be found.
    fn no_picture(&self, painter: &egui::Painter, corner: Pos2, loading: bool) {
        let (p, size) = (self.setup.palette, self.setup.size);
        if !loading { icon(painter, corner + vec2(size * 0.5, 0.0), size * 0.36, CalloutKind::Warning, p.soft) }
        painter.text(corner + vec2(size * 1.2, 0.0), Align2::LEFT_CENTER, if loading { "loading picture" } else { "image not found" }, FontId::proportional(size * 0.85), p.soft);
    }

    /// A drawn diagram, centred on the page. True when clicked.
    fn diagram(&self, ui: &Ui, id: Id, band: Rect, drawing: &Drawing, [w, h]: [f32; 2]) -> bool {
        let (p, size, painter) = (self.setup.palette, self.setup.size, ui.painter());
        let rect = Rect::from_min_size(pos2(band.left() + (self.setup.width - w).max(0.0) / 2.0, band.center().y - h / 2.0), vec2(w, h));
        let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Click to edit the diagram");
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Diagram"));
        match drawing {
            Drawing::Picture { name, svg, .. } => {
                ui.ctx().include_bytes(name.clone(), svg.clone());
                match egui::Image::from_uri(name).load_for_size(ui.ctx(), rect.size()) {
                    Ok(TexturePoll::Ready { texture }) => { painter.image(texture.id, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE); }
                    Ok(_) => ui.ctx().request_repaint(),
                    Err(error) => { painter.text(rect.left_top(), Align2::LEFT_TOP, error.to_string(), FontId::monospace(size * 0.8), p.caution); }
                }
            }
            Drawing::Text(lines) => {
                let mut job = LayoutJob::simple(lines.clone(), FontId::monospace(size), p.ink, f32::INFINITY);
                job.sections[0].format.line_height = Some(size * 1.3);
                painter.galley(rect.min, ui.fonts_mut(|f| f.layout_job(job)), p.ink);
            }
            Drawing::Failed(_) => {}
        }
        response.clicked()
    }

    /// A table too wide for the page, or with pictures, drawn as a grid with rules between its rows. True when clicked.
    fn grid(&self, ui: &Ui, id: Id, band: Rect, mark: &Mark, loaded: &BTreeMap<String, Picture>) -> bool {
        let Mark::Grid { header, cells, widths, sides, pictures, heights, .. } = mark else { return false };
        let (p, size, painter) = (self.setup.palette, self.setup.size, ui.painter());
        let letter = size * LETTER;
        let line = (size * LINE).round();
        let left = band.left();
        let starts: Vec<f32> = widths.iter().scan(0, |x, w| { let at = *x; *x += w + GRID_GAP; Some(left + at as f32 * letter) }).collect();
        let right = starts.last().zip(widths.last()).map_or(left, |(x, w)| x + *w as f32 * letter);
        let mut y = band.top() + line * 0.25;
        let mut clicked = false;
        for (index, row) in cells.iter().enumerate() {
            for (column, cell) in row.iter().enumerate().take(widths.len()) {
                let placed = pictures.get(index).and_then(|r| r.get(column)).map_or(&[][..], Vec::as_slice);
                let top = self.cell_pictures(ui, id.with((index, column)), pos2(starts[column], y), placed, loaded, &mut clicked);
                for (k, pieces) in cell.iter().enumerate() {
                    let mut job = LayoutJob::default();
                    for (words, look) in pieces { job.append(words, 0.0, cell_format(size, p, *header && index == 0, *look)); }
                    let used = pieces.iter().map(|(w, _)| w.chars().count()).sum::<usize>().min(widths[column]);
                    let x = starts[column] + (widths[column] - used) as f32 * letter * sides.get(column).copied().unwrap_or(0.0);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    painter.galley(pos2(x, y + top + k as f32 * line + (line - galley.size().y) / 2.0), galley, p.ink);
                }
            }
            y += heights.get(index).copied().unwrap_or(line);
            let heavy = *header && index == 0 || index + 1 == cells.len();
            painter.hline(left..=right, y, Stroke::new(if heavy { 2.0 } else { 1.0 }, if heavy { p.soft } else { p.line }));
        }
        let response = ui.interact(Rect::from_min_max(pos2(left, band.top()), pos2(right, y)), id, Sense::click()).on_hover_cursor(CursorIcon::Text);
        response.widget_info(|| WidgetInfo::labeled(Role::Table, true, "Table"));
        response.clicked() || clicked
    }

    /// The pictures of one grid cell whose top left corner is `corner`. Gives how far down the cell's text starts.
    fn cell_pictures(&self, ui: &Ui, id: Id, corner: Pos2, placed: &[CellPicture], loaded: &BTreeMap<String, Picture>, clicked: &mut bool) -> f32 {
        let mut bottom = 0.0_f32;
        for (n, picture) in placed.iter().enumerate() {
            let [x, y] = picture.at;
            let height = picture.size.map_or(self.setup.size * LINE, |[_, h]| h);
            let left_middle = corner + vec2(x, y + height / 2.0);
            match (loaded.get(&picture.url), picture.size) {
                (Some(Picture::Ready(texture)), Some(shown)) => *clicked |= self.picture(ui, id.with(n), left_middle, texture, Vec2::from(shown), &picture.alt),
                (other, _) => self.no_picture(ui.painter(), left_middle, matches!(other, Some(Picture::Loading))),
            }
            bottom = bottom.max(y + height + 4.0);
        }
        bottom
    }

    /// The rules, caption and alignment signs drawn around a Markdown table spanning `span`.
    fn table(&self, painter: &egui::Painter, span: &Span, divider: &Span, rows: &[Span], label: Option<&(usize, String)>, align: &[(usize, f32)]) {
        let (p, size) = (self.setup.palette, self.setup.size);
        let right = |row: &Span| self.x(row.end);
        let edge = rows.iter().map(right).fold(0.0, f32::max);
        let line = |y: f32, width: f32| { painter.hline(self.x(span.start)..=edge, y, Stroke::new(width, if width > 1.0 { p.soft } else { p.line })); };
        if divider.end > 0 { line(self.band(divider).center().y, 2.0) }
        for (index, row) in rows.iter().enumerate().skip(1) { line(self.band(row).bottom(), if index + 1 == rows.len() { 2.0 } else { 1.0 }) }
        if let Some((at, words)) = label { painter.text(pos2(self.x(span.start), self.band(&(*at..*at)).bottom()), Align2::LEFT_BOTTOM, words, FontId::proportional(size * 0.75), p.soft); }
        for (at, side) in align {
            let c = pos2(self.x(*at) + size * 0.4, self.band(&(*at..*at)).center().y);
            let points = if *side == 0.0 { vec![vec2(0.0, -1.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(-1.0, 0.0)] } else { vec![vec2(*side, 0.0), vec2(-side * 0.7, -1.0), vec2(-side * 0.7, 1.0)] };
            painter.add(Shape::closed_line(points.into_iter().map(|v| c + v * size * 0.2).collect(), Stroke::new(1.0, p.soft)));
        }
    }
}

/// How a piece of a grid cell looks: the head row bold, links in the accent colour, code on a tint.
fn cell_format(size: f32, p: &Palette, head: bool, look: u8) -> egui::TextFormat {
    egui::TextFormat {
        font_id: FontId::new(size, writing(head || look & BOLD != 0, false)),
        color: if look & LINK != 0 { p.accent } else { p.ink },
        background: if look & CODE != 0 { p.tint } else { Color32::TRANSPARENT },
        background_corner_radius: CornerRadius::same(3),
        ..Default::default()
    }
}

/// The five callout signs, drawn as shapes so they look the same with any font.
fn icon(painter: &egui::Painter, c: Pos2, r: f32, kind: CalloutKind, colour: Color32) {
    let stroke = Stroke::new(r * 0.24, colour);
    let outline = |points: &[(f32, f32)]| { painter.add(Shape::closed_line(points.iter().map(|(x, y)| c + vec2(*x, *y) * r).collect(), stroke)); };
    let sign = |dot: f32, from: f32, to: f32| {
        painter.circle_filled(c + vec2(0.0, dot) * r, r * 0.15, colour);
        painter.line_segment([c + vec2(0.0, from) * r, c + vec2(0.0, to) * r], stroke);
    };
    match kind {
        CalloutKind::Note => { painter.circle_stroke(c, r, stroke); sign(-0.45, -0.1, 0.55) }
        CalloutKind::Tip => outline(&[(0.0, -1.1), (0.85, 0.0), (0.0, 1.1), (-0.85, 0.0)]),
        CalloutKind::Important => { painter.rect_stroke(Rect::from_center_size(c, Vec2::splat(r * 2.0)), CornerRadius::same(2), stroke, egui::StrokeKind::Middle); sign(0.5, -0.55, 0.15) }
        CalloutKind::Warning => { outline(&[(0.0, -1.0), (1.1, 0.9), (-1.1, 0.9)]); sign(0.58, -0.35, 0.25) }
        CalloutKind::Caution => { outline(&[(-0.42, -1.0), (0.42, -1.0), (1.0, -0.42), (1.0, 0.42), (0.42, 1.0), (-0.42, 1.0), (-1.0, 0.42), (-1.0, -0.42)]); sign(0.5, -0.55, 0.15) }
    }
}

fn rows(galley: &Galley, text: &str) -> Vec<Row> {
    let mut at = 0;
    let mut line = 0;
    let mut starts = true;
    galley.rows.iter().map(|row| {
        let start = at;
        let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
        // Shaped text (Hebrew marks, ligatures) can hold more or fewer glyphs than characters, so stay inside the line.
        at = text[start..end].char_indices().nth(row.glyphs.len()).map_or(end, |(i, _)| start + i);
        let number = starts.then(|| { line += 1; line });
        starts = row.ends_with_newline;
        if starts { at = (end + 1).min(text.len()) }
        Row { start, line: number }
    }).collect()
}

/// Centres lines, or moves them to the right.
fn move_sideways(galley: &Galley, text: &str, sides: &[(usize, f32)], width: f32) -> Arc<Galley> {
    let mut moved = galley.clone();
    for (row, place) in moved.rows.iter_mut().zip(rows(galley, text)) {
        let line = line_at(text, place.start).start;
        let Some((_, side)) = sides.iter().find(|(at, _)| *at == line) else { continue };
        let used = row.glyphs.last().map_or(0.0, |g| g.max_x());
        row.pos.x += ((width - used) * side).max(0.0).round();
    }
    moved.rect.max.x = moved.rect.max.x.max(width);
    Arc::new(moved)
}

/// Every picture the page shows, by address, when pictures are on.
fn pictures(ctx: &egui::Context, elements: &[Element], setup: &Setup) -> BTreeMap<String, Picture> {
    let mut pictures: BTreeMap<String, Picture> = BTreeMap::new();
    if !(setup.settings.images && setup.settings.enabled && setup.markdown) { return pictures }
    for element in elements {
        if let Kind::Image { url, .. } = &element.kind && !pictures.contains_key(url) { pictures.insert(url.clone(), load(ctx, url, setup)); }
    }
    pictures
}

fn load(ctx: &egui::Context, url: &str, setup: &Setup) -> Picture {
    let uri = if url.starts_with("https://") || url.starts_with("http://") { url.to_string() } else {
        let path = percent_decode(url.split(['?', '#']).next().unwrap_or_default());
        let Some(path) = setup.folder.as_ref().map(|f| f.join(&path)).filter(|p| p.is_file()) else { return Picture::Missing };
        format!("file://{}", path.display())
    };
    match egui::Image::from_uri(uri.as_str()).load_for_size(ctx, Vec2::splat(600.0)) {
        Ok(TexturePoll::Ready { texture }) => Picture::Ready(texture),
        Ok(TexturePoll::Pending { .. }) => Picture::Loading,
        Err(_) if url.starts_with("http") => svg_by_content(ctx, &uri),
        Err(_) => Picture::Missing,
    }
}

/// Badges such as `img.shields.io/badge/...` are SVG without `.svg` in their address, which egui's SVG loader needs:
/// the fetched bytes are handed to it again under a name that ends in `.svg`.
fn svg_by_content(ctx: &egui::Context, uri: &str) -> Picture {
    let Ok(egui::load::BytesPoll::Ready { bytes, mime, .. }) = ctx.try_load_bytes(uri) else { return Picture::Missing };
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]).trim_start().to_lowercase();
    let svg = mime.is_some_and(|m| m.contains("svg")) || start.starts_with("<svg") || (start.starts_with("<?xml") && start.contains("<svg"));
    if !svg { return Picture::Missing }
    let named = format!("bytes://{}.svg", uri.replace(['#', '?'], "_"));
    if ctx.try_load_bytes(&named).is_err() { ctx.include_bytes(named.clone(), bytes) }
    match egui::Image::from_uri(named).load_for_size(ctx, Vec2::splat(600.0)) {
        Ok(TexturePoll::Ready { texture }) => Picture::Ready(texture),
        Ok(TexturePoll::Pending { .. }) => Picture::Loading,
        Err(_) => Picture::Missing,
    }
}

/// The first of the headings `wide` that fit in `room` after a "…" standing for the ones before it;
/// the last heading always shows, cut short if it must be.
fn sticky_fit(wide: &[f32], between: f32, ellipsis: f32, room: f32) -> usize {
    let needs = |first: usize| wide[first..].iter().sum::<f32>() + between * (wide.len() - first - 1) as f32 + if first > 0 { ellipsis + between } else { 0.0 };
    (0..wide.len().saturating_sub(1)).find(|&first| needs(first) <= room).unwrap_or(wide.len().saturating_sub(1))
}

/// Which headings a sticky bar shows: of those above `top`, the last one and each heading it sits under.
fn sticky_path(heads: &[(u8, f32)], top: f32) -> Vec<usize> {
    let mut path: Vec<usize> = vec![];
    for (index, (level, _)) in heads.iter().enumerate().take_while(|(_, (_, y))| *y < top) {
        while path.last().is_some_and(|&i| heads[i].0 >= *level) { path.pop(); }
        path.push(index);
    }
    path
}

fn byte_at(text: &str, index: usize) -> usize { text.char_indices().nth(index).map_or(text.len(), |(i, _)| i) }

fn floor(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) { at -= 1 }
    at
}

/// Where a position lands after a change: moved along when it was behind the change, otherwise where it was.
fn shifted(before: &str, after: &str, at: usize) -> usize {
    let same: Range<usize> = 0..before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
    if at < same.end { return at }
    let tail = before.bytes().rev().zip(after.bytes().rev()).take_while(|(a, b)| a == b).count();
    if at >= before.len() - tail { (at + after.len()).saturating_sub(before.len()) } else { same.end }
}

/// The width a page of `size` text gets inside `room`.
fn read(asciidoc: bool, text: &str) -> Vec<Element> { if asciidoc { asciidoc::parse(text) } else { parse(text) } }

pub fn column(size: f32, room: f32) -> f32 { (size * LETTER * 90.0).min(room).max(200.0).floor() }

#[cfg(test)]
mod tests {
    use super::{rows, shifted, sticky_fit, sticky_path};
    use eframe::egui;

    /// egui names a widget's hover hints after the widget, on their own layer; nothing on the page may share those names.
    #[test]
    fn a_link_hint_beside_a_task_box_does_not_crash() {
        use crate::{settings::{Look, Settings}, theme::{Palette, install_fonts}};
        let ctx = egui::Context::default();
        install_fonts(&ctx, None);
        let (settings, palette) = (Settings::default(), Palette::pick(&Look::Light, false, &[]));
        let mut page = super::Page::new("- [ ] a task\n\nSee [a link](https://example.com) here.\n".into(), egui::Id::unique("page"));
        let (mut time, mut hinted) = (0.0, false);
        // The pointer rests on each spot long enough for a hint to show, so it shows over the link somewhere.
        for y in (0..120).step_by(8) {
            for x in (0..400).step_by(16) {
                for still in 0..3 {
                    time += 1.0;
                    let mut input = egui::RawInput { time: Some(time), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))), ..Default::default() };
                    if still == 0 { input.events.push(egui::Event::PointerMoved(egui::pos2(x as f32, y as f32))) }
                    let mut output = ctx.run_ui(input, |ui| {
                        page.show(ui, &super::Setup { settings: &settings, palette: &palette, size: 16.0, width: 500.0, height: 300.0, markdown: true, numbers: false, folder: None, found: &[] });
                    });
                    hinted |= output.shapes.iter().any(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text().contains("click to open")));
                    output.textures_delta.clear();
                }
            }
        }
        assert!(hinted, "the pointer never rested on the link");
    }

    #[test]
    fn sticky_headings_that_overflow_keep_the_deepest() {
        // Headings 100, 100 and 50 wide, 10 between them, 10 for the "…".
        assert_eq!(sticky_fit(&[100.0, 100.0, 50.0], 10.0, 10.0, 300.0), 0);
        assert_eq!(sticky_fit(&[100.0, 100.0, 50.0], 10.0, 10.0, 200.0), 1);
        assert_eq!(sticky_fit(&[100.0, 100.0, 50.0], 10.0, 10.0, 60.0), 2);
        assert_eq!(sticky_fit(&[100.0, 100.0, 50.0], 10.0, 10.0, 5.0), 2);
        assert_eq!(sticky_fit(&[500.0], 10.0, 10.0, 100.0), 0);
    }

    #[test]
    fn contents_list_headings_in_order() {
        let text = "<h1>Top</h1>\n\n## One\n\ntext\n\n### Two\n\n#\n";
        let heads = super::Page::new(text.into(), egui::Id::unique("contents test")).headings();
        let at = |piece: &str| text.find(piece).unwrap();
        assert_eq!(heads, [(1, 0, "Top".into()), (2, at("## One"), "One".into()), (3, at("### Two"), "Two".into())]);
    }

    #[test]
    fn sticky_headings_keep_the_ones_above_the_view() {
        // # A (0), ## B (100), ### C (200), ## D (300), # E (900)
        let heads = [(1, 0.0), (2, 100.0), (3, 200.0), (2, 300.0), (1, 900.0)];
        assert_eq!(sticky_path(&heads, 0.0), Vec::<usize>::new());
        assert_eq!(sticky_path(&heads, 250.0), [0, 1, 2]);
        assert_eq!(sticky_path(&heads, 350.0), [0, 3]);
        assert_eq!(sticky_path(&heads, 950.0), [4]);
    }

    #[test]
    fn positions_follow_edits() {
        assert_eq!(shifted("a\n> x", "ab\n> x", 2), 3);
        assert_eq!(shifted("a\n> x", "\n> x", 2), 1);
        assert_eq!(shifted("> x\na", "> x\nabc", 0), 0);
        assert_eq!(shifted("aXXb", "ab", 2), 1);
    }

    #[test]
    fn rows_start_on_characters_in_hebrew() {
        let text = "שָׁלוֹם עוֹלָם, זֶהוּ טֶקְסְט אָרֹךְ מְאֹד שֶׁצָּרִיךְ לְהִשָּׁבֵר לְכַמָּה שׁוּרוֹת\nמִי\n\nאֵין עוֹד מִלְּבַדּוֹ ‏ﬠﬡ יִשְׂרָאֵל\nend";
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let galley = ui.fonts_mut(|f| f.layout(text.to_string(), egui::FontId::proportional(14.0), egui::Color32::BLACK, 80.0));
            let starts: Vec<usize> = rows(&galley, text).iter().map(|r| r.start).collect();
            assert!(starts.iter().all(|s| text.is_char_boundary(*s)), "{starts:?}");
            for line in [text.find("מִי").unwrap(), text.find("אֵין").unwrap(), text.find("end").unwrap()] { assert!(starts.contains(&line), "{line} not in {starts:?}") }
        });
        output.textures_delta.clear();
    }
}
