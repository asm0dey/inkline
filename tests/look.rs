use std::collections::BTreeSet;
use inkline::{markdown::{CalloutKind, Kind, Room, parse}, settings::{Look, Settings}, style::{Mark, Op, View, job, style}, theme::Palette};

/// Letters as a font draws them: a variation sign takes no room, a skull takes two.
fn letters(piece: &str) -> f32 { piece.chars().map(|c| match c { '\u{FE0F}' => 0.0, '💀' => 2.0, _ => 1.0 }).sum() }

fn with<T>(text: &str, cursor: usize, settings: &Settings, folds: &BTreeSet<usize>, f: impl FnOnce(&inkline::style::Styled, &View) -> T) -> T {
    let palette = Palette::pick(&Look::Light, false, &[]);
    let view = View { settings, palette: &palette, size: 16.0, width: 800.0, cursor: Some(cursor), folds, picture: &|_| None, letters: &letters, found: &[] };
    f(&style(text, &parse(text), &view), &view)
}

/// What a reader sees: hidden symbols gone, stand-ins shown, faint text in {braces}.
fn seen_with(text: &str, cursor: usize, settings: &Settings) -> String {
    with(text, cursor, settings, &BTreeSet::new(), |styled, view| {
        // Every document must also survive being laid out: the pieces cover the text exactly, in order.
        let job = job(text, styled, view);
        assert!(job.sections.windows(2).all(|w| w[0].byte_range.end == w[1].byte_range.start));
        assert_eq!(job.sections.last().map_or(0, |s| s.byte_range.end.0), text.len());

        let mut out = String::new();
        for (i, c) in text.char_indices() {
            out.extend(styled.marks.iter().filter_map(|mark| stand_in(mark, i)));
            let has = |want: &dyn Fn(&Op) -> bool| styled.ops.iter().any(|(span, op)| span.contains(&i) && want(op));
            if has(&|op| matches!(op, Op::Hide | Op::Blank)) { continue }
            let ghost = |at: usize| styled.ops.iter().any(|(span, op)| span.contains(&at) && *op == Op::Fade(settings.ghost_opacity));
            if ghost(i) && (i == 0 || !ghost(i - 1)) { out.push('{') }
            out.push(c);
            if ghost(i) && !ghost(i + c.len_utf8()) { out.push('}') }
        }
        out
    })
}

/// The symbol a reader sees in place of a mark that starts at `i`.
fn stand_in(mark: &Mark, i: usize) -> Option<char> {
    match mark {
        Mark::Task { at, done } if at.start == i => Some(if *done { '☑' } else { '☐' }),
        Mark::Bullet { at } if at.start == i => Some('•'),
        Mark::Callout { at, kind, .. } if *at == i => Some(if *kind == CalloutKind::Note { 'ⓘ' } else { '◇' }),
        _ => None,
    }
}
fn seen(text: &str, cursor: usize) -> String { seen_with(text, cursor, &Settings::default()) }

#[test]
fn symbols_hide_then_fade_then_show() {
    let text = "a **bold** b\n";
    assert_eq!(seen(text, text.len()), "a bold b\n");
    assert_eq!(seen(text, 0), "a {**}bold{**} b\n");
    assert_eq!(seen(text, 6), text);
}

#[test]
fn every_element_hides_its_symbols() {
    for (text, want) in [
        ("# Title\n", "Title\n"), ("## Closed ##\n", "Closed\n"), ("*i* ~~s~~ ***both***\n", "i s both\n"),
        ("`code` ``a`b``\n", "code a`b\n"), ("[text](https://x.y \"t\")\n", "text\n"), ("<https://x.y>\n", "https://x.y\n"),
        ("- one\n* two\n\n", "• one\n• two\n\n"), ("1. one\n\n", "1. one\n\n"), ("- [ ] a\n- [x] b\n\n", "☐ a\n☑ b\n\n"),
        ("> quote\n> > deep\n\n", "quote\ndeep\n\n"), ("a\n\n---\n", "a\n\n\n"),
        ("[[note]] [[a/b|Label]]\n", "note Label\n"), ("> [!NOTE]\n> body\n\n", "ⓘNOTE\nbody\n\n"),
        ("> [!tip]- Mine\n> body\n\n", "◇Mine\nbody\n\n"), ("---\n# no\n---\n# Yes\n\n", "---\n# no\n---\nYes\n\n"),
        ("# Привет **мир** 👋🏽\n\n", "Привет мир 👋🏽\n\n"),
    ] {
        assert_eq!(seen(text, text.len()), want, "{text}");
    }
}

#[test]
fn look_alikes_are_left_alone() {
    for text in ["[word] and \\[[x]]\n", "[[a|b|c]] [[x#y]]\n", "    - [ ] code\n", "[!OTHER]x\n", ""] { assert_eq!(seen(text, text.len()), text) }
}

#[test]
fn switches_turn_elements_off() {
    let off = |change: fn(&mut Settings)| { let mut s = Settings::default(); change(&mut s); s };
    assert_eq!(seen_with("# T\n", 4, &off(|s| s.headings = false)), "# T\n");
    assert_eq!(seen_with("- [ ] a\n\n", 9, &off(|s| s.tasks = false)), "- [ ] a\n\n");
    assert_eq!(seen_with("# T **b**\n", 10, &off(|s| s.enabled = false)), "# T **b**\n");
}

#[test]
fn only_the_edited_line_of_a_quote_shows_its_mark() {
    assert_eq!(seen("> one\n> two\n\n", 9), "one\n> two\n\n");
}

#[test]
fn tables_hide_pipes_except_on_the_edited_row() {
    let on = Settings { tables: true, ..Default::default() };
    let text = "| a | b |\n|---|---|\n| 1 | 2 |\n\n";
    assert_eq!(seen_with(text, text.len(), &on), " a  b \n\n 1  2 \n\n");
    assert_eq!(seen_with(text, 2, &on), "| a | b |\n{|---|---|}\n 1  2 \n\n");
}

#[test]
fn asciidoc_admonitions_look_like_callouts() {
    let shown = |text: &str| {
        let (settings, folds, palette) = (Settings::default(), BTreeSet::new(), Palette::pick(&Look::Light, false, &[]));
        let view = View { settings: &settings, palette: &palette, size: 16.0, width: 800.0, cursor: None, folds: &folds, picture: &|_| None, letters: &letters, found: &[] };
        let styled = style(text, &inkline::asciidoc::parse(text), &view);
        let job = job(text, &styled, &view);
        assert_eq!(job.sections.last().map_or(0, |s| s.byte_range.end.0), text.len());
        let hidden = |i: usize| styled.ops.iter().any(|(span, op)| span.contains(&i) && matches!(op, Op::Hide));
        let words: String = text.char_indices().filter(|(i, _)| !hidden(*i)).map(|(_, c)| c).collect();
        (words, styled.marks.iter().filter(|m| matches!(m, Mark::Callout { .. })).count(), styled.ops.iter().filter(|(_, op)| matches!(op, Op::Colour(_))).count())
    };
    assert_eq!(shown("NOTE: one\n\nafter"), ("NOTE: one\n\nafter".into(), 1, 2));
    let (words, boxes, _) = shown("[WARNING]\n.Title\n====\none\n====\n\nafter");
    assert_eq!((words.as_str(), boxes), ("WARNING\nTitle\n\none\n\n\nafter", 1));
    // Code in the box keeps its colours.
    assert!(shown("[TIP]\n====\n[source,rust]\n----\nlet a = 1;\n----\n====").2 > 3);
}

#[test]
fn asciidoc_tables_have_a_header_only_when_they_say_so() {
    let header = |text: &str| {
        let (settings, folds, palette) = (Settings::default(), BTreeSet::new(), Palette::pick(&Look::Light, false, &[]));
        let view = View { settings: &settings, palette: &palette, size: 16.0, width: 800.0, cursor: None, folds: &folds, picture: &|_| None, letters: &letters, found: &[] };
        style(text, &inkline::asciidoc::parse(text), &view).marks.iter().find_map(|m| match m { Mark::Grid { header, .. } => Some(*header), _ => None }).expect("a grid")
    };
    assert!(!header("|===\n|a |b\n|c |d\n|==="));
    assert!(header("|===\n|a |b\n\n|c |d\n|==="));
    assert!(header("[options=\"header\"]\n|===\n|a |b\n|c |d\n|==="));
    assert!(header("[%header]\n|===\n|a |b\n|c |d\n|==="));
    assert!(!header("[%noheader]\n|===\n|a |b\n\n|c |d\n|==="));
}

#[test]
fn folded_callouts_take_no_room() {
    let text = "> [!NOTE] T\n> one\n>\n> two\n\nafter\n";
    with(text, text.len(), &Settings::default(), &BTreeSet::from([0]), |styled, view| {
        let job = job(text, styled, view);
        let height = |at: usize| job.sections.iter().find(|s| s.byte_range.contains(&eframe::egui::text::ByteIndex(at))).and_then(|s| s.format.line_height);
        assert_eq!(height(text.find("one").unwrap()), Some(0.0));
        assert_eq!(height(text.find("two").unwrap()), Some(0.0));
        assert_eq!(height(text.find("after").unwrap()), Some(26.0));
    });
}

#[test]
fn diagrams_take_the_place_of_their_source() {
    let on = Settings { diagrams: true, ..Default::default() };
    let text = "```mermaid\ngraph LR\n A-->B\n```\n\n";
    let drawn = |cursor: usize| with(text, cursor, &on, &BTreeSet::new(), |styled, _| styled.marks.iter().any(|m| matches!(m, Mark::Diagram { size: [w, h], .. } if *w > 50.0 && *h > 20.0)));
    assert!(drawn(text.len()));
    assert!(!drawn(15));
    with("```mermaid\nnonsense\n```\n\n", 25, &on, &BTreeSet::new(), |styled, _| {
        assert!(styled.marks.iter().any(|m| matches!(m, Mark::Code { problem: Some(_), .. })));
    });
}

#[test]
fn unpadded_tables_line_up() {
    let on = Settings { tables: true, ..Default::default() };
    // Each table, and pieces of it that must start at one spot.
    for (text, same_spot) in [
        ("| Action | Keys |\n| --- | --- |\n| Find | Ctrl+Shift+F |\n| Split right | a \\| b |\n\n", [("Keys", "Ctrl+Shift+F"), ("Keys", "a \\|")]),
        ("a|b\n-|-:\nlong one|1\nx|22\n\n", [("1\n", "2\n"), ("1\n", "2\n")]),
        ("| Q | Keys |\n|---|---|\n| ⚠️ bad | Ctrl+Shift+F |\n| 💀 worst | a \\| b |\n\n", [("Keys", "Ctrl+Shift+F"), ("Keys", "a \\|")]),
        // Written for a terminal, where ✅ takes two letters and ⚠️ one: the words after them line up.
        ("| Quality | Win |\n|---|---|\n| ⚠️  bad | 52% |\n| ✅ good | 97% |\n\n", [("bad", "good"), ("52%", "97%")]),
    ] {
        with(text, text.len(), &on, &BTreeSet::new(), |styled, view| {
            let job = job(text, styled, view);
            // Where a letter lands: letters are as wide as `letters` says, and sections can add room in front.
            let x = |at: usize| job.sections.iter().take_while(|s| s.byte_range.start.0 <= at).filter(|s| s.byte_range.start.0 >= text[..at].rfind('\n').map_or(0, |i| i + 1))
                .map(|s| s.leading_space).sum::<f32>() + letters(&text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at]) * 16.0 * inkline::style::LETTER;
            for (a, b) in same_spot {
                let (a, b) = (x(text.find(a).unwrap()), x(text.rfind(b).unwrap()));
                assert!((a - b).abs() < 0.1, "{text}: {a} {b}");
            }
        });
    }
}

#[test]
fn formatted_cells_start_where_their_column_does() {
    let on = Settings { tables: true, ..Default::default() };
    let text = "| Tab | Value | R |\n|---|---|---:|\n| a | the host of `X` | 12345 |\n| b | `http`, `r` | **ab** |\n| c | **off** | `cd` |\n\n";
    with(text, text.len(), &on, &BTreeSet::new(), |styled, view| {
        let job = job(text, styled, view);
        let hidden = |i: usize| styled.ops.iter().any(|(span, op)| span.contains(&i) && *op == Op::Hide);
        // Where a letter lands: hidden letters take no room, and sections can add room in front.
        let x = |at: usize| {
            let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
            let room: f32 = job.sections.iter().filter(|s| (line..at + 1).contains(&s.byte_range.start.0)).map(|s| s.leading_space).sum();
            room + (line..at).filter(|&i| text.is_char_boundary(i) && !hidden(i)).count() as f32 * 16.0 * inkline::style::LETTER
        };
        let at = |piece: &str| text.find(piece).unwrap();
        for (a, b) in [(at("Value"), at("the host")), (at("Value"), at("http")), (at("Value"), at("off"))] { assert!((x(a) - x(b)).abs() < 0.1, "{a} {b}") }
        // A column leaning right ends its words at one spot.
        for b in [at("ab**") + 2, at("cd`") + 2] { assert!((x(at("12345") + 5) - x(b)).abs() < 0.1, "{b}") }
    });
}

#[test]
fn simple_html_hides_its_tags() {
    for (text, want) in [
        ("<h1 align=\"center\">Kinglet</h1>\n\nend", "Kinglet\n\nend"),
        ("<p align='center'>A <a href=\"https://x.y?a=1&amp;b\">link</a>, <b>bold</b><br>\nnext</p>\n\nend", "A link, bold\nnext\n\nend"),
        ("Press <kbd>Ctrl</kbd> and <em>wait</em>.\n\nend", "Press Ctrl and wait.\n\nend"),
        ("<div align=center>\n\n# Title\n\n</div>\n\nend", "\n\nTitle\n\n\n\nend"),
        // What isn't understood, closed or HTML at all stays as it is.
        ("a <blink>b</blink> <b>c 1 < 2 <!-- <i>d</i> -->\n\nend", "a <blink>b</blink> <b>c 1 < 2 <!-- <i>d</i> -->\n\nend"),
        ("`<b>x</b>`\n\nend", "<b>x</b>\n\nend"), ("<p a=\"\n\nend", "<p a=\"\n\nend"), ("</p></p>\n\nend", "</p></p>\n\nend"),
    ] { assert_eq!(seen(text, text.len()), want, "{text}") }
    let text = "<p align=\"center\">mid</p>\n\nend";
    with(text, text.len(), &Settings::default(), &BTreeSet::new(), |styled, _| assert_eq!(styled.sides, [(0, 0.5)]));
    assert!(parse("<a href=\"https://x.y?a=1&amp;b\">l</a>").iter().any(|e| matches!(&e.kind, Kind::Link { url, .. } if url == "https://x.y?a=1&b")));
    assert!(parse("<img src=\"a.svg\" width=\"112\" alt='Logo'>").iter().any(|e| matches!(&e.kind, Kind::Image { url, alt, room: Room::Exact(112.0) } if url == "a.svg" && alt == "Logo")));
}

#[test]
fn wide_tables_wrap_instead_of_shrinking() {
    let long = "word ".repeat(60);
    let text = format!("| # | File | Scope |\n|---|---|---|\n| 1 | `plan.md` | {long}|\n\nend\n");
    // While the cursor is in the table, it stays text.
    with(&text, text.find("| 1").unwrap() + 1, &Settings::default(), &BTreeSet::new(), |styled, view| {
        assert!(!styled.ops.iter().any(|(_, op)| matches!(op, Op::Size(s) if *s < 0.85)));
        let job = job(&text, styled, view);
        let row = text.find("| 1").unwrap();
        let indent = job.sections.iter().find(|s| s.byte_range.start.0 == row).map(|s| s.wrap_indent).unwrap();
        // Exactly where the text of the third column starts: `| # | File      | `.
        assert!((indent - 18.0 * 16.0 * inkline::style::LETTER).abs() < 0.1, "{indent}");
    });
}

#[test]
fn wide_tables_become_a_grid_with_cells_wrapped_in_their_column() {
    let long = "word ".repeat(60);
    let text = format!("| # | File | Scope |\n|---|---|---|\n| 1 | `plan.md` | **{}** |\n\nend\n", long.trim_end());
    with(&text, text.len(), &Settings::default(), &BTreeSet::new(), |styled, view| {
        let Some(Mark::Grid { cells, widths, .. }) = styled.marks.iter().find(|m| matches!(m, Mark::Grid { .. })) else { panic!("no grid") };
        let letters = (view.width / (view.size * inkline::style::LETTER)) as usize;
        assert!(widths.iter().sum::<usize>() + inkline::style::GRID_GAP * (widths.len() - 1) <= letters, "{widths:?}");
        assert_eq!(cells[1][1], vec![vec![("plan.md".to_string(), inkline::style::CODE)]]);
        let scope = &cells[1][2];
        assert!(scope.len() > 1 && scope.iter().all(|l| l.iter().map(|(w, _)| w.chars().count()).sum::<usize>() <= widths[2]));
        assert!(scope.iter().flatten().all(|(_, look)| *look == inkline::style::BOLD));
        // The table's own text is hidden while the grid shows.
        assert!(styled.ops.iter().any(|(span, op)| *op == Op::Hide && span.contains(&text.find("word").unwrap())));
    });
}

#[test]
fn tables_with_pictures_become_a_grid_that_shows_them() {
    let text = "| Shot | Note |\n|---|---|\n| ![The landing page](img/landing.png) | b |\n\nend\n";
    with(text, text.len(), &Settings::default(), &BTreeSet::new(), |styled, _| {
        let Some(Mark::Grid { cells, pictures, heights, .. }) = styled.marks.iter().find(|m| matches!(m, Mark::Grid { .. })) else { panic!("no grid") };
        let shot = &pictures[1][0];
        assert_eq!((shot.len(), shot[0].url.as_str(), shot[0].alt.as_str(), shot[0].size), (1, "img/landing.png", "The landing page", None));
        // The description is the picture's, not words in the cell.
        assert!(cells[1][0].is_empty());
        assert_eq!(heights.len(), 2);
    });
}
