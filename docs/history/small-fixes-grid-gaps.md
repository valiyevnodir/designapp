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
