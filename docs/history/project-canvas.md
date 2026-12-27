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
