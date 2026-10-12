# DesignApp roadmap (DRAFT: feature lists are proposals until the owner approves them)

## Principles
- Version order: DTP first, then vector tools, then raster tools. UI grows along the way.
- Each version must be usable on its own and print-reliable before the next one starts.
- Everything MIT/Apache/BSD only. Nothing proprietary (no Pantone, no Adobe formats beyond open PDF).

## Foundation (v0.x): the build steps in ARCHITECTURE.md
Setup, document model, PDF-with-embedded-data save/load, app shell (menu bar, page view, pages panel), text engine, DTP layout, color/ICC/FOGRA, print export, import.

## v1.0: "DTP release"
Documents and pages
- New document dialog with presets (A-series, custom size, mm, bleed, margins, columns, facing pages)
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
- Save/open own working PDF (embedded data), import images (PNG, JPEG, TIFF, WebP), import SVG (own importer), import PDF (best-effort editable)
Quality
- Undo/redo, autosave and crash recovery, keyboard shortcuts, light menu-bar UI with system font

## v1.x: DTP depth
Tables, footnotes/endnotes, table of contents, index, cross-references, data merge (variable data), booklet/imposition, import IDML (open XML format), spell check (license check needed), more export formats.

## v2.0: Vector tools
Pen and node editing, boolean operations, shape builder, gradients and patterns, stroke options, text on path, symbols/components, icon and logo workflows, SVG export, color-aware effects.

## v3.0: Raster tools
Non-destructive image adjustments, crop/mask, filters, layers, brushes, retouching, CMYK-aware conversion, PSD import.

## v4.0: Platform and UI growth
Docking panels, themes, customizable shortcuts, command palette, low-hardware edition, other OS packages (Windows, macOS, more Linux formats, FreeBSD), mobile/tablet, plugins, collaboration.

## Open questions for the owner
1. Is the v1.0 list right? What is missing, what is too much?
2. Are tables, footnotes and the table of contents required in 1.0 or acceptable in 1.x?
3. Which output must be exactly right first: poster/flyer, or book interior?
4. Is spell check needed early? (free dictionaries have mixed licenses)
5. Which languages should the app UI itself be translated into?
