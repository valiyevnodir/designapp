# Typography: how print programs measure text, and the tools a DTP app needs

Research notes (23 Nov 2026) for the owner's question: "calibration, proper
rules, necessary tools". Facts marked (verified) were checked in sources;
the rest is general knowledge, marked (believed).

## Calibration: how text is measured

| What | InDesign / Scribus (print) | Figma / CSS (screen) | DesignApp now |
|---|---|---|---|
| Type size | points; the size of the font's "em" box (verified for InDesign: kerning and tracking are in 1/1000 em) | same | same (pt) |
| Letter spacing | InDesign: tracking in 1/1000 em (verified); Scribus: % of the size (believed) | % of the size | % of the size, stored as 1/1000 em (1% = 10/1000 em): same scale as both |
| Kerning | font's own kern pairs ("metrics", verified) or computed from shapes ("optical", verified) | font's kern pairs | font's kern pairs (metrics) |
| Line spacing (leading) | measured BASELINE TO BASELINE; InDesign's "Auto" = 120% of the size (believed) | a line box; the extra space is split half above, half below each line (CSS half-leading, believed) | like Figma/CSS (parley; believed) |
| Where the first line sits | "first baseline offset" of the frame: Ascent (default), Cap height, x height, Leading, Em box, Fixed (verified) | half the extra line space above the first line | like Figma/CSS |

What this means: our sizes and spacing NUMBERS match the other programs; the
POSITION of lines inside a frame follows the screen convention. For print
(frames on a margin, a baseline grid, matching InDesign/Scribus layouts) the
print convention is better: baseline-to-baseline leading and a choosable
first-baseline offset. This is the one calibration change recommended now.

## Tools a complete DTP app needs (typesetting)

Characters:
- OpenType features: ligatures (on), kerning (on), small caps, old-style and
  tabular figures, fractions, stylistic sets, super/subscript (real glyphs).
- Baseline shift; all caps / small caps as a style; underline, strikethrough.
- Optical kerning (for fonts with poor kern pairs and mixed sizes).
- Language per text (needed for hyphenation, quotes, spell check).
- Special characters: non-breaking space, thin and en spaces, em/en dashes,
  discretionary hyphen, smart quotes per language.

Paragraphs:
- Space before / after; first-line indent; left / right indents; tabs.
- Hyphenation (by language, with min word length and zone).
- Justification settings: word spacing (min / desired / max), letter spacing
  and glyph scaling limits; a paragraph-wide line breaker (Knuth-Plass, like
  InDesign's "Paragraph Composer") for even grey on justified text.
- Widows and orphans control, keep with next, keep lines together.
- Drop caps; optical margin alignment (hanging punctuation).
- Baseline grid (document-wide, align paragraphs to it).

Text frames:
- Columns inside a frame with a gutter; inset (padding).
- First baseline offset (see above); vertical alignment (done).
- Threaded frames and overflow to new pages; story editor (planned).
- Text wrap around objects.

Document:
- Named character and paragraph styles (change one, all follow).
- Find / replace (also by style); spell check (planned later).
- Right-to-left and vertical text (parley handles direction; vertical later).

## Sources

- InDesign first baseline offset options: Adobe community and CreativePro
  ("Understanding the First Baseline Position of Text"), InDesign scripting
  DOM `FirstBaseline` (CAP_HEIGHT, X_HEIGHT, ...).
- InDesign kerning and tracking (1/1000 em, metrics and optical kerning):
  helpx.adobe.com/indesign/using/kerning-tracking.html
- Figma line height and letter spacing as % of the size: Figma community
  forum threads on percentages.
