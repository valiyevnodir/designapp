- File extension: plain .pdf for the working file (valid PDF with embedded editable data, recognized by the app via the embedded data). A custom extension may be added later as an optional setting.

## Step 2: document model and PDF save/load

Decisions (Step 2):
- **Editable data location:** embedded file attachment inside the PDF, named `designapp-document.json`. Standard PDF feature; any PDF tool can extract it. Known risk: tools that "optimize" PDFs may strip attachments.
- **Embedded data format:** JSON (serde). Human-readable, easy to debug. The data carries a `format_version` (currently 1). Files from a newer version are refused with a clear message.
- **PDF library:** lopdf (reads and writes). It pulls in many dependencies (e.g. chrono). Revisit only if compile time becomes a problem.
- **Measurements:** whole numbers of 1/1000 PDF point (`Length` type, no rounding drift). Display units (mm, inch, pt) are a UI setting and never change stored data.
- **Model scope:** documents have pages, pages have objects. Only a rectangle object exists so far. Text comes in a later step.
- **Coordinates:** origin at the top-left of the page, y increases downward (like Scribus and most design apps). Changed in Step 3.5 from the original bottom-left choice. The PDF export flips y in one place (`pdf.rs`), because PDF itself measures from the bottom-left.
- **Code structure:** `crates/document` is a library with no UI code (model, PDF save, load, file access). `crates/app` uses it.
- **Safe saving:** write to a hidden temporary file next to the target, flush to disk, then rename over the target. A failed save never damages the existing file.
- **Opening non-app PDFs:** refused with a clear message for now. Importing ordinary PDFs is a possible later feature.

Notes:
- The package in `crates/app` is named `designapp` (not `app`). Use `cargo run -p designapp -- ...`.
- Licenses allowed in `deny.toml`: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, Unicode-3.0. Check with `cargo deny check licenses` after adding any library.
- Command line (temporary, until the UI exists): `designapp sample <file.pdf>` and `designapp info <file.pdf>`.

## Step 3: first window (decisions)

- **GUI library:** egui via eframe. Chosen for the fastest path to a visible canvas. The model and file code live in `crates/document`, so the UI can be replaced later without touching saved files.
- **Step 3 scope:** read-only window that shows the page and its rectangle. No editing yet.
- **Screen drawing:** the window draws the model directly (not a rendered PDF), so zoom is instant and always sharp. Geometry is identical to the PDF because both use the same integer `Length` values. Differences can appear later in text smoothing, font substitution, color conversion and transparency.
- **Zoom and pan:** mouse-wheel zoom and drag to pan, from the start, so exact sizes can be inspected.
- **Rejected for now:** showing the exported PDF rendered by a PDF renderer (slow, awkward for editing). Possible future idea: an optional "exact view" mode that renders the exported PDF with hayro (pure Rust, MIT/Apache per its docs) and/or a comparison tool that flags differences between the screen and the PDF. Not a commitment.
- **Avoid:** MuPDF (AGPL, incompatible with MIT). `zenpdf` (commercial license).

## Step 3.5 notes (supersede earlier entries where they differ)

- **Coordinates:** the model's origin is the top-left corner of the page, y increases downward (like Scribus and most design apps). This replaces the Step 2 choice of bottom-left. The PDF export flips y in one place (`pdf.rs`), because PDF itself measures from the bottom-left. The screen conversion is in one place too (`PageView` in `gui.rs`).
- **Window controls:** two-finger drag or mouse wheel pans; Ctrl + wheel / Ctrl + two-finger drag zooms; middle-drag or Space + left-drag pans; key `0` fits the page. A status line shows the mouse position in mm and the zoom.
- **Requirement:** trackpad pinch-to-zoom must work on KDE (the main developer's system). Currently only the Ctrl fallback arrives; being investigated (depends on whether eframe's windowing layer, winit, delivers pinch events on Linux).
- **Idea, not a commitment:** an optional "exact view" that renders the exported PDF (for example with hayro) to compare with the on-screen drawing.

## Step 3.5 notes (supersede earlier entries where they differ)

- **Coordinates:** the model's origin is the top-left corner of the page, y increases downward (like Scribus and most design apps). This replaces the Step 2 choice of bottom-left. The PDF export flips y in one place (`pdf.rs`), because PDF itself measures from the bottom-left. The screen conversion is in one place too (`PageView` in `gui.rs`).
- **Window controls:** two-finger drag or mouse wheel pans; Ctrl + wheel / Ctrl + two-finger drag zooms; middle-drag or Space + left-drag pans; key `0` fits the page. A status line shows the mouse position in mm and the zoom.
- **Requirement:** trackpad pinch-to-zoom must work on KDE (the main developer's system). Currently only the Ctrl fallback arrives; being investigated (depends on whether eframe's windowing layer, winit, delivers pinch events on Linux).
- **Idea, not a commitment:** an optional "exact view" that renders the exported PDF (for example with hayro) to compare with the on-screen drawing.

## Step 3.6: GUI toolkit changed from egui to GTK4

- **Why:** trackpad pinch-to-zoom is a must-have (KDE Plasma on Wayland). Wayland pinch support was added to winit in 0.31.0-beta.1; eframe/egui still uses winit 0.30.x, and its winit 0.31 migration was only in draft when checked (Oct 2026). Iced and Slint are also winit-based by default.
- **Test:** a minimal GTK4 window (gtk4-rs `GestureZoom` and scroll controller) received both pinch and two-finger scroll on KDE Wayland (LMDE 7).
- **Decision:** GTK4 through `gtk4-rs` (MIT bindings), drawing with GTK's Snapshot API in a custom widget. Qt via cxx-qt was rejected for now: no QWidgets bindings (would need QML/C++), and Qt's LGPL/GPL licensing needs a careful review for an MIT project.
- **Consequences:** GTK is a system library (LGPL, believed; not yet verified) that `cargo deny` cannot see; list it in the future third-party notices. Packaging on Windows and macOS must bundle GTK. On KDE the look is GTK-style, not native Qt.
- **egui:** to be removed in Step 3.8 (eframe dependency, its font license exceptions in `deny.toml`, `gui.rs`). History keeps it.
- **Pinch semantics:** GTK reports a scale relative to the start of each gesture (1.0 at start). The app must apply only the change between consecutive values.

## Step 3.8: egui removed, GTK4 window is the viewer

- **Removed:** eframe/egui, `gui.rs`, and the font license exceptions in `deny.toml` (they existed only for egui's bundled fonts).
- **Command line:** `designapp window [file.pdf]` opens the GTK window (the sample document if no file is given). `sample` and `info` are unchanged.
- **Final window controls** (supersede the Step 3.5 list): pinch zooms around the point between the fingers; two-finger drag or mouse wheel pans; Ctrl + two-finger drag or Ctrl + wheel zooms; middle-drag or Space + left-drag pans; key `0` fits the page. The status line shows the mouse position in mm (origin top-left) and the zoom percentage.
- **Tuning:** speeds are named constants at the top of `crates/app/src/gtk_gui.rs` (`PINCH_SPEED`, `TOUCHPAD_PAN_SPEED`, `WHEEL_PAN_STEP`, `TOUCHPAD_ZOOM_SPEED`, `WHEEL_ZOOM_STEP`).
- **Open items:**
  - The canvas widget does not declare the GTK `Accessible` interface (the name was not found in this gtk4-rs version); screen-reader support needs a closer look later.
  - The look is GTK-style on KDE, not native Qt.
  - GTK itself is a system library, not covered by `cargo deny`. Add it to the future third-party notices file.
  - Packaging on Windows and macOS must bundle GTK.
  - Trackpad direction and speed were tuned by feel on one system (KDE Wayland, LMDE 7); other platforms may need different values.
