use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Look {
    System, Light, Paper, Dark,
    /// The name of a theme the person added.
    Own(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum DiagramStyle { Auto, Picture, Text }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub look: Look,
    pub font_size: f32,
    /// An installed font for the page; `None` is the built-in IBM Plex Mono.
    pub font: Option<String>,
    pub enabled: bool,
    pub ghost_opacity: f32,
    pub headings: bool,
    /// The headings of the part being read stay above the page while it scrolls.
    pub sticky_headings: bool,
    pub emphasis: bool,
    pub links: bool,
    pub tasks: bool,
    pub lists: bool,
    pub quotes: bool,
    pub italic_quotes: bool,
    pub callouts: bool,
    pub inline_code: bool,
    pub code_blocks: bool,
    pub copy_button: bool,
    pub rules: bool,
    pub metadata: bool,
    pub tables: bool,
    pub images: bool,
    pub diagrams: bool,
    pub diagram_style: DiagramStyle,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            look: Look::System, font_size: 16.0, font: None, enabled: true, ghost_opacity: 0.3,
            headings: true, sticky_headings: false, emphasis: true, links: true, tasks: true, lists: true, quotes: true, italic_quotes: true,
            callouts: true, inline_code: true, code_blocks: true, copy_button: true, rules: true, metadata: true,
            tables: true, images: true, diagrams: true,
            diagram_style: DiagramStyle::Auto,
        }
    }
}

type Switch = (fn(&mut Settings) -> &mut bool, &'static str, &'static str);

pub const FORMATTED: [Switch; 14] = [
    (|s| &mut s.headings, "Headings", ""),
    (|s| &mut s.sticky_headings, "Sticky headings", "The headings of the part you are reading stay at the top while you scroll. Click one to go to it."),
    (|s| &mut s.emphasis, "Bold, italic and strikethrough", ""),
    (|s| &mut s.links, "Links and note links", ""),
    (|s| &mut s.tasks, "Task boxes", ""),
    (|s| &mut s.lists, "List bullets and numbers", ""),
    (|s| &mut s.quotes, "Quotes", ""),
    (|s| &mut s.italic_quotes, "Quotes in italics", ""),
    (|s| &mut s.callouts, "Callouts", "Notes, tips and warnings you can fold."),
    (|s| &mut s.inline_code, "Code inside a sentence", ""),
    (|s| &mut s.code_blocks, "Code blocks", ""),
    (|s| &mut s.copy_button, "Copy button on code blocks", ""),
    (|s| &mut s.rules, "Dividing lines", ""),
    (|s| &mut s.metadata, "Dim the details block at the top", ""),
];

pub const EXTRAS: [Switch; 3] = [
    (|s| &mut s.tables, "Tables", ""),
    (|s| &mut s.images, "Pictures", "Loads pictures from your disk, and from websites the document names."),
    (|s| &mut s.diagrams, "Mermaid diagrams", ""),
];
