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

## Step 4.2: editable data as a standard Associated File, change detection (supersedes the Step 2 attachment details)

- **Where:** the editable data is an embedded file `designapp-document.json` (MIME `application/json`), declared as an Associated File with `AFRelationship /Source` in the catalog's `/AF` list (the PDF 2.0 / PDF/A-3 mechanism for "the source of this PDF"), and also listed in the normal embedded-files name tree so any viewer shows it. Nothing is hidden: the project is open and uses standards, not private keys. (A /PieceInfo variant was considered and rejected: it is private by definition.)
- **Envelope:** the JSON has `generator`, `fingerprint` and `document` (the model, with its own `format_version`).
- **Fingerprint:** FNV-1a 64 (`fnv1a64:`) over the drawing instructions of all pages after collapsing whitespace. The loader recomputes it from the PDF's actual pages and also compares page sizes (MediaBox, inheritance followed, tolerance 0.01 pt). Mismatch = "changed outside". Detection only, not security. Strict: a tool that rewrites numbers or reorders instructions triggers the warning even if nothing visible changed; the survival test shows how often.
- **Changed outside:** the window asks first (Cancel is the default; "Open DesignApp version" discards the outside edits). Once PDF import exists the choice becomes "import the PDF as it is now". The command line prints a warning.
- **Honest limits:** no placement survives programs that rebuild the PDF (verified: Scribus drops it). Optimizers can strip embedded files and other private data. Which programs keep it is measured in the table below.
- **Working file vs export:** the working PDF is the master file; a separate print export (PDF/X, planned) carries no editable data. File extension stays plain `.pdf`.
- **Format version:** stays 1 until the first public release. PDFs made before Step 4.2 no longer open (regenerate).
- **Tools:** `designapp extract <file.pdf>` prints the JSON. `cargo run -p document --example tamper -- in.pdf out.pdf` simulates another program that keeps our data but changes a page.
- **Also resolved:** the canvas widget declares the GTK `Accessible` interface (needed once the `v4_10` feature is on).
- **Open items:** the error dialog uses GTK's own look (GNOME-style on KDE); colors are RGB only until the color work.

## Interchange layers (plan, agreed with the owner)

1. **Working file (now):** PDF + exact data as Associated File + fingerprint.
2. **Source-visible PDF export (later, built together with the PDF importer):** an optional export where everything normally hidden is visible and labeled (masters as labeled pages, guides on a non-printing layer, swatch and style sample pages, and so on) so other programs can open and edit it as ordinary PDF content. DesignApp's tolerant importer recognizes the conventions and rebuilds objects (merging text lines into paragraphs by position). Naming idea: `name-source.pdf`, distinct from the print PDF.
3. **Structured exports (after an experiment):** ODF Drawing (ISO standard; masters, styles, layers as structure) and SVG, for programs that read them.
4. **Other open formats (later):** Scribus `.sla`, IDML (open spec; roadmap v1.x), and other open-source art/craft formats to be named by the owner. Each is judged on spec openness and license before it is listed.

**Rule for the model:** every feature added to the model (guides, masters, styles, text frames...) must come with (a) its normal PDF output, (b) its fallback visible encoding for layer 2, and (c) the importer rule, decided when the feature is added.

**Experiment planned before text and master pages:** write small test files (PDF with shapes, text lines, a guide layer and labeled pages; SVG with layers; flat ODF drawing with a master page) and record what Scribus, Inkscape and LibreOffice Draw make of them.

**Facts gathered so far:** Affinity's PDF import is one-way and offers editability-versus-fidelity and line-grouping options; LibreOffice Draw imports PDF text runs as separate text boxes; Scribus can open and import ODG, and supports SVG layers when opening; one unverified source says Scribus imports a single PDF page at a time.

### Survival table (which programs keep the embedded data)

| Program / action | Data kept? |
|---|---|
| Scribus: open and export as PDF | No (verified) |
| Ghostscript 10.05.1: pdfwrite re-write | No (verified) |

Note: the Scribus row was measured with the earlier attachment layout (before Step 4.2); to be repeated with the Associated File layout. Not yet tested: qpdf, pdftk, Okular annotations.

## Step 4.3: page navigation

- The window shows one page at a time. The canvas remembers the page number (counting from 0); opening or creating a document goes back to page 1; changing page fits the new page to the window (zoom resets, because pages can differ in size).
- **Keys and menu:** Page Up / Page Down (previous / next page), Home / End (first / last page), `Ctrl+0` or `0` (fit page). The View menu has the same items. The status line shows "page N of M".
- **Testing:** `designapp sample <file.pdf> <pages>` writes a document of 1 to 500 A4 pages whose blue rectangle sits lower on each page.
- **Later:** a pages panel (add, delete, reorder, duplicate), per-page zoom memory, and "go to page" are not built yet. The page number lives inside the canvas for now; selection and undo (next step) will move it into proper app state.

## Step 5a: object tree with permanent IDs

- **Model:** a page holds a list of objects, back to front (last = on top). An object is a `Group` (with children), `Rect`, `Ellipse` (the ellipse inside its box) or `Path` (move / line / cubic curve / close). Every object has an optional `name`.
- **IDs:** whole numbers from one counter per document (`next_id`), shared by pages and objects, never reused. Page numbers shown to the user come from the page's position, never from its ID. Loading refuses ID 0, duplicate IDs, and IDs at or above `next_id`.
- **Positions:** every shape stores page positions, also inside groups. Groups have no position of their own; rotation will need an extra field later.
- **Style:** optional fill and optional stroke (color + width). RGB until the color work.
- **PDF output:** groups are written as their children; ellipses as four Bézier curves (standard kappa 0.5523, error below 0.03 %), control points rounded to whole length units.
- **Old files:** files without `next_id` get a clear "older development version" message. `format_version` stays 1.
- **Screen:** until the Vello renderer (5c), the window draws only filled rectangles (also inside groups).
- **Interchange rule (proposal, to confirm when the source-visible export is built):** shapes are already visible in the PDF. Groups need a visible encoding, probably marked content tagged with the group's name. The importer turns paths into paths, recognizes a 4-curve ellipse as an ellipse, and recognizes `re` as a rectangle.

## Step 5b: commands and undo history

- **Commands** (`edit.rs`): `Move` (a list of objects by a distance; an object whose group is also listed moves once), `Insert` (an object into a page or group at a stacking position), `Delete`. Applying a command returns its exact reverse, so undo and redo are the same operation. A command that cannot be applied changes nothing and returns an error.
- **History** (`history.rs`): undo and redo lists, unlimited, kept only while the app is open. `record_done` records a change that was already made live (a drag). A saved point follows undo/redo: undoing back to the saved state counts as unchanged.
- **Test rule:** every command passes `assert_reversible`: apply, undo, redo must give exactly the documents before and after.
- **Precision note:** distances in mm are rounded to whole units, so ten moves of 0.5 mm (10 × 1417) are not exactly one move of 5 mm (14173). A drag must record the distance actually moved; nudging needs a decision in 5e.
- **Not yet:** page commands (add, remove, resize) and style changes come when a feature needs them.

## Units changed to 1/360,000 mm (supersedes "1/1000 PDF point")

- **Why:** 1 mm is 2834.6457… thousandths of a point, so every mm value was rounded (up to 0.00018 mm), and repeated moves added up (100 nudges of 1 mm = 0.0125 mm off). The owner's rule: 0.01 mm off is a mistake.
- **New scale:** 1 mm = 360,000, 1 pt = 127,000, 1 inch = 9,144,000 (all whole, because 1 inch = 25.4 mm = 72 pt exactly). Values typed in mm (4 decimals), pt or inches (3 decimals) are exact; sums never drift. Same idea as Microsoft Office's EMU (36,000 per mm), 10 times finer so 0.001 pt is exact too.
- **Saved data** names its unit: `"length_unit": "1/360000 mm"`. Files without it (made before this change) get the "older development version" message instead of opening at the wrong size.
- **PDF output:** points with up to 5 decimals, computed with whole numbers (at most 0.000005 pt = 0.0000018 mm off). MediaBox goes through lopdf's 32-bit reals (about 7 digits): A4 is written as 595.2756 x 841.8898, at most about 0.000013 mm off.
- **Compared:** Scribus stores points as 64-bit floating-point numbers (doubles); DXF (CAD) stores coordinates as doubles. Doubles were option C: precise enough, but +d then -d may not return the exact same number, which complicates undo and change detection.
- **Rejected:** PDF `/UserUnit`. Okular, Scribus, Firefox, Chromium and Inkscape are reported to ignore it (Launchpad bug 1943366), and 1 mm in points has endless decimals anyway.
- **Display unit:** mm by default; inches, points and others selectable later. Display only.

## Step 5c: Vello CPU renderer

- **New crate `crates/render`** (no GTK): `Renderer::render(page, view, pixel_factor, width, height)` returns premultiplied RGBA pixels; the GTK canvas wraps them in a `gdk::MemoryTexture`. GTK Snapshot drawing is gone.
- **`View`** (scale in window pixels per point, page top-left position) replaces `PageView` and is the one place for page-to-window conversion, both ways. On high-resolution or fractionally scaled screens the picture is drawn at the real pixel count (GTK surface scale, gtk4 feature `v4_12`).
- **Shared geometry** (`document/src/geometry.rs`): rectangle and ellipse outlines are built once for PDF and screen. Outlines use PDF defaults (miter joins, miter limit 10, butt caps); fill uses the nonzero rule, like PDF's `f`.
- **Owner's choices:** objects off the page are drawn in full on the gray; Vello uses several cores (feature `multithreading`, Vello's default thread count); no page shadow.
- **Libraries:** vello_cpu 0.3.0 with features std, u8_pipeline, multithreading (text and PNG off). It brought 20 crates, all MIT, Apache-2.0 or Zlib.
- **Speed:** A4 sample plus 300 rectangles: about 1 ms per redraw at 2400 x 1600 pixels (12-core machine). Unoptimized builds took about 100 ms, so normal builds now optimize libraries and `render`.

## Step 5d: library folder and auto-save (replaces the planned title marker and save warnings)

- **Owner's idea:** like Figma, but local. Documents live in a library folder the user chooses on first start; every change is saved automatically. No save warnings unless saving fails.
- **Crate `crates/editor`** (no GTK): `Session` holds the document, undo history, name, library file and `SaveState` (Untouched, Pending, Saved, Failed with a reason). `library.rs` names files (`DesignApp-N`, `name 2`), checks names. `settings.rs` keeps the library folder in `$XDG_CONFIG_HOME/designapp/settings.json` (usually `~/.config/designapp/`).
- **Trust rule:** `Saved` is set only after the safe save (temp file, flush, rename, folder flush, which is new in this step) and after reading the file back and finding the same document with unchanged pages. Otherwise `Failed`, retried every 5 seconds.
- **Timing:** saves 1 second after the last change; Ctrl+S saves now; closing saves first and warns only if that fails.
- **Renaming:** the new file is written and confirmed first, then the old one is removed. A name already used by another file is refused; a different file is never overwritten.
- **Opening:** files in the library are edited in place; files from elsewhere are copied in (original untouched; an identical existing copy is reused). "Changed in another program" still asks first.
- **Save a copy (Ctrl+Shift+S):** a one-time snapshot anywhere.
- **Window:** left panel with the name (click to rename), the save icon (click when there is a problem), and a page list. The `window` command without a file starts a new document (the built-in sample is still available with `designapp sample`).

## Step 5e: selecting and moving

- **`editor::hit`:** exact outer boxes (curves use their true extremes, not control points; outlines not included, like Figma's numbers); hit-testing only where painted: inside a fill (nonzero rule) or within 4 window pixels plus half the outline width of the outline, on both sides. Uses kurbo (already in the project through Vello).
- **`editor::select::SelectTool`:** click picks the top-most object at the current level (inside an entered group, or the page); Shift+click toggles; dragging on empty space draws a selection box that selects everything it touches (outer boxes); dragging an object moves the selection live so its top-left corner lands on whole millimetres; release records one undo step; Esc puts a drag back, otherwise leaves the group (selecting it) or clears the selection. A click becomes a drag after 3 window pixels.
- **Commands:** new `Command::Batch` (several commands as one undo step; if one fails, the rest is undone). Delete uses it.
- **Keys** (not while typing): arrows 1 mm, Shift+arrows 10 mm (exact), Delete/Backspace, Esc, Ctrl+Z, Ctrl+Shift+Z. The Edit menu has Undo, Redo, Delete.
- **Renderer:** `Overlay` draws the blue selection boxes and the selection area, snapped to whole pixels so 1-pixel lines are crisp.
- **Status line:** the selection's x, y, width and height in mm, up to 4 decimals, trailing zeros dropped.
- **Saving:** a drag marks the document changed at once (the icon leaves ✓) and saves on release.

## Step 5f: snapping and the reference point

- **`editor::snap`:** snap targets are the page's edges and center lines and every other object's edges and centers (any depth), except the moving objects, their contents, and groups that contain them (worked out once per drag). `move_along` per axis: Ctrl = exactly the mouse distance; else the closest target within the snap distance lines up exactly with the selection's low edge, middle or high edge; else the reference point lands on whole mm.
- **Snap distance:** max(6 window pixels, 1 mm), so it works at every zoom and for "near 50 mm" cases.
- **Reference point** (`RefPoint`, 9 positions): the status line's x/y and the mm rounding use it. Middles are exact to half a length unit.
- **Ctrl:** Ctrl+drag free move, Ctrl+click deepest shape (scope becomes its group), Ctrl+arrows 0.1 mm. Alt is avoided because KDE uses Alt/Meta+drag to move windows (believed; not checked).
- **Settings** gain `snapping` and `reference_point` (older settings files get the defaults). View > Snapping is a remembered check box.
- **Renderer:** red snap lines across the view, 1 pixel, snapped to whole pixels.
- **Delete** skips objects that lie inside another selected object (they go with it).

## Step 6: drawing tools

- **Toolbar** under the menu bar: Select, Rectangle, Ellipse, Line (keys V, R, O, L when not typing). The canvas cursor is a crosshair while a drawing tool is chosen. Esc stops a drawing; Esc again goes back to Select.
- **`editor::draw::DrawTool`:** start and end points snap like moving (`snap::snap_point`: closest page/object line within 7 px or 1 mm, else whole mm; red lines through the point and the objects on that line). Shift = square/circle, lines at 0/45/90 degrees (45 degrees stays exact: equal whole-unit distances); Alt = from the center; Ctrl = no snapping. Zero-size drags make nothing.
- **While dragging** the shape is only a preview (`render::Overlay::preview`), so the document and the save icon do not change until release. Release inserts it at the top of the page as one undo step (`Command::Insert`), then switches back to Select with the new shape selected (Shift held on release keeps the tool).
- **New shapes:** light gray fill (217, 217, 217), no outline; lines black, 1 pt. A click without dragging makes a 100 x 100 mm shape with its top-left at the point (a 100 mm line to the right).
- **Status line** shows the new shape's x, y, w, h while drawing.
- **Open check:** Alt+drag may be taken by KDE to move the window (to be tested by the owner).

## Step 7: properties panel

- **Panel** (`app/src/panel.rs`, right side, 230 px): title (Rectangle, Ellipse, Line, Shape, Group, N objects, Nothing selected); X, Y, W, H; Fill (check box, color button, hex); Outline (check box, color button, hex), Width (mm), Corners (Sharp, Round, Cut). Enter or leaving a field applies it; Esc puts the shown value back; clicking the page finishes typing. A wrong entry turns red with the reason on hover.
- **`editor::input`:** lengths with units (mm, cm, pt, in; plain = mm), `+ - * /`, brackets, comma as decimal mark; one rounding at the end. Hex colors `#RRGGBB`, `RRGGBB`, `#RGB`.
- **`editor::props`:** `read` gives the selection's values (`Shared::Mixed` when shapes differ); `apply` makes one undo step: x/y = `Move`; w/h = `Replace` of every selected object with a scaled copy around the reference point. The outer size (outlines included) is corrected until exact (sharp corners change with the shape), then everything is shifted so the reference point stays. A single rectangle or ellipse gets exactly the typed size.
- **New command `Replace`:** an edited copy takes the original's place; it must hold the same IDs inside; the reverse holds the old copy.
- **Model:** `Stroke.join` (`Sharp` default, `Round`, `Cut`); older data without it reads as Sharp. PDF: `1 j` / `2 j` only when not sharp (PDF's default), so earlier pages stay byte-identical. Screen and measurements use the same corner style. Interchange: it is ordinary visible PDF; an importer reads the `j` operator.
- **Defaults:** a newly added outline is 0.35 mm black.
