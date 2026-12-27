# Step 22: linked text frames, columns, text wrap, story editor

Answers (24 Dec 2026): all as recommended, except question 8 (A, and also the space round the object shown as an outline) and 11 (B).

## Behaviour
- **Linking:** a selected text frame has a mark at the bottom right (empty square, arrow = goes on, red plus = text does not fit). Click it, then click another text frame or draw a new one; Esc stops. Linking to a frame with text adds that text to the end. Thin lines show the frames before and after.
- **Add pages when the text is too long:** a switch in Text > "Columns and pages"; on for "Fill pages with text" (Text menu), otherwise off: the text spills out as before. Added pages use the same master and go away when empty and nothing was put on them.
- **Deleting a linked frame or its page never deletes text.** A copied frame gets its own copy of what it showed. "Unlink this frame" is in the panel.
- **Columns:** count and gap. "Change all pages of this text" (shown for linked texts; on in a book, off for frames linked by hand): columns, gap and "Ignore text wrap" change in all its frames (owner, 26 Dec). "Fill pages with text" follows the page's columns.
- **Breaks:** Text > Insert: next column (Ctrl+Shift+Enter), next frame, next page (Ctrl+Enter). No single line alone at the top or bottom; headings stay with the text below ("Keep with the next paragraph" in Typography > Paragraph; heading styles of NEW documents have it on).
- **Text wrap** (right panel, any object): Off / Box / Shape / Jump over; Both / Left / Right / Wider side; distance from the visible edge, outline width included (3 mm; Box: four sides, Jump: top and bottom). The dashed line shows it when selected. Only text BELOW the object moves; master objects push text on every page; a frame can ignore it. Hidden objects push nothing; auto-width text never wraps; wrapped text starts at the top.
- **Photos:** Shape follows the solid part; "Empty below n %" (50).
- **See-through background** (Image section, owner's answers of 26 Dec): a setting of the photo (`ImageFill::clear`: colour, and `near` = how far a colour may be from it; the panel shows the reverse as Closeness: 100 % = only exactly this colour; starts with 40 %), the photo itself is never changed. The colour is first taken from the photo's edge; only background connected to the edge goes, or with "Also inside the photo" (off at first) the colour everywhere, also one that is not at the edge at all; the edge fades softly. Text wrap follows it. It replaced "Skip white background" (24-26 Dec); files with that open and get white, 6 %.
- **Position and size** of a linked frame follow on all pages with "Change all pages of this text" on: each edge by the same distance, left and right swapped on the other side of a spread; added pages get frames like the last one. While dragging only the dragged frame moves, the others follow on release.
- **Story editor** (Ctrl+E, Text menu, button in the panel): between canvas and right panel, its edge can be dragged. Whole text in one size, bold and italic, style names at the left, breaks as "Next page" lines, a red bar beside text that does not fit. Same cursor as on the page.

## How it is built
- `document/flow.rs`: the first frame ("head") holds the whole story, the others an empty one; `TextFlow` (columns, gap, ignore_wrap, links) is saved, the `Piece` each frame shows is worked out in `relayout` and never saved. Frames without links, columns or wrap have no piece and are laid out as before.
- `document/text/flow.rs`: places every line first, then lays out each frame from its piece. `document/wrap.rs`: outlines and photo edges.
- Automatic pages and handing the text on when the head is deleted happen in `History` (part of the same undo step).
- `editor/flow.rs`: linking, filling pages, wrap changes. `editor/story_view.rs`: the story editor's lines, paragraph by paragraph.
- `app`: `links.rs` (marks), `flow_panel.rs` (panel sections, ids 1600-1649), `story_panel.rs`.

## Speed (26 Dec, after the owner's test)
- `document/text/done.rs`: finished paragraphs are remembered by look and room (the longest recent text whole, else some 200,000 letters); many new ones are worked out on up to 8 cores. A test compares remembered with fresh results.
- The auto-save runs in the background (`Session::save_in_background`), read back and checked as before; the state stays Pending until then, and everything else that touches the file waits for it. The first save, a new name and saves after a problem are still made in the foreground.
- A drag follows the mouse once per picture (`moved_since`, `catch_up`): a mouse reports its place far more often, and the window fell 10 s behind.
- 1 million letters, 213 pages: paste 0.15 s (was 1.4), bold and italic 0.1 s (was 1.3), a letter 16 ms, a step of dragging a shape 5 ms (was 18). In one unlinked frame: a letter 50 ms (was 800).

## Traps
- Text wrap and the see-through background work on a photo's small copy (`wrap::small`). It is made when the photo is read for the screen (`remember_small`, the same numbers either way): reading a big photo while the window waits took seconds.
- While a photo's background is being set, the screen shows it taken out of the small copy at hand (`render::quickly_cleared`, 27 Dec); the exact one is made from every pixel in the background, one at a time per photo. Reading the whole photo for each slider position fell behind and threw work away. No auto-save while a panel slider or label is held: it wrote a see-through channel for positions in between.
- A see-through background in the working file is a soft mask of the graphics state (the photo's bytes stay shared and untouched). Scribus 1.6.5 misplaces that for turned photos, so the PDF for print has it inside the picture (`print_pictures::reworked`, own colours and bits kept). Okular's engine and Ghostscript show both right.
- Panel drags (labels, sliders, picker) run once per picture (`right_catch_up`); while a label is dragged the letters are kept shaped (`text::keep_shaped`), only lines are broken anew.
- `TextEdit.id` is the head, `TextEdit.shown` the frame with the cursor. Use `shown` for places, `id` for the text.
- Never lay out all frames after a letter: `sync_fonts` did and took 1 second in a 254-page text. Fonts are now remembered per paragraph.
- Never look up paragraph after paragraph from the start of a text (`paragraph_bytes`, `paragraph_index` in a loop): with thousands of paragraphs selected the window hung and KDE killed it (25 Dec). `styles::each_paragraph` goes through them once; `with_paragraphs` changes them.
- Nothing asked at every mouse movement may build `right_controls()` (it reads all selected text).
- Never go along a height by adding rounded steps: it can stay on one spot for ever (choosing Text wrap froze the window, 26 Dec). Count whole rows; `wrap.rs` tests thousands of random shapes.
- "Killed" in the terminal with SIGABRT in `coredumpctl` = KDE closed a window that did not answer; the crash report shows where it hung.
- `window_size()`, `page_point_of_mouse` and the pop-ups count with `story_width()`.
- Linked frames show nothing of their own: use `flow::shown_story` for their text.

## Checks
- `cargo run -p render --example wrap_check -- out.ppm out.pdf cut-out.png on-white.png`: screen against PDF.
- `cargo run -p editor --example long_story [-- pages [frame]]`: pasting, bold, typing, saving, dragging in a long text (every paragraph different: repeated ones look faster than they are).
- A time in the past handed to the event loop wakes it without a pause (a whole core busy during drags).
