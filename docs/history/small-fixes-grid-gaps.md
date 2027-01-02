# Small fixes: reference grid and equal gaps (27 Dec 2026)

**Answers:** (1) A: dragging a handle keeps the point chosen in the 3x3 grid still; (2) A: moving snaps with all edges and centres, as before; (3) the owner has seen typed numbers or turning ignore the grid but not how, and asked for a double check; (4) A: equal gaps filled light pink with their size in the middle; (5) A: they appear while moving, resizing and drawing.

**What is true now**
- Resizing with the mouse (`select.rs`, `resize_to`): on each axis `stay` says what does not move: Alt or a middle point = the middle; the chosen point on the dragged side = the opposite side; otherwise the chosen point. With Shift on a side handle the other direction also grows away from the chosen point (before: always round its middle). Past the point that stays, the shape flips. Works in a turned shape's own space.
- Cropping a picture (Ctrl) moves only the dragged sides, whatever the grid says (Alt: from the middle).
- Equal gaps: `snap::equal_gaps` (what is shown), `spacing_positions` (moving), `spacing_edges` (a dragged edge, also for drawing). Something that lies completely behind the shape (a background photo) is not a neighbour. Drawing inside a frame looks at that frame's contents. Not while resizing a turned shape, nor for lines.
- `Overlay::equal_gaps` draws them; red lines stay for aligned edges and the Alt distances.

**Found by the double check** (`typed_numbers_keep_the_chosen_grid_point_for_every_kind_of_object`: every kind of object, plain, turned and mirrored, with all 9 points)
- Typed W/H of groups and curves with sharp outline corners moved the point across by up to 0.18 mm (the corners' points change length). Fixed in `props::resized`.
- An auto layout frame whose height (or width) follows its contents always grew down (or right) when a typed or dragged size, gap or padding changed it. Now the chosen point stays (not for a frame placed by another auto layout frame).
- Turning and X/Y followed the grid in every case.

**Text that grows by itself** (owner, 2 Jan 2027): auto width and auto height frames keep the chosen grid point still while typing, with another font size, style or line height (`document/src/grow.rs`, a move that joins the same undo step). Before, they always grew right and down. Not for page numbers the app places itself.

**Numbers over the pages (27 Dec, owner's request):** distance labels and ruler numbers are drawn in the built-in Source Sans 3 (`ui::number_path`); the hand-drawn 3 x 5 number font is gone. The rest of the interface keeps the desktop's font.

**Tested by the owner (27 Dec):** the grid and the pink gaps work.

## Also fixed on 2 Jan 2027 (`fix/text-grid-names-menus`)
- With the side panels hidden (Ctrl+\), menus AND message boxes were not drawn: they were drawn with the left panel. Now `App::menu_widgets`.
- The canvas's name shows above its page also when the file has only one canvas, and fitting a page leaves room for it below the ruler (`Viewport::above`).

## Gaps, selection box, whole fonts (2 Jan 2027, `fix/gaps-selection-fonts`)

**Equal gaps.** When a gap of the moved (resized, drawn) shape equals another, EVERY gap of that size in its row or column is pink, not only the one next to its neighbour. Snapping finds all those gaps too. `snap::gaps_in_row` decides who is a neighbour: two boxes that share some height with nothing between them, so two rows beside a tall shape each have their own gaps.

**A selection across pages and canvases, like Figma** (owner's second test, 2 Jan; the first try selected on one page only).
- A box selects every object it touches on every page; a canvas lying completely in it as a whole; a single page of a book with nothing else in the box: that page. Shift+click and Shift+box add and take away, also a canvas by its name. Moving, resizing, turning, arrows, aligning, gaps, the right panel, delete, copy, cut, paste, Ctrl+D, Alt+drag, group and Esc work on all of it; a drag is one undo step. Afterwards each object belongs to the page it lies on.
- **How** (`editor/src/across.rs`, `app/src/across.rs`): everything selected is copied onto one page of a small document standing where the page worked in stands (a canvas as a plain box). `App::across` puts that document in the window's place while a tool or the panel works, then `Gathered::carry_over` makes the same change in the real one. Ordinary selections on one page never go this way.
- **Traps:** inside `across`, `session.doc` is NOT the real document (`canvas.wide.inside`); `changed`, `update_overlay` and `settle_on_page` wait until it is over. Anything new that works on `selection.ids` needs `across` too. Linked text keeps its words and links (`carry_over`). Selected canvases have their item ID in `selection.ids`.
- Canvases are not resized, grouped or put into auto layout this way. Not done: Shift+click across pages in the layer list; arranging (front/back) across pages.

**Whole fonts in the pages** (`document/src/whole_font.rs`). When the license inside the font allows sharing (`fonts::sharing`), the pages' own font holds every glyph plus the tables for typing (characters, ligatures, kerning, names), in the working file and in the PDF for print. Otherwise only the letters used, as before. A variable font is fixed at each setting used, each under its own name; its kerning there is that of the font's default setting.
- Written once per file: `FileLayout::fonts` has them under "page:..." keys, found again by `/DesignAppFont` in the CID font. A fixed TrueType font uses the attached font file's own stream, so it is not in the file twice.
- Measured with one page of text (`cargo run -p document --example whole_fonts`): DejaVu Sans 816 KB; Source Sans 3 in five weights 1.3 MB; Noto Sans CJK (font file 19 MB) 29 MB, and its first save takes 4 s in the quick build. Later saves add 5-14 KB.
- Checked: pdffonts shows "sub no", Ghostscript and Poppler draw the text. Not checked: editing such a PDF in Scribus, Inkscape or Affinity.
- Tested 2 Jan with a font that is not installed: Inkscape 1.4 and LibreOffice 26.8 open the text as text but take only the font's NAME from the PDF, never the embedded font itself. They need it installed. So whole fonts in the pages do not help there; what the owner wants done about the size is open.
