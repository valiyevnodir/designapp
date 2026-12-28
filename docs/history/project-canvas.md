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
- **App** (`app/src/items.rs`): names above items (only with two or more; click = work there, drag = move), the "Canvas" list, item menu (rename, duplicate, delete), detached rows, export of ticked items.

**Traps:** an ID on another item is not found by `find_object`; use `InItem` or activate first. An item's own version of a master has the SAME IDs as the shared one. After `activate` in the app, call `arrived_in_item`.

**Not done:** selecting objects of several items at once; snapping to other items' objects; dragging layers in the list from one item to another; reordering items in the list.
