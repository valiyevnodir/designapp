# DesignApp roadmap

What comes next is in "The order of work" (owner, 24-26 Dec 2026). The rest is the wider plan of 20 Nov 2026; where they differ, the order of work counts. Finished steps: `docs/history/`.

## The order of work (rest of the DTP version)
Each step starts with its own questions to the owner.

1. **Small fixes** (done, 27 Dec): the 3x3 reference grid applies to resizing, moving, rotating and typed numbers; equal gaps between objects shown like in Figma, not as red lines.
2. **Project canvas** (done, 29 Dec): several frames and books in one file, on one canvas of 1 x 1 km; answers in `docs/history/project-canvas.md`.
3. **Version history** (done, 2 Jan 2027): go back to any earlier state of a document, also after closing it, with every branch kept; answers in `docs/history/version-history.md`.
4. **Hyphenation** (questions among others: which languages), with the **baseline grid** (added 26 Dec).
5. **Two-language books** (added 26 Dec): two texts side by side, one on the left pages and one on the right pages (or in two columns), that add pages together; optionally with paragraphs starting at the same height.
6. **Attachment grid** (3x3, right panel, like Figma's constraints): each object remembers the side it holds on to when its frame or page is resized.
7. **Tables.**
8. **Masking,** with **turning a photo inside its frame** (straightening, added 26 Dec).
9. **Colour:** CMYK, a global colour-mode switch, **named colours** that change everywhere at once; with **object styles** (fill, outline, corners and wrap under one name, like text styles; both added 26 Dec).
10. **Small books on larger paper** (with vertical spreads), with the **check before printing** (added 26 Dec).
11. **Fonts:** Google Fonts, then other free libraries; "Noto Fallback" as ONE entry in the font list that picks the installed Noto font needed.
12. **Files, in rounds** (each reader's licence checked first):
   - a. BMP, AVIF, JPEG XL
   - b. TXT, MD, CSV, TSV
   - c. SVG, Inkscape SVG
   - d. PDF import, AI, UserUnit: text of PDFs not made by us stays editable with no letter moving or changing shape; glyphs from the embedded font, outlines when the font's licence does not allow it
   - e. super compatible PDF
   - f. SLA, IDML, then INDD marked experimental (candidate: github.com/storytold/indd-utils; its licence and what it reads are NOT checked by us yet)
   - g. DOCX, ODT, XLSX, ODS, PPTX, ODP, ODG
   - h. ORA, KRA, XCF
   - i. DXF, HTML
   - j. after legal checks: DWG, CDR, AF, FIG, EPS
13. **MCP** (lets AI assistants work with the app).
14. **Plugins** (other apps add functions).
15. **KDE .colors themes,** with the final redesign.

The places of the tools added on 26 Dec were chosen by Claude (owner: "add the missing features"); the owner can move them.

**Decided:** the base file always stays PDF, never DXF. PDF has no millimetres of its own, so our exact units travel inside it (the embedded JSON). To ask in the DXF round: an optional DXF attached inside the PDF for CAD users.

## Rule: nothing is set permanently (non-destructive editing, owner, 26 Dec 2026)
Every tool keeps the original and stores a setting that can be changed or switched off later, also after saving and reopening. Checked on 26 Dec:
- Already so: cropping, photo modes and ppi, see-through background, rotation and flipping, corners, dashes, arrowheads, opacity, capitals and other type options, named styles, columns, text wrap, linked frames, auto layout, masters. Pictures are stored whole; export settings touch only the exported file.
- Not so: undo ends when the document is closed; a deleted photo leaves the file at closing; ungrouping loses the group's name and opacity (only undo brings them back).

## Principles
- Version order: DTP first, then vector tools, then raster tools. UI grows along the way.
- Each version must be usable on its own and print-reliable before the next one starts.
- Everything MIT/Apache/BSD only. Nothing proprietary (no Pantone, no Adobe formats beyond open PDF).

## Foundation (v0.x): the build steps in ARCHITECTURE.md
Setup, document model, PDF-with-embedded-data save/load, app shell (menu bar, page view, pages panel), text engine, DTP layout, color/ICC/FOGRA, print export, import.

## v1.0: "DTP release"
Documents and pages
- No "new document" dialog (owner, 20 Nov): New simply opens a document; size, margins, bleed and the rest are changed afterwards in the page panel (done in Steps 10-11)
- Multiple pages, add/delete/reorder/duplicate pages, pages panel, master pages, automatic page numbers
- Rulers, guides, margin and column guides, baseline grid, snapping
Text
- Text frames, linked frames (threading), overflow indicator, columns
- Character and paragraph styles, OpenType features, variable fonts, kerning/tracking, hyphenation and justification
- All scripts: Latin, Cyrillic, Greek, Arabic, Hebrew (right-to-left), CJK, Indic
- Find and replace, missing-font warning and fallback
Objects
- Rectangle, ellipse, line, polygon, simple paths; fill, stroke, opacity, corner radius
- Place images (embedded or linked), crop, fit modes; group, align, distribute, arrange
Color
- Swatches (CMYK, RGB, gray, own spot colors), ICC profiles, FOGRA defaults, soft-proof view, ink-total check
Output
- Clean PDF/X-4 export (PDF/X-1a optional), bleed and crop marks, font embedding with permission checks, preflight panel
- Export PNG/JPEG for screen
File support
- Save/open own working PDF (embedded data), import images (PNG, JPEG, TIFF, WebP), import SVG (usvg, approved), import PDF (best-effort editable)
- Owner's list (20 Nov) to support: Scribus (.sla), Inkscape SVG, ArtCraft's native files (DesignCraft, VectorCraft, PhotoCraft; open-source Rust apps, Apache-2.0 / MIT), ODF (OpenDocument), EPS, WebP; text from Markdown (.md), Word (.docx, Office Open XML, ISO/IEC 29500) and plain text (.txt)
- Other apps' formats (Adobe .ai, .psd, .indd, Affinity .af, ...) are welcome wherever a legal reader exists (owner's rule: legally usable in MIT software); each is checked before adding
- "Super compatible" export for people using other apps (Figma, Scribus, InDesign, Affinity, ...): ONE zip with a PDF in which guides become lines of no thickness, plus all images, vector parts (SVG), the text AS A .docx (all styles kept: fonts, sizes, weights, alignment), an SVG of the layout with an OUTLINE of every frame (position and size, so the layout can be rebuilt in any app), and the fonts (only fonts whose licenses allow it, checked one by one). Reason (owner, 21 Nov): no PDF importer keeps text formatting (tested: Inkscape joins lines but splits styles, LibreOffice Draw joins styles within a line but not lines, Scribus joins lines but loses fonts); full fidelity comes from native exports (.sla, .odg) and this zip. The owner may add more files to the zip: ask when this is built.
Quality
- Undo/redo, autosave and crash recovery, keyboard shortcuts, light menu-bar UI with system font

## v1.x: DTP depth (still the DTP phase, before vector tools)
Tables, footnotes/endnotes, table of contents (owner, 20 Nov: DTP features, in 1.x), index, cross-references, data merge (variable data), booklet/imposition, import IDML (open XML format), spell check (owner: later; dictionary licenses checked one by one), more export formats.

## v2.0: Vector tools
Pen and node editing, boolean operations, shape builder, patterns, stroke options, text on path, symbols/components, icon and logo workflows, SVG export, color-aware effects.

## v3.0: Raster tools
Non-destructive image adjustments (brightness, contrast, saturation, black and white, one-colour tint), gradients, soft fading edges, blend modes and shadows (owner, 26 Dec: all of these here, not in the DTP version), crop/mask, filters, layers, brushes, retouching, CMYK-aware conversion, PSD import.

## v4.0: Platform and UI growth
Docking panels, themes, customizable shortcuts, command palette, low-hardware edition, plugins, collaboration.
Note (17 Nov): the platforms are no longer a v4.0 item. GTK is replaced by our own pure-Rust UI right after the text engine, so the app can reach Windows, macOS, Linux (all package formats), FreeBSD, Android, iOS/iPadOS and the web (see CLAUDE.md, Platforms).

## Decided (20 Nov 2026)
- Text work is tuned first for posters and flyers (few words, large type, exact placement); book interiors (long threaded text, hyphenation) build on it.
- UI languages: English ONLY until right before a real release (after the raster tools and the UI work); then English, Russian, Uzbek (Latin alphabet, the new one), Esperanto, and as many well-known languages as possible. All UI text lives in one place from the start of our own UI, so translating is easy later.
- Default typeface for typing and for the UI: Source Sans 3 (variable, with italic; about 1 MB; SIL Open Font License). Added when text needs it, not before.

## Open questions for the owner
(none right now)
