# Hyphenation, baseline grid, tables (owner's answers, 2 Jan 2027; not built yet)

**Hyphenation.** The owner asked afterwards whether it is needed at all: answer that first.
1. All languages of the `hypher` library (48, MIT OR Apache-2.0), plus Uzbek (our own rules; the library has none) and Esperanto (not in the library; patterns by S. B. Pokrovsky exist in hyph-utf8, LPPL).
2. The LPPL license is allowed for word-break lists (Russian, Turkish, Ukrainian, Italian, Danish, Esperanto), for nothing else.
3. The app guesses the language from the letters; it can be changed for any text.
4. Off at first, a switch per paragraph or style; older files do not change.

**Baseline grid.** 5. Set once per canvas. All text follows it; a paragraph can be taken off it (Claude's choice).

**Tables.** 6. An object of its own, like a frame. 7. A long table goes on on the next page, its header row repeated. 8. A cell holds text, or a picture as its background. Claude's choices: rows grow with their text; pasting from a spreadsheet makes a table.

**Selection.** 9. Across pages and canvases: done (`small-fixes-grid-gaps.md`).
