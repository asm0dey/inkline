use inkline::files::{decode, encode, find, percent_decode};
use inkline::format::{apply, format_plain, sentence_edits, split_sentences, table_edits, toggle_task};
use inkline::markdown::{Kind, parse};

fn sentences(text: &str) -> String { apply(text, &sentence_edits(text, &parse(text))) }
fn tables(text: &str) -> String { apply(text, &table_edits(text, &parse(text))) }
fn toggled(text: &str, at: usize) -> Option<String> { toggle_task(text, &parse(text), at).map(|e| apply(text, &[e])) }

#[test]
fn one_sentence_per_line() {
    for (from, to) in [
        ("One. Two\nthree. Four.\n", "One.\nTwo three.\nFour.\n"),
        ("> - One. Two.\n", "> - One.\n>   Two.\n"),
        ("- [ ] One. Two.\n", "- [ ] One.\n      Two.\n"),
        ("> [!TIP] A. B.\n> One. Two.\n", "> [!TIP] A. B.\n> One.\n> Two.\n"),
        ("---\nt: One. Two.\n---\nOne. Two.\n", "---\nt: One. Two.\n---\nOne.\nTwo.\n"),
        ("Он пришёл. Потом ушёл.\n", "Он пришёл.\nПотом ушёл.\n"),
        ("Count them. 2. Three.\n", "Count them. 2.\nThree.\n"),
    ] {
        assert_eq!(sentences(from), to);
        assert_eq!(sentences(to), to, "a second run changes nothing");
    }
    for same in ["**A. B.** c\n", "[A. B.](x) c\n", "[[A. B]] c\n", "One.  \nTwo. Three.\n", "```\nOne. Two.\n```\n", "# One. Two.\n", "|A. B|\n|-|\n"] {
        assert_eq!(sentences(same), same);
    }
}

#[test]
fn sentence_ends() {
    for whole in ["Dr. Smith arrived.", "e.g. Vim, i.e. This", "The U.S. Government", "A. Smith", "Version 1.5 Shipped", "Wait... Something", "Ends. then", "Ends here. "] {
        assert_eq!(split_sentences(whole, &[]), [whole]);
    }
    assert_eq!(split_sentences("He said \"stop.\" Then? (Aside.)  3 left", &[]), ["He said \"stop.\"", "Then?", "(Aside.)", "3 left"]);
}

#[test]
fn plain_text() {
    assert_eq!(format_plain("One. Two.\n* A. Bee. Cee.\n"), "One.\nTwo.\n* A. Bee.\n  Cee.\n");
    assert_eq!(format_plain("----\nOne. Two.\n----\nSee link:a[B. C]. Two."), "----\nOne. Two.\n----\nSee link:a[B. C].\nTwo.");
    for same in ["term:: One. Two.", "= One. Two.", ":a: One. Two.", "// One. Two."] { assert_eq!(format_plain(same), same) }
}

#[test]
fn tables_line_up() {
    let once = tables("|a|long \\| cell|\n|:-:|--:|\n|`x`|1|extra|\n");
    assert_eq!(once, "|  a  | long \\| cell |\n|:---:|-------------:|\n| `x` |            1 | extra |\n");
    assert_eq!(tables(&once), once);
    assert_eq!(tables("> a|b\n> -|-\n> 1|2\n"), "> | a   | b   |\n> |-----|-----|\n> | 1   | 2   |\n");
}

#[test]
fn task_boxes() {
    assert_eq!(toggled("- [ ] a", 7).unwrap(), "- [x] a");
    assert_eq!(toggled("> 1. [X] a", 0).unwrap(), "> 1. [ ] a");
    assert_eq!(toggled("```\n- [ ] a\n```", 6), None);
}

#[test]
fn links() {
    let urls = |text: &str| parse(text).into_iter().filter_map(|e| match e.kind { Kind::Link { url, text: t, .. } => Some((url, text[t].to_string())), _ => None }).collect::<Vec<_>>();
    let one = |url: &str, label: &str| vec![(url.to_string(), label.to_string())];
    assert_eq!(urls("[**a** b](<x y> \"t\")"), one("x y", "**a** b"));
    assert_eq!(urls("[[a/My Note|Label]]"), one("a/My Note.md", "Label"));
    assert_eq!(urls("see (https://a.b/c_d_e?x=1)."), one("https://a.b/c_d_e?x=1", "https://a.b/c_d_e?x=1"));
    assert_eq!(urls("<https://a.b>"), one("https://a.b", "https://a.b"));
    for none in ["[word]", "![[a]]", "`[[a]]`", "[[a|b|c]]", "[[a#b]]", "[[https://a]]x".trim_end_matches('x'), "[[/etc/a]]", "```\nhttps://a.b\n```"] {
        assert!(urls(none).iter().all(|(u, _)| !u.ends_with(".md")), "{none}: {:?}", urls(none));
    }
    assert!(urls("```\nhttps://a.b\n```").is_empty());
}

#[test]
fn files_survive() {
    for bytes in ["a\r\nb\r\n", "\u{feff}a\nb", "a\nb\n", ""] {
        let (text, encoding) = decode(bytes.as_bytes()).unwrap();
        assert!(!text.contains(['\r', '\u{feff}']));
        assert_eq!(encode(&text, encoding), bytes.as_bytes());
    }
    assert!(decode(&[0xff, 0xfe, 0x41]).is_none());
    assert_eq!(percent_decode("a%20b%"), "a b%");

    let root = std::env::temp_dir().join(format!("inkline-test-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Sub")).unwrap();
    for name in ["About.md", "Sub/one.md", "two.md"] { std::fs::write(root.join(name), "").unwrap() }
    let document = root.join("Sub/one.md");
    // Mac and Windows accept any capitals, so compare the files themselves, as opening one does.
    let found = |folder, target| find(&document, folder, target).map(|p| p.canonicalize().unwrap());
    assert_eq!(found(None, "ONE.md"), Some(document.canonicalize().unwrap()));
    assert_eq!(found(Some(root.as_path()), "about.md"), Some(root.join("About.md").canonicalize().unwrap()));
    assert_eq!(find(&document, None, "about.md"), None);
    std::fs::remove_dir_all(root).unwrap();
}
