# Make a theme

An Inkline theme is one `.json` file in the format of VS Code colour themes. You only name the
colours you want to change; the rest come from Inkline's normal light or dark colours, or are
mixed from the ones you did name.

## Start with a small one

1. Save this as `harbour.json`:

   ```json
   {
     "name": "Harbour",
     "type": "dark",
     "colors": {
       "editor.background": "#10202b",
       "editor.foreground": "#d7e3ea",
       "sideBar.background": "#162a37",
       "textLink.foreground": "#6cc7d9"
     },
     "tokenColors": [
       { "scope": "markup.heading", "settings": { "foreground": "#ffd08a" } },
       { "scope": "string", "settings": { "foreground": "#9fd8a4" } }
     ]
   }
   ```

2. In Inkline, open **Settings**, click **Add a theme…** and pick the file.
3. Choose **Harbour** under **Colours**.

To start from a complete theme instead, copy
[`calliope-paper.json`](../assets/themes/calliope-paper.json) and give it a new name.

## Change it and look again

Adding a theme copies it, so later edits to your own file don't show by themselves. Either add
the file again (the same name replaces the old copy), or edit the copy in the
[themes folder](../README.md#themes): Inkline reads it again when you return to its window.

## The file

- `name` is what Settings shows. Without it, the file name is used. Two themes can't share a name.
- `type` is `"light"` or `"dark"` and decides where missing colours come from. Without it, Inkline
  looks at how bright `editor.background` is.
- `colors` is required, but may be empty (`{}`).
- `tokenColors` holds the colours of headings and code.

Colours are written `#rgb`, `#rrggbb` or, with transparency, `#rrggbbaa`. See-through colours are
mixed with the page. The page itself must be solid, or it is ignored.
Comments and trailing commas are fine.

## Page and window colours

These go in `colors`. Where several names are listed, the first one in your file is used.

| Paints | Name |
| --- | --- |
| Page and dialogs | `editor.background` |
| Text | `editor.foreground`, `foreground` |
| Bars, file list and buttons | `sideBar.background`, `activityBar.background`, `editorWidget.background` |
| Quiet text, line numbers and comments in code | `descriptionForeground`, `editorLineNumber.foreground` |
| Borders and dividing lines | `sideBar.border`, `panel.border`, `editorGroup.border`, `widget.border` |
| Links, list bullets, ticked tasks and the cursor | `textLink.foreground`, `button.background`, `focusBorder` |
| Behind code | `textCodeBlock.background`, `editor.lineHighlightBackground` |
| Bar beside a quote | `textBlockQuote.border` |
| Behind a quote | `textBlockQuote.background` |
| Selected text | `editor.selectionBackground` |
| Search results | `editor.findMatchBackground`, `editor.findMatchHighlightBackground` |

Mermaid diagrams use the page, text, link and code background colours.

## Callout colours

These go in `colors` too. A callout's background is a faint wash of its colour.

| Callout | Name |
| --- | --- |
| Note | `editorInfo.foreground`, `terminal.ansiBlue` |
| Tip | `terminal.ansiGreen`, `charts.green` |
| Important | `terminal.ansiMagenta`, `charts.purple` |
| Warning | `editorWarning.foreground`, `terminal.ansiYellow` |
| Caution | `editorError.foreground`, `errorForeground`, `terminal.ansiRed` |

## Heading and code colours

These go in `tokenColors`. Anything you leave out gets the text colour.

| Paints | Scope |
| --- | --- |
| Headings | `markup.heading`, or else `entity.name.section` |
| Keywords | `keyword`, or else `storage` |
| Strings | `string` |
| Numbers | `constant.numeric` |
| Function names | `entity.name.function` |
| Type names | `entity.name.type` |

A wider scope works as well: `entity.name` colours functions and types. A narrower one, such as
`keyword.control`, is ignored. If several rules fit, the longest scope wins, then the last rule.

## Use a theme you have in VS Code

Most theme files work as they are. Inkline ignores what it has no use for: `fontStyle`,
`semanticTokenColors` and all other colours.

It also ignores `include`, so a theme split over several files is missing colours. In that case
choose the theme in VS Code, run **Developer: Generate Color Theme From Current Settings** from the
Command Palette, save the result as a `.json` file and add that.

## If something is off

- **"That file isn't a VS Code colour theme."** The file has a typing mistake, or no `colors`.
- **The theme isn't in the list.** In the themes folder, the file name must end in `.json`, and no other theme may have the same name.
- **One colour doesn't change.** Check its spelling in the tables above. Colour names such as `red` don't work.
