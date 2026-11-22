# DesignApp roadmap (owner's answers of 20 Nov 2026 included; still a draft where marked)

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
Pen and node editing, boolean operations, shape builder, gradients and patterns, stroke options, text on path, symbols/components, icon and logo workflows, SVG export, color-aware effects.

## v3.0: Raster tools
Non-destructive image adjustments, crop/mask, filters, layers, brushes, retouching, CMYK-aware conversion, PSD import.

## v4.0: Platform and UI growth
Docking panels, themes, customizable shortcuts, command palette, low-hardware edition, plugins, collaboration.
Note (17 Nov): the platforms are no longer a v4.0 item. GTK is replaced by our own pure-Rust UI right after the text engine, so the app can reach Windows, macOS, Linux (all package formats), FreeBSD, Android, iOS/iPadOS and the web (see CLAUDE.md, Platforms).

## Decided (20 Nov 2026)
- Text work is tuned first for posters and flyers (few words, large type, exact placement); book interiors (long threaded text, hyphenation) build on it.
- UI languages: English ONLY until right before a real release (after the raster tools and the UI work); then English, Russian, Uzbek (Latin alphabet, the new one), Esperanto, and as many well-known languages as possible. All UI text lives in one place from the start of our own UI, so translating is easy later.
- Default typeface for typing and for the UI: Source Sans 3 (variable, with italic; about 1 MB; SIL Open Font License). Added when text needs it, not before.

## Open questions for the owner
(none right now)
