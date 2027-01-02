# Project canvas (owner's answers, 27 Dec 2026)

Several frames and books in one file, on an endless canvas. Comes BEFORE version history (owner). "Item" = a single frame or a whole book.

1. A new file starts with one A4 page on the canvas.
2. Frame and book are the same thing: every item has one or more pages.
3. **Shared, detachable:** text styles, masters, units and ppi are shared by all items. Changing one while working in an item changes only that item, which is then marked "detached" for it; two buttons appear: "Apply to all items" and "Back to shared". Always per item: page size, margins, bleed, facing pages, page numbers.
4. **Loose objects** outside all items are allowed, editable, with the same settings as frames, and each can be exported on its own. Normal PDF export and printing leave out what is outside a frame. In the working PDF they are written on the closest page, outside its edges, so that Scribus gets everything; our app does not tie them to that page.
5. The strip below a book is reserved for its pages: an item dropped there slides to the nearest free place beside it; if a book gets wider, its neighbours move aside.
6. The left panel lists the items; opening one shows its pages. Loose objects have their own place in the list.
7. Export with nothing selected lists all items with tick boxes, one file each.

Claude's own choices (no objection): older files open as one book; Ctrl+P prints the current item; linked text stays inside one item; find and replace searches the whole file.

The file stays a PDF with the editable JSON embedded: each page of each item is one PDF page, and each item's place on the canvas is in the JSON.

**Scribus test (28 Dec, Scribus 1.6.5, opening a PDF with its default choices):** objects outside the page edge are KEPT, in place: filled, outlined and round shapes, pictures, text (as outlines) and groups, 40 mm to 1 m away, both sides (4 m in a hand-made PDF); positions right to 0.003 mm at 1 m. So answer 4 works as the owner worded it, with the page's normal MediaBox (no bigger sheet, no extra page). A real document of the owner's shows the same.
Trap: the first test (27 Dec) said they were dropped. That was wrong: Scribus's `getAllObjects()` lists only what is ON the current page, and objects outside belong to page -1. Check with a saved .sla (`PAGEOBJECT`, `OwnPage`), not with that command.

## How it is built (28 Dec)

- **The active item and the waiting ones** (`document/src/items.rs`). `Document::pages`, `page_size`, `margins` ... are those of the item being worked in (`Document::item`); the others lie in `Document::waiting`; `place` is the active one's place in the order. `Document::activate(index)` changes places (quick: lists are swapped, not copied); not while a master is edited. So everything written for one document works on the active item unchanged. Walks that must miss nothing (fonts, pictures) use `every_list`.
- **Files:** saved with the first item active (`saved_form`), so a file with one item is written exactly as before; the others are under `"items"` in the JSON. The PDF pages of all items follow each other.
- **Loose objects** live in an item of their own (`ItemInfo::loose`, always last) with one paperless page whose corner is the canvas's 0, 0. In the PDF each is drawn on the closest page, outside its edge (`pdf::all_contents`). An object becomes loose when it is dropped touching no page (`items::rehome`); one that still touches its page stays. Objects outside a page in older files stay with that page until they are moved. Linked text frames never leave their item.
- **Shared and detached:** text styles, masters, unit, ppi. While an item is active the fields hold ITS versions and `Document::own` the shared ones; while it waits, the other way round. `Command::apply` notices a change and detaches by itself (`note_own_versions`); a version equal to the shared one (after an undo) counts as shared again. A master with text in a changed style is detached too. Deleting a style or master is for the whole file.
- **Undo:** each step remembers its item (`History::work_in`) and goes there first. Commands for another item: `Command::InItem`.
- **Places:** `move_item` slides a dropped item sideways to the nearest free place; `make_room` (in `history::settled`) moves the others aside when the active item gets more or wider pages. Only items with several pages keep the strip below them; under a single page another item may stand. At least 10 mm apart; new places are 50 mm away.
- **Drawing:** `Renderer::render_project` makes each item active for a moment.
- **App** (`app/src/items.rs`): names above items (since 2 Jan 2027 also with only one; click = work there, drag = move), the "Canvas" list, item menu (rename, duplicate, delete), detached rows, export of ticked items.

**Traps:** an ID on another item is not found by `find_object`; use `InItem` or activate first. An item's own version of a master has the SAME IDs as the shared one. After `activate` in the app, call `arrived_in_item`.

**Not done:** selecting objects of several items at once; snapping to other items' objects; dragging layers in the list from one item to another; reordering items in the list.

## After the owner's first test (28 Dec)

- **Left panel, like Figma's layers:** Masters, then "Canvas"; every canvas is a row with ▸ that opens its "Pages" (with their layers as before). Masters, Canvas and each Pages line have a +. Several canvases can be open at once. Loose objects are ordinary rows with their own names, no heading. All in the order they were made (`items::top_level`, by ID), none dimmed. A canvas's row is marked only when the canvas itself is selected. Double-click renames.
- **Names:** "Canvas 1", "Canvas 2" ... given once and stored; they never change by themselves (files saved earlier the same day get names when opened). In the interface an item is called a canvas.
- **Nothing selected:** a click on the empty canvas lets go of everything (`App::nothing_selected`): no blue page edge, no marked row; the right panel shows only units and Export (all canvases ticked).
- **Guides across the file:** `Document::canvas_guides` (canvas positions, straight only). Dropped outside every page = such a guide; onto a page = that page's. `editor::guides::{Home, put}`. A guide let go on a ruler OR anywhere past it (menus, left panel) is deleted.
- **Canvases line up** with each other, loose objects and canvas guides while dragged (red lines, pink equal gaps; `snap::{canvas_targets, move_item}`); loose objects line up with the canvases' pages. Canvases may touch.
- **Speed of long texts:** it was the drawing, not the text engine (laying out 1.1 million letters takes 0.1 s). See `big-documents.md`.

## After the owner's second test (29 Dec)

- **List:** canvases, pages and groups that opened by themselves close again when something else is worked in; what was opened with its arrow stays open (`PagesPanel::by_hand`). A scrollbar. Dragged layers can go onto another canvas's row or page, from the loose objects onto a page, and out of every page (dropped on the "Canvas" title, a loose object or below the list): `items::send`. Linked text stays.
- **A canvas selected by its name or row** (`App::whole_item_selected`; a click on its page does NOT select it, but Alt distances work then too): Delete / Backspace, Ctrl+C / X / V, Ctrl+D, Alt+drag (`items::{snapshot, insert_copy}`), and Alt shows the space to the canvas or loose object under the mouse. A copied canvas can only be pasted in the same window: only a number goes on the clipboard. The view does not jump for copies and deleting.
- **"0" / Ctrl+0** among loose objects fits the selected ones (`App::fit_view`); the holder's own page is 1 mm large.
- **Guides:** a click selects one (blue), Delete / Backspace takes it away. (It never worked before; only dragging onto the ruler.)

## After the owner's third test (29 Dec)

- **Copied canvas:** its text is placed on all its pages when it goes in (`items::place_text_of`, from `InsertItem`); before, only the next change of that canvas did it.
- **Pages between canvases:** a page picture in the list, also one of a canvas not worked in, can be dragged between the pages of any open canvas, or onto a canvas's row (after its last page): `items::send_page`, `PagesPanel::page_drop`. The page keeps its size and objects; margins and columns it did not have itself follow the new canvas. A page with linked text stays (message). A canvas whose only page is dragged away goes away (one undo step brings it back).
- **Alt distances:** also after a click on a canvas's page (nothing on it selected), and from a selected object to another canvas. The line is drawn at the mouse's height (`measure::Distance::near`); it used to be at the middle of both canvases, out of sight for long ones.

**Precision far away (measured 29 Dec in Scribus 1.6.5: pairs of 20 mm squares 5 mm apart in a hand-made PDF, saved as .sla).** DesignApp counts in whole units and is exact everywhere. Other programs often keep positions as short numbers whose steps get coarser with the distance from the page's corner, and each edge is rounded on its own, so sizes and gaps change too:

| Distance from the page | Size of 20 mm | Gap of 5 mm |
| --- | --- | --- |
| 1 m | 19.999-20.003 | 4.999 |
| 4-30 m | 20.003 | 4.974-5.009 |
| 100 m | 19.756 | 5.292 |
| 1 km | 21.167 | 3.528 |

It concerns only loose objects, in the working PDF, opened in another program: every canvas's page is written from its own corner, wherever it stands. 

**The canvas is 1 x 1 km** (owner, 29 Dec 2026): 500 m each way from its middle (`items::CANVAS_HALF_MM`). `items::keep_inside` runs after every change (`history::settled`, and after a drag in `App::settle_on_item`): a canvas or an object on no page that went past the edge comes back to it, in the same undo step; objects moved together keep their places to each other; a short message says why. A long book may go on below the edge: only its first page has to be on the canvas. Scrolling stops when the middle of the window reaches the edge. A selected loose object more than 30 m from every page (`FAR_MM`) shows a note in the right panel. The file format did not change.
