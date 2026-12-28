# Checking DesignApp without the owner's screen

Collected from the step notes (docs/history); read when a change must be seen running.

## Hidden display
- Start a private desktop: `kwin_wayland --virtual --xwayland --socket wl-test`. Its Xwayland was `:1` in earlier sessions; check.
- Run the app on it: `env -u WAYLAND_DISPLAY DISPLAY=:1 XDG_CONFIG_HOME=<scratch> DESIGNAPP_CPU=1 target/debug/designapp <file>`. Without `DESIGNAPP_CPU=1` the picture can stay stale.
- Always use a scratch `XDG_CONFIG_HOME` and a scratch library folder, never the owner's.
- Screenshot: find the window with `xwininfo -root -tree`, then `xwd -id <window>`.
- Mouse and keys: python-xlib with XTEST; window coordinates through `root.translate_coords(win, x, y)`.
- Clipboard: `DESIGNAPP_CLIPBOARD_SOCKET=wl-test` uses the hidden desktop's clipboard.
- Screen readers: pyatspi reads the whole accessibility tree.
- Stop ONLY your own processes, by PID. Never `pkill -f`: it can close the owner's running app, or your own shell.
- Not testable there: moving and resizing the window, real file dialogs, the print window, drag-and-drop, the touchpad.

- Ready-made: `tools/hidden-display/run.sh <scratch folder> <script.py> [file]` starts the desktop and the app, plays a small script (`click`, `drag`, `key`, `shot`; see `drive.py`), stops both and leaves the pictures in `<scratch>/shots` and the frame times in `app.log`.

## Screen against PDF
- Examples that draw the same thing on screen and in the PDF: `cargo run -p render --example <name> -- out.ppm out.pdf` (`turn_check`, `dash_check`, `sides_check`, `arrow_check`); screen only: `text_check`, `pages_check`, `label_check`, and `-p ui --example bar_check`.
- PDF for print: `cargo run -p document --example print_check -- out.pdf`.
- Compare with Ghostscript; look inside with `pdfinfo -box`, `pdffonts`, `pdfimages`, `pdfdetach`, `pdftotext`.
- Scribus is a Flatpak here (`net.scribus.Scribus`, 27 Dec 2026): `flatpak run --filesystem=<scratch> --env=HOME=<scratch> net.scribus.Scribus`. Opening a PDF asks a question even with `-g`, so run it on the hidden display (`--nosocket=wayland --socket=x11 --env=QT_QPA_PLATFORM=xcb`), Esc for "New Document", Return for "PDF-Import". Read the result from a saved .sla (`saveDocAs`): `getAllObjects()` leaves out everything outside the page. End the script with `scribus.fileQuit()`; never `flatpak kill`, it can close the owner's own Scribus.
- Scribus without a window (when `scribus` is installed directly): `HOME=<scratch> QT_QPA_PLATFORM=offscreen scribus -g -ns -py script.py`.
- Inkscape: always inside `dbus-run-session` with its own `XDG_CONFIG_HOME`, or the file opens in the owner's running Inkscape.

## Timing
- `cargo run --release -p render --example timing` (also `image_timing`), `-p editor --example save_timing`.
- Switches: `DESIGNAPP_FPS=1`, `DESIGNAPP_PICTURES=1`, `DESIGNAPP_COPY_TIMING=1`, `DESIGNAPP_CPU=1`.
- Big scratch builds go on the real disk, not in /tmp (it lives in memory, 7.5 GB).
