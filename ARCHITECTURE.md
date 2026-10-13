- File extension: plain .pdf for the working file (valid PDF with embedded editable data, recognized by the app via the embedded data). A custom extension may be added later as an optional setting.

## Step 2: document model and PDF save/load

Decisions (Step 2):
- **Editable data location:** embedded file attachment inside the PDF, named `designapp-document.json`. Standard PDF feature; any PDF tool can extract it. Known risk: tools that "optimize" PDFs may strip attachments.
- **Embedded data format:** JSON (serde). Human-readable, easy to debug. The data carries a `format_version` (currently 1). Files from a newer version are refused with a clear message.
- **PDF library:** lopdf (reads and writes). It pulls in many dependencies (e.g. chrono). Revisit only if compile time becomes a problem.
- **Measurements:** whole numbers of 1/1000 PDF point (`Length` type, no rounding drift). Display units (mm, inch, pt) are a UI setting and never change stored data.
- **Model scope:** documents have pages, pages have objects. Only a rectangle object exists so far. Text comes in a later step.
- **Coordinates:** origin at the bottom-left of the page, y increases upward (PDF convention).
- **Code structure:** `crates/document` is a library with no UI code (model, PDF save, load, file access). `crates/app` uses it.
- **Safe saving:** write to a hidden temporary file next to the target, flush to disk, then rename over the target. A failed save never damages the existing file.
- **Opening non-app PDFs:** refused with a clear message for now. Importing ordinary PDFs is a possible later feature.

Notes:
- The package in `crates/app` is named `designapp` (not `app`). Use `cargo run -p designapp -- ...`.
- Licenses allowed in `deny.toml`: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, Unicode-3.0. Check with `cargo deny check licenses` after adding any library.
- Command line (temporary, until the UI exists): `designapp sample <file.pdf>` and `designapp info <file.pdf>`.
