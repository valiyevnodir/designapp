# Version history (owner's answers, 29 Dec 2026)

1. **B:** the switch "Keep in the file" is per document and off at first. Off: everything is remembered until the document is closed.
2. **B:** a clock button in the toolbar opens the list; no message when something undone is kept.
3. **B:** a click on a version goes there at once. Doing something there starts a new line; nothing is ever lost.
4. **A:** for one canvas: "Bring back only ..." and "Put ... beside as a new canvas" in the row's menu (right click or the three dots). The list can show one canvas's changes only.
5. **A:** in the file, everything for 30 days, then the last version of each hour worked, plus the end of every line. Deleted photos stay while a kept version uses them.
6. **A:** versions can be named; named ones are never removed automatically or by clearing.
7. **A:** Ctrl+Shift+S first asks "With history / Without history" (our own box: the desktop's file window has no place for choices).
8. No limit on the number of lines; only age (answer 5) and storage count. So the list shows ONE line, and a row "N other lines" where others start, which unfolds.

**After the owner's first test (2 Jan 2027):**
9. The history is shown as a graph, with a button to show it as the list. Not chosen: the list with Light memory use, else the graph (`Settings::history_graph`).
10. The limit is time, not a number of steps. "30 days in full / Everything" (shown while "Keep in the file" is on) is the document's own: with Everything nothing is ever thinned out (`/KeepAll` in the catalog's `/DesignAppHistory`). Back to 30 days: what is too old goes when the file is opened the next time.

11. **Ctrl+Z follows the lines** (2 Jan 2027): to the step before on the line the document is on, and at the line's start on to the one it came from; Ctrl+Shift+Z goes back the way it came, else along the line. Going to a version is not a step itself. It also works past the moment the file was opened, when its history is kept.
12. **Deleting** (right click on a dot, its text or the line): "from this step on" or "this whole branch", with everything made from it. Asked first, cannot be undone. When the document is in there, it goes to the step before.

Claude's own choices (no objection): "Clear old versions..." says how much smaller the file gets; switching off asks whether to keep or delete what is in the file; quick steps of the same kind share a row; older files open, their history starts then.

## Storage (measured 29 Dec on about 60 of the owner's files, `cargo run --release -p document --example history_size -- files`)

- One step: 0.2-2.4 KB, also in books of 1,000 pages. 1,000 steps: about 1-2.5 MB.
- The first version: 1-9 KB for normal documents, about 260 KB for a text of 165 pages, 1.1 MB for 1,033 pages.
- Storing one step takes 1-6 ms, in the 1,033-page book about 0.25 s (in the background).
- Photos are stored once; a deleted one stays as long as a kept version uses it.

## How it is built

- **The tree** (`document/src/history.rs`): every state is a `Version` with the one it was made from. While the app is open, each step is a `Link` whose command always leads AWAY from where the document is; going over it turns it round. So everything that hangs together can be reached without storing anything. States read from the file have no links: then the stored state is swapped in, and whatever was not stored yet is stored first. Ways over 50 steps take that road too when everything is stored.
- **Deleted versions** are listed as `gone` in the next pack, and the file is written anew without them when it is closed at the latest. Before anything goes (also thinning and clearing), the others keep their places in the graph (`Version::dot`).
- **Drags that change the document live** must use `History::take_back` to replace their own step, not `undo`: else every mouse movement would leave a line.
- **`execute_joined`** makes a step of its own when another line starts at the latest step, or after a minute of typing once that text was stored.
- **Stored states** (`versions.rs`): the document's JSON cut into pieces of about 1 KB, named by their content (FNV-1a, 128 bits), each kept once. Lists and long texts are cut where their content says so, so typing in a long text adds only a few pieces. Every state is read back when it is stored.
- **In the file** (`pdf.rs`, `load.rs`): the catalog's `/DesignAppHistory << /Newest pack /Paused bool >>`; packs are compressed streams (`/Type /DesignAppVersions`), one more with each save, each naming the one before (`/Before`) and the pictures and fonts that came with it. The document itself does not need them. A pack's text: a first line `{"at", "versions"}`, then one line per piece: key, space, JSON.
- **Saving** (`editor/src/session.rs`): `Keeping::{No, Yes, Paused}`. The background save stores the new states and writes a pack; whole files (`Whole`) hold only what kept versions need and are read back and compared. If the history cannot be read any more, the document is saved all the same and a message says so.
- **One canvas** (`items::with_item_from`): settings, styles and masters that differ from the shared ones now become the canvas's own ("detached").
- **The list**: rows in `editor/src/history_view.rs`, drawn in the right panel's place by `app/src/history_panel.rs`; only the rows in view are made.

- **The graph** (`history_view::graph`) is a fixed picture (owner, 2 Jan 2027: a graph whose lines changed places and colours, and folded some, was confusing). Every version has its row, newest first. Lanes and colours are given in the order things were done and depend only on what came before; going somewhere or adding a step never changes what is drawn (tested with trees made by chance). The first step from a version goes on with its line, any other starts one. A lane is used again only when its line ended before the new one starts. Only the ring (where the document is) moves. A dot can be clicked like its row (`Control::Row::dot`).
- **Too narrow:** the words keep `TEXT_W`; lanes that do not fit are left out with a note ("6 lines don't fit"), "Widen", arrows to move sideways, and a small coloured arrow on the rows of hidden lanes. The history has its own panel width (`Settings::history_width`), up to what leaves the canvas 280 pixels.
- With "This canvas" or "Named" it is always a plain list.

**Not done:** two lines cannot be merged (copy and paste between them works); on Windows the times will be world time until `history_view::local` gets its own call there.
