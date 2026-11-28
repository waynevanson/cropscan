# CropScan

Crop scanned, multi-photo PDF pages into separate image files. CropScan uses
[GPUI](https://github.com/zed-industries/zed) (pinned to the latest development
revision), [hayro](https://crates.io/crates/hayro) for pure-Rust PDF rendering,
and [imageproc](https://crates.io/crates/imageproc) for rotation and
straightening.

## What it does

- Opens scanned PDFs, including pages that contain several photos/collages.
- Lets you drag any number of rectangular crops on each page.
- Refuses overlapping crops on the same page.
- Assigns every crop to a **buffer section**.
- Each buffer section has its own 90-degree rotation (`Rotate -90` / `Rotate +90`)
  and tilt/straighten adjustment (in 0.5-degree steps).
- Shows live thumbnails of the transformed crops in each buffer.
- Saves every selection as a high-resolution PNG in one output directory.
  Scans are rendered at **300 DPI** for export, matching the reference PDFs.

## Development environment

The repo is a Nix flake backed by [devenv](https://devenv.sh/), with direnv
auto-activation.

```sh
direnv allow
# or, without direnv:
nix develop --no-pure-eval
```

The shell provides Rust 1.100.0, `pkg-config`, Wayland/X11/Vulkan runtime
libraries, `cargo-watch`, and `direnv`. It also puts the dynamic Wayland/Vulkan
libraries on `LD_LIBRARY_PATH`, which GPUI and wgpu load at runtime.

## Run

```sh
cargo run --release -- ~/Pictures/p3.pdf
```

The PDF argument is optional; you can also use **Open PDF...** in the app.

Use `~` expansion in the shell, or pass an absolute path. The reference PDFs in
`~/Pictures` are single-page or multi-page Simple Scan files with photos placed
at arbitrary angles on a white page.

## Controls

1. Draw a crop by dragging on the page. It is added to the currently selected
   buffer.
2. Add or select a buffer on the left. Rotate and tilt controls there apply to
   every crop in that buffer.
3. Review the transformed thumbnails under **Selections in buffer**.
4. Choose an output directory (defaults to `~/Pictures/CropScan`), then press
   **Save all**.

Output filenames look like:

```text
buffer-1_page-001_crop-001.png
```

Existing files are never overwritten; a numeric suffix is added if needed.

## PDF/scan notes

- Rendering is done on a background thread, so page navigation stays responsive.
- Export renders only pages that contain crops; pages are rendered at
  `300 / 72` times their PDF point size.
- Crops are stored as page-normalised rectangles, so the page preview resolution
  does not affect export quality.
- Tilt fills newly exposed corners with white, matching the scanned page
  background.
- Password-protected PDFs are not supported by the current hayro release.

## Checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
