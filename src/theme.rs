use std::{fs, path::{Path, PathBuf}, sync::LazyLock};
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use crate::{markdown::CalloutKind, settings::Look};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub page: Color32, pub panel: Color32, pub ink: Color32, pub soft: Color32, pub line: Color32,
    pub accent: Color32, pub heading: Color32, pub tint: Color32, pub bar: Color32, pub quote: Color32, pub select: Color32, pub found: Color32,
    pub note: Color32, pub tip: Color32, pub important: Color32, pub warning: Color32, pub caution: Color32,
    pub keyword: Color32, pub string: Color32, pub number: Color32, pub function: Color32, pub kind: Color32,
}

const fn c(hex: u32) -> Color32 { Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8) }

const LIGHT: Palette = Palette {
    dark: false,
    page: c(0xffffff), panel: c(0xf5f5f8), ink: c(0x1f2028), soft: c(0x676a78), line: c(0xdfe0e7),
    accent: c(0x4f46e5), heading: c(0x2b2a6b), tint: c(0xf2f2f7), bar: c(0xc9c9e8), quote: c(0xffffff), select: c(0xd9d9fb), found: c(0xfde68a),
    note: c(0x1d5fd1), tip: c(0x13753a), important: c(0x7c3aed), warning: c(0x946200), caution: c(0xb91c1c),
    keyword: c(0x7c2fc4), string: c(0x13753a), number: c(0xa84300), function: c(0x1d5fd1), kind: c(0x0b7285),
};
const DARK: Palette = Palette {
    dark: true,
    page: c(0x17181d), panel: c(0x1f2027), ink: c(0xdcdde4), soft: c(0x9698a8), line: c(0x32343e),
    accent: c(0xa5a0ff), heading: c(0xf1f1f7), tint: c(0x22242c), bar: c(0x4d4b7a), quote: c(0x17181d), select: c(0x3b3a6b), found: c(0x6b5518),
    note: c(0x7db0ff), tip: c(0x6fd195), important: c(0xc3a3ff), warning: c(0xe9bd5b), caution: c(0xff9a93),
    keyword: c(0xc9a2ff), string: c(0x8fd6a3), number: c(0xf2b27a), function: c(0x8ab8ff), kind: c(0x76cfe0),
};

static PAPER: LazyLock<Palette> = LazyLock::new(|| read(include_str!("../assets/themes/calliope-paper.json")).expect("the built-in theme is readable").1);

#[derive(Clone, Debug, PartialEq)]
pub struct Theme { pub name: String, pub palette: Palette, pub path: PathBuf }

/// Reads a VS Code colour theme. Colours it doesn't name come from the normal light or dark ones.
pub fn read(source: &str) -> Option<(Option<String>, Palette)> {
    let theme: serde_json::Value = json5::from_str(source).ok()?;
    let colours = theme.get("colors")?.as_object()?;
    let colour = |name: &str| Color32::from_hex(colours.get(name)?.as_str()?).ok();
    let opaque = |c: Option<Color32>| c.filter(|c| c.is_opaque());
    let page = opaque(colour("editor.background"));
    let dark = match theme.get("type").and_then(|t| t.as_str()) {
        Some(kind) => kind.contains("dark") || kind == "hcDark",
        None => page.is_some_and(|c| c.intensity() < 0.5),
    };
    let base = if dark { DARK } else { LIGHT };
    let page = page.unwrap_or(base.page);
    // See-through colours are mixed with the page, as they would look on it.
    let first = |names: &[&str], or: Color32| names.iter().find_map(|n| colour(n)).filter(|c| c.a() > 0).map_or(or, |c| page.blend(c));
    let token = |wanted: &str, or: Color32| {
        let rules = theme.get("tokenColors").and_then(|t| t.as_array()).into_iter().flatten();
        let best = rules.filter_map(|rule| {
            let found = Color32::from_hex(rule.pointer("/settings/foreground")?.as_str()?).ok()?;
            let scopes: Vec<&str> = match rule.get("scope")? {
                serde_json::Value::String(all) => all.split(',').collect(),
                all => all.as_array()?.iter().filter_map(|s| s.as_str()).collect(),
            };
            // `entity.name` also colours `entity.name.function`; the longest match wins, and the last of equals.
            let fit = scopes.iter().map(|s| s.trim()).filter(|s| wanted == *s || wanted.strip_prefix(s).is_some_and(|rest| rest.starts_with('.'))).map(str::len).max()?;
            Some((fit, found))
        }).max_by_key(|(fit, _)| *fit);
        best.map_or(or, |(_, c)| page.blend(c))
    };
    let ink = first(&["editor.foreground", "foreground"], base.ink);
    let accent = first(&["textLink.foreground", "button.background", "focusBorder"], base.accent);
    let palette = Palette {
        dark, page, ink, accent,
        panel: first(&["sideBar.background", "activityBar.background", "editorWidget.background"], base.panel),
        soft: first(&["descriptionForeground", "editorLineNumber.foreground"], page.lerp_to_gamma(ink, 0.65)),
        line: first(&["sideBar.border", "panel.border", "editorGroup.border", "widget.border"], page.lerp_to_gamma(ink, 0.16)),
        heading: token("markup.heading", token("entity.name.section", ink)),
        tint: first(&["textCodeBlock.background", "editor.lineHighlightBackground"], page.lerp_to_gamma(ink, 0.06)),
        bar: first(&["textBlockQuote.border"], page.lerp_to_gamma(accent, 0.4)),
        quote: first(&["textBlockQuote.background"], page),
        select: first(&["editor.selectionBackground"], page.lerp_to_gamma(accent, 0.3)),
        found: first(&["editor.findMatchBackground", "editor.findMatchHighlightBackground"], base.found),
        note: first(&["editorInfo.foreground", "terminal.ansiBlue"], base.note),
        tip: first(&["terminal.ansiGreen", "charts.green"], base.tip),
        important: first(&["terminal.ansiMagenta", "charts.purple"], base.important),
        warning: first(&["editorWarning.foreground", "terminal.ansiYellow"], base.warning),
        caution: first(&["editorError.foreground", "errorForeground", "terminal.ansiRed"], base.caution),
        keyword: token("keyword", token("storage", ink)), string: token("string", ink), number: token("constant.numeric", ink),
        function: token("entity.name.function", ink), kind: token("entity.name.type", ink),
    };
    Some((theme.get("name").and_then(|n| n.as_str()).map(str::to_string), palette))
}

/// The themes in the person's themes folder.
pub fn list(folder: &Path) -> Vec<Theme> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")));
    let mut themes: Vec<Theme> = files.filter_map(|path| {
        let (name, palette) = read(&load(&path)?)?;
        Some(Theme { name: name.unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().to_string()), palette, path })
    }).collect();
    themes.sort_by_key(|t| (t.name.to_lowercase(), t.path.clone()));
    themes.dedup_by(|a, b| a.name == b.name);
    themes
}

/// Copies a theme file into the themes folder and returns its name, or says why it can't.
/// A theme of the same name is replaced, so a changed file can simply be added again.
pub fn add(folder: &Path, file: &Path) -> Result<String, String> {
    let wrong = || "That file isn't a VS Code colour theme.".to_string();
    let source = load(file).ok_or_else(wrong)?;
    let (name, _) = read(&source).ok_or_else(wrong)?;
    let name = name.unwrap_or_else(|| file.file_stem().unwrap_or_default().to_string_lossy().to_string());
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect();
    let target = list(folder).into_iter().find(|t| t.name == name).map_or_else(|| folder.join(format!("{}.json", safe.trim())), |t| t.path);
    fs::create_dir_all(folder).and_then(|()| fs::write(target, source)).map_err(|e| format!("The theme couldn't be kept: {e}"))?;
    Ok(name)
}

fn load(path: &Path) -> Option<String> {
    // Real themes are far smaller; this keeps a wrong file from being read into memory.
    if fs::metadata(path).ok()?.len() > 4_000_000 { return None }
    Some(fs::read_to_string(path).ok()?.trim_start_matches('\u{feff}').to_string())
}

impl Palette {
    pub fn pick(look: &Look, system_dark: bool, own: &[Theme]) -> Self {
        let system = if system_dark { DARK } else { LIGHT };
        match look {
            Look::Light => LIGHT,
            Look::Paper => *PAPER,
            Look::Dark => DARK,
            Look::System => system,
            // A theme whose file is gone makes way for the normal colours.
            Look::Own(name) => own.iter().find(|t| t.name == *name).map_or(system, |t| t.palette),
        }
    }

    pub fn callout(&self, kind: CalloutKind) -> Color32 {
        match kind {
            CalloutKind::Note => self.note,
            CalloutKind::Tip => self.tip,
            CalloutKind::Important => self.important,
            CalloutKind::Warning => self.warning,
            CalloutKind::Caution => self.caution,
        }
    }

    pub fn apply(&self, ctx: &egui::Context) {
        ctx.set_theme(if self.dark { egui::Theme::Dark } else { egui::Theme::Light });
        ctx.all_styles_mut(|style| {
            style.text_styles = [
                (TextStyle::Small, 12.0), (TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Heading, 20.0),
            ].into_iter().map(|(s, size)| (s, FontId::proportional(size))).chain([(TextStyle::Monospace, FontId::monospace(14.0))]).collect();
            style.spacing.button_padding = egui::vec2(9.0, 5.0);
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            let v = &mut style.visuals;
            v.panel_fill = self.panel;
            v.window_fill = self.page;
            v.extreme_bg_color = self.page;
            v.window_stroke = Stroke::new(1.0, self.line);
            v.window_corner_radius = CornerRadius::same(10);
            v.hyperlink_color = self.accent;
            v.selection.bg_fill = self.select;
            v.selection.stroke = Stroke::new(1.0, self.ink);
            v.text_cursor.stroke = Stroke::new(2.0, self.accent);
            // Anything that can be clicked shows the pointing hand.
            v.interact_cursor = Some(egui::CursorIcon::PointingHand);
            let w = &mut v.widgets;
            for (widget, fill, text) in [
                (&mut w.noninteractive, self.panel, self.ink), (&mut w.inactive, self.panel, self.ink),
                (&mut w.hovered, self.line, self.ink), (&mut w.active, self.select, self.ink), (&mut w.open, self.line, self.ink),
            ] {
                widget.bg_fill = fill;
                widget.weak_bg_fill = fill;
                widget.fg_stroke = Stroke::new(1.0, text);
                widget.bg_stroke = Stroke::new(1.0, self.line);
                widget.corner_radius = CornerRadius::same(6);
                widget.expansion = 0.0;
            }
            w.inactive.bg_stroke.color = self.soft.gamma_multiply(0.5);
            w.hovered.bg_stroke.color = self.soft;
            w.active.bg_stroke.color = self.accent;
        });
    }
}

pub fn writing(bold: bool, italic: bool) -> FontFamily {
    match (bold, italic) {
        (false, false) => FontFamily::Monospace,
        (true, false) => FontFamily::Name("bold".into()),
        (false, true) => FontFamily::Name("italic".into()),
        (true, true) => FontFamily::Name("bold-italic".into()),
    }
}

pub const REGULAR: &[u8] = include_bytes!("../assets/IBMPlexMono-Regular.ttf");

/// This computer's fonts, read the first time a font is listed or chosen.
static SYSTEM: std::sync::LazyLock<fontdb::Database> = std::sync::LazyLock::new(|| { let mut db = fontdb::Database::new(); db.load_system_fonts(); db });

/// Every installed font family, like VS Code's editor.fontFamily, which Calliope's page uses.
pub fn system_fonts() -> &'static [String] {
    static NAMES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let mut names: Vec<String> = SYSTEM.faces().filter_map(|f| f.families.first().map(|(n, _)| n.clone())).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    });
    &NAMES
}

/// The bytes of `family` in one of its styles, if this computer has it.
fn system_face(family: &str, bold: bool, italic: bool) -> Option<FontData> {
    let query = fontdb::Query {
        families: &[fontdb::Family::Name(family)],
        weight: if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
        style: if italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
        ..Default::default()
    };
    let id = SYSTEM.query(&query)?;
    SYSTEM.with_face_data(id, |bytes, index| { let mut data = FontData::from_owned(bytes.to_vec()); data.index = index; data })
}

/// Sets up the fonts; `writing` is an installed font for the page, or `None` for the built-in IBM Plex Mono.
pub fn install_fonts(ctx: &egui::Context, writing_font: Option<&str>) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, name, bytes, bold, italic) in [
        (FontFamily::Proportional, "sans", &include_bytes!("../assets/IBMPlexSans.ttf")[..], false, false),
        (writing(false, false), "mono", REGULAR, false, false),
        (writing(true, false), "mono-bold", include_bytes!("../assets/IBMPlexMono-SemiBold.ttf"), true, false),
        (writing(false, true), "mono-italic", include_bytes!("../assets/IBMPlexMono-Italic.ttf"), false, true),
        (writing(true, true), "mono-bold-italic", include_bytes!("../assets/IBMPlexMono-SemiBoldItalic.ttf"), true, true),
    ] {
        let mine = writing_font.filter(|_| family != FontFamily::Proportional).and_then(|f| system_face(f, bold, italic));
        let mut names = vec![name.to_string()];
        if let Some(data) = mine {
            // The chosen font first; the built-in one still covers letters it lacks.
            fonts.font_data.insert(format!("chosen-{name}"), data.into());
            names.insert(0, format!("chosen-{name}"));
        }
        fonts.font_data.insert(name.into(), FontData::from_static(bytes).into());
        fonts.families.insert(family, names.into_iter().chain(fallback.clone()).collect());
    }
    ctx.set_fonts(fonts);
}
