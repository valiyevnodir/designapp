# Big documents

Check: `cargo run --release -p editor --example many_pages -- <empty folder> [pages]` (use a folder on the real disk).

**Fixed:**
- Saving asked for the list of all pictures again for every page: 1,000 pages with photos took 3.8 s per auto-save. `FontSet::used_images` now works it out once per file written; about 0.5 s.
- Above 2,000 text frames every change laid out all text again (570 ms): `text::keep_layouts` gives room for twice the document's texts.

**Measured on 23 Dec (1,000 different 1.5 MB photos, a text on each page, 1.5 GB file):** drawing one page 4 ms; one change about 20 ms; opening 1.7 s; first save 14 s.

**Still open:**
- Memory: opening peaked at 3 GB, the tidy-up at 6.1 GB (the file is read whole, and pictures are copied while writing and checking).
- Every save writes all pages and all editable data again (8.3 MB at 1,000 pages), so `TIDY_AFTER` (10 MB, the owner's rule) rewrites the whole file about every second save. A rule relative to the file's size needs the owner's decision.
- Auto-save runs on the window's thread, so the window waits for it.
