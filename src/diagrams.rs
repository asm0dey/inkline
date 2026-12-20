//! Draws Mermaid diagrams, entirely inside this program.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};
use eframe::egui::Color32;
use merman::{
    AsciiRequest, OperationControl, RenderOutput, RenderRequest, Renderer,
    ascii::AsciiRenderOptions, svg::export::NativeFontContext, theme::{Appearance, ThemeCompiler, ThemeSelection},
};
use crate::{settings::DiagramStyle, theme::{Palette, REGULAR}};

#[derive(Debug, PartialEq)]
pub enum Drawing {
    /// An SVG whose letters are shapes, so it looks the same on every computer.
    Picture { name: String, svg: Arc<[u8]>, size: [f32; 2] },
    Text(String),
    Failed(String),
}

type Key = (String, u8, Color32, Color32);
thread_local! { static DONE: RefCell<HashMap<Key, Rc<Drawing>>> = RefCell::default(); }

pub fn draw(code: &str, style: DiagramStyle, p: &Palette) -> Rc<Drawing> {
    let key = (code.to_string(), style as u8, p.page, p.accent);
    if let Some(done) = DONE.with_borrow(|d| d.get(&key).cloned()) { return done }
    let drawing = match style {
        DiagramStyle::Picture => picture(code, p),
        DiagramStyle::Text => text(code),
        DiagramStyle::Auto => picture(code, p).or_else(|error| text(code).map_err(|_| error)),
    };
    let result = Rc::new(drawing.unwrap_or_else(|error| Drawing::Failed(error.lines().next().unwrap_or_default().to_string())));
    DONE.with_borrow_mut(|d| {
        if d.len() > 100 { d.clear() }
        d.insert(key, result.clone());
    });
    result
}

fn picture(code: &str, p: &Palette) -> Result<Drawing, String> {
    let hex = |c: Color32| format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
    let theme = format!(
        r#"{{"schema_version":2,"extends":"studio","seed":{{"canvas":"{}","surface":"{}","ink":"{}","accent":"{}"}}}}"#,
        hex(p.page), hex(p.tint), hex(p.ink), hex(p.accent),
    );
    let appearance = if p.dark { Appearance::Dark } else { Appearance::Light };
    let theme = ThemeCompiler::new().compile_json(theme.as_bytes(), Some(appearance)).map_err(|e| e.to_string())?;
    let fonts = NativeFontContext::from_font_bytes([REGULAR.to_vec()], Default::default(), &OperationControl::new()).map_err(|e| e.to_string())?;
    let renderer = Renderer::builder().with_native_theme(ThemeSelection::compiled(theme))
        .with_native_font_context(fonts).map_err(|e| e.to_string())?
        .build().map_err(|e| e.to_string())?;
    let output = renderer.render_outlined_svg(code).map_err(|e| e.to_string())?;
    let name = format!("bytes://diagram-{:x}.svg", eframe::egui::Id::unique((code, p.page, p.accent)).value());
    let number = |name: &str| {
        let (_, rest) = output.svg().split_once(name)?;
        rest.split('"').next()?.parse::<f32>().ok().filter(|n| *n > 0.0)
    };
    let (Some(w), Some(h)) = (number(" width=\""), number(" height=\"")) else { return Err("the drawing has no size".into()) };
    Ok(Drawing::Picture { name, svg: output.svg().as_bytes().into(), size: [w, h] })
}

fn text(code: &str) -> Result<Drawing, String> {
    let request = AsciiRequest { options: AsciiRenderOptions::unicode(), ..Default::default() };
    match Renderer::new().render(RenderRequest::ascii(code, OperationControl::new(), request)) {
        Ok(RenderOutput::Ascii(Some(output))) => Ok(Drawing::Text(output.text.trim_end().to_string())),
        Ok(_) => Err("no diagram found".into()),
        Err(error) => Err(error.to_string()),
    }
}
