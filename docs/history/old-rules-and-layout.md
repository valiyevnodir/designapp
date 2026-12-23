<!-- Moved word for word out of CLAUDE.md on 23 Dec 2026. A record: later entries win over earlier ones. -->

# DesignApp: instructions for Claude

Read this whole file before doing anything. ARCHITECTURE.md is the older decision log. Where the two disagree, this file wins.

## The project

DesignApp is an open-source desktop-publishing app written in Rust, licensed MIT. Think Figma, but for print. The core is DTP (desktop publishing: page layout). Vector and raster editing come later, as tools inside the same window, the way Affinity does it. Goal: simple enough for a complete beginner, but complete. Order: DTP first (v1.0), then vector tools, then raster and photo tools. ROADMAP.md is a draft that the owner has not approved yet.

Hard rules:
- **Pure Rust wherever possible.** Every dependency must allow the app to stay MIT: MIT, Apache-2.0, BSD, Zlib, ISC and similar. No GPL, no AGPL, no commercial licenses. `deny.toml` holds the allow-list; the check is `cargo deny check licenses`.
- **The owner decides on new licenses.** If a dependency brings in a license that is not on the list, explain it in plain words, recommend, and wait. Never edit `deny.toml` without permission.
- **Legally usable formats (owner's rule, corrected 20 Nov 2026):** the test is "can we legally add this": open source and allowed in MIT software. Formats from other apps (Adobe .ai, .psd, .indd, EPS, Affinity .af, ArtCraft's formats, ...) are WELCOME whenever a legal reader exists (an MIT/Apache/BSD-compatible library, or a published or legally reverse-engineered description we may implement ourselves); check each one before adding. Our own working files stay open and documented. Pantone (licensed color names) stays out.
- **Precision.** Exact millimetres and exact page sizes. The owner checks results in Scribus.

## Working rules (how to work with the owner)

- **The owner is not a developer, and wants to understand everything except writing the code itself.** Use simple words. Explain each technical term the first time it comes up. Teach git and the tools as you go.
- **The owner does ALL git commits. Never run `git commit`, `git push`, `git reset`, `git checkout`, `git rebase` or anything else that changes history or branches.** Reading is fine (`git status`, `git diff`, `git log`). After each verified step: summarize the change in plain words, say what to try in the app, and suggest a commit message plus the exact commands (`git add -A` and `git commit -m "..."`).
- **Design questions come before code.** At the start of each step, ask the questions the owner must decide, each with options (A, B, C), short pros and cons, and a recommendation. The owner answers with letters, or with "go with your recommendations".
- **Small, complete steps.** Build and test before you report: `cargo build`, `cargo test --workspace`, `cargo clippy`, and `cargo deny check licenses` when dependencies change. Report results honestly. Only the owner can judge how things feel (trackpad, zoom speed, looks), so say exactly what to try.
- **Facts that can change must be checked:** library versions and APIs, licenses, what other programs do. Search the web or read the crate's documentation. Mark anything unverified as "I believe" or "unverified". If you were wrong, say so briefly and fix it.
- **Keep replies short and focused.** The owner reads on a laptop.
- **After the owner answers a step's questions, report ONLY what to check** (owner, 29 Nov): no restating the plan or what was built; mention problems, deviations or new questions only when there are some.
- Run the app as `cargo run -p designapp -- ~/Documents/something/"pages4 102.pdf"` (~/pages4.pdf no longer exists; no file = a new document; `designapp window [file]` still works). The package is named `designapp`; its folder is `crates/app`.
- **Reply habits the owner relies on:** put "Run once:" above every command block and "Answer in chat:" above every question; every report ends with the window command (`cargo run -p designapp -- ~/Documents/something/"pages4 102.pdf"`), what to try, and the commit command (`git add -A && git commit -m "..."`). The owner runs commands with the Run button; old blocks may be re-run by accident, so check `git status` / `git log` when outputs look odd.

## Owner's setup

LMDE 7 (Debian 13 based), KDE Plasma on Wayland, mostly a trackpad. Scribus, Okular and Ghostscript are installed; qpdf and pdftk are not. Every GTK run prints a harmless warning, `Unknown key gtk-modules in ~/.config/gtk-4.0/settings.ini`. Ignore it.

## Repository layout

- `crates/document`: library with the model, units, PDF save and load, box measuring (`bounds.rs`), margins/columns/rows/bleed per page (`aids.rs`), the auto layout engine (`layout.rs`) and spreads (`pages.rs`: which pages pair up, partner offsets, blank/duplicate page). NO UI code.
- `crates/render`: pure-Rust renderer (Vello CPU). Draws all pages into pixels (`render_document`; pages placed by `document::pages::canvas_positions`) and holds `View`, the one place that converts between canvas/page and window positions. The window keeps ONE canvas view; tools get the current page's view (`View::shifted`). NO GTK.
- `crates/editor`: application state without GTK: `Session` (open document, undo history, library file, save state), the library folder rules, settings (`~/.config/designapp/settings.json`), `hit.rs` (object boxes, what is under a point) `select.rs` (`SelectTool`: click, Shift+click, Ctrl+click, selection box, drag, Esc, groups, arrow keys, Delete) `snap.rs` (snap targets, reference point, mm rounding) `draw.rs` (`DrawTool`: rectangle, ellipse, line with snapping, Shift/Alt/Ctrl, click = 50 mm), `props.rs` (properties panel logic: read values, apply changes as one undo step, exact resizing), `input.rs` (typed lengths with units and sums, hex colors) and `clipboard.rs` (copy/cut/paste/duplicate, JSON + SVG), `align.rs` (Alt alignment, distribute), `group.rs` (Ctrl+G) and `measure.rs` (Alt distances).
- `crates/ui`: our own widgets drawn by the renderer (buttons, fields, panel controls, menus, the main menu, message boxes, the color picker) and the interface texts (`i18n.rs`, `locales/en.ftl`). NO window code.
- `crates/app`: package `designapp` (Step 13; the GTK app was deleted in 13f-4): `main.rs` (winit window, event routing, GPU or shared-memory output), `cli.rs` (command-line tools), `canvas.rs`, `text.rs`, `guides.rs`, `spacing.rs`, `bars.rs` (title row with the menu bar + toolbar), `main_menu.rs`, `pages_panel.rs`, `right_panel.rs` + `page_panel.rs` / `layout_panel.rs` / `text_panel.rs`, `clipboard.rs`, `dialogs.rs`, `access.rs` (screen readers), `focus.rs` (keyboard navigation), `gpu.rs`.
- Shape outlines (rectangle, the 4-curve ellipse) are built once in `document/src/geometry.rs`, used by both the PDF and the screen.
- Normal builds optimize libraries and `render` (`[profile.dev.package]` in `Cargo.toml`), because unoptimized Vello took about 100 ms per redraw. Timing check: `cargo run --release -p render --example timing`.
- Command line: `designapp [file.pdf]` (the window; no file = a new document; a file from outside the library is copied into it; also `window [file.pdf]`), `sample <file.pdf> [pages]`, `sample-text <file.pdf>`, `info <file.pdf>`, `extract <file.pdf>`, `fonts` (list the fonts found), `help`.
