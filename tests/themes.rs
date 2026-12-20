use eframe::egui::Color32;
use inkline::{settings::Look, theme::{Palette, add, list, read}};

fn hex(c: &str) -> Color32 { Color32::from_hex(c).unwrap() }

#[test]
fn vs_code_themes_are_read() {
    let (name, p) = read(r##"{ /* comments */ "name": "Mine", "type": "dark", // and more
        "colors": { "editor.background": "#101010", "editor.foreground": "#eeeeee", "editor.selectionBackground": "#ffffff80", "sideBar.border": null, "focusBorder": "#oops", },
        "tokenColors": [
            { "settings": { "foreground": "#123456" } },
            { "scope": "entity, entity.name", "settings": { "foreground": "#111111" } },
            { "scope": ["entity.name.function"], "settings": { "foreground": "#222222" } },
            { "scope": "keyword.control", "settings": { "foreground": "#333333" } },
            { "scope": "string", "settings": { "fontStyle": "bold" } },
        ], }"##).unwrap();
    assert_eq!(name.as_deref(), Some("Mine"));
    assert!(p.dark);
    assert_eq!((p.page, p.function, p.kind), (hex("#101010"), hex("#222222"), hex("#111111")));
    assert_eq!((p.keyword, p.string), (p.ink, p.ink), "colours for narrower or styled-only rules don't spread");
    assert!(p.select.is_opaque() && p.select.r() > 0x60 && p.select.r() < 0xb0, "see-through colours mix with the page");
    for bad in ["", "{}", "[]", "not a theme", r#"{"colors": 1}"#] { assert!(read(bad).is_none(), "{bad}") }
}

#[test]
fn paper_keeps_its_colours() {
    let p = Palette::pick(&Look::Paper, true, &[]);
    assert_eq!((p.page, p.heading, p.bar, p.quote, p.number), (hex("#fffdf8"), hex("#913f33"), hex("#48614f"), hex("#eef1e9"), hex("#80591f")));
}

#[test]
fn themes_are_added_replaced_and_missed() {
    let dir = std::env::temp_dir().join(format!("inkline-themes-{}", std::process::id()));
    let (folder, file) = (dir.join("themes"), dir.join("down.json"));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |page: &str| std::fs::write(&file, format!(r##"{{"name": "../My: Theme", "colors": {{"editor.background": "{page}"}}}}"##)).unwrap();
    write("#111111");
    assert_eq!(add(&folder, &file).as_deref(), Ok("../My: Theme"));
    write("#222222");
    add(&folder, &file).unwrap();
    let themes = list(&folder);
    assert_eq!(themes.len(), 1, "the same name replaces, and stays inside the folder");
    assert_eq!(themes[0].palette.page, hex("#222222"));
    let look = Look::Own(themes[0].name.clone());
    assert_eq!(Palette::pick(&look, false, &themes).page, hex("#222222"));
    assert_eq!(Palette::pick(&look, false, &[]), Palette::pick(&Look::Light, false, &[]));
    std::fs::write(&file, "nope").unwrap();
    assert!(add(&folder, &file).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}
