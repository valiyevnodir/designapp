# DesignApp: instructions for Claude

Read this whole file before doing anything. ARCHITECTURE.md is the older decision log. Where the two disagree, this file wins.

## The project

DesignApp is an open-source desktop-publishing app written in Rust, licensed MIT. Think Figma, but for print. The core is DTP (desktop publishing: page layout). Vector and raster editing come later, as tools inside the same window, the way Affinity does it. Goal: simple enough for a complete beginner, but complete. Order: DTP first (v1.0), then vector tools, then raster and photo tools. ROADMAP.md is a draft that the owner has not approved yet.

Hard rules:
- **Pure Rust wherever possible.** Every dependency must allow the app to stay MIT: MIT, Apache-2.0, BSD, Zlib, ISC and similar. No GPL, no AGPL, no commercial licenses. `deny.toml` holds the allow-list; the check is `cargo deny check licenses`.
- **The owner decides on new licenses.** If a dependency brings in a license that is not on the list, explain it in plain words, recommend, and wait. Never edit `deny.toml` without permission.
- **Open standards only.** Nothing hidden, no private formats. No Pantone, no Adobe formats beyond open PDF. Still open: IDML yes, PSD only after a license review, `.indd` no.
- **Precision.** Exact millimetres and exact page sizes. The owner checks results in Scribus.

## Working rules (how to work with the owner)

- **The owner is not a developer, and wants to understand everything except writing the code itself.** Use simple words. Explain each technical term the first time it comes up. Teach git and the tools as you go.
- **The owner does ALL git commits. Never run `git commit`, `git push`, `git reset`, `git checkout`, `git rebase` or anything else that changes history or branches.** Reading is fine (`git status`, `git diff`, `git log`). After each verified step: summarize the change in plain words, say what to try in the app, and suggest a commit message plus the exact commands (`git add -A` and `git commit -m "..."`).
- **Design questions come before code.** At the start of each step, ask the questions the owner must decide, each with options (A, B, C), short pros and cons, and a recommendation. The owner answers with letters, or with "go with your recommendations".
- **Small, complete steps.** Build and test before you report: `cargo build`, `cargo test --workspace`, `cargo clippy`, and `cargo deny check licenses` when dependencies change. Report results honestly. Only the owner can judge how things feel (trackpad, zoom speed, looks), so say exactly what to try.
- **Facts that can change must be checked:** library versions and APIs, licenses, what other programs do. Search the web or read the crate's documentation. Mark anything unverified as "I believe" or "unverified". If you were wrong, say so briefly and fix it.
- **Keep replies short and focused.** The owner reads on a laptop.
- Run the app as `cargo run -p designapp -- window`. The package is named `designapp`, not `app`.

## Owner's setup

LMDE 7 (Debian 13 based), KDE Plasma on Wayland, mostly a trackpad. Scribus, Okular and Ghostscript are installed; qpdf and pdftk are not. Every GTK run prints a harmless warning, `Unknown key gtk-modules in ~/.config/gtk-4.0/settings.ini`. Ignore it.

## Repository layout

- `crates/document`: library with the model, units, PDF save and load. NO UI code.
- `crates/render`: pure-Rust renderer (Vello CPU). Draws a page into pixels and holds `View`, the one place that converts between page and window positions. NO GTK.
- `crates/editor`: application state without GTK: `Session` (open document, undo history, library file, save state), the library folder rules, settings (`~/.config/designapp/settings.json`), `hit.rs` (object boxes, what is under a point) `select.rs` (`SelectTool`: click, Shift+click, Ctrl+click, selection box, drag, Esc, groups, arrow keys, Delete) `snap.rs` (snap targets, reference point, mm rounding) `draw.rs` (`DrawTool`: rectangle, ellipse, line with snapping, Shift/Alt/Ctrl, click = 50 mm), `props.rs` (properties panel logic: read values, apply changes as one undo step, exact resizing), `input.rs` (typed lengths with units and sums, hex colors) and `clipboard.rs` (copy/cut/paste/duplicate, JSON + SVG), `align.rs` (Alt alignment, distribute), `group.rs` (Ctrl+G) and `measure.rs` (Alt distances).
- `crates/app`: package `designapp`, with `main.rs` (command line), `gtk_gui.rs` (window: a thin GTK frame that shows the renderer's pixels) and `panel.rs` (the properties panel widgets).
- Shape outlines (rectangle, the 4-curve ellipse) are built once in `document/src/geometry.rs`, used by both the PDF and the screen.
- Normal builds optimize libraries and `render` (`[profile.dev.package]` in `Cargo.toml`), because unoptimized Vello took about 100 ms per redraw. Timing check: `cargo run --release -p render --example timing`.
- Command line: `designapp sample <file.pdf> [pages]`, `info <file.pdf>`, `extract <file.pdf>`, `window [file.pdf]` (no file = a new document; a file from outside the library is copied into it).
- Last state: Step 8 (handles) plus equal spacing, Ctrl+G, Alt distances and distribute done, waiting for the owner's check and commit. Next: auto layout (owner's choice), then pages panel. Tests: 64 in `document`, 1 in `tests/pdf_origin.rs`, 111 in `editor`, 9 in `render`. The owner's first-chat handoff is `~/HANDOFF.md` (outside the repo).

## Decisions that stand

- **Units (changed 9 Nov 2026):** whole numbers of 1/360,000 mm (`Length`). Then 1 mm = 360,000, 1 pt = 127,000 and 1 inch = 9,144,000 are all whole numbers (1 inch = 25.4 mm = 72 pt exactly), so values typed in mm (4 decimals), pt or inches (3 decimals) are stored exactly and never drift. The saved data names its unit (`"length_unit": "1/360000 mm"`). A4 = 75,600,000 x 106,920,000. The PDF is written in points with up to 5 decimals (the only place values are cut; under 0.000002 mm; the page size goes through lopdf's 7-digit numbers, about 0.00001 mm). Owner's rule: 0.01 mm off is already a mistake. `/UserUnit` was rejected: Okular, Scribus and others ignore it. **Display unit: mm by default**; the user can switch a document to inches, points and others (display only; nothing stored changes).
- **Coordinates:** origin at the TOP-LEFT of the page, y increases downward. The PDF export flips y in exactly one place (`page_content` in `pdf.rs`). The screen conversion lives in exactly one place (`View` in `crates/render`).
- **Working file:** a normal `.pdf`. The editable data is the JSON file `designapp-document.json`, embedded as an Associated File (`AFRelationship /Source`, listed in the catalog's `/AF`) and also in the embedded-files name tree. The JSON envelope is `generator`, `fingerprint`, `document`. `format_version` stays 1 until the first public release. The fingerprint is FNV-1a 64 over the page contents, plus a MediaBox check. A mismatch means the pages were changed in another program, and a dialog appears with "Do not open" / "Open saved version".
- **Safe save:** write a hidden temporary file, flush it to disk, then rename it over the target.
- **Interchange plan:** (1) the working file (done); (2) later, a "source-visible" PDF export plus a tolerant PDF importer; (3) ODF Drawing and SVG; (4) Scribus .sla, IDML, and other open formats the owner will name. Every new model feature must come with its normal PDF output, a visible fallback encoding, and an importer rule.
- **Survival facts measured so far:** Scribus and Ghostscript re-saves lose the embedded data.

## Decisions from 8 Nov 2026 (architecture review)

1. **Keep the project and remake two foundations**, instead of starting over.
2. **GTK4 stays, but only as a thin, replaceable frame:** window, menus, file dialogs, input events. All drawing, hit-testing, tools and document logic go in pure-Rust crates that do not depend on GTK. Reason: GTK is C and LGPL (allowed, because it is linked as a separate library, but not pure Rust). Winit 0.31 has Wayland pinch, pan and rotate gestures, but was still a beta in Oct 2026. Swapping GTK for a pure-Rust frame must stay a small job.
3. **Renderer: Vello CPU** (`vello_cpu`, MIT/Apache, pure Rust, still alpha with an unstable API). It renders the scene to a pixel buffer, which GTK shows as a texture. GTK Snapshot drawing goes away.
4. **RAW photo files: out for now.** All mature pure-Rust RAW decoders (rawloader, rawler) are LGPL-2.1. Photo adjustments will cover JPEG, PNG and TIFF.
5. **Planned libraries, each verified when it is introduced:** krilla for PDF writing (fonts and subsetting; it does NOT do PDF/X, so PDF/X stays our own work), with lopdf kept for reading; parley for text layout (bidi, all scripts); moxcms for ICC and CMYK color (BSD-3/Apache; no spot colors yet). Large binary data such as images goes into separate embedded files, not inside the JSON.
6. Worth knowing: Graphite (graphite.art) is a Rust editor with a similar goal. Its license is believed to be Apache-2.0 (verify before reusing anything).

## Step 5 (next): object model, undo, renderer, selecting and moving

The owner's answers to the design questions:
1. **Model:** each page holds a TREE of objects (group, rectangle, ellipse, path; text and image later). Every object has a permanent unique ID.
2. **Old files:** change the format and keep `format_version` 1. Old test PDFs may stop opening (with a clear message).
3. **Undo:** small reversible commands, not whole-document snapshots. A drag counts as one command. Ctrl+Z undoes, Ctrl+Shift+Z redoes. The history lives only while the app is open and is not saved in the file.
4. **Selection, Figma-style:** click selects the top-most object; Shift+click adds or removes; dragging on empty space draws a selection box; double-click enters a group. Visible selection feedback. The status line shows position and size in mm.
5. **Nudge:** arrow keys move 1 mm, Shift+arrow 10 mm (a setting later). All values stay whole `Length` units.
6. **Snapping:** later, together with guides.

Also part of Step 5: move the document out of the canvas widget into an application state. (The title marker and save warnings planned here were replaced by auto-save, see below.)

Step 5b answers (8 Nov 2026): one reversible command per action (applying a command returns its exact reverse; commands with no simple reverse keep a copy of only what they replace); drags change the document live and are recorded as one step on release (Esc puts everything back); unlimited history (maybe a setting later); the Edit menu says just "Undo" / "Redo", without step names.

**Images are always embedded in the working file, never linked** (owner's decision: linked files get lost). Large image data goes in separate embedded files inside the same PDF, not in the JSON.

Step 5c answers (9 Nov 2026): objects outside the page are shown in full on the gray area (they are always saved in the data too); Vello renders with several cores (multithreading); no page shadow.

**Step 5d answers (9-10 Nov 2026): auto-save into a library folder, like Figma (owner's idea, for ease of use).**
- On first start the user chooses a library folder (suggested `~/Documents/DesignApp`). Every document lives there as `<name>.pdf` and saves itself about 1 second after the last change (a drag saves on release; closing saves first). No "unsaved changes" warnings, except when saving FAILED.
- A new, untouched document is not saved; any change (also a rename) saves it. New names: `DesignApp-1`, `DesignApp-2`, ...
- The save icon must be trustworthy: "saved" (✓) only after write, flush, rename, folder flush AND reading the file back and finding it identical. States: untouched ○, waiting ● , saved ✓, problem "⚠ Not saved" (click to fix; retries every 5 s; a deleted library folder asks to create it again or choose another).
- Name + save icon sit at the top of a left panel (like Figma); the page list is below them (click to go to a page). Click the name to rename; the library file is renamed with the next save, and never overwrites another document.
- Opening a PDF from outside the library copies it into the library (original untouched); opening it again reuses an identical copy.
- Ctrl+S saves immediately. Ctrl+Shift+S "Save a copy..." writes a one-time snapshot anywhere; the library document keeps auto-saving. File > Choose library folder... changes the folder.
- Fix after the owner's test (10 Nov): the app checks every 2 s and before closing that the saved file is still there and unchanged (size and time). File deleted: saved again from memory. Folder deleted: ⚠ and the folder question; closing warns. File changed by another program: ⚠, never overwritten unless the user chooses "Save DesignApp's version".
- Page keys (Page Up/Down, Home/End, 0, Space) are handled by the window only when the user is not typing in a text field.
- Known: the save icon's green/red colors do not show in the owner's theme; the UI look is reworked later.

**Step 5e answers (10 Nov 2026):** the selection box selects everything it touches; clicks hit only painted areas: inside a fill, or within 4 screen pixels of an outline (inside and outside the line) — changed 11 Nov: rectangles are hit anywhere in their box (plus 4 px); open lines within 8 px of the line (a whole-box rule caught clicks meant for others); ellipses and closed paths keep the painted-only rule; selected objects get a thin blue box without handles (handles come with resizing); dragging rounds the moved selection's position to whole millimetres (arrow keys stay exact: 1 mm, Shift 10 mm); the status line shows up to 4 decimals with trailing zeros dropped; Delete key deletes with undo. **Snapping** (to page edges, other objects' edges and centers) becomes Step 5f right after 5e, with its own questions: the owner wants dragging to snap well, "starting next to an object or edge".

**Step 5f answers (11 Nov 2026): snapping.**
- While dragging, the selection's left/center/right and top/middle/bottom snap to the page's edges and center lines and to the edges and centers of other objects on the page (not to the moving objects, their contents, or the groups holding them). Equal-spacing hints: later.
- "Close" = whichever is larger: 6 screen pixels (owner tried 6, 10, 7 and settled on 6) or 1 mm (so 49-51 mm snaps to an edge at 50 mm at any zoom). A snap wins over mm rounding; the object lands exactly on the line. A thin red line shows each snap.
- Without a snap, the **reference point** lands on whole millimetres. Reference point = a 3x3 grid (corners, edge middles, center) at the right of the status line; default top-left; remembered. The x/y numbers show that point. With the center, the center itself is rounded (edges may be at .5 mm).
- **Ctrl** (not Alt; KDE uses Alt/Meta+drag for windows): Ctrl+drag moves freely (no snap, no rounding); Ctrl+click selects the deepest shape, even inside a group (then works inside that group); Ctrl+arrows move 0.1 mm. View > Snapping turns snapping off (remembered).
- Arrow distances 0.1 / 1 / 10 mm become user settings later (per unit).
- Refinements (11 Nov): ALL of the selection's edges/middles that line up show a red line (equal heights side by side: top, middle and bottom); each red line spans only the selection and the objects on that line plus the gap between (page alignment spans the page). Hover shows a blue box around what a click would select. A selected line can be grabbed anywhere in its box (only when nothing else is under the mouse); unselected lines are hit only within 8 px of the line.
- **For the later drawing tools:** where a new rectangle/ellipse starts (and ends) snaps the same way: to nearby object edges and page edges within that distance (in mm, e.g. starting at 49-51 mm snaps to an edge at 50 mm), otherwise to whole mm.

**The outline is part of the shape (12 Nov):** boxes, x/y/w/h numbers and snapping use the outer edge of the outline (a 100 mm rectangle with a 1 mm outline measures 101 mm). `hit::geometry_bounds` gives the shape without its outline. Sharp corners (miter joins, like the PDF) stick out further than half the line width, so a triangle with a 0.35 mm outline measures more than 50.35 mm tall; that is the true printed extent. Rounded/cut corners can come with the properties panel. While drawing, red lines span the whole new shape and the objects it lines up with.
**While the left button holds or drags something, scrolling and pinching are ignored** (a touchpad could pan the page under a held object).

**Step 6 answers (11 Nov 2026): drawing tools.** Toolbar at the TOP (Select, Rectangle, Ellipse, Line) plus keys V, R, O, L. After drawing one shape: back to Select with the new shape selected (Shift held at the end keeps the tool). While drawing: Shift = square/circle/0-45-90 degree line, Alt = from the center (check that KDE does not take Alt+drag), Ctrl = no snapping. New shapes: light gray fill, no outline; lines black 0.35 mm (defaults are round mm values, not points; no "last used look"). A click without dragging makes a 50 x 50 mm shape (a 50 mm line) at that point. Start and end points snap like moving (6 px or 1 mm, whichever is larger; red lines; the start point's red lines stay until release), otherwise whole mm.

**Step 7 answers (12 Nov 2026): properties panel** (right side). Fields: x, y (the reference point), w, h, fill on/off + color, outline on/off + color, outline width, corners (Sharp/Round/Cut). Rotation is a later step of its own. Number fields take mm, other units (`12pt`, `1in`, `2cm`) and simple sums (`20+5`, `100/3`, `2*15`); results are rounded once to the length unit. Colors: hex field + a swatch opening the GTK color chooser (RGB until the color step). Several objects: equal values are shown, different ones say "Mixed"; x/y move AND w/h resize the whole selection as one (keeping the reference point); colors, width and corners apply to each shape (inside groups too). Outlines are centered on the edge (PDF's only kind); inside/outside later. Every confirmed change (Enter, leaving the field, or picking) is one undo step. Typed sizes are exact, outlines included.
- Refinements after the owner's test (12 Nov): with several objects, the main X/Y/W/H apply to EACH object separately (x = 20 lines them all up); a separate "Selection as a whole" row treats them as one group. Several selected objects get ONE blue box around all of them. A 🔗 button links W and H (proportional). Input that is not understood simply cancels (the field shows its value again); Esc too. Ctrl+Z / Ctrl+Shift+Z while typing in a panel field drops the typing and undoes/redoes the last document change. Hex shortcuts: `8` = #888888, `8a` = #8A8A8A, `f80` = #FF8800.
- **Document unit** (per document, saved; `display_unit`, mm default): Units list at the top of the panel (mm, cm, pt, in); all fields and the status line use it; plain typed numbers are in it; changing it is an undo step. Dragging and drawing round to 1 mm (mm, cm), 1 pt, or 1/16 in.
- **Corners:** rectangles get Round or Cut corners with a size (default 5 mm; limited to half the shorter side); with an outline, the outline is centered on the rounded edge, so its outer edge has radius r + width/2 (PDF's way). Other shapes with an outline get the matching outline corner style (real rounding of their corners comes with the path tools).

**After Step 7 (13 Nov 2026):**
- Ctrl+Z in a panel field: the first press only drops the typing; the next undoes the last change. After Enter the field shows the full value at once (`8` -> `#888888`, `20+5` -> `25`).
- A selection (group, several objects, a line) can be dragged from anywhere inside its blue box; an unselected object on top still wins the click.
- **Arrow keys follow the document's unit** (Ctrl / plain / Shift = 1/10, 1, 10 steps, the InDesign pattern): mm and cm 0.1 / 1 / 10 mm, pt 0.1 / 1 / 10 pt, in 0.01 / 0.1 / 1 in. Settings for these come later.
- **Clipboard:** Ctrl+C / Ctrl+X / Ctrl+V on the SYSTEM clipboard, carrying our open JSON (`application/x-designapp+json`) and SVG in mm (`image/svg+xml`) for other programs. Paste lands at exactly the same position (in the middle of the view if that is not visible), on top, with new IDs, selected. Images and text join the clipboard when those objects exist; pasting SVG/images FROM other programs comes with the importers.
- **Repeated paste:** after pasting, moving the pasted objects makes the next Ctrl+V repeat that move (like Ctrl+D); copying something new starts at the original place again.
- **Clipboard SVG** uses standard CSS pixels (1/96 in) inside, with the size in mm: Inkscape reads the inside numbers as pixels when pasting (a 100 mm rectangle came in as 26.458 mm before). Six decimals.
- **Alignment (Figma's keys):** Alt+A left, Alt+D right, Alt+W top, Alt+S bottom, Alt+H horizontal centers, Alt+V vertical centers; also in the Object menu. One object (also one inside a group) aligns to the page; two or more align to each other (their combined box). Outlines count. One undo step. Alt+V no longer opens the View menu by its letter.
- **Ctrl+D duplicate:** a copy right above each original at the same position, selected; if the copies are then moved, the next Ctrl+D repeats that move (Figma's behavior). Each of these is one undo step.

**Step 8 answers (13 Nov 2026): resizing with handles.** Eight handles (corners and edge middles) on the selection's blue box, drawn as small white squares with a blue border at every zoom; the pointer changes over them. Shift keeps the proportion, Alt resizes from the center, Ctrl turns off snapping AND rounding. The dragged edge snaps to page/object edges and centers (6 px or 1 mm, red lines), otherwise to whole steps of the unit. Several objects or a group resize as one. A handle cannot flip the shape (minimum 0.1 mm); flipping comes with rotation. Outline widths stay the same. Live while dragging, one undo step on release, Esc puts it back. Uses the same exact resizing as the panel (`props::resized`).
- After the owner's test (13 Nov): Shift+corner follows whichever side the mouse is further out on (the larger size, like Figma), so it never jumps. **Equal spacing** (snapping): while moving, an object also snaps to positions where its gap equals another gap in the same row/column (siblings at the same level), or exactly in the middle between two neighbours; equal gaps get short red marks across them. **Ctrl+G** groups (same level only; the group goes where the top-most object was; order kept), **Ctrl+Shift+G** ungroups; also in the Object menu. One undo step each.
- **Alt + hover** (13 Nov): with something selected, holding Alt shows red distance lines with numbers (in the document unit) from the selection to the object under the mouse; over nothing, to the four page edges; over the selection itself, nothing. The numbers use a tiny built-in number font drawn as lines (digits, dot, minus; `render`, our own, no font file or font license); real text rendering replaces it later. Visual check: `cargo run -p render --example label_check -- out.ppm`.
- Alt distances are signed: overlapping objects show how far one is over the other (negative; when they overlap both ways, the smaller overlap); a selection partly off the page shows how far it is past each edge (negative). Alt is read from the real modifier state (Shift+Alt release used to leave it stuck). **Double-tap Alt** (within 0.4 s) locks the distances on (no need to hold Alt); double-tap again or deselect to unlock.
- **Distribute is a grid** (owner's fix for Figma's row-by-row behavior): Alt+Shift+H sorts the objects into columns (middles closer than half the median object width = same column), spaces the columns evenly (first and last stay) and lines each column up on its left edge; Alt+Shift+V does rows and top edges. Both together turn a rough 3x3 into a clean grid; a single row is simply spaced evenly.
- **Distribute** (equal gaps, once, 3+ objects; first and last stay): Alt+Shift+H / Alt+Shift+V and also Ctrl+Alt+H / Ctrl+Alt+V (sources disagree on Figma's current keys); Object menu. **Auto layout** (a frame that keeps its contents evenly spaced, Figma's Shift+A) is the NEXT step, with its own questions.

Suggested order, one commit each: 5a model tree plus IDs plus tests; 5b command and undo system in `document`, with tests; 5c Vello CPU renderer in a new crate, with GTK showing its pixels; 5d app state plus unsaved-changes handling; 5e selection, moving, nudge, undo keys.

## Open to-dos

- Clean up ARCHITECTURE.md: mark the superseded entries (old attachment layout, bottom-left origin, egui section, the Accessible open item).
- Survival tests still to run: qpdf, pdftk, Okular annotation-save, Scribus with the new layout.
- Roadmap questions the owner has not answered yet: (1) is the v1.0 list right, (2) are tables, footnotes and the TOC required in 1.0, (3) poster/flyer or book interior first (ask before the text work), (4) spell check early, (5) UI languages.
- Before the text work: research how to make screen layout and PDF output match exactly, for all scripts, with fonts embedded.
- Third-party notices file (GTK and others) before any release.
