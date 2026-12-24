<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="AxnSuite logo">
</p>

<h1 align="center">AxnSuite</h1>
<p align="center"><strong>A collection of day-to-day usable apps, built natively in Rust.</strong></p>

AxnSuite is a family of small, fast, offline-first desktop utilities. Every app in the suite is built in Rust with a native UI, minimal runtime overhead, and a focused feature set that gets daily work done without bloat, subscriptions, or web wrappers.

## The suite

| App | Status | What it does |
| --- | --- | --- |
| **AxnPDF** | First app · v0.1 | Fast native PDF reader with Edge-style navigation and annotation tools |
| More suite apps | Planned | Daily-use tools will be added here as they are built |

## Why a Rust suite?

- **Native on Windows** — real desktop executables, no Electron, WebView2, or Qt runtime.
- **Small binaries** — release builds use size-optimised profiles and strip unused code.
- **Offline-first** — your documents stay on your machine; no accounts or cloud dependency.
- **Fast and memory-conscious** — background rendering, virtualised views, and bounded caches.
- **Open source** — every app lives together in this repository under the Apache-2.0 licence.

---

# AxnPDF

AxnPDF is the first app in AxnSuite: a fast, lightweight native Windows PDF viewer written in pure Rust, modelled after Microsoft Edge's clean PDF reader and basic annotation tools.

<p align="center">
  <img src="assets/icon.png" width="128" height="128" alt="AxnPDF icon">
</p>

## Highlights

- **Fast native viewing** — PDFs render on a background worker thread using `hayro`; only visible pages plus a one-page buffer are requested.
- **Bounded memory** — page raster density is capped and an LRU texture cache keeps memory use predictable on large documents.
- **Edge-style controls** — single-row toolbar with page navigation, zoom presets, Fit Width, Fit Page, rotate, and single/two-page spreads.
- **Smooth zooming** — cached pages scale immediately while zooming, then swap to a crisp DPI-aware raster once zoom settles. `Ctrl + wheel` zooms around the cursor.
- **Thumbnails** — collapsible sidebar with lazy-rendered page thumbnails and current-page highlighting.
- **Annotations** — freehand pen, highlighter (hold `Shift` to snap straight), inline text notes, and object-level eraser.
- **Undo / redo** — add, erase, move, and text edits are reversible with `Ctrl+Z` / `Ctrl+Y`.
- **Interoperable saving** — writes standard PDF annotations (`/Ink`, `/Highlight`, `/FreeText`) with normal appearance streams and saves atomically.
- **Dark mode** — one click themes both the app and the rendered PDF pages, including the native title bar.
- **Lightweight delivery** — a single stripped Windows executable around 7 MB, with no installer dependency.

## Install on Windows

1. Download or build `AxnPDF.exe`.
2. Place it anywhere you like (the installed copy lives in `%LOCALAPPDATA%\Programs\AxnPDF\AxnPDF.exe`).
3. Create a Desktop or Start Menu shortcut if you want one.
4. Open PDFs from the toolbar, drag one onto the window, or pass a path on the command line.

AxnPDF is not registered as the default `.pdf` handler by default, so Windows will keep using your chosen PDF app unless you associate it manually.

## Build from source

Requirements: Rust 1.92 or newer on Windows x64 with the MSVC toolchain.

```powershell
cargo build --release
```

The stripped release binary is written to `target/release/axnpdf.exe`.

### Android build

The app shares its UI and annotation code through a library target and has an Android entry point using `winit`'s native activity with the wgpu backend.

Prerequisites on the build machine:

- Android SDK and NDK installed, with `ANDROID_HOME` / `ANDROID_NDK_HOME` set.
- `rustup target add aarch64-linux-android` (add the other targets from `Cargo.toml` as needed).
- `cargo install cargo-apk`

Then from the repository root:

```powershell
cargo apk build --release
```

The Android port currently opens files through an in-app file browser for folders the app can access (including its app-specific external files folder) because native Windows dialogs are desktop-only. On first launch, place PDFs in the app's external files folder or grant storage access so Downloads/Documents are readable.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+O` | Open a PDF |
| `Ctrl+S` | Save annotations |
| `Ctrl+Shift+S` | Save As |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Ctrl+0` | Reset zoom to 100% |
| `Ctrl` + `+` / `-` | Zoom in / out |
| `Ctrl + mouse wheel` | Zoom around the cursor |
| `PageUp` / `PageDown` | Previous / next page |
| `Home` / `End` | First / last page |
| Arrow keys | Page navigation |
| `R` | Rotate clockwise |
| `Esc` | Return to Select tool |
| `Shift` while highlighting | Snap highlight horizontally |

## Saving annotations

When you save, AxnPDF writes annotations as standard ISO 32000 PDF annotation objects on each page's `/Annots` array:

- Pen strokes become `/Subtype /Ink` with `/InkList`, RGB `/C`, and `/BS`.
- Highlights become `/Subtype /Highlight` with `/QuadPoints` and `/CA 0.35`.
- Text notes become `/Subtype /FreeText` with `/Rect`, `/Contents`, and `/DA`.
- Every annotation gets an `/AP /N` normal appearance stream so other viewers render it.

Saving writes to a temporary file in the same directory, validates the result by reparsing it, and then atomically replaces the destination, so a failed save never corrupts the source file.

## Source layout

- `src/main.rs` — application state, shortcuts, dialogs, window setup.
- `src/document.rs` — PDF opening and page metadata via `hayro-syntax`.
- `src/renderer.rs` — background render worker, dark-page transform, and texture cache.
- `src/annotations.rs` — annotation model, hit-testing, smoothing, and undo/redo.
- `src/pdf_save.rs` — `lopdf` annotation export and atomic save.
- `src/ui/toolbar.rs` — top toolbar and tool settings popover.
- `src/ui/viewport.rs` — virtualised page layout, scrolling, zooming, and annotation input.
- `src/ui/sidebar.rs` — thumbnail sidebar.
- `assets/` — vector logo and generated Windows icon assets.

## Known limitations

- Previously saved annotations are displayed as read-only content by `hayro` on reopen rather than reloaded into the editable overlay.
- Encrypted PDFs can be opened but cannot be saved with annotations.
- The sidebar Outline tab is currently a placeholder.
- Annotations are saved with original colours; appearance in third-party viewers depends on how each viewer renders standard PDF annotation objects.

## Release status

AxnPDF v0.1 is the first release of the suite and is being prepared for an initial Windows build. Release binaries will be attached as draft release assets once ready.

---

## License

Apache License 2.0 — see [LICENSE](LICENSE).
