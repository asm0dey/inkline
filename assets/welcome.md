---
title: Welcome
tags: [start, markdown]
---

# Write, and see it take shape

This page is a **real document**. Click into any line and its Markdown symbols come back; move away and they *hide* again. Nothing is ever changed behind your back: what you typed is what gets saved.

- **Elsewhere:** symbols are hidden
- **On the same line:** symbols are faint
- **Inside the text:** symbols are plain, ready to edit

## Things to click

- [x] Open the editor
- [ ] Tick this box
- [ ] Hold Ctrl (Cmd on a Mac) and click [this link](https://commonmark.org/help/)

> [!TIP] Notes that stand out
> Start a quote with `[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` or `[!CAUTION]`.
> The arrow beside the title folds it.

> An ordinary quote sits behind a bar, in italics.

Link your own notes with two brackets: [[ideas|My ideas]] opens the file ideas.md beside this one.

## Code keeps its colours

Short pieces such as `npm test` sit on a tint, and `ts:const pages: number = 12` is coloured as TypeScript.

```js
function greet(name) {
  return `Hello, ${name}!`;
}
```

## Tables, diagrams and pictures

Click into one to see its Markdown. You can switch each of them off in **Settings**.

| Command               | What it does                     | Shortcut |
|-----------------------|----------------------------------|:--------:|
| Tidy tables           | Lines up the columns             |          |
| One sentence per line | Splits paragraphs into sentences |          |
| Presentation mode     | Large text and nothing else      | yes      |

```mermaid
graph LR
  A[You type] --> B{Cursor here?}
  B -->|yes| C[Show symbols]
  B -->|no| D[Hide symbols]
```

---

Open the **Commands** list at the top right to see everything else.
