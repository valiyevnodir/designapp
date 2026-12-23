# Big documents

Check: `cargo run --release -p editor --example many_pages -- <empty folder> [pages] [picture KB]` (use a folder on the real disk; `1000 1500` = 1.5 GB). `memory_by_kind` (same way) shows what shapes, texts and letter places take, and the disk's speed.

**The owner's rule (23 Dec 2026): the app should use no more memory than the document's size, 0.5 to 1 GB for a 1,000-page photo document.**

**How it is kept:**
- Photos are not in memory while working: they are read from the file when drawn (Step 15d-2).
- Opening (`light.rs`): a small copy of the PDF without the pictures' bytes is built in memory and read; `Places` holds where everything really is. A file in any other form, or damaged at the end, is read whole as before. A trap: a buffer of the file's full length with untouched gaps does NOT save memory (Linux fills it in 2 MB blocks).
- Saving (`update::Prepared`): one writer for whole files and for saves added to the end. Pictures are `pdf::Later`: copied from file to file 1 MB at a time. An added save is read back and compared byte by byte (`file::append_and_check`); whole files are read back and every picture checked against its key.
- Text: the cursor and selection data (parley's layout) is kept only for the last 4 texts edited (`text::EditLayout`, `layout_for`); the letters of a run share one string (`GlyphTexts`). The layouts have a limit in bytes (`keep_layouts`: 64 MB + twice what the document needs), the longest unused go first.
- Balanced mode keeps up to 512 MB of screen copies of pictures (1.5 GB before).
- Tidy-up while working (`tidy_due`): when the replaced parts reach 10 MB AND a quarter of the file (owner, 23 Dec 2026, answer A). On closing: always, as before.

**Measured, 1,000 pages with 1,000 photos of 1.5 MB (release build):**

| | before | 23 Dec |
| --- | --- | --- |
| opening | 1.7 s, 3 GB | 0.14 s, 52 MB |
| tidy-up, highest memory | 6.1 GB | 0.3 GB |
| auto-save | 0.5 s | 0.4 s |
| the window after 500 pages | not measured | 317 MB |

A text of 2,000 letters: 282 KB -> 71 KB. From the disk (the owner's SSD): 4 KB in 0.08 ms, a 1.5 MB photo in 1.6 ms; an object from memory in 0.000006 ms. Shapes take 0.6 KB each, so they stay in memory.

**Still open:**
- Auto-save runs on the window's thread, so the window waits for it (0.4 s at 1,000 pages). Every save writes all pages and all editable data again.
- Export and printing still build the whole PDF in memory.
- Placing many photos at once keeps them in memory until the next auto-save; a file with a damaged end is read whole.
- The PDF library counts places in a file with 32 bits: files over 4 GB cannot be opened again.
