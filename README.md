<p align="center"><img src="assets/icon.svg" width="112" alt="Inkline icon"></p>

<h1 align="center">Inkline</h1>

<p align="center">A native Markdown editor that shows your text formatted while you write it.<br>No browser inside: Rust and <a href="https://github.com/emilk/egui">egui</a>, drawn by your graphics card.</p>

<p align="center"><img src="docs/screenshot.png" alt="Inkline with a list of notes on the left and a page with a heading, ticked tasks, a tip, a table and a diagram. On the line being edited, the Markdown symbols are faint."></p>

Markdown symbols disappear while you read and come back when you need them. Put the cursor on a line
and its symbols turn faint; put it inside the text and they turn plain. The file itself only
changes when you change it.

> Inkline is an independent remake of the VS Code extension
> [Calliope](https://github.com/gAmUssA/calliope-md) by Viktor Gamov (MIT) as a program of its own.

## Features

**Write**
- Headings, bold, italic, strikethrough, links, lists, quotes, code and dividing lines, shown in place.
- **Task boxes** you can click.
- **Sticky headings**, if you switch them on in Settings: the headings of the part you are reading stay at the top while you scroll.
- **Callouts** (`[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`) that fold.
  `[!NOTE]-` starts folded.
- **Code** in its own colours, with a Copy button. `` `ts:const a = 1` `` colours code inside a sentence.
- **Note links**: `[[ideas]]` opens `ideas.md` beside the file or in the open folder.
- **Simple HTML**, as READMEs use it: centred text, headings, links, pictures, bold and the like. Other tags stay visible.
- **Tables, pictures and [Mermaid](https://mermaid.js.org) diagrams**. Pictures from websites are loaded when you open a
  document that names them; switch **Pictures** off in Settings if those sites shouldn't know.

**Tidy up**
- Line up tables, or put one sentence on each line so that changes are easy to compare.
- Find and replace.
- **Contents** (Ctrl+Shift+T): a floating list of the headings; click one to go there.
- **Go to a file** (Ctrl+P): type a few letters of its name, in order, to jump to any file in the open folder.

**Keep it yours**
- Files keep their line endings. If another program changed a file, Inkline asks before saving over it.
- Presentation mode: large text and nothing else.
- Light, dark and Calliope Paper colours, or any VS Code colour theme.
- Any font on your computer for the page, chosen in Settings.

## Install

Get the file for your system from the [releases page](https://github.com/asm0dey/inkline/releases/latest).

**Linux**: unpack `inkline-linux-x86_64.tar.gz` and run:

```sh
./inkline/install-linux.sh
```

That puts the program in `~/.local/bin` and an entry in your menu. `--uninstall` removes both.
It runs on 64-bit Intel and AMD systems with glibc 2.30 or newer (Ubuntu 20.04, Debian 11, Fedora 32 and later).

**Arch Linux**: install it from the AUR instead, with a helper such as `yay` or `paru`:

```sh
yay -S inkline-bin
```

[`inkline-bin`](https://aur.archlinux.org/packages/inkline-bin) is the released program,
[`inkline`](https://aur.archlinux.org/packages/inkline) builds the same release on your computer, and
[`inkline-git`](https://aur.archlinux.org/packages/inkline-git) builds the newest code.

**Windows**: unpack `inkline-windows-x86_64.zip` and start `inkline.exe`. Windows may warn about an
unknown publisher, because the program isn't signed.

**macOS** (Apple chips, macOS 11 or newer): unpack `inkline-macos-arm64.zip` and move `Inkline.app` to Applications.
Apple hasn't checked it, so macOS blocks the first start: allow it under System Settings, Privacy & Security, Open Anyway.

### From source

You need [Rust](https://rustup.rs) 1.95 or newer.

```sh
cargo run --release              # start it
cargo build --release            # make target/release/inkline
```

## Themes

Open **Settings**, then **Add a theme…**, and pick a VS Code colour theme file (`.json`). It is copied to
the themes folder and shows up under **Colours**. **Remove** deletes that copy.

You can also manage the folder yourself; Inkline looks again each time you return to its window:

| System | Folder |
| --- | --- |
| Linux | `~/.local/share/inkline/themes` |
| Windows | `%APPDATA%\inkline\data\themes` |
| macOS | `~/Library/Application Support/inkline/themes` |

To make your own, see [Make a theme](https://github.com/asm0dey/inkline/blob/main/docs/themes.md).

## Shortcuts

| Action | Keys |
| --- | --- |
| Commands | Ctrl+Shift+P |
| New / open / save | Ctrl+N / Ctrl+O / Ctrl+S |
| Open a folder | Ctrl+Shift+O |
| Go to a file in the folder | Ctrl+P |
| Show or hide contents | Ctrl+Shift+T |
| Show or hide files | Ctrl+\ |
| Find and replace | Ctrl+F |
| Tick a task | Ctrl+Enter |
| Formatting on or off | Ctrl+E |
| Presentation mode | Ctrl+Shift+Enter, Esc to leave |
| Text size | Ctrl+= / Ctrl+- |
| Open a link | Ctrl+click |

On a Mac, use Cmd instead of Ctrl.

## Development

```sh
cargo test
```

## Licence

MIT, see [LICENSE](LICENSE). The IBM Plex fonts in `assets` are © IBM, under the
[SIL Open Font License](assets/IBMPlexMono-OFL.txt).
