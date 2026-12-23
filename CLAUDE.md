# DesignApp: instructions for Claude

This file is loaded in every chat, so it stays short (under 200 lines). The details of every finished step are in `docs/history/`; read only the file for the part you are changing. Where they disagree: this file, then the newest history entry, then ARCHITECTURE.md (the oldest log).

## The project

DesignApp is an open-source desktop-publishing app in Rust, licensed MIT. Think Figma, but for print: simple enough for a complete beginner, but complete. Order: DTP (page layout) first (v1.0), then vector tools (v2), then raster and photo tools (v3), all in the same window. ROADMAP.md holds the wider plan (draft).

Hard rules:
- **Pure Rust wherever possible; the app must stay MIT.** Dependencies: MIT, Apache-2.0, BSD, Zlib, ISC and similar. No GPL, AGPL, LGPL code inside, or commercial licenses. `deny.toml` holds the allow-list. **The owner decides on new licenses:** explain in plain words, recommend, wait. Never edit `deny.toml` without permission.
- **Formats of other apps are welcome when a legal reader exists** (a compatible library, or a published or legally reverse-engineered description). Check each one before adding. Our own files stay open and documented. Pantone stays out.
- **Precision.** Exact millimetres and page sizes; 0.01 mm off is already a mistake. Screen and PDF must match. The owner checks in Scribus and Okular.
- **A save counts only after it was read back and found identical.** Before the first public release the format may change, but tell the owner before a change that stops older files from opening.
- Do not add features outside the approved list without asking.

## Working with the owner

- **The owner is not a developer** and wants to understand everything except writing the code. Simple words; explain a technical term the first time. Short replies.
- **The owner does ALL git commits.** Never run `git commit`, `push`, `reset`, `checkout`, `rebase` or anything that changes history or branches. Reading is fine.
- **Design questions come before code.** Ask all questions of a step at once, each with options (A, B, C), short pros and cons, and a recommendation. Ask only what changes how the app looks, behaves, or what is saved in files. Decide the rest yourself (follow Figma, then InDesign) and name those choices in one line.
- **After the answers, build the whole step in one go,** and report when it can be tried. Stop halfway only for a real decision, or when the owner must judge the feel before the rest can be built.
- **Verify before reporting:** `cargo test --workspace`, `cargo clippy --workspace --all-targets`, and `cargo deny check licenses` when dependencies change. While working, use `cargo check` and the tests of the crate you touch. Every fixed bug gets a test. Report honestly what failed or was not checked.
- **Look at it running** before handing it over when the change is visible: `docs/testing.md`. Only the owner can judge touchpad, speed and looks, so say exactly what to try.
- **Check facts that can change** (library versions, licenses, what other programs do) and mark anything unverified. If you were wrong, say so briefly and fix it.
- **Step reports contain ONLY what to check:** no restating the plan or the build. Add problems, deviations and new questions when there are some.
- **Reply habits:** "Run once:" above every command block, "Answer in chat:" above every question. A step report ends with the window command, what to try, and the commit command:
  - `cargo run -p designapp -- ~/Documents/something/"pages4 102.pdf"` (no file = a new document)
  - `git add -A && git commit -m "..."`
- Old command blocks may be run again by accident: check `git status` / `git log` when outputs look odd.

## Keeping these notes

When a step is finished, write its answers, final behaviour, traps and commit into `docs/history/step-NN.md` (say what is true now, not every round of the way there), and update only "Now" below. A rule goes into this file only when it matters for most future steps.

## Owner's setup

LMDE 7 (Debian 13 based), KDE Plasma on Wayland, laptop with a trackpad, 1920 x 1080 at scale 1. Installed: Scribus, Okular, Ghostscript, Inkscape. Not installed: qpdf, pdftk. F10 does not reach the app there (believed taken by KDE); the owner also types in a Russian layout, so shortcuts must work in every layout (`canvas::shortcut_letter`).

## Code map

- `crates/document`: the model, units, commands (`edit.rs`), layout, text engine (`text.rs`, `fonts.rs`, `styles.rs`), pictures, PDF writing (`pdf.rs`, `pdf_text.rs`, `update.rs`) and loading (`load.rs`). No UI code.
- `crates/render`: draws documents into pixels (Vello CPU); `View` is the ONE place converting canvas and window positions; `ui.rs` draws interface items.
- `crates/editor`: application logic without a window: `Session` (open file, undo, saving), select/draw/snap/rotate tools, panel logic (`props.rs`, `text_style.rs`), clipboard, masters, find, settings.
- `crates/ui`: our own widgets, menus, message boxes, and all interface texts (`locales/en.ftl`, used through `tr!`). No window code.
- `crates/app` (package `designapp`): the winit window, event routing, panels, dialogs, accessibility, printing, command-line tools (`designapp help`).

New logic goes in `document` or `editor` with tests; `app` stays thin.

## Facts that must stay true

- **Units:** `Length` = whole numbers of 1/360,000 mm (1 mm = 360,000; 1 pt = 127,000; 1 inch = 9,144,000). Default display unit mm. Pixels are an exact ratio (`Density`); always read the unit through `Document::unit()`.
- **Coordinates:** origin top-left, y downward. The PDF flips y in one place (`page_content` in `pdf.rs`).
- **Changes** go through `Command`s (applying one returns its exact reverse). One user action or drag = one undo step. `document::layout::relayout` runs after every command.
- **Working file:** a normal PDF with the editable JSON `designapp-document.json` embedded, plus a fingerprint of the pages. Pictures and shareable fonts are stored once in the same file, never linked. New fields are left out of the JSON when they hold the default. `format_version` stays 1 until the first public release.
- **Saving:** auto-save into the library folder; later saves add to the end of the file, a tidy-up rewrites it whole; whole saves use a temporary file and a rename.
- **Every new model feature** needs: screen, PDF, print PDF, measuring (`bounds`), hits, clipboard SVG, scaling (`scale.rs`), masters, and a save-and-reload test.
- **Every new control** needs: text in `en.ftl`, keyboard focus and a screen-reader name, one undo step per drag. Interface English only until shortly before the first release.
- **One text layout** (parley) serves screen and PDF. Interface text uses the desktop's own font.
- Pictures are never recompressed or lose quality unless the owner of the document asks at export.
- Must also work without a graphics card and on weak computers (Light / Balanced / Fast memory modes). Later targets: Windows, macOS, FreeBSD, Android, iOS, web.

## Where the details are (`docs/history/`)

| File | About |
| --- | --- |
| `decisions-steps-5-12.md` | Selection, snapping, panel, alignment, auto layout, pages, guides, text decisions; platforms; open to-dos |
| `steps-10-12.md` | How pages, guides, the text engine and PDF text were built |
| `step-13.md` | The window, our widgets, panels, menus, dialogs, clipboard, accessibility, keyboard focus |
| `step-14.md` | Typography: case, spacing, lists, font options |
| `step-15.md` | Pictures, cropping, saving to the end of the file, memory modes, TIFF/PSD layers |
| `step-16.md`, `step-17.md` | Rotation and flipping; opacity, hide/lock, outlines, dashes, arrowheads |
| `step-18.md` | Export and printing |
| `step-19.md` | Tabs, find and replace, named styles; the full file-format list |
| `step-20.md` | Pixels and ppi, zoom, pictures in the print PDF |
| `step-21.md` | Master pages, page numbers, sections |
| `big-documents.md` | Speed and memory with hundreds of pages; what is still open |
| `old-rules-and-layout.md` | The earlier rules and a longer code map |

`docs/testing.md`: running the app on a hidden display, comparing screen and PDF. `TYPOGRAPHY.md`: type research.

## Now

Steps 1-21 are done and committed (last: 8aa78dd).

**Approved order for what is left of the DTP version:** linked text frames + story editor (Step 22, next), tables, masking, colour (CMYK + a global colour-mode switch), small books on larger paper (with vertical spreads), font installing (Google Fonts), then files in rounds: BMP + AVIF; SVG + Inkscape SVG; PDF import + AI + UserUnit; super compatible PDF; ORA, KRA, XCF; SLA, IDML; DXF, HTML; after legal checks DWG, CDR, AF, FIG, EPS.

**Step 22, linked text frames + story editor.** Decided in 12b: a story flows through frames, book text adds pages by itself, posters spill out, the story editor shows the whole story. Questions NOT ANSWERED yet; ask them first (recommendation in brackets):
1. Linking: A = a small mark at the bottom right of a selected text frame; click it, then click an empty text frame or draw a new one (InDesign); B = select two frames and choose Link in a menu [A].
2. Text that does not fit: A = a switch on the story "Add pages when the text is too long", on for text made with question 3's command, off otherwise (then a red mark on the last frame and the text spills out as now); B = always add pages [A].
3. Starting a book: A = a command "Fill pages with text" (a frame inside the current page's margins, the switch on, new pages use the same master); B = a text frame drawn on a master gives each page its own linked frame [A].
4. Text gets shorter: A = automatically added pages are removed again when empty and nothing was added to them; B = they stay [A].
5. Story editor: A = a panel over the canvas, the whole story in one readable size with bold/italic/style names, pages update while typing; B = a separate window [A].

**Open, not decided:** (a) the same file open in two DesignApp windows gives "changed by another program" messages (believed cause); offered: bring the existing window forward; (b) find and replace does not search text on masters; (c) proposed 23 Dec, not answered: memory and the tidy-up rule for big files before Step 22 (`big-documents.md`); version history; a check before printing; hyphenation and baseline grid after Step 22.

**Before any public release:** third-party notices file, `ROADMAP.md` and `ARCHITECTURE.md` cleaned up, the ".pdf survives other programs" tests (Okular, Scribus, qpdf, pdftk).
