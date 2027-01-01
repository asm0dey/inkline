#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{collections::BTreeSet, fs, io, path::{Path, PathBuf}, sync::mpsc::{Receiver, Sender, channel}, time::SystemTime};
use eframe::egui::{self, Align, Button, Context, Id, Key, KeyboardShortcut, Layout, Modal, Modifiers, Panel, RichText, ScrollArea, Slider, TextEdit, Ui, ViewportCommand, vec2};
use inkline::{
    files::{self, Encoding},
    format::{apply, format_plain, sentence_edits, table_edits, toggle_task},
    markdown::{Span, line_at},
    page::{Link, Page, Setup, column},
    settings::{DiagramStyle, EXTRAS, FORMATTED, Look, Settings},
    theme::{self, Palette, Theme, install_fonts},
};

const APP: &str = "Inkline";
const SIZES: std::ops::RangeInclusive<f32> = 11.0..=32.0;

#[derive(Clone, Copy, PartialEq)]
enum Kind { Markdown, AsciiDoc, Plain }

impl Kind {
    fn of(name: &str) -> Self {
        match Path::new(name).extension().and_then(std::ffi::OsStr::to_str).unwrap_or("md").to_lowercase().as_str() {
            "adoc" | "asciidoc" | "asc" => Kind::AsciiDoc,
            "txt" | "text" => Kind::Plain,
            _ => Kind::Markdown,
        }
    }
    fn label(self) -> &'static str { match self { Kind::Markdown => "Markdown", Kind::AsciiDoc => "AsciiDoc", Kind::Plain => "Plain text" } }
}

struct Doc { id: u64, path: Option<PathBuf>, name: String, kind: Kind, page: Page, saved: String, modified: Option<SystemTime>, encoding: Encoding }

impl Doc {
    fn new(id: u64, name: &str, path: Option<PathBuf>, text: String, encoding: Encoding) -> Self {
        let modified = path.as_deref().and_then(files::modified);
        let (kind, mut page) = (Kind::of(name), Page::new(text.clone(), Id::unique(("document", id))));
        page.set_asciidoc(kind == Kind::AsciiDoc);
        Self { id, name: name.into(), kind, page, saved: text, modified, encoding, path }
    }
    fn dirty(&self) -> bool { self.page.text != self.saved }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command { New, Open, GoTo, OpenFolder, Save, SaveAs, Close, Rendering, Task, Tables, Sentences, Present, Find, FoldAll, UnfoldAll, Files, Contents, Larger, Smaller, Settings, Palette }

const CTRL: Modifiers = Modifiers::COMMAND;
const BOTH: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
const fn key(modifiers: Modifiers, key: Key) -> Option<KeyboardShortcut> { Some(KeyboardShortcut::new(modifiers, key)) }

const COMMANDS: [(Command, &str, Option<KeyboardShortcut>); 21] = [
    (Command::New, "New document", key(CTRL, Key::N)),
    (Command::Open, "Open a file", key(CTRL, Key::O)),
    (Command::GoTo, "Go to a file", key(CTRL, Key::P)),
    (Command::OpenFolder, "Open a folder", key(BOTH, Key::O)),
    (Command::Save, "Save", key(CTRL, Key::S)),
    (Command::SaveAs, "Save as a new file", key(BOTH, Key::S)),
    (Command::Close, "Close this document", key(CTRL, Key::W)),
    (Command::Rendering, "Turn live rendering on or off", key(CTRL, Key::E)),
    (Command::Task, "Tick or untick this task", key(CTRL, Key::Enter)),
    (Command::Tables, "Tidy tables", None),
    (Command::Sentences, "Put one sentence on each line", None),
    (Command::Present, "Presentation mode", key(BOTH, Key::Enter)),
    (Command::Find, "Find and replace", key(CTRL, Key::F)),
    (Command::FoldAll, "Fold every callout", None),
    (Command::UnfoldAll, "Unfold every callout", None),
    (Command::Files, "Show or hide files", key(CTRL, Key::Backslash)),
    (Command::Contents, "Show or hide contents", key(BOTH, Key::T)),
    (Command::Larger, "Larger text", key(CTRL, Key::Equals)),
    (Command::Smaller, "Smaller text", key(CTRL, Key::Minus)),
    (Command::Settings, "Settings", key(CTRL, Key::Comma)),
    (Command::Palette, "Commands", key(BOTH, Key::P)),
];

/// What happens once a document has been saved, or its changes given up.
#[derive(Clone, Copy, PartialEq)]
enum Then { Stay, Close, Quit }

/// A question that has to be answered before anything else.
#[derive(Clone, Copy)]
enum Ask { Unsaved(u64, Then), Changed(u64, Then) }


enum Reply { Open(Vec<PathBuf>), Themes(Vec<PathBuf>), Folder(PathBuf), SaveAs(u64, PathBuf, Then) }

struct Folder { path: PathBuf, tree: Tree, scan: Option<Receiver<Tree>> }

/// A folder's text files grouped by subfolder, built once per look at the disk instead of on every frame.
#[derive(Default)]
struct Tree { folders: Vec<(PathBuf, Tree)>, files: Vec<PathBuf> }

impl Tree {
    fn of(dir: &Path, files: Vec<PathBuf>) -> Self {
        // Sorted ignoring capitals, but `a` and `A` stay two folders where the disk allows both.
        let mut folders: std::collections::BTreeMap<(String, String), (PathBuf, Vec<PathBuf>)> = Default::default();
        let mut own = vec![];
        for file in files {
            let mut parts = file.strip_prefix(dir).unwrap_or(&file).components();
            let first = match (parts.next(), parts.next()) { (Some(first), Some(_)) => Some(first.as_os_str().to_string_lossy().into_owned()), _ => None };
            match first {
                Some(name) => folders.entry((name.to_lowercase(), name.clone())).or_insert_with(|| (dir.join(&name), vec![])).1.push(file),
                None => own.push(file),
            }
        }
        Self { folders: folders.into_values().map(|(sub, inside)| { let tree = Self::of(&sub, inside); (sub, tree) }).collect(), files: own }
    }

    fn is_empty(&self) -> bool { self.folders.is_empty() && self.files.is_empty() }

    fn all(&self, out: &mut Vec<PathBuf>) {
        for (_, inside) in &self.folders { inside.all(out) }
        out.extend(self.files.iter().cloned());
    }
}

/// Lists a folder on another thread: a big project takes seconds, and the window must not stop for them.
fn scan(ctx: &Context, path: &Path) -> Receiver<Tree> {
    let (sender, receiver) = channel();
    let (ctx, path) = (ctx.clone(), path.to_path_buf());
    std::thread::spawn(move || {
        let tree = Tree::of(&path, files::list(&path).unwrap_or_default());
        if sender.send(tree).is_ok() { ctx.request_repaint() }
    });
    receiver
}

/// "Go to a file": what was typed, the highlighted row, and the best matches for `matched`, the words they were found for.
#[derive(Default)]
struct GoTo { words: String, at: usize, shown: Vec<PathBuf>, matched: Option<String> }

#[derive(Default)]
struct Search { text: String, with: String, at: usize, focus: bool }

struct App {
    settings: Settings,
    themes: Vec<Theme>,
    /// The theme about to be removed, until the person confirms.
    removing: Option<String>,
    docs: Vec<Doc>,
    active: usize,
    made: u64,
    folder: Option<Folder>,
    files_open: bool,
    contents_open: bool,
    presenting: bool,
    ask: Option<Ask>,
    /// Documents whose changes the person chose to lose while quitting.
    given_up: BTreeSet<u64>,
    quitting: bool,
    palette: Option<(String, usize)>,
    goto: Option<GoTo>,
    settings_open: bool,
    search: Option<Search>,
    toast: Option<(String, f64)>,
    replies: (Sender<Reply>, Receiver<Reply>),
    painted: Option<Palette>,
    title: String,
    focus: bool,
    /// When open files were last compared with the disk, in seconds since start.
    watched: f64,
    /// The font last handed to egui, so a new choice in Settings is installed once.
    font: Option<Option<String>>,
    /// Set by `--screenshot` or `--self-test`: Craft Anything's checks of a build.
    check: Option<Check>,
}

/// What was open when the program last closed: the folder, the files with a place on disk, and the one in front.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Session { folder: Option<PathBuf>, files: Vec<PathBuf>, active: Option<PathBuf> }

#[derive(Default)]
struct Check { screenshot: Option<PathBuf>, self_test: Option<PathBuf>, frame: u32, start: usize, steps: Vec<serde_json::Value> }

impl Check {
    fn step(&mut self, step: &str, passed: bool, detail: String) { self.steps.push(serde_json::json!({ "step": step, "passed": passed, "detail": detail })) }
}

impl App {
    fn new(cc: &eframe::CreationContext, files: Vec<PathBuf>, check: Option<Check>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        // Ctrl and plus change the size of the text, which this program does itself.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let settings: Settings = cc.storage.and_then(|s| eframe::get_value(s, "settings")).unwrap_or_default();
        install_fonts(&cc.egui_ctx, settings.font.as_deref());
        let font = Some(settings.font.clone());
        let mut app = Self {
            settings, themes: themes_folder().map(|f| theme::list(&f)).unwrap_or_default(), removing: None, docs: vec![], active: 0, made: 0, folder: None, files_open: false, contents_open: false, presenting: false, ask: None, given_up: BTreeSet::new(), quitting: false,
            palette: None, goto: None, settings_open: false, search: None, toast: None, replies: channel(), painted: None, title: String::new(), focus: true, watched: 0.0, font, check: None,
        };
        app.add("Welcome.md", None, include_str!("../assets/welcome.md").into(), Encoding::default());
        // Started with nothing named, it opens what was open last time; checks always start the same way.
        let last: Option<Session> = (files.is_empty() && check.is_none()).then(|| cc.storage.and_then(|s| eframe::get_value(s, "session"))).flatten();
        app.check = check;
        let files = match &last { Some(last) => last.folder.iter().chain(&last.files).filter(|p| p.exists()).cloned().collect(), None => files };
        for path in files {
            let path = std::path::absolute(&path).unwrap_or(path);
            if path.is_dir() { app.open_folder(&cc.egui_ctx, path) } else { app.open(&cc.egui_ctx, &path) }
        }
        if let Some(index) = last.and_then(|l| l.active).and_then(|a| app.docs.iter().position(|d| d.path.as_ref() == Some(&a))) { app.go(index) }
        app
    }

    fn add(&mut self, name: &str, path: Option<PathBuf>, text: String, encoding: Encoding) {
        self.made += 1;
        self.docs.push(Doc::new(self.made, name, path, text, encoding));
        self.go(self.docs.len() - 1);
    }

    fn go(&mut self, index: usize) { self.active = index; self.focus = true; if let Some(s) = &mut self.search { s.at = 0 } }
    fn index(&self, id: u64) -> Option<usize> { self.docs.iter().position(|d| d.id == id) }
    fn say(&mut self, ctx: &Context, words: impl Into<String>) { self.toast = Some((words.into(), ctx.input(|i| i.time) + 4.0)) }

    // ---------- Files ----------

    fn open(&mut self, ctx: &Context, path: &Path) {
        let path = path.canonicalize().map_or_else(|_| path.to_path_buf(), plain);
        if let Some(open) = self.docs.iter().position(|d| d.path.as_deref() == Some(&path)) { self.go(open); return }
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        match fs::read(&path) {
            Err(error) => self.say(ctx, format!("{name} can't be opened: {}", reason(&error))),
            Ok(bytes) => match files::decode(&bytes) {
                None => self.say(ctx, format!("{name} isn't a text file in UTF-8, so it can't be opened here.")),
                Some((text, encoding)) => {
                    // An untouched starting page makes way for the first real file.
                    if matches!(&self.docs[..], [only] if only.path.is_none() && !only.dirty()) { self.docs.clear() }
                    self.add(&name, Some(path), text, encoding);
                }
            },
        }
    }

    fn open_folder(&mut self, ctx: &Context, path: PathBuf) {
        self.folder = Some(Folder { scan: Some(scan(ctx, &path)), tree: Tree::default(), path });
        self.files_open = true;
    }

    /// Takes in what other programs did: new files in the folder, new themes, and new versions of files without changes here.
    fn refresh(&mut self, ctx: &Context) {
        if let Some(folder) = themes_folder() { self.themes = theme::list(&folder) }
        if let Some(folder) = &mut self.folder && folder.scan.is_none() { folder.scan = Some(scan(ctx, &folder.path)) }
        for doc in &mut self.docs {
            let Some(path) = &doc.path else { continue };
            let now = files::modified(path);
            if now.is_some() && now != doc.modified && !doc.dirty() { reload(doc); }
        }
    }

    /// Takes the folder's list once its thread has made it.
    fn take_scan(&mut self) {
        let Some(folder) = &mut self.folder else { return };
        let Some(scan) = &folder.scan else { return };
        match scan.try_recv() {
            Ok(tree) => { folder.tree = tree; folder.scan = None }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => folder.scan = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Notices files that other programs change while they are open here: takes the new text in,
    /// or asks which version wins when this copy has unsaved changes too.
    fn watch(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        ctx.request_repaint_after_secs(1.0);
        if now - self.watched < 1.0 { return }
        self.watched = now;
        for doc in &mut self.docs {
            let Some(path) = &doc.path else { continue };
            let on_disk = files::modified(path);
            if on_disk.is_none() || on_disk == doc.modified { continue }
            if !doc.dirty() { reload(doc); }
            else if self.ask.is_none() { self.ask = Some(Ask::Changed(doc.id, Then::Stay)) }
        }
    }

    /// Saves every changed file that has a place on disk, as the window loses focus.
    fn autosave(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let changed: Vec<u64> = self.docs.iter().filter(|d| d.path.is_some() && d.dirty()).map(|d| d.id).collect();
        for id in changed {
            if self.ask.is_some() { break }
            self.save(ctx, frame, id, false, Then::Stay);
        }
    }

    /// Runs a file window beside the program, so that it never freezes while the window is open.
    fn dialog(&self, ctx: &Context, frame: &eframe::Frame, show: impl FnOnce(rfd::AsyncFileDialog) -> std::pin::Pin<Box<dyn Future<Output = Option<Reply>> + Send>>) {
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(frame);
        if let Some(folder) = self.docs[self.active].path.as_ref().and_then(|p| p.parent()).or(self.folder.as_ref().map(|f| f.path.as_path())) { dialog = dialog.set_directory(folder) }
        let (answer, sender, ctx) = (show(dialog), self.replies.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(reply) = pollster::block_on(answer) { let _ = sender.send(reply); }
            ctx.request_repaint();
        });
    }

    fn save(&mut self, ctx: &Context, frame: &eframe::Frame, id: u64, elsewhere: bool, then: Then) {
        let Some(index) = self.index(id) else { return };
        let doc = &self.docs[index];
        match doc.path.clone().filter(|_| !elsewhere) {
            Some(path) => {
                let now = files::modified(&path);
                if now.is_some() && now != doc.modified { self.ask = Some(Ask::Changed(id, then)) } else { self.write(ctx, frame, id, path, then) }
            }
            None => {
                let name = doc.name.clone();
                self.dialog(ctx, frame, |d| {
                    let answer = d.set_file_name(name).add_filter("Text", &files::TEXT_TYPES).save_file();
                    Box::pin(async move { answer.await.map(|f| Reply::SaveAs(id, f.path().into(), then)) })
                });
            }
        }
    }

    fn write(&mut self, ctx: &Context, frame: &eframe::Frame, id: u64, path: PathBuf, then: Then) {
        let Some(index) = self.index(id) else { return };
        let doc = &mut self.docs[index];
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        if let Err(error) = fs::write(&path, files::encode(&doc.page.text, doc.encoding)) {
            self.say(ctx, format!("{name} couldn't be saved: {}", reason(&error)));
            return;
        }
        doc.saved = doc.page.text.clone();
        doc.modified = files::modified(&path);
        doc.kind = Kind::of(&name);
        doc.page.set_asciidoc(doc.kind == Kind::AsciiDoc);
        doc.name = name.clone();
        doc.path = Some(path);
        self.refresh(ctx);
        self.say(ctx, format!("Saved {name}"));
        self.after(ctx, frame, id, then);
    }

    fn after(&mut self, ctx: &Context, frame: &eframe::Frame, id: u64, then: Then) {
        match then {
            Then::Stay => {}
            Then::Close => {
                let Some(index) = self.index(id) else { return };
                self.docs.remove(index);
                if self.docs.is_empty() { self.run(ctx, frame, Command::New) }
                else { self.go(if index < self.active { self.active - 1 } else { self.active.min(self.docs.len() - 1) }) }
            }
            Then::Quit => match self.docs.iter().position(|d| d.dirty() && !self.given_up.contains(&d.id)) {
                Some(index) => { self.go(index); self.ask = Some(Ask::Unsaved(self.docs[index].id, Then::Quit)) }
                None => { self.quitting = true; ctx.send_viewport_cmd(ViewportCommand::Close) }
            },
        }
    }

    fn add_theme(&mut self, ctx: &Context, path: &Path) {
        let added = themes_folder().ok_or_else(|| "This computer has no place to keep themes.".to_string()).and_then(|folder| theme::add(&folder, path));
        match added {
            Ok(name) => { self.refresh(ctx); self.say(ctx, format!("Added {name}")); self.settings.look = Look::Own(name) }
            Err(why) => self.say(ctx, why),
        }
    }

    fn follow(&mut self, ctx: &Context, link: &Link) {
        let lower = link.url.to_lowercase();
        if ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s)) { ctx.open_url(egui::OpenUrl::new_tab(&link.url)); return }
        let scheme = lower.split_once(':').is_some_and(|(s, _)| s.len() > 1 && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)));
        if scheme { self.say(ctx, "That kind of link can't be opened from here."); return }
        let target = if link.note { link.url.clone() } else { files::percent_decode(link.url.split(['?', '#']).next().unwrap_or_default()) };
        if target.is_empty() { self.say(ctx, "Links to a place inside the same document aren't supported yet."); return }
        let Some(here) = self.docs[self.active].path.clone() else { self.say(ctx, "Save this document first, so links to files beside it can be found."); return };
        match files::find(&here, self.folder.as_ref().map(|f| f.path.as_path()), &target) {
            Some(found) => self.open(ctx, &found),
            None => self.say(ctx, format!("There is no file called {target} next to this one or in the open folder.")),
        }
    }

    // ---------- Commands ----------

    fn run(&mut self, ctx: &Context, frame: &eframe::Frame, command: Command) {
        // New runs first: closing the last document calls it with no docs left to index.
        if matches!(command, Command::New) {
            let name = untitled(&self.docs);
            self.add(&name, None, String::new(), Encoding::default());
            return;
        }
        let doc = &mut self.docs[self.active];
        match command {
            Command::New => unreachable!(),
            Command::Open => self.dialog(ctx, frame, |d| {
                let answer = d.add_filter("Markdown and text", &files::TEXT_TYPES).add_filter("All files", &["*"]).pick_files();
                Box::pin(async move { answer.await.map(|f| Reply::Open(f.iter().map(|f| f.path().into()).collect())) })
            }),
            Command::OpenFolder => self.dialog(ctx, frame, |d| {
                let answer = d.pick_folder();
                Box::pin(async move { answer.await.map(|f| Reply::Folder(f.path().into())) })
            }),
            Command::Save => { let id = doc.id; self.save(ctx, frame, id, false, Then::Stay) }
            Command::SaveAs => { let id = doc.id; self.save(ctx, frame, id, true, Then::Stay) }
            Command::Close => {
                let id = doc.id;
                if doc.dirty() { self.ask = Some(Ask::Unsaved(id, Then::Close)) } else { self.after(ctx, frame, id, Then::Close) }
            }
            Command::Rendering => {
                self.settings.enabled = !self.settings.enabled;
                self.say(ctx, if self.settings.enabled { "Live rendering is on" } else { "Live rendering is off" });
            }
            Command::Task => {
                let edit = (doc.kind != Kind::Plain).then(|| { let elements = doc.page.elements(); toggle_task(&doc.page.text, &elements, doc.page.cursor) }).flatten();
                match edit {
                    Some((span, with)) => doc.page.text.replace_range(span, &with),
                    None => self.say(ctx, "Put the cursor on a task first, such as “- [ ] Buy milk”."),
                }
            }
            Command::Tables | Command::Sentences => {
                let text = doc.page.text.clone();
                let next = match (command, doc.kind) {
                    (Command::Tables, Kind::Markdown) => apply(&text, &table_edits(&text, &doc.page.elements())),
                    (Command::Tables, _) => { self.say(ctx, "Tables can only be tidied in Markdown documents."); return }
                    (_, Kind::Markdown) => apply(&text, &sentence_edits(&text, &doc.page.elements())),
                    _ => format_plain(&text),
                };
                let changed = next != text;
                if changed { doc.page.replace(next) }
                self.say(ctx, match (command, changed) {
                    (Command::Tables, true) => "Tables tidied",
                    (Command::Tables, false) => "Every table is already tidy.",
                    (_, true) => "One sentence per line",
                    (_, false) => "Already one sentence per line.",
                });
            }
            Command::Present => {
                self.presenting = !self.presenting;
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.presenting));
            }
            Command::Find => { let old = self.search.take().unwrap_or_default(); self.search = Some(Search { focus: true, ..old }) }
            Command::FoldAll | Command::UnfoldAll => doc.page.fold_all(command == Command::FoldAll),
            Command::Files => self.files_open = !self.files_open,
            Command::Contents => self.contents_open = !self.contents_open,
            Command::Larger | Command::Smaller => {
                let by = if command == Command::Larger { 1.0 } else { -1.0 };
                self.settings.font_size = (self.settings.font_size + by).clamp(*SIZES.start(), *SIZES.end());
            }
            Command::Settings => self.settings_open = true,
            Command::Palette => self.palette = Some((String::new(), 0)),
            Command::GoTo => self.goto = Some(GoTo::default()),
        }
        if !matches!(command, Command::Find | Command::Settings | Command::Palette | Command::GoTo) { self.focus = true }
    }

    fn keys(&mut self, ctx: &Context, frame: &eframe::Frame) {
        // A question or list is waiting; nothing may change underneath it.
        if self.ask.is_some() || self.palette.is_some() || self.goto.is_some() || self.settings_open { return }
        let plus = key(CTRL, Key::Plus).map(|k| (Command::Larger, "", Some(k)));
        let mut all: Vec<_> = COMMANDS.into_iter().chain(plus).filter_map(|(c, _, k)| Some((c, k?))).collect();
        // Longer combinations first: Ctrl+S also matches while Shift is held.
        all.sort_by_key(|(_, k)| !k.modifiers.shift);
        let pressed = ctx.input_mut(|i| all.iter().find(|(_, k)| i.consume_shortcut(k)).map(|(c, _)| *c));
        if let Some(command) = pressed { self.run(ctx, frame, command) }
        else if self.search.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) { self.search = None; self.focus = true }
        else if self.presenting && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) { self.run(ctx, frame, Command::Present) }
    }

    // ---------- The window ----------

    fn top(&mut self, ui: &mut Ui) -> Option<Command> {
        let mut chosen = None;
        let mut close = None;
        let mut open = None;
        ui.horizontal(|ui| {
            let files = ui.selectable_label(self.files_open, "Files").on_hover_text(hint(ui.ctx(), Command::Files));
            if files.clicked() { chosen = Some(Command::Files) }
            ui.separator();
            let room = (ui.available_width() - 210.0).max(80.0);
            ScrollArea::horizontal().max_width(room).auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| ui.horizontal_centered(|ui| self.tabs(ui, &mut open, &mut close)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Settings").clicked() { chosen = Some(Command::Settings) }
                if ui.button("Commands").on_hover_text(hint(ui.ctx(), Command::Palette)).clicked() { chosen = Some(Command::Palette) }
                if ui.selectable_label(self.contents_open, "Contents").on_hover_text(hint(ui.ctx(), Command::Contents)).clicked() { chosen = Some(Command::Contents) }
            });
        });
        if let Some(index) = open.or(close) { self.go(index) }
        if close.is_some() { chosen = Some(Command::Close) }
        chosen
    }

    /// One tab for each document, with its close button; notes which tab was clicked and which closed.
    fn tabs(&self, ui: &mut Ui, open: &mut Option<usize>, close: &mut Option<usize>) {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (index, doc) in self.docs.iter().enumerate() {
            let tab = ui.selectable_label(index == self.active, &doc.name);
            if index == self.active && self.focus { tab.scroll_to_me(None) }
            if tab.clicked() { *open = Some(index) }
            if tab.middle_clicked() { *close = Some(index) }
            let words = if doc.dirty() { format!("Close {} (not saved)", doc.name) } else { format!("Close {}", doc.name) };
            let cross = ui.add(Button::new(if doc.dirty() { "•" } else { "×" }).frame(false).min_size(vec2(20.0, 24.0))).on_hover_text(&words);
            cross.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &words));
            if cross.clicked() { *close = Some(index) }
            ui.add_space(6.0);
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, p: &Palette) -> Option<Command> {
        let mut chosen = None;
        let (mut open, mut close) = (None, false);
        ui.add_space(4.0);
        ui.horizontal(|ui| for (icon, words, command) in [(Icon::New, "New", Command::New), (Icon::Open, "Open", Command::Open), (Icon::Folder, "Folder", Command::OpenFolder), (Icon::Save, "Save", Command::Save)] {
            if icon_button(ui, icon, words).on_hover_text(hint(ui.ctx(), command)).clicked() { chosen = Some(command) }
        });
        ui.add_space(8.0);
        match &self.folder {
            Some(folder) => folder_panel(ui, folder, self.docs[self.active].path.as_deref(), p, &mut open, &mut close),
            None => { ui.label(RichText::new("Open a folder to keep its notes here and link between them.").color(p.soft)); }
        }
        if close { self.folder = None }
        if let Some(path) = open { self.open(ui.ctx(), &path) }
        chosen
    }

    fn finder(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(search) = &mut self.search else { return };
        let page = &mut self.docs[self.active].page;
        let found = matches(&page.text, &search.text);
        let (step, close) = ui.horizontal_wrapped(|ui| find_bar(ui, p, search, page, &found)).inner;
        // The text may have changed since the list was made at the top.
        let found = matches(&page.text, &search.text);
        if step != 0 && !found.is_empty() {
            let now = search.at as isize - 1;
            search.at = (if search.at == 0 { found.iter().position(|s| s.start >= page.cursor).unwrap_or(0) as isize } else { now + step }).rem_euclid(found.len() as isize) as usize + 1;
            page.select(found[search.at - 1].clone());
        }
        if close { self.search = None; self.focus = true }
    }

    fn question(&mut self, ctx: &Context, frame: &eframe::Frame, p: &Palette) {
        let Some(ask) = self.ask else { return };
        let (Ask::Unsaved(id, then) | Ask::Changed(id, then)) = ask;
        let Some(index) = self.index(id) else { self.ask = None; return };
        let name = self.docs[index].name.clone();
        let (title, detail, answers) = match ask {
            Ask::Unsaved(..) => (format!("Save changes to {name}?"), "If you don't save, your changes are lost.", ["Save", "Don't save"]),
            Ask::Changed(..) => (format!("{name} changed on disk"), "Another program changed this file while it has unsaved changes here.", ["Overwrite it with mine", "Load the changes from disk"]),
        };
        let (unsaved, page) = (matches!(ask, Ask::Unsaved(..)), self.docs[self.active].page.id);
        let mut answer = None;
        let modal = Modal::new(Id::unique("question")).frame(sheet(p)).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(title);
            ui.label(RichText::new(detail).color(p.soft));
            ui.add_space(12.0);
            answer = ui.horizontal(|ui| answer_buttons(ui, p, answers, unsaved, page)).inner;
        });
        // Which version wins can't be left unanswered: that question only closes through its buttons.
        let Some(answer) = answer.or((modal.should_close() && unsaved).then_some(2)) else { return };
        self.ask = None;
        self.focus = true;
        match (ask, answer) {
            (Ask::Unsaved(..), 0) => self.save(ctx, frame, id, false, then),
            (Ask::Unsaved(..), 1) => { self.given_up.insert(id); self.after(ctx, frame, id, then) }
            (Ask::Changed(..), 0) => if let Some(path) = self.docs[index].path.clone() { self.write(ctx, frame, id, path, then) },
            (Ask::Changed(..), 1) => if reload(&mut self.docs[index]) { self.after(ctx, frame, id, then) } else { self.say(ctx, format!("{name} can't be read any more, so your version stays open.")) },
            _ => self.given_up.clear(),
        }
    }

    /// The open folder's files and every open document with a place on disk, once each.
    fn findable(&self) -> Vec<PathBuf> {
        let mut all = vec![];
        if let Some(folder) = &self.folder { folder.tree.all(&mut all) }
        for path in self.docs.iter().filter_map(|d| d.path.clone()) { if !all.contains(&path) { all.push(path) } }
        all
    }

    /// Ranks the files again once the words typed have changed.
    fn rematch(&mut self, folder: Option<&Path>) {
        if !self.goto.as_ref().is_some_and(|g| g.matched.as_ref() != Some(&g.words)) { return }
        let all = self.findable();
        let Some(goto) = self.goto.as_mut() else { return };
        goto.shown = best_matches(folder, all, &goto.words);
        goto.matched = Some(goto.words.clone());
    }

    /// The "Go to a file" list; the file picked, once one is.
    fn file_list(&mut self, ctx: &Context, p: &Palette) -> Option<PathBuf> {
        let folder = self.folder.as_ref().map(|f| f.path.clone());
        self.rematch(folder.as_deref());
        let goto = self.goto.as_mut()?;
        let mut chosen = None;
        let (step, enter) = list_keys(ctx);
        let modal = Modal::new(Id::unique("go to a file")).show(ctx, |ui| {
            ui.set_width(520.0);
            let field = ui.add(TextEdit::singleline(&mut goto.words).hint_text("Type letters from a file's name, in order").desired_width(f32::INFINITY));
            field.request_focus();
            if field.changed() { goto.at = 0; ctx.request_repaint() }
            if goto.shown.is_empty() { ui.label(RichText::new(nothing_found(folder.is_some(), &goto.words)).color(p.soft)); return }
            goto.at = moved(goto.at, step, goto.shown.len());
            ScrollArea::vertical().max_height(380.0).show(ui, |ui| for (index, path) in goto.shown.iter().enumerate() {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let row = ui.add(Button::selectable(index == goto.at, &*name).shortcut_text(RichText::new(place(folder.as_deref(), path)).color(p.soft)).min_size(vec2(ui.available_width(), 28.0)));
                if index == goto.at && step != 0 { row.scroll_to_me(None) }
                if row.clicked() || (enter && index == goto.at) { chosen = Some(path.clone()) }
            });
        });
        if chosen.is_some() || modal.should_close() { self.goto = None; self.focus = true }
        chosen
    }

    fn command_list(&mut self, ctx: &Context, p: &Palette) -> Option<Command> {
        let (words, at) = self.palette.as_mut()?;
        let mut chosen = None;
        let (step, enter) = list_keys(ctx);
        let modal = Modal::new(Id::unique("commands")).show(ctx, |ui| {
            ui.set_width(440.0);
            let field = ui.add(TextEdit::singleline(words).hint_text("What do you want to do?").desired_width(f32::INFINITY));
            field.request_focus();
            if field.changed() { *at = 0 }
            let lower = words.to_lowercase();
            let shown: Vec<_> = COMMANDS.iter().filter(|(c, title, _)| *c != Command::Palette && lower.split_whitespace().all(|w| title.to_lowercase().contains(w))).collect();
            if shown.is_empty() { ui.label(RichText::new("No command matches.").color(p.soft)); return }
            *at = moved(*at, step, shown.len());
            ScrollArea::vertical().max_height(380.0).show(ui, |ui| for (index, (command, title, shortcut)) in shown.iter().enumerate() {
                let keys = shortcut.map(|k| ctx.format_shortcut(&k)).unwrap_or_default();
                let row = ui.add(Button::selectable(index == *at, *title).shortcut_text(keys).min_size(vec2(ui.available_width(), 28.0)));
                if index == *at && step != 0 { row.scroll_to_me(None) }
                if row.clicked() || (enter && index == *at) { chosen = Some(*command) }
            });
        });
        if chosen.is_some() || modal.should_close() { self.palette = None; self.focus = true }
        chosen
    }

    fn settings_window(&mut self, ctx: &Context, frame: &eframe::Frame, p: &Palette) {
        if !self.settings_open { return }
        let (mut done, mut add, mut remove) = (false, false, None);
        let modal = Modal::new(Id::unique("settings")).frame(sheet(p)).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.horizontal(|ui| {
                ui.heading("Settings");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.add(Button::new(RichText::new("Done").color(p.page)).fill(p.accent)).clicked() { done = true });
            });
            ui.separator();
            let room = (ctx.content_rect().height() - 160.0).clamp(160.0, 620.0);
            ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| egui::Frame::new().inner_margin(egui::Margin { right: 18, left: 2, ..Default::default() }).show(ui, |ui| {
                settings_page(ui, p, &mut self.settings, &self.themes, &mut self.removing, &mut add, &mut remove);
            }));
        });
        if done || modal.should_close() { self.settings_open = false; self.removing = None; self.focus = true }
        if add { self.dialog(ctx, frame, |d| {
            let answer = d.add_filter("VS Code colour themes", &["json", "jsonc"]).pick_files();
            Box::pin(async move { answer.await.map(|f| Reply::Themes(f.iter().map(|f| f.path().into()).collect())) })
        }) }
        if let Some(theme) = remove {
            self.removing = None;
            match fs::remove_file(&theme.path) {
                Ok(()) => { if self.settings.look == Look::Own(theme.name.clone()) { self.settings.look = Look::System } self.say(ctx, format!("Removed {}", theme.name)) }
                Err(error) => self.say(ctx, format!("{} couldn't be removed: {}", theme.name, reason(&error))),
            }
            self.refresh(ctx);
        }
    }

    /// Takes in what the file windows answered.
    fn answered(&mut self, ctx: &Context, frame: &eframe::Frame) {
        while let Ok(reply) = self.replies.1.try_recv() {
            match reply {
                Reply::Open(paths) => for path in paths { self.open(ctx, &path) },
                Reply::Themes(paths) => for path in paths { self.add_theme(ctx, &path) },
                Reply::Folder(path) => self.open_folder(ctx, path),
                Reply::SaveAs(id, path, then) => self.write(ctx, frame, id, path, then),
            }
        }
    }

    /// The document itself, in a column down the middle. Gives the link that was clicked, if any.
    fn document(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) -> Option<Link> {
        let mut link = None;
        let shown = egui::CentralPanel::default().frame(egui::Frame::new().fill(p.page)).show(ui, |ui| {
            let size = if self.presenting { self.settings.font_size.max(26.0) } else { self.settings.font_size };
            let doc = &mut self.docs[self.active];
            let found = self.search.as_ref().map(|s| matches(&doc.page.text, &s.text)).unwrap_or_default();
            if std::mem::take(&mut self.focus) && self.ask.is_none() { ctx.memory_mut(|m| m.request_focus(doc.page.id)) }
            ScrollArea::vertical().id_salt(doc.id).auto_shrink(false).show(ui, |ui| {
                let side = if self.presenting { 24.0 } else { 64.0 };
                let width = column(size, ui.available_width() - side - 28.0);
                let left = ((ui.available_width() - width) / 2.0).max(side).floor();
                let height = ui.available_height();
                ui.add_space(24.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(left);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        let folder = doc.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
                        link = doc.page.show(ui, &Setup {
                            settings: &self.settings, palette: p, size, width, height: (height - 100.0).max(100.0), markdown: doc.kind != Kind::Plain,
                            numbers: !self.presenting, folder, found: &found,
                        });
                    });
                });
                ui.add_space(60.0);
            });
        });
        if self.contents_open && !self.presenting { self.contents(ctx, shown.response.rect, p) }
        link
    }

    /// The document's headings, floating over its top right corner; a click goes to one.
    fn contents(&mut self, ctx: &Context, over: egui::Rect, p: &Palette) {
        let doc = &mut self.docs[self.active];
        let heads = if doc.kind == Kind::Plain { vec![] } else { doc.page.headings() };
        let here = heads.iter().rposition(|(_, at, _)| *at <= doc.page.cursor);
        let mut go = None;
        let corner = egui::pos2(over.right() - 300.0, over.top() + 10.0);
        egui::Area::new(Id::unique("contents")).order(egui::Order::Foreground).fixed_pos(corner).show(ctx, |ui| egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(260.0);
            ui.label(RichText::new("Contents").small().color(p.soft));
            if heads.is_empty() { ui.label(RichText::new("No headings yet.").color(p.soft)); return }
            ScrollArea::vertical().max_height((over.height() - 80.0).max(100.0)).show(ui, |ui| for (index, (level, at, title)) in heads.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(f32::from(level - 1) * 12.0);
                    let row = ui.add(Button::selectable(Some(index) == here, (title.as_str(), egui::Atom::grow())).truncate().min_size(vec2(ui.available_width(), 24.0)));
                    if row.on_hover_text(title).clicked() { go = Some(*at) }
                });
            });
        }));
        if let Some(at) = go { doc.page.reveal(at); self.focus = true }
    }

    /// The short message at the bottom, until its time is up.
    fn show_toast(&mut self, ctx: &Context, p: &Palette) {
        let Some((words, until)) = &self.toast else { return };
        let left = until - ctx.input(|i| i.time);
        if left <= 0.0 { self.toast = None } else {
            egui::Area::new(Id::unique(("toast", words))).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -44.0)).interactable(false).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).fill(p.ink).inner_margin(10).show(ui, |ui| ui.label(RichText::new(words).color(p.page)));
            });
            ctx.request_repaint_after_secs(left as f32);
        }
    }

    /// Names the window after the document, telling the system only when that changes.
    fn retitle(&mut self, ctx: &Context) {
        let doc = &self.docs[self.active];
        let title = format!("{}{}{} – {APP}", if self.presenting { "[PRESENTING] " } else { "" }, doc.name, if doc.dirty() { " •" } else { "" });
        if title != self.title { ctx.send_viewport_cmd(ViewportCommand::Title(title.clone())); self.title = title }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = Palette::pick(&self.settings.look, ctx.system_theme() == Some(egui::Theme::Dark), &self.themes);
        if self.painted != Some(p) { p.apply(&ctx); self.painted = Some(p) }
        self.run_check(&ctx);
        if self.font.as_ref() != Some(&self.settings.font) { install_fonts(&ctx, self.settings.font.as_deref()); self.font = Some(self.settings.font.clone()) }

        self.answered(&ctx, frame);
        let (focused, left, dropped, closing) = ctx.input(|i| (
            i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true))),
            i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))),
            i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>(),
            i.viewport().close_requested(),
        ));
        if focused { self.refresh(&ctx) }
        self.take_scan();
        if left { self.autosave(&ctx, frame) }
        self.watch(&ctx);
        for path in dropped { if path.is_dir() { self.open_folder(&ctx, path) } else { self.open(&ctx, &path) } }
        if closing && !self.quitting && self.docs.iter().any(Doc::dirty) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.ask.is_none() { self.palette = None; self.settings_open = false; self.given_up.clear(); self.after(&ctx, frame, 0, Then::Quit) }
        }
        self.keys(&ctx, frame);

        let mut command = None;
        let bar = egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(10, 6));
        if !self.presenting {
            command = Panel::top("top").frame(bar).show(ui, |ui| self.top(ui)).inner;
            if self.files_open { command = Panel::left("files").frame(bar).default_size(240.0).size_range(180.0..=420.0).show(ui, |ui| self.sidebar(ui, &p)).inner.or(command) }
            let doc = &self.docs[self.active];
            let line = line_at(&doc.page.text, doc.page.cursor.min(doc.page.text.len()));
            let place = format!("Line {}, column {}", doc.page.text[..line.start].matches('\n').count() + 1, doc.page.text[line.start..doc.page.cursor.min(line.end)].chars().count() + 1);
            Panel::bottom("status").show(ui, |ui| ui.horizontal(|ui| {
                ui.label(RichText::new(doc.kind.label()).small().color(p.soft));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(place).small().color(p.soft)));
            }));
        }
        if self.search.is_some() { Panel::top("find").frame(bar).show(ui, |ui| self.finder(ui, &p)); }

        if let Some(link) = self.document(ui, &ctx, &p) { self.follow(&ctx, &link) }

        self.settings_window(&ctx, frame, &p);
        command = self.command_list(&ctx, &p).or(command);
        if let Some(path) = self.file_list(&ctx, &p) { self.open(&ctx, &path) }
        self.question(&ctx, frame, &p);
        if let Some(command) = command { self.run(&ctx, frame, command) }

        self.show_toast(&ctx, &p);
        self.retitle(&ctx);
    }

    fn raw_input_hook(&mut self, _ctx: &Context, raw: &mut egui::RawInput) {
        let Some(check) = &self.check else { return };
        // The check window never takes focus, so it is told it has it, and gets the scripted keys.
        raw.focused = true;
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        if check.self_test.is_some() {
            match check.frame {
                12..=14 => raw.events.push(key(Key::ArrowDown)),
                24 => raw.events.push(egui::Event::Text("Typed by the self-test. ".into())),
                50 => raw.events.push(egui::Event::WindowFocused(false)),
                _ => {}
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.check.is_some() { return } // a check never changes the person's settings
        eframe::set_value(storage, "settings", &self.settings);
        let session = Session {
            folder: self.folder.as_ref().map(|f| f.path.clone()),
            files: self.docs.iter().filter_map(|d| d.path.clone()).collect(),
            active: self.docs.get(self.active).and_then(|d| d.path.clone()),
        };
        eframe::set_value(storage, "session", &session);
    }

    // Scroll places and cursors belong to one run; the window's own size is kept separately.
    fn persist_egui_memory(&self) -> bool { false }
}

/// Reads the file again. The text here stays when it can't be read.
fn reload(doc: &mut Doc) -> bool {
    let Some(path) = &doc.path else { return false };
    let Some((text, encoding)) = fs::read(path).ok().and_then(|bytes| files::decode(&bytes)) else { return false };
    doc.modified = files::modified(path);
    doc.encoding = encoding;
    doc.page.replace(text.clone());
    doc.saved = text;
    true
}

/// The find and replace row. Gives how far to move through what was found, and whether Done was clicked.
fn find_bar(ui: &mut Ui, p: &Palette, search: &mut Search, page: &mut Page, found: &[Span]) -> (isize, bool) {
    let mut step = 0_isize;
    let field = ui.add(TextEdit::singleline(&mut search.text).hint_text("Find").desired_width(200.0));
    if std::mem::take(&mut search.focus) { field.request_focus() }
    if field.changed() { search.at = 0; step = 1 }
    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { step = if ui.input(|i| i.modifiers.shift) { -1 } else { 1 }; field.request_focus() }
    let words = if search.text.is_empty() { String::new() } else if found.is_empty() { "Nothing found".into() } else { format!("{} of {}", search.at.clamp(1, found.len()), found.len()) };
    ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(words).color(p.soft)));
    if ui.button("Previous").clicked() { step = -1 }
    if ui.button("Next").clicked() { step = 1 }
    ui.add_space(8.0);
    ui.add(TextEdit::singleline(&mut search.with).hint_text("Replace with").desired_width(160.0));
    if ui.add_enabled(!found.is_empty(), Button::new("Replace")).clicked() && let Some(span) = found.get(search.at.max(1) - 1) {
        let next = apply(&page.text, &[(span.clone(), search.with.clone())]);
        page.replace(next);
        page.select(span.start..span.start + search.with.len());
    }
    if ui.add_enabled(!found.is_empty(), Button::new("Replace all")).clicked() {
        let edits: Vec<_> = found.iter().map(|span| (span.clone(), search.with.clone())).collect();
        let next = apply(&page.text, &edits);
        page.replace(next);
    }
    (step, ui.button("Done").clicked())
}

/// The answers to a question, then Cancel as answer 2. The first answer to unsaved changes takes the keyboard, unless something besides the page has it.
fn answer_buttons(ui: &mut Ui, p: &Palette, answers: [&str; 2], unsaved: bool, page: Id) -> Option<usize> {
    let mut answer = None;
    for (index, words) in answers.into_iter().enumerate() {
        let button = ui.add(if index == 0 { Button::new(RichText::new(words).color(p.page)).fill(p.accent) } else { Button::new(words) });
        if index == 0 && unsaved && ui.memory(|m| m.focused().is_none_or(|f| f == page)) { button.request_focus() }
        if button.clicked() { answer = Some(index) }
    }
    if ui.button("Cancel").clicked() { answer = Some(2) }
    answer
}

/// One setting: its name and hint on the left, what changes it on the right.
fn row(ui: &mut Ui, p: &Palette, label: &str, hint: &str, control: &mut dyn FnMut(&mut Ui) -> egui::Response) {
    ui.columns_const(|[left, right]| {
        let words = left.vertical(|ui| {
            let words = ui.label(label);
            if !hint.is_empty() { ui.label(RichText::new(hint).small().color(p.soft)); }
            words
        }).inner;
        right.with_layout(Layout::right_to_left(Align::Min), |ui| control(ui).labelled_by(words.id));
    });
    ui.add_space(4.0);
}

/// Everything in Settings below its heading.
fn settings_page(ui: &mut Ui, p: &Palette, s: &mut Settings, themes: &[Theme], removing: &mut Option<String>, add: &mut bool, remove: &mut Option<Theme>) {
    let mut looks = vec![(Look::System, "Same as the computer"), (Look::Light, "Light"), (Look::Paper, "Calliope Paper"), (Look::Dark, "Dark")];
    looks.extend(themes.iter().map(|t| (Look::Own(t.name.clone()), t.name.as_str())));
    let title = |ui: &mut Ui, words: &str| { ui.add_space(10.0); ui.label(RichText::new(words).strong().color(p.accent)); };
    title(ui, "Look");
    row(ui, p, "Colours", "", &mut |ui| choice(ui, "colours", &mut s.look, &looks));
    row(ui, p, "Your themes", "Any VS Code colour theme file works here.", &mut |ui| { let button = ui.button("Add a theme…"); *add |= button.clicked(); button });
    for theme in themes { theme_row(ui, p, theme, removing, remove) }
    ui.add_space(4.0);
    let fonts: Vec<(Option<String>, &str)> = std::iter::once((None, "IBM Plex Mono (built in)")).chain(theme::system_fonts().iter().map(|n| (Some(n.clone()), n.as_str()))).collect();
    row(ui, p, "Font", "Any font on this computer. Tables line up best in fonts whose letters all have one width.", &mut |ui| choice(ui, "font", &mut s.font, &fonts));
    row(ui, p, "Text size", "", &mut |ui| ui.add(Slider::new(&mut s.font_size, SIZES).integer()));
    row(ui, p, "Live rendering", "Off shows the plain Markdown.", &mut |ui| switch(ui, &mut s.enabled));
    row(ui, p, "Strength of faint symbols", "How visible symbols are on the line you are editing.", &mut |ui| ui.add(Slider::new(&mut s.ghost_opacity, 0.0..=1.0).step_by(0.05)));
    title(ui, "Show formatted");
    for (get, label, hint) in FORMATTED { row(ui, p, label, hint, &mut |ui| switch(ui, get(s))) }
    title(ui, "Tables, pictures and diagrams");
    for (get, label, hint) in EXTRAS { row(ui, p, label, hint, &mut |ui| switch(ui, get(s))) }
    row(ui, p, "Draw diagrams as", "", &mut |ui| choice(ui, "diagrams", &mut s.diagram_style, &[(DiagramStyle::Auto, "Pictures if possible"), (DiagramStyle::Picture, "Pictures"), (DiagramStyle::Text, "Text")]));
}

/// One of the person's themes: a swatch of its colours, its name, and a way to remove it that asks first.
fn theme_row(ui: &mut Ui, p: &Palette, theme: &Theme, removing: &mut Option<String>, remove: &mut Option<Theme>) {
    ui.horizontal(|ui| {
        let (swatch, _) = ui.allocate_exact_size(vec2(30.0, 18.0), egui::Sense::hover());
        ui.painter().rect(swatch, 4.0, theme.palette.page, egui::Stroke::new(1.0, p.soft), egui::StrokeKind::Inside);
        for (at, colour) in [theme.palette.ink, theme.palette.accent, theme.palette.string].into_iter().enumerate() { ui.painter().circle_filled(swatch.left_center() + vec2(8.0 + at as f32 * 7.0, 0.0), 2.5, colour); }
        ui.label(&theme.name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| if removing.as_ref() == Some(&theme.name) {
            if ui.button("Keep").clicked() { *removing = None }
            if ui.button(RichText::new("Delete its file").color(p.caution)).clicked() { *remove = Some(theme.clone()) }
        } else if ui.button("Remove").clicked() { *removing = Some(theme.name.clone()) });
    });
}

fn themes_folder() -> Option<PathBuf> { eframe::storage_dir("inkline").map(|d| d.join("themes")) }

fn matches(text: &str, words: &str) -> Vec<Span> {
    if words.is_empty() { return vec![] }
    // Capitals are ignored, as long as that leaves every letter in its place.
    let lower = text.to_lowercase();
    let (text, words) = if lower.len() == text.len() { (lower.as_str(), words.to_lowercase()) } else { (text, words.to_string()) };
    text.match_indices(&words).map(|(at, found)| at..at + found.len()).collect()
}

impl App {
    /// Drives `--screenshot` and `--self-test`, one step per frame, then leaves.
    fn run_check(&mut self, ctx: &Context) {
        let Some(check) = &mut self.check else { return };
        ctx.request_repaint();
        check.frame += 1;
        if check.self_test.is_some() && (45..=53).contains(&check.frame) {
            let frame = check.frame;
            if let Some((step, passed, detail)) = self.check_files(ctx, frame) && let Some(check) = &mut self.check { check.step(step, passed, detail) }
            return;
        }
        let page = &self.docs[self.active].page;
        if check.self_test.is_some() {
            match check.frame {
                10 => check.start = page.cursor,
                22 => { let (from, to) = (check.start, page.cursor); check.step("move", to > from, format!("three presses of the down arrow moved the cursor from byte {from} to {to}")) }
                23 => check.start = page.text.len(),
                34 => {
                    let grew = page.text.len() > check.start && page.text.contains("Typed by the self-test.");
                    check.step("act", grew, format!("typing changed the document from {} to {} bytes", check.start, page.text.len()));
                    match theme::system_fonts().first() {
                        Some(name) => self.settings.font = Some(name.clone()),
                        None => check.step("font", false, "this computer lists no fonts".into()),
                    }
                }
                44 => if let Some(name) = self.settings.font.clone() {
                    let used = ctx.fonts(|f| f.definitions().families.get(&theme::writing(false, false)).and_then(|v| v.first().cloned()));
                    check.step("font", used.as_deref() == Some("chosen-mono"), format!("chose {name} in Settings; the page now writes with {}", used.unwrap_or_default()));
                },
                55 => {
                    let hud = !self.title.is_empty() && !self.docs.is_empty();
                    check.step("hud", hud, format!("window title \"{}\", {} document tab(s), status line with line and words drawn", self.title, self.docs.len()));
                    let out = serde_json::json!({ "version": 1, "steps": check.steps });
                    let path = check.self_test.clone().unwrap_or_default();
                    if let Err(e) = fs::write(&path, serde_json::to_string_pretty(&out).unwrap_or_default()) { eprintln!("couldn't write {}: {e}", path.display()); std::process::exit(1) }
                    std::process::exit(0);
                }
                _ => {}
            }
        } else if check.frame == 120 && let Some(path) = check.screenshot.clone() {
            ctx.request_screenshot(move |image| {
                let [w, h] = image.resolution();
                let pixels: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
                let saved = image::RgbaImage::from_raw(w as u32, h as u32, pixels).map(|i| i.save(&path));
                if !matches!(saved, Some(Ok(()))) { eprintln!("couldn't save {}", path.display()); std::process::exit(1) }
                std::process::exit(0);
            });
        }
    }
}

impl App {
    /// Self-test of a file another program changes: a clean copy takes the change in, a changed copy asks which version wins.
    fn check_files(&mut self, ctx: &Context, frame: u32) -> Option<(&'static str, bool, String)> {
        let path = std::env::temp_dir().join(format!("inkline-self-test-{}.md", std::process::id()));
        // Later modification times, so that the change shows even on file systems that count whole seconds.
        let rewrite = |text: &str, ahead: u64| fs::write(&path, text).and_then(|()| fs::File::options().write(true).open(&path)?.set_modified(SystemTime::now() + std::time::Duration::from_secs(ahead)));
        match frame {
            45 => { fs::write(&path, "one\n").ok()?; self.open(ctx, &path); None }
            46 => { rewrite("two\n", 2).ok()?; self.watched = f64::NEG_INFINITY; None }
            47 => {
                let reloaded = self.docs[self.active].page.text == "two\n";
                if let Some(check) = &mut self.check { check.start = usize::from(reloaded) }
                self.docs[self.active].page.replace("mine\n".into());
                rewrite("three\n", 4).ok()?;
                self.watched = f64::NEG_INFINITY;
                None
            }
            49 => {
                let reloaded = self.check.as_ref().is_some_and(|c| c.start == 1);
                let asked = matches!(self.ask, Some(Ask::Changed(..)));
                // Next, leaving the window saves the changes: the conflict is settled as if the file were in step.
                self.ask = None;
                let doc = &mut self.docs[self.active];
                doc.modified = files::modified(&path);
                doc.page.replace("autosaved\n".into());
                Some(("files", reloaded && asked, format!("a file changed on disk was {}reloaded; with unsaved changes here, the question which version wins was {}shown", if reloaded { "" } else { "not " }, if asked { "" } else { "not " })))
            }
            53 => {
                let on_disk = fs::read_to_string(&path).unwrap_or_default();
                let _ = fs::remove_file(&path);
                let doc = &mut self.docs[self.active];
                (doc.path, doc.saved) = (None, doc.page.text.clone());
                Some(("autosave", on_disk == "autosaved\n", format!("after the window lost focus the file on disk holds {on_disk:?}")))
            }
            _ => None,
        }
    }
}

/// The files under `dir` as folders that open and close, folders first, as VS Code shows them.
#[derive(Clone, Copy)]
enum Icon { New, Open, Folder, Save }

/// A button with a small line drawing before its words, drawn in the words' colour so it follows the theme.
fn icon_button(ui: &mut Ui, icon: Icon, words: &str) -> egui::Response {
    let (side, gap, pad) = (14.0, 6.0, ui.spacing().button_padding);
    let galley = egui::WidgetText::from(words).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button);
    let size = vec2(pad.x * 2.0 + side + gap + galley.size().x, (galley.size().y + pad.y * 2.0).max(ui.spacing().interact_size.y));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), words));
    if ui.is_rect_visible(rect) {
        let look = ui.style().interact(&response);
        ui.painter().rect(rect, look.corner_radius, look.weak_bg_fill, look.bg_stroke, egui::StrokeKind::Inside);
        let spot = egui::Rect::from_center_size(egui::pos2(rect.left() + pad.x + side / 2.0, rect.center().y), vec2(side, side));
        draw_icon(ui.painter(), spot, icon, egui::Stroke::new(1.3, look.text_color()));
        ui.painter().galley(egui::pos2(spot.right() + gap, rect.center().y - galley.size().y / 2.0), galley, look.text_color());
    }
    response
}

/// Line drawings on a square, in shares of its side: a page, a page with a plus, a folder and a floppy disk.
fn draw_icon(painter: &egui::Painter, spot: egui::Rect, icon: Icon, stroke: egui::Stroke) {
    let at = |points: &[(f32, f32)]| points.iter().map(|&(x, y)| spot.lerp_inside(vec2(x, y))).collect::<Vec<_>>();
    let open = |points: &[(f32, f32)]| { painter.add(egui::Shape::line(at(points), stroke)); };
    let closed = |points: &[(f32, f32)]| { painter.add(egui::Shape::closed_line(at(points), stroke)); };
    let page = || {
        closed(&[(0.6, 0.05), (0.15, 0.05), (0.15, 0.95), (0.85, 0.95), (0.85, 0.3)]);
        open(&[(0.6, 0.05), (0.6, 0.3), (0.85, 0.3)]);
    };
    match icon {
        Icon::New => { page(); open(&[(0.5, 0.48), (0.5, 0.8)]); open(&[(0.34, 0.64), (0.66, 0.64)]) }
        Icon::Open => { page(); open(&[(0.32, 0.55), (0.68, 0.55)]); open(&[(0.32, 0.75), (0.68, 0.75)]) }
        Icon::Folder => closed(&[(0.05, 0.15), (0.4, 0.15), (0.5, 0.3), (0.95, 0.3), (0.95, 0.85), (0.05, 0.85)]),
        Icon::Save => {
            closed(&[(0.1, 0.1), (0.75, 0.1), (0.9, 0.25), (0.9, 0.9), (0.1, 0.9)]);
            open(&[(0.3, 0.1), (0.3, 0.35), (0.68, 0.35), (0.68, 0.1)]);
            open(&[(0.28, 0.9), (0.28, 0.6), (0.72, 0.6), (0.72, 0.9)]);
        }
    }
}

/// The open folder's name, with a cross that closes it, and its files.
fn folder_panel(ui: &mut Ui, folder: &Folder, here: Option<&Path>, p: &Palette, open: &mut Option<PathBuf>, close: &mut bool) {
    ui.horizontal(|ui| {
        // The cross first, from the right, so a long name is cut short instead of pushing it away.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(Button::new("×").frame(false).min_size(vec2(20.0, 20.0))).on_hover_text("Close this folder").clicked() { *close = true }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let name = folder.path.file_name().unwrap_or(folder.path.as_os_str()).to_string_lossy();
                ui.add(egui::Label::new(RichText::new(&*name).strong()).truncate()).on_hover_text(folder.path.to_string_lossy());
            });
        });
    });
    ScrollArea::vertical().auto_shrink([false, true]).max_height(ui.available_height()).show(ui, |ui| {
        if folder.tree.is_empty() {
            let words = if folder.scan.is_some() { "Looking for files…" } else { "No Markdown or text files in this folder." };
            ui.label(RichText::new(words).color(p.soft));
        }
        tree(ui, &folder.tree, here, p, open);
    });
}

/// A file's path as the finder matches and shows it: from the open folder when it is inside it.
fn shown_path(folder: Option<&Path>, path: &Path) -> String {
    folder.and_then(|f| path.strip_prefix(f).ok()).unwrap_or(path).to_string_lossy().into_owned()
}

/// The folder a file sits in, as the finder shows it beside the name.
fn place(folder: Option<&Path>, path: &Path) -> String {
    path.parent().map(|dir| shown_path(folder, dir)).unwrap_or_default()
}

/// How far a list's highlight moves this frame: a row for each arrow, ten for each PageUp or PageDown; and whether Enter was pressed.
fn list_keys(ctx: &Context) -> (isize, bool) {
    ctx.input_mut(|i| {
        let mut count = |key, by: isize| i.count_and_consume_key(Modifiers::NONE, key) as isize * by;
        let step = count(Key::ArrowDown, 1) - count(Key::ArrowUp, 1) + count(Key::PageDown, 10) - count(Key::PageUp, 10);
        (step, i.consume_key(Modifiers::NONE, Key::Enter))
    })
}

/// The highlighted row after moving `step` rows in a list of `len`: single rows wrap around, pages stop at the ends.
fn moved(at: usize, step: isize, len: usize) -> usize {
    if step.abs() == 1 { (at + len).wrapping_add_signed(step) % len } else { at.saturating_add_signed(step).min(len - 1) }
}

/// What the finder says when it has nothing to list.
fn nothing_found(folder: bool, words: &str) -> &'static str {
    if folder || !words.is_empty() { "No file matches." } else { "Open a folder to find its files here." }
}

/// The hundred files that match `words` best, best first.
fn best_matches(folder: Option<&Path>, all: Vec<PathBuf>, words: &str) -> Vec<PathBuf> {
    let mut scored: Vec<(i64, String, PathBuf)> = all.into_iter().filter_map(|path| {
        let shown = shown_path(folder, &path);
        Some((files::fuzzy(words, &shown)?, shown, path))
    }).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(100).map(|(_, _, path)| path).collect()
}

/// The first name no open, never-saved document has: closing them frees their names again.
fn untitled(docs: &[Doc]) -> String {
    let taken = |name: &str| docs.iter().any(|d| d.path.is_none() && d.name == name);
    (1..).map(|n| if n == 1 { "Untitled.md".to_string() } else { format!("Untitled {n}.md") }).find(|n| !taken(n)).expect("names never run out")
}

fn tree(ui: &mut Ui, node: &Tree, here: Option<&Path>, p: &Palette, open: &mut Option<PathBuf>) {
    for (sub, inside) in &node.folders {
        egui::CollapsingHeader::new(sub.file_name().unwrap_or_default().to_string_lossy()).id_salt(sub)
            .default_open(here.is_some_and(|h| h.starts_with(sub)))
            .show(ui, |ui| tree(ui, inside, here, p, open));
    }
    for file in &node.files {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let row = ui.add(Button::selectable(here == Some(file.as_path()), RichText::new(&*name).color(p.ink)).truncate().min_size(vec2(ui.available_width(), 0.0)));
        if row.on_hover_text(&*name).clicked() { *open = Some(file.clone()) }
    }
}

fn choice<T: PartialEq + Clone>(ui: &mut Ui, id: &str, value: &mut T, all: &[(T, &str)]) -> egui::Response {
    let now = all.iter().find(|(v, _)| v == value).map_or("", |(_, words)| words);
    egui::ComboBox::from_id_salt(id).width(170.0).selected_text(now).show_ui(ui, |ui| for (v, words) in all { ui.selectable_value(value, v.clone(), *words); }).response
}

fn sheet(p: &Palette) -> egui::Frame { egui::Frame::new().fill(p.page).stroke(egui::Stroke::new(1.0, p.line)).corner_radius(10).inner_margin(20) }

/// An on and off switch, which shows its state more clearly than a tick.
fn switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(38.0, 22.0), egui::Sense::click());
    if response.clicked() { *on = !*on; response.mark_changed() }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, ""));
    let how = ui.ctx().animate_bool_responsive(response.id, *on);
    let visuals = ui.visuals();
    let edge = if response.has_focus() { visuals.text_color() } else { egui::Color32::TRANSPARENT };
    ui.painter().rect(rect, 11.0, visuals.weak_text_color().lerp_to_gamma(visuals.hyperlink_color, how), egui::Stroke::new(2.0, edge), egui::StrokeKind::Outside);
    ui.painter().circle_filled(egui::pos2(egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, how), rect.center().y), 8.0, visuals.window_fill);
    response
}

fn hint(ctx: &Context, command: Command) -> String {
    COMMANDS.iter().find(|(c, ..)| *c == command).map(|(_, title, k)| format!("{title} ({})", k.map(|k| ctx.format_shortcut(&k)).unwrap_or_default())).unwrap_or_default()
}

fn reason(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "the file doesn't exist.".into(),
        io::ErrorKind::PermissionDenied => "you don't have permission.".into(),
        io::ErrorKind::StorageFull => "the disk is full.".into(),
        _ => error.to_string(),
    }
}

/// Windows answers with `\\?\C:\…`, which nobody types and links can't be built on.
fn plain(path: PathBuf) -> PathBuf {
    path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|p| !p.starts_with("UNC")).map(PathBuf::from).unwrap_or(path)
}

/// Started from a terminal, the program goes on in a process of its own, so the terminal is free at once and can be
/// closed. What it would print, such as the reason for a crash, goes to `inkline.log` beside its settings.
#[cfg(unix)]
fn detach() {
    use std::{io::IsTerminal, os::unix::process::CommandExt, process::{Command, Stdio}};
    if !(io::stdin().is_terminal() || io::stdout().is_terminal() || io::stderr().is_terminal()) { return }
    let Ok(me) = std::env::current_exe() else { return };
    let log = eframe::storage_dir("inkline").and_then(|dir| { fs::create_dir_all(&dir).ok()?; fs::File::create(dir.join("inkline.log")).ok() });
    // A process group of its own: the terminal's Ctrl+C and hang-up reach only the group in front.
    let started = Command::new(me).args(std::env::args_os().skip(1)).stdin(Stdio::null()).stdout(Stdio::null())
        .stderr(log.map_or_else(Stdio::null, Stdio::from)).process_group(0).spawn();
    // Without a new process this one stays, still tied to the terminal.
    if started.is_ok() { std::process::exit(0) }
}

fn main() -> eframe::Result {
    let (mut files, mut check) = (vec![], Check::default());
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--screenshot") => check.screenshot = args.next().map(PathBuf::from),
            Some("--self-test") => check.self_test = args.next().map(PathBuf::from),
            _ => files.push(PathBuf::from(arg)),
        }
    }
    let check = (check.screenshot.is_some() || check.self_test.is_some()).then_some(check);
    // Checked before detaching, while the terminal still shows the message.
    let missing: Vec<_> = files.iter().filter_map(|f| fs::metadata(f).err().map(|e| format!("inkline: {}: {e}", f.display()))).collect();
    if !missing.is_empty() { eprintln!("{}", missing.join("\n")); std::process::exit(1) }
    #[cfg(unix)]
    if check.is_none() { detach() }
    let mut viewport = egui::ViewportBuilder::default().with_app_id("inkline").with_inner_size([1180.0, 800.0]).with_min_inner_size([520.0, 360.0]).with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) { viewport = viewport.with_icon(icon) }
    if check.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)] { viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom) }
    }
    eframe::run_native(APP, eframe::NativeOptions { viewport, run_and_return: false, ..Default::default() }, Box::new(|cc| Ok(Box::new(App::new(cc, files, check)))))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use super::{Doc, Tree, best_matches, moved, untitled};

    #[test]
    fn lists_wrap_by_rows_and_stop_by_pages() {
        assert_eq!((moved(0, -1, 5), moved(4, 1, 5), moved(2, 0, 5)), (4, 0, 2));
        assert_eq!((moved(3, 10, 5), moved(3, -10, 5), moved(0, 10, 30)), (4, 0, 10));
    }

    #[test]
    fn the_finder_ranks_names_above_folders() {
        let folder = PathBuf::from("/notes");
        let all = ["/notes/readme.md", "/notes/drafts/old.md", "/notes/road/map.md", "/elsewhere/ram.md"].map(PathBuf::from).to_vec();
        let shown = best_matches(Some(&folder), all.clone(), "rd");
        assert_eq!(shown.first(), Some(&PathBuf::from("/notes/readme.md")));
        assert_eq!(shown.last(), Some(&PathBuf::from("/notes/drafts/old.md")));
        assert_eq!(best_matches(Some(&folder), all.clone(), "").len(), 4);
        assert!(best_matches(Some(&folder), all, "xyz").is_empty());
    }

    #[test]
    fn new_documents_take_the_first_free_untitled_name() {
        let doc = |id, name: &str, path: Option<&str>| Doc::new(id, name, path.map(PathBuf::from), String::new(), Default::default());
        assert_eq!(untitled(&[]), "Untitled.md");
        assert_eq!(untitled(&[doc(1, "Untitled.md", None), doc(2, "Untitled 3.md", None)]), "Untitled 2.md");
        // A saved file that happens to be called that doesn't hold the name.
        assert_eq!(untitled(&[doc(1, "Untitled.md", Some("/notes/Untitled.md"))]), "Untitled.md");
    }

    #[test]
    fn a_tree_groups_files_by_folder() {
        let files = ["/n/z.md", "/n/b/x.md", "/n/b/c/y.md", "/n/B/w.md", "/n/a/v.md"].map(PathBuf::from).to_vec();
        let tree = Tree::of(&PathBuf::from("/n"), files);
        assert_eq!(tree.files, [PathBuf::from("/n/z.md")]);
        let names: Vec<_> = tree.folders.iter().map(|(path, _)| path.clone()).collect();
        assert_eq!(names, ["/n/a", "/n/B", "/n/b"].map(PathBuf::from));
        let b = &tree.folders[2].1;
        assert_eq!(b.files, [PathBuf::from("/n/b/x.md")]);
        assert_eq!(b.folders[0].1.files, [PathBuf::from("/n/b/c/y.md")]);
    }
}
