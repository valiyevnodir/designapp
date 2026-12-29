# Big documents

Check: `cargo run --release -p editor --example many_pages -- <empty folder> [pages] [picture KB]` (use a folder on the real disk; `1000 1500` = 1.5 GB). `memory_by_kind` (same way) shows what shapes, texts and letter places take, and the disk's speed.

**The owner's rule (23 Dec 2026): the app should use no more memory than the document's size, 0.5 to 1 GB for a 1,000-page photo document.**

**How it is kept:**
- Photos are not in memory while working: they are read from the file when drawn (Step 15d-2).
- Opening (`light.rs`): a small copy of the PDF without the pictures' bytes is built in memory and read; `Places` holds where everything really is. A file in any other form, or damaged at the end, is read whole as before. A trap: a buffer of the file's full length with untouched gaps does NOT save memory (Linux fills it in 2 MB blocks).
- Saving (`update::Prepared`): one writer for whole files and for saves added to the end. Pictures are `pdf::Later`: copied from file to file 1 MB at a time. An added save is read back and compared byte by byte (`file::append_and_check`); whole files are read back and every picture checked against its key.
- Text: the cursor and selection data (parley's layout) is kept only for the last 4 texts edited (`text::EditLayout`, `layout_for`); the letters of a run share one string (`GlyphTexts`). The layouts have a limit in bytes (`keep_layouts`: 64 MB + twice what the document needs), the longest unused go first.
- Export and printing (24 Dec): `pdf::write_print_pdf` writes straight into the file (`update::write_objects`, the same writer as saving); untouched photos are copied from the working file 1 MB at a time. Pictures made anew (cropped, made smaller, packed again) wait in a temporary file (`spill.rs`), not in memory.
- Placing (24 Dec): `editor::images::read_files` reads up to 4 files at a time and puts each picture into a `Spill` at once (JPEGs byte for byte); the next save copies them into the working file. The temporary file is in ~/.cache/designapp (exports: beside the exported file) and has no name on Linux, so it disappears by itself, also after a crash. A trap: `InFile` pictures are therefore not always in the WORKING file; the save's layout says which are.
- After placing, exporting, saving and tidying, freed memory is handed back to the system (`render::give_back_memory`).
- Balanced mode keeps up to 512 MB of screen copies of pictures (1.5 GB before).
- Tidy-up while working (`tidy_due`): when the replaced parts reach 10 MB AND a quarter of the file (owner, 23 Dec 2026, answer A). On closing (`tidy_due_on_close`; owner, 24 Dec 2026): only when a photo was deleted or a tenth of the file is replaced parts. Opening works the waste out from the file (everything small before the newest save, `layout_of`), so it adds up over sessions.

**Measured, 1,000 pages with 1,000 photos of 1.5 MB (release build):**

| | before | 23 Dec |
| --- | --- | --- |
| opening | 1.7 s, 3 GB | 0.14 s, 52 MB |
| tidy-up, highest memory | 6.1 GB | 0.3 GB |
| auto-save | 0.5 s | 0.4 s |
| the window after 500 pages | not measured | 317 MB |

24 Dec (release build): 100 photos of 5 MB placed: highest 45 MB (528 MB when they wait in memory). Print PDF of 300 pages with 1.5 MB photos: 0.46 s, 31 MB (before: 1.15 s, 1.3 GB, which includes the test program reading the whole file).

A text of 2,000 letters: 282 KB -> 71 KB. From the disk (the owner's SSD): 4 KB in 0.08 ms, a 1.5 MB photo in 1.6 ms; an object from memory in 0.000006 ms. Shapes take 0.6 KB each, so they stay in memory.

**Still open:**
- Auto-save runs on the window's thread, so the window waits for it (0.4 s at 1,000 pages). Every save writes all pages and all editable data again.
- One picture placed with File > Place image, or a pasted picture without a file, still waits in memory until the next auto-save; a TIFF with several pages is held while its page is chosen.

**No size limit (24 Dec 2026):**
- Up to 10 GB a file ends in the classic table (10 digits per place). With anything further on, `write_objects` writes the newer form (a cross-reference stream, PDF 1.5; 6 bytes per place = 281,000 GB); it may follow classic tables. `light.rs` reads both. Checked with an 11 GB copy (mostly a gap) of a real document: opens in 49 ms, poppler and Ghostscript draw every page the same as from the small file.
- A save cut off halfway is recovered without reading the file whole (`file::recover_light`). lopdf counts places with 32 bits, so a file over 4 GB is ONLY ever read this way; one that another program changed is refused, not treated as damaged.
- Pictures over 512 MB unpacked are accepted (that was the image library's own limit); one picture must still fit in memory. One TIFF export of many pages stops at 4 GB with a message (before: a broken file).
- What stays: a page side of 5,080 mm (PDF; UserUnit is planned), exported pictures up to `MAX_EXPORT_SIDE` pixels a side, texts and shapes are in memory, a tidy-up needs free space as big as the file.

**What saving writes to the disk (24 Dec 2026):** the owner's 12 pages (58 MB): 0.09 MB per auto-save; 1,000 pages: 6 MB. Tidy-ups while working add about 4 times that. Closing used to write the whole file after any change, by far the most for big files; now see `tidy_due_on_close` above. The owner's SSD: 15.8 TB written so far, 3% worn by its own count.

**Drawing long texts (28 Dec 2026; the owner's book, 403 pages, 1.1 million letters):** every frame filled the outline of every visible letter anew, also in the left panel's page pictures (27 ms) and the interface's own words (10 ms). Now letters up to 7 pixels high come from a kept picture of their frame's text (`render/src/small_text.rs`, 48 MB at most, only for the window, never for exports), and the interface's words and icons from small pictures (`ui::stamp`). In the real window (no graphics card used): scrolling 5-15 -> 30-43 frames/s, a frame while the mouse moves 104 -> 7 ms. The dev build is only 10-30% slower than the release build.
Still open: letters bigger than 7 pixels are filled each time (6-9 ms a page); pages coming into view for the first time cost 1-3 ms each.

**Typing, saving and zooming in long books (29 Dec 2026).** One book = 403 pages, 1.1 million letters; six = six such canvases.
- A typed letter: 60 -> 22 ms (one), 127 -> 23 ms (six). Unchanged paragraphs are taken over (`text/flow.rs`, `paragraphs_like`); what the waiting canvases' texts use is known (`Item::text_use`).
- A save after a change: 2.1 s and 30 MB -> 0.7 s and 1.3 MB (one); 10 s and 84 MB -> 2.1 s and 3.8 MB (six). The pages' drawings were stored unpacked and all written again each time. Now they are packed (`FlateDecode`) and one that did not change is referred to (`FileLayout::pages`, by `page_key`); finished drawings of flowing text are kept from save to save (`pdf_text::Kept`), and with them the letters' numbers in the fonts, which must not change while a file is only added to.
- **Kept pictures of text (rebuilt 29 Dec; the gray boxes of the first version are gone, the owner disliked them):** `small_text.rs`. A picture belongs to what a frame LOOKS like (`text::look_number`), not to its layout, so a letter typed on page 1 leaves the pictures of the other pages good. Missing ones are made by background threads; until then the page shows another size of itself, or what it showed before. A small picture of every page (1/4 pixel per point) is made when nothing else goes on (`prepare_text`). One byte a pixel, at most 96 MB (Light mode 24 MB); pictures at rest are the same to the pixel as text drawn directly (tested).
- **Typing in a long text** places only the changed paragraph again and takes over the rest where it lands in the same spot (`text/flow.rs`: `LastPlaced`; a test compares 160 random changes with placing all from the start). A picture of the window while typing in the 403-page book: 7-9 ms.
- Measured on the hidden display, without a graphics card, 403 pages, before -> after this rebuild's second half: scrolling 35-42 -> 67 pictures a second. The slowest single picture while zooming quickly is still 45-125 ms.
Still open: the FIRST save of a long text (new, or a file opened from outside the library) takes about 5 s a book and the window waits for it; it lays out every page.
