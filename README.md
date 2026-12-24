# AxnPDF

The PDF reader in the AxnSuite family — a fast, lightweight native Windows viewer written in Rust, with Edge-style reading controls and annotation tools.

## Build

```powershell
cargo build --release
```

The stripped release binary is written to `target/release/axnpdf.exe`.

## Features

- Open PDFs from the CLI, the Open dialog, or drag-and-drop.
- Virtualized page rendering with background rasterization and bounded texture caches.
- Page navigation, zoom presets, Fit Width, Fit Page, rotation, single/two-page spread, and a thumbnail sidebar.
- Pen, highlight (Shift snaps horizontally), text, and object eraser annotations in PDF page-space coordinates.
- Undo/redo for annotation add, erase, move, and text edits.
- Save/Save As writing standard PDF annotations (`/Ink`, `/Highlight`, `/FreeText`) with appearance streams and an atomic replace.
- Single-click light/dark theme toggle that themes both the UI and rendered PDF pages.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+O` | Open |
| `Ctrl+S` | Save |
| `Ctrl+Shift+S` | Save As |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Ctrl+0` | Reset zoom to 100% |
| `Ctrl+` `+` / `-` | Zoom in / out |
| `Ctrl + mouse wheel` | Zoom around the cursor |
| `PageUp` / `PageDown` | Previous / next page |
| `Home` / `End` | First / last page |
| Arrow keys | Page navigation |
| `R` | Rotate clockwise |
| `Esc` | Return to Select tool |

## Source layout

- `src/main.rs` — application state, shortcuts, dialogs, window setup.
- `src/document.rs` — PDF loading and page metadata via `hayro-syntax`.
- `src/renderer.rs` — background render worker, dark page transform, LRU texture cache.
- `src/annotations.rs` — annotation model, hit-testing, smoothing, undo/redo.
- `src/pdf_save.rs` — `lopdf` annotation export and atomic save.
- `src/ui/toolbar.rs` — top toolbar and tool settings popover.
- `src/ui/viewport.rs` — virtualized page layout, scrolling, zooming, annotation input.
- `src/ui/sidebar.rs` — thumbnail sidebar.
