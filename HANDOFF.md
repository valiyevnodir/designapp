# DesignApp: project handoff

Prepared Sunday 8 November 2026, at the end of a long first chat. This file is meant to be attached to a NEW chat so work continues with nothing lost. It replaces the old chat's memory. Where it disagrees with ARCHITECTURE.md in the repository, this file is newer (ARCHITECTURE.md still has some outdated entries, see section 11).

---

## 0. Start here

Attach three things to the new chat:
1. this file (HANDOFF.md)
2. `designapp-sources.txt`, which holds the real current code (made with the command below)
3. `ROADMAP.md` from the project folder

Command that makes the sources file (run it in the terminal):

```bash
cd ~/designapp
for f in Cargo.toml deny.toml rust-toolchain.toml crates/app/Cargo.toml crates/document/Cargo.toml crates/app/src/*.rs crates/document/src/*.rs crates/document/examples/*.rs crates/document/tests/*.rs; do echo "=== $f ==="; cat "$f"; done > ~/designapp-sources.txt
wc -l ~/designapp-sources.txt
```

The file lands in your home folder (`/home/nodir/designapp-sources.txt`).

First message to paste into the new chat:

> I'm building an open-source DTP app in Rust and I'm not a developer. Read the attached HANDOFF.md (it has everything: working rules, my setup, decisions, current state, next steps), designapp-sources.txt (the current code) and ROADMAP.md. Follow the working rules in HANDOFF.md. First give me the sync commands from section 9 and I will paste the output. Then confirm where we stopped (Step 4.3) and continue.

---

## 1. Working rules (how to work with me)

These came out of the first chat. Follow them.

- **I am not a developer.** Use simple words. Explain a term the first time. No jargon without a plain explanation.
- **Design questions come before code.** At the start of every new step, ask the design questions that need my decision, each with pros and cons and a recommendation. I answer with letters, or "go with your recommendations".
- **Then small, complete steps I can paste into the terminal.** Every block starts with `cd ~/designapp`. Every block says what I should see and what to paste back. After a verified step, give a commit block with a clear message. Do not tell me to commit before I have reported the checks.
- **You cannot compile my code.** Say so. Expect rounds of compile errors. Ask me to paste only the first one or two errors. Fix with the smallest change.
- **Prefer whole-file rewrites** (`cat > file << 'EOF'`) or simple `sed` lines followed by a `grep` that prints the changed line. Edits that need an exact text match failed once and silently changed nothing.
- **Read ALL of what I paste.** I often paste the whole terminal, including old failed lines. Separate old output from new output.
- **Facts that can change must be checked.** Libraries, APIs, licenses, what other programs do: search the web if search is available, and mark anything unverified as "I believe" or "unverified". No overconfidence. If you were wrong, say so briefly and fix it. No long apologies.
- **License decisions are mine.** When a new license appears, explain it in plain words, recommend, and wait for my decision before editing `deny.toml`.
- **Standards and openness.** I want the project to be open source in practice, not only on GitHub: use existing standards, hide nothing, no private formats. Everything must be MIT, Apache, BSD or similarly permissive. No proprietary things (no Pantone, no Adobe formats beyond open PDF; see section 10 for an open question about IDML/PSD).
- **Precision matters to me.** Exact millimetres, exact page sizes (I check with Scribus).
- **Keep replies focused.** I read on a laptop and paste in a terminal. Do not make me scroll for the one block I must run.

### Mistakes made earlier (do not repeat)
- Assumed the folder name equals the package name. The package in `crates/app` is named **`designapp`**, not `app`. Use `cargo run -p designapp -- ...`.
- Gave blocks without `cd ~/designapp` first, and one block ran inside `~/pinchtest` (a leftover test folder, safe to delete with `rm -rf ~/pinchtest`).
- Recommended a technical option (PieceInfo) on weak evidence. When a choice rests on how other programs behave, say it is unverified and offer a test.
- Wrote library calls from memory. API details differ by version (see section 8).

---

## 2. Me and my machine

- User name `nodir`, computer `Nodirlinux`, time zone Asia/Tashkent (UTC+5).
- **LMDE 7** (Linux Mint Debian Edition, Debian 13 based), **KDE Plasma on Wayland**, mostly a **trackpad** (a mouse is available sometimes).
- Project folder: `~/designapp`.
- Installed: Rust (version pinned in `rust-toolchain.toml`), cargo-deny 0.20.2, GTK 4 development packages (`libgtk-4-dev`, `build-essential`, `pkg-config`; the GTK version number was never reported, but code using the GTK 4.10 features compiles), Scribus, Okular, Ghostscript (`gs`).
- Not installed: `qpdf`, `pdftk`.
- Every GTK run prints a harmless warning: `Unknown key gtk-modules in /home/nodir/.config/gtk-4.0/settings.ini`. Ignore it.
- **Git author is still the default** `Your Name <you@example.com>`. To do: ask me for a name and e-mail and give `git config --global user.name ...` / `user.email ...`.

---

## 3. The project

Open-source desktop-publishing (DTP) app in Rust, MIT license. Roadmap order: DTP first (v1.0), then vector tools, then raster tools. The roadmap (ROADMAP.md, DRAFT) lists the v1.0 features; the owner has not yet approved the feature lists. Its five open questions are still unanswered (ask me at a good moment, question 3 before the text step):
1. Is the v1.0 list right? What is missing, what is too much?
2. Are tables, footnotes and the table of contents required in 1.0 or acceptable in 1.x?
3. Which output must be exactly right first: poster/flyer, or book interior?
4. Is spell check needed early? (free dictionaries have mixed licenses)
5. Which languages should the app UI itself be translated into?

The roadmap's "Foundation" build order is: setup, document model, PDF-with-embedded-data save/load, app shell (menu bar, page view, pages panel), text engine, DTP layout, color/ICC/FOGRA, print export, import.

**Working file format decision (from the project record, kept):** plain `.pdf` (a valid PDF with embedded editable data, recognized by the app through that data). A custom extension may be added later as an optional setting, but I do not want it: I chose `.pdf` because it is universal and can be viewed on any device.

---

## 4. Repository state

Layout:

```
~/designapp
  Cargo.toml          workspace: members crates/app and crates/document, resolver 2,
                      [workspace.package] version 0.1.0, edition 2021, license MIT
  Cargo.lock
  rust-toolchain.toml pins the Rust version (from Step 1)
  deny.toml           license rules for cargo-deny
  LICENSE             MIT, "Copyright (c) 2026 The DesignApp contributors"
  ARCHITECTURE.md     decision log (needs a cleanup pass, see section 11)
  ROADMAP.md          draft roadmap
  .gitignore
  crates/
    app/              package name: designapp   (src/main.rs, src/gtk_gui.rs)
    document/         library, NO UI code
      src/            lib.rs, units.rs, model.rs, pdf.rs, load.rs, file.rs
      examples/       make_sample.rs, read_sample.rs, tamper.rs
      tests/          pdf_origin.rs
```

Dependencies: `document` uses serde (derive), serde_json, lopdf 0.45.0. `designapp` uses `document` (path), gtk4 0.11.5 with features `v4_10` and `v4_8`.

Allowed licenses in `deny.toml` (the check is `cargo deny check licenses`): MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, Unicode-3.0, Zlib, ISC, BSL-1.0, Apache-2.0 WITH LLVM-exception. **Pending/unknown:** a block was given to remove ISC and BSL-1.0 (only the removed egui needed them); I never reported whether I ran it. Check `cat deny.toml`. The check printed `licenses ok` last time, with a harmless "BSD-2-Clause not encountered" warning.

Commits (last confirmed commit is **17af5d1**):
```
17af5d1 Step 4.2 (second commit: clearer error text + Ghostscript result)
6d5b873 Step 4.2: Associated File (Source) with fingerprint, change warning, extract command, interchange plan
3e5e41e Step 4.1: menu bar with New/Open/Save/Save As/Quit, file dialogs, window title
8d040dc Step 3.8: remove egui; GTK4 window is the viewer; record decisions
f918207 Step 3.7b: GTK window with pinch zoom, pan, Ctrl+scroll zoom, fit key
77216bf Step 3.7a: GTK window draws page and objects (Snapshot), status line
970377c Allow Apache-2.0 WITH LLVM-exception license
7a96d60 / c75f940 Step 3.5 (top-left origin; c75f940 was a first attempt whose test did not compile)
5f019ec Step 3.4, 3de35ce Step 3.3, f84640a Step 3.2, 0368f04 add eframe + licenses, 18da205 Step 3 decisions
76b7b81 Step 2 decisions in ARCHITECTURE.md, 3bd2605 Step 2.5, 6e2fc90 Unicode-3.0, 42aab20 2.4, f3f13a0 2.3, a7b5ba6 2.2, 90b5438 2.1
5a42846 file extension decision, f5646e7 Step 1
```

**Not yet confirmed (given in the old chat, results never reported):**
1. The commit "Clearer button names in the changed-file dialog" (buttons "Do not open" and "Open saved version").
2. **Step 4.3, page navigation** (spec in section 10). Its block also adds the test command `designapp sample <file.pdf> <pages>` and one more test (the `document` crate then has 23 unit tests plus 1 in `pdf_origin`).
Both are visible in the sync commands (section 9): look for a "Step 4.3" commit and for `page_index` in `gtk_gui.rs`.

Tests at the last confirmed state: 22 in the `document` crate, 1 in `pdf_origin`, all passing.

---

## 5. Decisions made (all of them)

### Step 2: document model and PDF save/load
- Editable data lives inside the PDF as an embedded file (see section 6: Associated File).
- Data format: **JSON** (serde). A `format_version` (currently 1; stays 1 until the first public release, after which any change needs a bump).
- PDF library: **lopdf** (reads and writes). It pulls in many dependencies. Revisit only if build time becomes a problem.
- Measurements: whole numbers of **1/1000 PDF point** (the `Length` type; no rounding drift). Display units (mm, inch, pt) are a UI matter and never change stored data. 1 pt = 1/72 inch.
- Model scope so far: documents have pages, pages have objects; the only object is a **rectangle** (position, size, RGB fill).
- Code structure: `crates/document` is a library with no UI code; `crates/app` uses it.
- Safe saving: write a hidden temporary file next to the target (`.name.ext.tmp`), flush to disk, then rename over the target. A failed save never damages the old file.
- Opening a PDF without our data: clear message, no import yet.

### Step 3: first window
- GUI toolkit: first egui, **replaced by GTK4 (gtk4-rs)** because **trackpad pinch-to-zoom is a must-have** for me on KDE Wayland. egui's window layer (winit 0.30.x) does not deliver Wayland pinch; winit added it in 0.31 beta; egui's migration to 0.31 was still a draft in October 2026. Iced and Slint are also winit-based. Qt (cxx-qt) was rejected for now: no QWidgets bindings (would need QML/C++), and Qt's LGPL/GPL licensing needs a careful review.
- Screen drawing: the window draws the **model directly** (GTK Snapshot API, my choice), not a rendered PDF. Geometry matches the PDF because both use the same integer `Length` values. Possible later idea, not a commitment: an optional "exact view" that renders the exported PDF (hayro, pure Rust MIT/Apache per its docs), and/or a screen-versus-PDF comparison tool.
- Avoid: MuPDF (AGPL), the `zenpdf` crate (commercial license).
- **Coordinates: origin at the TOP-LEFT of the page, y increases downward** (my request; same as Scribus). The PDF export flips y in exactly one place (`page_content` in `pdf.rs`). The screen conversion is in exactly one place (`PageView` in `gtk_gui.rs`).
- Status line shows the mouse position in mm and the zoom percent (zoom 100% = 1 PDF point per screen pixel, not true physical size).

### Step 4: app shell, part 1
- Menu bar inside the window (roadmap: "light menu-bar UI"), built with a GTK `PopoverMenuBar` because `set_menubar` showed nothing on KDE.
- File menu: New (Ctrl+N, blank single A4 page), Open… (Ctrl+O), Save (Ctrl+S), Save As… (Ctrl+Shift+S), Quit (Ctrl+Q). Save As adds `.pdf` if I type no extension and refuses if that file already exists. Window title: `name — DesignApp` or `Untitled — DesignApp`.
- File dialogs are native (through the desktop). The error dialogs use GTK's own look (GNOME-style on KDE); known and accepted for now.
- **The working file (Associated File):** the editable data is an embedded file `designapp-document.json` (MIME `application/json`), declared as an **Associated File with `AFRelationship /Source`** in the catalog's `/AF` list (PDF 2.0 / PDF/A-3 standard), and also in the normal embedded-files name tree so every viewer shows it. Nothing is hidden. (Hiding it in `/PieceInfo` was considered and rejected: private by definition.)
- **Envelope inside the JSON:** `generator` ("DesignApp"), `fingerprint`, `document`.
- **Fingerprint:** FNV-1a 64 bit (`fnv1a64:` + 16 hex digits) over the drawing instructions of all pages, after collapsing whitespace, including the page count and lengths. On open the app recomputes it from the PDF's real pages and also compares each page's MediaBox with the stored page size (tolerance 0.01 pt). A mismatch means "changed in another program". It only detects changes; it is not a security feature. It is strict: a tool that rewrites numbers triggers it even if nothing visible changed.
- **Changed-file dialog:** when a file's pages were changed outside, a dialog asks first: **"Do not open"** (default) or **"Open saved version"** (shows DesignApp's own saved version; the outside edits are not shown and are lost if saved over). In the future, with a PDF importer, a third choice will be "import the PDF as it is now". The command line prints a warning instead.
- **Page navigation** (Step 4.3, see section 10).

### Interchange plan (agreed in Step 4.2)
Four layers, each added when useful:
1. **Working file (done):** PDF + exact data as Associated File + fingerprint.
2. **Source-visible PDF export (later, built together with the PDF importer):** an optional separate export in which everything normally hidden is visible and labeled (masters as labeled pages, guides on a non-printing layer, swatch and style sample pages, and so on) so any program can open and edit it as ordinary PDF content; DesignApp's tolerant importer recognizes the conventions and rebuilds proper objects (merging text lines into paragraphs by position). Name idea: `name-source.pdf`, distinct from the print PDF. It must also open in DesignApp as a proper editable file.
3. **Structured exports (after an experiment):** ODF Drawing (ISO standard; masters, styles, layers as structure) and SVG.
4. **Other open formats (later):** Scribus `.sla`, IDML (open spec; roadmap v1.x), and "the new open-source art and craft file formats" that I will name (ask me which). Each one is judged on spec openness and license before it is listed.

**Rule for the model:** every feature added to the model (guides, masters, styles, text frames, ...) must come with (a) its normal PDF output, (b) its fallback visible encoding for layer 2, (c) the importer rule. Decide these when the feature is added.

**Experiment planned before the text and master-page work:** write small test files (a PDF with shapes, text lines, a guide layer and labeled pages; an SVG with layers; a flat ODF drawing with a master page) and record what Scribus, Inkscape and LibreOffice Draw make of them.

---

## 6. File format details (the working file)

- Page content: per rectangle `q <r g b> rg <x> <pdf_y> <w> <h> re f Q`, where `pdf_y = page_height - y - object_height`; numbers with 3 decimals (exact because units are 1/1000 pt). `MediaBox [0 0 width height]` in points.
- JSON model: `Document { format_version, pages: [Page { width, height, objects: [ {"type":"Rect", x, y, width, height, fill:{r,g,b}} ] }] }`. A `Length` is saved as a plain integer (1/1000 pt). A4 = 595276 x 841890.
- Sample document: one A4 page; blue rectangle (40, 90, 200) at x 20 mm, y 217 mm from the top, 100 x 50 mm.
- Loader finds the data first through the catalog `/AF` list, then through the name tree. Errors: not a PDF, not an app file, damaged data, newer format version. Old test files made before Step 4.2 do not open (message says they were probably saved by an older test version).
- `designapp extract <file.pdf>` prints the embedded JSON. `cargo run -p document --example tamper -- in.pdf out.pdf` simulates another program that keeps our data but changes a page (draws a red square).

### Command line
```
designapp sample <file.pdf> [pages]   write a sample document (pages option arrives with Step 4.3)
designapp info <file.pdf>             summary + whether the pages changed since DesignApp saved them
designapp extract <file.pdf>          print the embedded JSON
designapp window [file.pdf]           open the window (sample document if no file)
```
Run as `cargo run -p designapp -- window` (note the package name).

---

## 7. The window (gtk_gui.rs) and its controls

Structure of the code: a custom GTK widget `Canvas` (inner modules `canvas` and `imp`) draws the gray background, the white page and the rectangles with `snapshot.append_color`; `PageView` is the only place that converts model coordinates to screen coordinates; `Shell` bundles window, canvas, current file path and a refresh function for the menu actions; helpers `blank_document()`, `add_action()`, `build_menu_bar()`, `run(doc, path)`, `build_ui()`. **The document is currently held inside the canvas widget**, which must change in Step 5 (see section 10).

Controls (all tuned by feel on my trackpad; speeds are named constants at the top of `gtk_gui.rs`):
- **Pinch** zooms around the point between the fingers (GTK reports a scale relative to the start of each gesture; the code applies only the change since the previous report). `PINCH_SPEED = 1.8`.
- **Two-finger drag** pans (`TOUCHPAD_PAN_SPEED = 3.0`). Mouse wheel pans in steps (`WHEEL_PAN_STEP = 60`).
- **Ctrl + two-finger drag** zooms (`TOUCHPAD_ZOOM_SPEED = 0.009`); **Ctrl + wheel** zooms (`WHEEL_ZOOM_STEP = 0.1`).
- **Middle-button drag** or **Space + left-button drag** pans (Space + drag does not work on my trackpad alone).
- **Key 0** fits the page. Zoom limits 0.05 to 60 screen pixels per point.
- Status line: `x … mm   y … mm   zoom …%` (and, after Step 4.3, `page N of M`). Origin top-left.

---

## 8. Facts: verified, unverified, and technical gotchas

**Verified in this project:**
- A PDF re-saved by **Scribus** loses the embedded data (measured with the OLD attachment layout; repeat with the Associated File layout).
- A PDF re-written by **Ghostscript** (`gs -sDEVICE=pdfwrite`) loses the data (measured with the new layout).
- Pinch and two-finger scroll arrive in a GTK4 window on KDE Wayland.
- Page sizes and the rectangle position are exact in Scribus (210 x 297 mm).
- cargo-deny passes with the license list above.

**Not yet tested:** qpdf, pdftk, Okular annotation-save, Acrobat, Scribus with the new layout.

**Unverified beliefs (check before relying on them):** GTK itself is LGPL (cargo-deny cannot see it, so it must be listed in a future third-party notices file); qpdf/Acrobat keep embedded files; Scribus imports only one PDF page at a time (one low-quality source); ODF Drawing carries masters, styles and linked text boxes as structure; PDF optional-content layers can be marked non-printing and other programs honor it; PDF page labels survive other programs. Evidence gathered: Affinity's PDF import is one-way (with editability-versus-fidelity and line-grouping options); LibreOffice Draw imports PDF text runs as separate text boxes; Scribus can open/import ODG and supports SVG layers when opening; an optimizer SDK removes /PieceInfo by default.

**Library gotchas:**
- lopdf 0.45.0: `get_page_content(page_id)` returns `Vec<u8>` directly (not a Result). `pdf.catalog()` exists. `dereference` is used to follow references.
- gtk4 0.11.5: with feature `v4_10` the custom widget must declare `@implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget`. Calling `width()` / `height()` on the widget needs `WidgetExt::width(&*obj)` (several traits have those names). Dialogs: `gtk::FileDialog` and `gtk::AlertDialog` need `v4_10`; scroll `unit()` needs `v4_8`.
- Menu bar: `app.set_menubar` showed nothing on KDE; `PopoverMenuBar::from_model` inside the window works.
- Terminal pastes sometimes show garbled lines; the compiler's line numbers are the reliable check.

---

## 9. Sync commands (run these first in the new chat; paste me the output)

```bash
cd ~/designapp
git status --short
git log --oneline -8
cat deny.toml
cat crates/app/Cargo.toml crates/document/Cargo.toml
grep -c "page_index" crates/app/src/gtk_gui.rs
grep -n "Do not open" crates/app/src/gtk_gui.rs
cargo build 2>&1 | tail -3
cargo test --workspace 2>&1 | grep -E "test result|FAILED"
cargo deny check licenses 2>&1 | grep -E "licenses (ok|FAILED)"
```

How to read the result:
- `grep -c "page_index"` printing `0` means Step 4.3 was not applied; a number above 0 (about 6) means it was.
- `grep -n "Do not open"` printing nothing means the button rename was not applied.
- Expected tests: 22 (or 23 after 4.3) in the `document` crate, 1 in `pdf_origin`.

---

## 10. Where we stopped, and what comes next

**Step 4.3, page navigation (given, results not reported).** Spec, so it can be checked or re-created: the canvas keeps `page_index`; status line shows `page N of M`; Page Up / Page Down (previous / next), Home / End (first / last), Ctrl+0 or 0 (fit) and a **View** menu with the same items (Previous page, Next page, First page, Last page, Fit page); changing page fits the new page (zoom resets); opening or New goes to page 1; `Document::sample_pages(n)` and `designapp sample <file> <n>` (1 to 500 pages, the rectangle sits lower on each page) for testing. Commit message used: "Step 4.3: page navigation (Page Up/Down, Home/End, View menu, page number in status line)". If it was not applied, re-create it from this spec and the real code in designapp-sources.txt. If it was applied, ask me for the test results and commit.

**Next: Step 5, selecting and moving objects with undo and redo** (agreed order: Step 4 file handling, then this). Ask the design questions first. Suggested topics:
1. **Undo/redo design.** I agreed (answered "as recommended") to small reversible commands rather than whole-document snapshots. Confirm once more. A drag is one command. Shortcuts Ctrl+Z and Ctrl+Shift+Z (and maybe Ctrl+Y).
2. **App state.** Move the document out of the canvas widget into a proper application state with a command history and a "changed since saved" flag.
3. **Unsaved changes.** Title marker, and a warning before New, Open and Quit when there are unsaved edits.
4. **Selection.** Click selects the top-most object (hit-testing in model units); single versus multiple selection; visual feedback; status line showing the selected object's position and size in mm.
5. **Moving.** Drag, arrow-key nudge (for example 1 mm, Shift 10 mm), snapping (grid, guides, object edges; off by default?), and keeping all values as whole `Length` units.

**Later steps, in rough order** (from the roadmap and our plan): pages panel (add, delete, reorder, duplicate pages); more object types and a creation tool; guides and rulers; **research for text frames before any code** (screen layout and PDF output must agree exactly; all scripts: Latin, Cyrillic, Greek, Arabic and Hebrew right-to-left, CJK, Indic; fonts embedded in PDF; ask me roadmap question 3 first); the interchange experiment; PDF importer; source-visible export; colors (CMYK, ICC, FOGRA) and print export (PDF/X); other open formats.

---

## 11. Open items and to-dos

- **ARCHITECTURE.md cleanup.** It still contains superseded entries: the Step 2 attachment details (now Associated File), the original "bottom-left origin" line (now top-left), the whole egui section of Step 3 (now GTK4), and an open item about `Accessible` that is resolved. Do one pass that marks or removes them.
- Remaining survival tests: install `qpdf` (`sudo apt install qpdf`), test pdftk, Okular annotation-save, and Scribus again with the new layout; record each in the survival table at the end of ARCHITECTURE.md.
- Error-dialog look (GNOME-style on KDE).
- Colors are RGB only until the color work (CMYK, ICC).
- Third-party notices file (GTK and others) before any release; packaging on Windows and macOS must bundle GTK.
- Git author name and e-mail (section 2).
- Open license/principle question: ROADMAP.md says "no Adobe formats beyond open PDF", yet it lists IDML (an open spec) and PSD import. My leaning: IDML yes, PSD only after a license review, `.indd` no. Ask me to confirm the wording.
- I still owe the names of the "new open-source art and craft formats" for layer 4.
- A text-handling idea to keep: PDF import in other programs scatters text into lines; our own importer must merge lines into paragraphs.
- Accessibility: the canvas declares the GTK Accessible interface but exposes nothing yet.
- The `~/pinchtest` leftover folder and test PDFs in my home folder (`step42*.pdf`, `pages5.pdf`, `scribus-output.pdf`) can be deleted whenever.
