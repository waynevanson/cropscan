# CropScan

Crop scanned, multi-photo PDF pages into separate image files. CropScan uses
[GPUI](https://github.com/zed-industries/zed) (pinned to the latest development
revision), [hayro](https://crates.io/crates/hayro) for pure-Rust PDF rendering,
and [imageproc](https://crates.io/crates/imageproc) for rotation and
straightening.

## What it does

- Keeps a **project** on disk with any number of imported PDFs.
- Puts page navigation, page numbers, and removal controls on every PDF row in
  the **PDF FILES** accordion. Each PDF remembers the page it was last on.
- Lets you drag any number of rectangular crops on any page of any PDF.
- Lets you move any crop by dragging inside it, resize it by dragging its
  corner or edge handles, and rotate it freely with its round rotation handle or
  by dragging just outside any of its corners.
  The rotated outline is the selection itself, not a separate box inside an
  axis-aligned crop.
- Finishes a crop, resize, or rotation when the mouse is released over the page
  or the canvas around it. Releasing outside the canvas cancels; out-of-bounds
  drags show a grey selection. Resizing outside the printed page clamps to the
  page edge instead of returning the crop to its previous area.
- Allows selections to overlap. The innermost selection receives hover, resize,
  and right-click input, and hovering highlights the selection that will be
  targeted.
- Opens a right-click menu on any selection with actions to delete it or focus
  it in the PDF view.
- Holding Shift snaps a selection edge to nearby page or selection edges while
  cropping, resizing, or moving.
- Collects every crop in one **buffer**, ordered by PDF and page.
- Groups the project, PDF files, and selections into collapsible,
  independently resizable accordions, with a draggable sidebar divider.
- Opens the buffer page, which shows all selections as an image-only grid. A
  filter button cycles between all PDFs, the current PDF, and the current page.
- Zooms the full-page PDF view in and out with the header buttons, Ctrl+scroll,
  or a trackpad pinch. Scroll to pan while zoomed.
- Switches between two PDF view modes. The full-page mode shows the unrotated
  page. The selection mode focuses a selection without leaving the PDF view:
  click its buffer thumbnail or use **Navigate to selection** in its
  right-click menu. The page rotates to the selection's output orientation,
  zooms in, and keeps 20% of the selection's size visible as a margin on every
  side. Double-clicking a selection enters selection mode, or returns to the
  unrotated full-page view when that selection is already focused. A focused
  selection also shows compact **Zone** and **Transformations** controls below
  the page. The zone's 80%–400% zoom slider changes the selection on the PDF
  live, keeping the rendered image's aspect ratio equal to the selection.
  Transformations provide -90/+90 output rotation and a -180 to +180 degree
  selection angle.
- Shows live thumbnails of the transformed crops in the buffer, including
  selections restored from a saved project. The thumbnail for the selection
  currently focused in the PDF view is outlined.
- Renders page previews at the window's scale factor, so HiDPI displays show a
  crisp page instead of a stretched bitmap.
- Saves every selection as a high-resolution PNG in one output directory.
  Scans are rendered at **300 DPI** for export, matching the reference PDFs.
- Follows the operating system's light/dark appearance.
- Behaves like a normal desktop window: movable, resizable, minimizable, with
  native decorations where the desktop provides them and a custom titlebar plus
  resize edges when it requests client-side decorations. Window size and
  position are remembered between launches.

## Development environment

The repo is a Nix flake backed by [devenv](https://devenv.sh/), with direnv
auto-activation.

```sh
direnv allow
# or, without direnv:
nix develop --no-pure-eval
```

The shell provides Rust 1.100.0, `pkg-config`, Wayland/X11/Vulkan runtime
libraries, `bacon`, and `direnv`. It also puts the dynamic Wayland/Vulkan
libraries on `LD_LIBRARY_PATH`, which GPUI and wgpu load at runtime.

Run `bacon` to continuously check the workspace while iterating, or use the
project jobs: `bacon clippy` for the strict clippy pass, `bacon test`,
`bacon fmt`, and `bacon run -- <path>` to rebuild and relaunch the app on
changes.

## Run

```sh
cargo run --release -- ~/Pictures/p3.pdf
cargo run --release -- ~/Documents/MyScanProject
```

The argument is optional. A PDF starts an unsaved project with that PDF
imported; a folder opens the CropScan project inside it. You can also use the
**Import PDF...** and **Open...** buttons in the app.

Use `~` expansion in the shell, or pass an absolute path. The reference PDFs in
`~/Pictures` are single-page or multi-page Simple Scan files with photos placed
at arbitrary angles on a white page.

## Projects

A project is a folder with this layout:

```text
MyScanProject/
  cropscan-project.json   manifest: imported PDFs, crops, transforms
  pdfs/
    0001.pdf              copies of every imported PDF
    0002.pdf
```

Choose **Save as...** the first time to pick a project folder. After that,
changes are written to the project automatically. **Save as...** copies the
project to a new folder, including all of its PDFs. **Open...** loads a project folder and
restores every PDF, crop, selection, output rotation, selection angle,
and zoom. When no
path is given on the command line, CropScan reopens the project that was open
when it last exited.

Imported PDFs are copied into the project so reopening a project does not depend
on the original files still being in the same place. PDFs are named by a stable
document id, so importing several files with the same name is safe.

## Controls

1. Import one or more PDFs with **Import PDF...**. Switch between them in the
   **PDF FILES** accordion. Select a PDF row to reveal the page numbers, `<`
   and `>` page controls, and the `x` remove button.
2. Draw a crop by dragging on the page. It is added to the currently selected
   buffer. Drag inside a crop to move it, drag its square handles to resize it,
   or drag its round rotation handle or just outside a corner to rotate it.
   Releasing over the background around the page finishes the crop, resize, or
   rotation. Right-click a selection to delete it or focus it in the PDF view.
   Hold Shift near another edge to snap to it, or while rotating to snap to
   15-degree steps. Double-click a selection to enter selection mode and zoom
   to it; double-click it again to return to the full page.
3. Use the **Selections** accordion to browse selection thumbnails for the
   selected PDF.
4. Press **Open** to see the buffer image grid, then click any selection to
   enter selection mode. The PDF page rotates to match the selection's output
   orientation and zooms to it. Adjust its zone, output rotation, and angle, or
   drag the selection to move it and its handles to resize it. Selection
   thumbnails in the sidebar enter the same mode.
5. Zoom the PDF page with the `-`, percentage, and `+` buttons in the header,
   Ctrl+scroll, or a trackpad pinch. Click the percentage to return to the
   unrotated full-page view.
6. Press **Save all images**. Every selection in the project is exported, even
   when only one PDF's selections are visible. Exports go to `exports/` inside
   the project folder.

Keyboard shortcuts:

- `Ctrl+Shift+S` save the project to another folder
- `Ctrl+Z` undo the last change
- `Ctrl+Shift+Z` or `Ctrl+Y` redo the last change
- `Ctrl+O` open a project folder
- `Ctrl+I` import PDFs
- `Ctrl+Q` quit

Output filenames look like:

```text
p3-1_buffer_page-001_crop-001.png
```

Existing files are never overwritten; a numeric suffix is added if needed.

## PDF/scan notes

- Rendering is done on a background thread, so page navigation stays responsive.
- Export renders only pages that contain crops; pages are rendered at
  `300 / 72` times their PDF point size.
- Crops are stored as page-normalised rectangles, so the page preview resolution
  does not affect export quality.
- Rotating a selection samples the rotated region from the page and writes it
  upright. Off-page corners are filled with white, matching the scanned page
  background.
- Password-protected PDFs are not supported by the current hayro release.

## Checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The same checks are available through bacon as `bacon fmt`, `bacon clippy`, and
`bacon test`.
