# How it behaves

The original is a VS Code extension written in JavaScript (`extension/out/extension.js` inside the .vsix), so
there is no machine code to decompile; "address" below is the byte offset in that bundled script.
Read with `core_archive_extract` (evidence ev_78dc5e96238fcb4f0b651bd1ae8d5ce2644de7e75741ad8af4458add82284558).

## Font

| Value | Original | Inkline | Source |
| --- | --- | --- | --- |
| Page font | No font setting of its own: the page is VS Code's editor, so it uses `editor.fontFamily`, any installed font. The bundle never sets `fontFamily` (0 matches) | Settings, Look, **Font**: every installed font family; default IBM Plex Mono | search of extension.js; package.json `contributes.configuration` has no font key |
| Bold / italic | `fontWeight:"bold"`, `fontStyle:"italic"` on the editor font | the chosen font's Bold / Italic faces, nearest match | extension.js @1809385 (decoration types) |
| Heading sizes h1–h6 | 1.5em, 1.35em, 1.2em, 1.1em, weight 600, weight 600 + opacity 0.85 | same (src/style.rs) | extension.js @1808974 |
| Table label size | 0.85em, italic | same | extension.js table label decoration |
| Presentation text | `editor.fontSize` 18 with `window.zoomLevel` 2 (×1.2² = 1.44) → about 26 px | at least 26 | extension.js @1849824 (`Zpn` settings table) |
| Diagram font | "Inter", loaded from Google Fonts (`mR` @1473793, default `font:"Inter"` @1632554, `d.font??"Inter"` @1617814) | built-in IBM Plex Mono, drawn offline | estimated equivalent: Inkline never contacts a font website |

## Other

| Value | Setting | Source |
| --- | --- | --- |
| Text size | 16, Ctrl+plus / Ctrl+minus change it by 1, range 11–32 | Inkline src/settings.rs, src/main.rs (Calliope uses VS Code's editor.fontSize) |
| Faint symbol strength | 0.3 | package.json `calliope.ghostOpacity` default 0.3 |
