# DesignApp's interface texts in English. Each line: a name = its text.
# Translations are files like this one (ru.ftl, uz.ftl, ...) with the same
# names. { $name } is filled in by the app. Plurals:
#   { $count -> [one] 1 object *[other] { $count } objects }

## The window

window-title = { $name } — DesignApp
window-close = Close
window-maximize = Maximize
window-restore = Restore
window-minimize = Minimize

## The toolbar

tool-select = Select and move (V)
tool-rectangle = Rectangle (R)
tool-ellipse = Ellipse (O)
tool-line = Line (L)
tool-text = Text (T)
bar-zoom = Zoom (100% = actual size)
bar-undo = Undo (Ctrl+Z)
bar-redo = Redo (Ctrl+Shift+Z)
bar-reference = Reference point: what x and y measure
bar-objects = { $count ->
    [one] { $count } object
   *[other] { $count } objects
}
bar-selection = x { $x }   y { $y }   w { $w }   h { $h }
bar-page-of = page { $page } of { $pages }
bar-mouse = x { $x }   y { $y }

## The save state (the icon in the title row)

save-untouched = New document: saved as soon as you change something
save-pending = Changes not saved yet: saving in a moment (click to save now)
save-saved = Saved and checked by reading the file back
save-failed = Not saved: { $problem } (click to try again)

## The menus

menu-search-commands = Search commands…
menu-new-document = New document
menu-new-window = New window
menu-open = Open…
menu-place-image = Place image…
menu-save-now = Save now
menu-save-a-copy = Save a copy…
menu-export = Export…
menu-print = Print…
menu-choose-library-folder = Choose library folder…
menu-quit = Quit
menu-undo = Undo
menu-redo = Redo
menu-cut = Cut
menu-copy = Copy
menu-paste = Paste
menu-duplicate = Duplicate
menu-delete = Delete
menu-select-all = Select all
menu-find = Find and replace…
menu-fit-the-page = Fit the page
menu-zoom-in = Zoom in
menu-zoom-out = Zoom out
menu-actual-size = Actual size
menu-screen-size = Screen size…
menu-rulers = Rulers
menu-guides = Guides
menu-margins = Margins
menu-bleed = Bleed
menu-lock-guides = Lock guides
menu-snapping = Snapping
menu-clip-content-to-pages = Clip content to pages
menu-tab-ruler = Tab ruler
menu-side-panels = Side panels
menu-memory-use = Memory use
menu-memory-automatic = Automatic ({ $mode })
menu-memory-light = Light: for old computers
menu-memory-balanced = Balanced
menu-memory-fast = Fast: use free memory
menu-group-selection = Group selection
menu-ungroup = Ungroup
menu-across = Across
menu-up-and-down = Up and down
menu-add-auto-layout = Add auto layout
menu-flip-horizontal = Flip horizontal
menu-flip-vertical = Flip vertical
menu-hide-show = Hide / show
menu-lock-unlock = Lock / unlock
menu-bold = Bold
menu-italic = Italic
menu-bigger = Bigger
menu-smaller = Smaller
menu-typography = Typography…
menu-insert = Insert
menu-insert-page-number = Page number
menu-insert-page-count = Page count
menu-add-page-after = Add page after
menu-duplicate-page = Duplicate page
menu-delete-page = Delete page
menu-make-master = Make a master from this page
menu-make-master-spread = Make a master from this spread
menu-no-master = No master
menu-detach-master = Detach from master
menu-start-numbering = Start numbering here
menu-continue-numbering = Continue numbering from the page before
menu-detach-page = Detach this page from master
menu-back-to-master = Back to master
menu-master-page = Master page
menu-facing-pages-spreads = Facing pages (spreads)
menu-file = File
menu-edit = Edit
menu-view = View
menu-tools = Tools
menu-object = Object
menu-group = Group
menu-align = Align
menu-distribute = Distribute
menu-text = Text
menu-page = Page
menu-align-left = Left
menu-align-right = Right
menu-align-top = Top
menu-align-bottom = Bottom
menu-align-centers-across = Centers across
menu-align-centers-up-and-down = Centers up and down
menu-tool-select-and-move = Select and move
menu-tool-rectangle = Rectangle
menu-tool-ellipse = Ellipse
menu-tool-line = Line
menu-tool-text = Text

## The command search (Ctrl+/)

search-placeholder = Search commands
search-nothing = Nothing found
search-hint = Type what you want to do

## Questions and messages

button-ok = OK
button-cancel = Cancel
button-apply = Apply
button-later = Later
button-choose-folder = Choose folder…
button-choose-another = Choose another folder…
button-create-again = Create it again
button-save-ours = Save DesignApp’s version
button-try-again = Try again
button-use-folder = Use this folder
button-lose-changes = Lose the changes
button-open-saved = Open saved version
button-do-not-open = Do not open
ask-not-saved = Your changes are not saved
ask-no-library = Choose the folder where DesignApp keeps your documents.
ask-library-gone = Your library folder is gone
ask-library-gone-text = { $problem }

    Your changes are not saved. If the folder is on a drive that was removed (a USB stick, a network drive), connect it again: saving goes on by itself. Otherwise create the folder again, or choose another one.
ask-could-not-create-folder = Could not create the folder
ask-changed-on-disk = The file was changed by another program
ask-changed-on-disk-text = { $problem }

    DesignApp has not overwritten it. Save DesignApp’s version over it, or leave the other program’s version.
ask-disk-text = { $problem }

    DesignApp keeps trying every few seconds.
ask-could-not-use-folder = Could not use this folder
ask-could-not-remember-folder = Could not remember the library folder
ask-could-not-remember-folder-text = { $error }

    It is used until DesignApp is closed.
ask-where = Where should DesignApp keep your documents?
ask-where-text = Every document saves itself in this folder while you work.

    Suggested: { $folder }
ask-no-home = (no home folder found)
ask-lose-elsewhere-text = { $problem }

    If you { $action } now, the other program’s version stays and DesignApp’s version is lost.
ask-lose-text = { $problem }

    If you { $action } now, these changes are lost.
ask-could-not-open-window = Could not open a new window
ask-could-not-open = Could not open the file
ask-could-not-place = Could not place the picture
ask-could-not-place-some = Some files could not be placed
ask-which-page = Which page?
ask-which-page-text = “{ $name }” has { $count } pages. Click the page to place.
picture-page-name = { $name }, page { $page }
# File names of copied pictures (pasted into a file manager).
copied-picture-name = Picture
copied-objects-name = Copied objects
ask-changed-outside = This file was changed in another program
ask-changed-outside-text = The pages of this PDF were changed after DesignApp saved it. DesignApp can open the version it saved, but the changes made in the other program will not be shown.
ask-could-not-save-copy = Could not save the copy
ask-copy-exists = { $file } already exists. Please choose another name.
action-new-document = start a new document
action-open-document = open another document
action-close = close DesignApp
file-filter-pdf = PDF documents
file-filter-images = Pictures (JPEG, PNG, WebP, TIFF, GIF)
file-filter-open = PDF documents and pictures
file-choose-library = Choose your library folder
file-open = Open
file-place-image = Place image
image-heading = Image
image-fill = Fill
image-fit = Fit
image-crop = Crop
image-tile = Tile
image-ppi = ppi
image-tile-size = Tile
image-pixels = { $w } × { $h } px
image-replace = Replace image…
image-remove = Remove
image-add = Add image…
file-save-copy = Save a copy

## Version history

bar-history = Version history
menu-history = Version history
history-title = Version history
history-close = Close the version history
history-keep = Keep in the file
history-30-days = 30 days in full
history-everything = Everything
history-show-list = Show as a list
history-show-graph = Show as a graph
history-on-line = line { $number }
history-too-narrow = { $count ->
    [one] 1 line doesn’t fit
   *[other] { $count } lines don’t fit
}
history-widen = Widen
history-lanes-left = Show the lines further left
history-lanes-right = Show the lines further right
history-all = All
history-this-canvas = This canvas
history-named = Named
history-clear = Clear old versions…
history-none = Nothing here yet
history-more = More for this version
history-steps = { $count } steps
history-times = { $what } × { $count }
history-line = { $what } ({ $count } steps)
history-lines = { $count ->
    [one] 1 other line
   *[other] { $count } other lines
}
history-today = Today
history-yesterday = Yesterday
history-day = { $day } { $month }
history-day-year = { $day } { $month } { $year }
month-1 = January
month-2 = February
month-3 = March
month-4 = April
month-5 = May
month-6 = June
month-7 = July
month-8 = August
month-9 = September
month-10 = October
month-11 = November
month-12 = December
history-about = { $did }: { $what }
history-objects = { $count } objects
history-start = Start
history-added = Added
history-deleted = Deleted
history-moved = Moved
history-resized = Resized
history-turned = Turned
history-look = Look
history-typed = Typed text
history-text-look = Text look
history-renamed = Renamed
history-switched = Hidden or locked
history-page-added = Page added
history-page-deleted = Page deleted
history-page-moved = Page moved
history-page-settings = Page settings
history-text-styles = Text styles
history-masters = Masters
history-guides = Guides
history-canvas-added = Canvas added
history-canvas-deleted = Canvas deleted
history-canvas-moved = Canvas moved
history-canvas-back = Brought back
history-changed = Changed
history-kind-group = group
history-kind-frame = frame
history-kind-rect = rectangle
history-kind-ellipse = ellipse
history-kind-picture = picture
history-kind-line = line
history-kind-shape = shape
history-kind-text = text
history-kind-object = object
history-go = Go back to this
history-only = Bring back only “{ $name }”
history-beside = Put “{ $name }” beside as a new canvas
history-set-name = Name this version…
history-rename = Rename this version…
history-delete-step = Delete this step…
history-delete-from = Delete from this step on…
history-delete-line = Delete this whole branch…
history-delete-ask = Delete from the history?
history-delete-text = { $count ->
    [one] 1 step goes away
   *[other] { $count } steps go away
} for good. This cannot be undone.
history-delete-named = Named versions go too: { $names }.
history-delete-here = You are on it now, so you go to the step before it.
history-delete-do = Delete
history-off = Stop keeping the history in the file?
history-off-text = The versions already in the file can stay there, or be deleted from it. This window remembers everything until you close the document.
history-off-keep = Keep them
history-off-delete = Delete them
history-clear-ask = Clear old versions?
history-clear-text = { $count ->
    [one] 1 version goes away
   *[other] { $count } versions go away
} for good. The file gets about { $size } smaller. Named versions and the document as it is now stay.
history-clear-text-window = { $count ->
    [one] 1 version goes away
   *[other] { $count } versions go away
} for good. Named versions and the document as it is now stay.
history-clear-do = Clear
history-nothing-to-clear = There are no old versions to clear.
history-lost = The version history could not be read any more. The document itself is saved.
copy-history = Save a copy
copy-history-text = Should the copy hold the version history? Whoever gets it could then look at earlier versions.
copy-without-history = Without history
copy-with-history = With history

## Save problems

problem-no-library = No library folder has been chosen.
problem-library-missing = The library folder { $folder } no longer exists.
problem-not-confirmed = The file was written, but reading it back did not match ({ $error }).
problem-changed-on-disk = { $file } was changed by another program after DesignApp saved it.
problem-could-not-save = The changes could not be saved.

## The text section and the Typography window

text-auto-w = Auto W
text-auto-h = Auto H
text-fixed = Fixed
text-top = Top
text-middle = Middle
text-bottom = Bottom
text-no-list = No list
text-bullets = • Bullets
text-numbers = 1. Numbers
text-standard = Standard
text-cap-to-baseline = Cap to baseline
text-as-typed = As typed
text-upper = UPPER
text-lower = lower
text-title-case = Title Case
text-small-caps = Small Caps
text-normal = Normal
text-superscript = Superscript
text-subscript = Subscript
text-default = Default
text-lining = Lining
text-old-style = Old-style
text-proportional = Proportional
text-tabular = Tabular
tab-letters = Letters
tab-paragraph = Paragraph
tab-variable = Variable
tab-advanced = Advanced
text-section = Text
text-mixed-fonts = Mixed fonts
text-weight = Weight { $weight }
text-mixed-styles = Mixed styles
mixed = Mixed
text-color = Color
text-typography = Typography…
font-note-missing = ⚠ This font is not on this computer: it is shown in Source Sans 3. Install it to see it.
font-note-shapes = ⚠ This font forbids embedding: its letters are printed as shapes.
font-note-not-shared = ⓘ Only the letters used go into the pages; the whole font is not stored (license: { $license }).
font-store-whole = Store the whole font anyway
para-before = Before
para-after = After
para-spacing = Spacing
para-spacing-split = Space before and after
auto = Auto
para-start-at = Start at
para-indents = Indents
para-left = Left
para-right = Right
para-first-line = First line
para-tabs = Tab stops
para-tabs-mixed = The chosen paragraphs have different tab stops; changing them sets the same stops for all.
tab-left = Left: the text starts at the stop
tab-center = Center: the text is centered on the stop
tab-right = Right: the text ends at the stop
tab-decimal = Decimal: numbers line up on their decimal point
tab-leader = Leader
tab-no-leader = None
tab-dots = Dots
tab-line = Line
tab-dashes = Dashes
tab-middle-dots = Middle dots
tab-remove = Remove this tab stop
tab-add = Add tab stop
tab-show-ruler = Ruler above the text while typing
para-trim = Trim
letters-case = Case (the typed letters stay)
advanced-none = This font has no options of its own.
advanced-ligatures = Ligatures
advanced-numbers = Numbers
advanced-sets = Stylistic sets
advanced-set = Set { $number }
advanced-all = All options ({ $count })
fonts-recent = Recently used
fonts-all = All fonts
fonts-search = Search fonts
fonts-looking = Looking for fonts…
text-size = Size
text-line = Line
text-letters = Letters
text-justify-all = All
text-justify-all-tip = Justify all lines
letters-underline = Underline
letters-strike = Strikethrough
letters-offset = Offset
letters-height = Height
letters-thick = Thick
feature-aalt = All alternates
feature-c2sc = Capitals to small capitals
feature-calt = Contextual alternates
feature-case = Forms for capitals
feature-ccmp = Accents (always on)
feature-clig = Contextual ligatures
feature-cpsp = Capital spacing
feature-dlig = Extra ligatures
feature-dnom = Denominators
feature-frac = Fractions
feature-hist = Historical forms
feature-hlig = Historical ligatures
feature-kern = Kerning
feature-liga = Standard ligatures
feature-lnum = Lining numbers
feature-locl = Local forms (always on)
feature-mark = Accent placing (always on)
feature-numr = Numerators
feature-onum = Old-style numbers
feature-ordn = Ordinals
feature-pnum = Proportional numbers
feature-salt = Stylistic alternates
feature-sinf = Scientific inferiors
feature-smcp = Small capitals
feature-subs = Subscript
feature-sups = Superscript
feature-swsh = Swashes
feature-titl = Titling
feature-tnum = Tabular numbers
feature-zero = Slashed zero
feature-ss = Stylistic set
feature-cv = Character variant

## Page settings and auto layout

page-custom = Custom
page-own-size = Own size
page-reset = Reset
page-facing = Facing pages (spreads)
page-start-numbering = Start numbering here
page-start-at = Start at
page-number-style = Numbers {$example}
page-printed-number = Page number: {$number}
page-numbers = Page numbers
page-numbers-show = Show page numbers
page-numbers-distance = From the edge
page-number-words-page = Page {$n}
page-number-words-of = {$n} of {$count}
page-number-words-page-of = Page {$n} of {$count}
page-own-aids = Own for page { $page }
page-document-size = Document size (all pages)
page-this-page = This page ({ $page })
page-margins = Margins
page-bleed = Bleed (all pages)
page-columns-rows = Columns and rows
page-guides = Guides (page { $page })
guides-remove-grid = Remove the grid
guides-clear = Clear my guides
page-ppi = Pixel density
page-pixel-size = { $w } × { $h } px
page-paper-and-ppi = Size on paper and ppi
page-size-refused = That would make the page { $w } × { $h } mm on paper. PDF pages can be 1.06 to 5080 mm on each side.
page-ppi-refused = That would need { $ppi }. The pixel density can be 1 to 10,000 ppi.
page-upright = Upright
page-sideways = Sideways
size-w = W
size-h = H
side-inside = Inside
side-center = Center
side-outside = Outside
side-left = Left
side-right = Right
side-top = Top
side-bottom = Bottom
grid-columns = Columns
grid-rows = Rows
grid-gap = Gap
guides-in-margins = In the margins
guides-on-page = On the page
link-all-four = All four the same
guides-golden = Golden
guides-6-col = 6 col
guides-12-col = 12 col
layout-add = Add auto layout (Shift+A)
layout-section = Auto layout
layout-wrap = Wrap onto new lines
layout-gap-across = Gap ↔
layout-pad-each = Each side on its own
layout-place = Where the contents sit
layout-remove = Remove auto layout
layout-row = Row
layout-column = Column
layout-grid = Grid
layout-gap-down = Gap ↕
layout-pad-top = Pad ↑
layout-pad-right = Pad →
layout-pad-bottom = Pad ↓
layout-pad-left = Pad ←
layout-pad-sides = Pad ↔
layout-pad-ends = Pad ↕
layout-width = Width
layout-height = Height
layout-hug = Hug
layout-fixed = Fixed
layout-fill = Fill

## The panels, page list and guides

panel-units = Units
panel-position-size = Position and size
size-x = X
size-y = Y
size-angle = Angle
panel-opacity = Opacity
line-style-button = Line style…
line-style = Line style
line-dashes = Dashes
line-solid = Solid
line-dashed = Dashed
line-pattern-dash = Dash
line-pattern-dot = Dot
line-dash-dot = Dash-dot
line-own = Custom
line-dash-length = Dash
line-gap-length = Gap
line-fit-corners = Fit to corners
line-exact = Exact lengths
line-sides = Sides
line-side-top = Top
line-side-right = Right
line-side-bottom = Bottom
line-side-left = Left
line-side-width = Width
line-arrows = Arrows
arrow-start = Start
arrow-end = End
arrow-size = Size
arrow-link = Same size at both ends
arrow-swap = Swap start and end
arrow-none = None
arrow-arrow = Arrow
arrow-open = Open arrow
arrow-triangle = Triangle
arrow-circle = Circle
arrow-square = Square
arrow-bar = Bar
line-ends = Ends
line-flat = Flat
line-round = Round
line-square = Square
line-position = Position
line-inside = Inside
line-centre = Center
line-outside = Outside
panel-link-size = Keep width and height in proportion
panel-flip-horizontal = Flip horizontal (Shift+H)
panel-flip-vertical = Flip vertical (Shift+V)
panel-whole = Selection as a whole
panel-fill = Fill
panel-outline = Outline
panel-outline-width = Outline width
panel-sharp = Sharp
panel-round = Round
panel-cut = Cut
panel-corners = Corners
panel-corner-size = Corner size
guide-x = X
guide-y = Y
guide-position = Position
guide-angle = Angle
key-delete = Delete
layers-empty = No objects
pages-title = Pages
items-title = Canvas
item-add-tip = New canvas
page-add-tip = New page
item-loose = Objects
nothing-selected-hint = Nothing is selected. Click a page or a canvas to see its settings.
item-loose-hint = Objects outside every page. Select one to export it on its own; printing leaves them out.
canvas-ends = The canvas ends here (it is 1 × 1 km).
far-note = More than 30 m from every page. It is exact here, but other programs opening this file can show its size and place slightly off.
item-rename = Rename…
item-duplicate = Duplicate
item-delete = Delete
item-last = A file keeps at least one canvas.
item-paste-elsewhere = A canvas can only be pasted in the window it was copied in.
page-send-linked = This page stays: its text goes on in other frames of this canvas.
item-send-linked = This cannot go there. (Linked text stays in its canvas.)
detached-note = Detached from the other canvases
detached-apply = Apply to all
detached-back = Back to shared
export-items = Canvases
export-no-items = Tick at least one canvas to export.
masters-title = Masters
master-add-tip = New master page
master-edit = Edit
master-rename = Rename…
master-duplicate = Duplicate
master-apply-all = Apply to all pages
master-applied = { $count ->
    [one] {$name} is now on the page
   *[other] {$name} is now on all {$count} pages
}
master-detach-all = Detach all pages
master-delete = Delete…
master-add-left = Add a left side
master-add-right = Add a right side
master-keep-left = One page: keep the left side
master-keep-right = One page: keep the right side
master-left = Left
master-right = Right
ask-delete-master = Delete “{ $name }”?
ask-delete-master-text = { $count ->
    [one] One page uses this master. It can keep the master's objects as its own, or lose them with the master (Ctrl+Z brings them back).
   *[other] { $count } pages use this master. They can keep the master's objects as their own, or lose them with the master (Ctrl+Z brings them back).
}
button-keep-on-pages = Keep on the pages
button-delete-with-master = Delete them too

## Screen readers

access-page = Page { $page }
access-option = Option { $number }
access-color = Color { $value }
access-properties = Properties
ref-top-left = top left
ref-top = top middle
ref-top-right = top right
ref-left = left middle
ref-center = center
ref-right = right middle
ref-bottom-left = bottom left
ref-bottom = bottom middle
ref-bottom-right = bottom right

## Renaming the document

ask-could-not-rename = Could not rename the document
name-empty = The name is empty.
name-too-long = The name is too long.
name-bad-character = A file name cannot hold “{ $character }”.
name-starts-with-dot = A name cannot start with a dot (the file would be hidden).
name-taken = Another document in your library already has this name.

## The title row

window-app-name = DesignApp

## Export (Step 18a)
export-title = Export
export-this-page = This page
export-all-pages = All pages
export-title-selection = Export selection
export-pages-label = Pages
export-some-pages = Pages…
export-range-hint = e.g. 1-3, 5 or all
export-format = File type
export-pdf-print = PDF for print
export-crop-marks = Crop marks
export-page-info = Page information
export-pictures = Pictures
export-original = Original
export-pictures-hint = Sharper pictures come down to this; softer ones stay as they are. Print uses it too.
export-more = More options
export-compression = Compression
export-compress-none = None
export-compress-zip = Lossless zip
export-compress-jpeg = Lossy JPEG
export-compress-none-hint = Pictures go in as they are stored: quickest, nothing lost.
export-compress-zip-hint = Nothing lost, a smaller file, takes a few seconds.
export-compress-jpeg-hint = The smallest file: pictures that are not JPEGs become JPEGs and lose a little detail.
export-cut-pictures = Cut cropped pictures
export-cut-pictures-off = Cropped pictures stay whole, the rest hidden (some apps show the whole picture).
export-cut-pictures-on = Only the part shown is kept, without loss. JPEGs are cut on their own grid: up to 15 pixels more stay at the left and top.
export-bleed = Bleed: { $bleed } (in the page settings)
export-bleed-none = none
export-no-pages = Type the pages, e.g. 1-3, 5
export-bad-range = Type page numbers from 1 to { $count }, e.g. 1-3, 5, or "all".
export-info-page = Page { $page } of { $count }
export-resolution = Resolution
export-quality = Quality
export-see-through = See-through background
export-button = Export…
export-pixels = { $width } × { $height } px
export-too-big = Too big: at most { $most } pixels on a side
export-pages = { $count } pages
export-page-word = page
export-choose-folder = Choose a folder for the pictures
export-replace = Replace
ask-export-replace = { $count ->
    [one] A file with the same name is already there. Replace it?
   *[other] { $count } files with the same names are already there. Replace them?
}
export-failed = Not exported

## Printing

print-title = Print
print-sent = Sent to the printer
print-failed = Not printed
print-not-available = This system has no print window that DesignApp can use. Export a PDF (File › Export…) and print it from another program.
print-no-cache = There is no folder to write the pages to before printing.
print-desktop-failed = The print window reported a problem.
export-done-one = Saved as { $file }
export-done-many = { $count } pictures saved in { $folder }
export-could-not-pack = The picture could not be packed.
export-tiff-too-big = One TIFF file can hold at most 4 GB. Export fewer pages at once, a lower ppi, or separate files.
export-one-tiff = One file with all pages
export-done-tiff = { $count } pages saved in { $file }

## Find and replace (Step 19b)
find-placeholder = Find
find-replace-placeholder = Replace with
find-match-case = Match case (Aa is not aa)
find-whole-words = Whole words only
find-patterns = Patterns: regular expressions; $1, $2 in Replace put back parts of the match
find-previous = Previous match (Shift+Enter)
find-next = Next match (Enter)
find-close = Close (Esc)
find-replace = Replace
find-replace-all = Replace all
find-replace-tip = Replace this match and go to the next (Enter in the Replace field)
find-replace-all-tip = Replace every match in the document (one undo step)
find-none = No results
find-count = { $n } of { $total }
find-total = { $total ->
    [one] 1 match
   *[other] { $total } matches
}
find-replaced = { $count ->
    [one] Replaced 1 match
   *[other] Replaced { $count } matches
}
find-bad-pattern = Pattern not understood

## Named text styles (Step 19c)
style-normal = Normal
style-mixed = Mixed styles
style-more-tip = Style options
style-create = Create a style from this text
style-new-name = New style
style-update = Update “{ $name }” from this text
style-clear = Clear my changes
style-rename = Rename…
style-based-on = Based on: { $name }…
style-based-on-none = Based on…
style-delete = Delete “{ $name }”
style-name-taken = A style called “{ $name }” already exists

## Screen size (Step 20c: actual size on this screen)

screen-size-title = Screen size
screen-size-text = DesignApp believes this screen is { $width } mm wide. Hold a ruler to the line below: it should be exactly { $length } mm. If it is not, type how long it really is.
screen-size-unknown = This screen does not say how big it is. Hold a ruler to the line below: type how long it really is, and 100% will show your documents at their real size.
screen-size-measures = The line measures
screen-size-forget = Use the screen's own size

## Linked text, columns, text wrap and the story editor (Step 22)
menu-fill-pages = Fill pages with text
menu-story-editor = Story editor
menu-next-column = Continue in the next column
menu-next-frame = Continue in the next frame
menu-next-page = Continue on the next page
link-hint = Click the text frame where the text goes on, or draw a new one (Esc: stop)
link-taken = That frame already belongs to another text
link-locked = This frame is locked
fill-pages-not = Text cannot fill the pages here
flow-section = Columns and pages
flow-all-frames = Change all pages of this text
flow-gap = Gap
flow-add-pages = Add pages when the text is too long
flow-ignore-wrap = Ignore text wrap
flow-story = Story editor…
flow-unlink = Unlink this frame
para-keep-next = Keep with the next paragraph
wrap-section = Text wrap
wrap-off = Off
wrap-box = Box
wrap-shape = Shape
wrap-jump = Jump over
wrap-both = Both
wrap-left = Left
wrap-right = Right
wrap-wider = Wider side
wrap-distance = Distance
wrap-same = The same distance on all sides
wrap-solid = Empty below { $percent }%
wrap-note = Pushes the text that lies below it in the layers.
story-title = Story editor
story-close = Close the story editor (Ctrl+E)
story-none = Select a text frame to see its whole text here.
story-text = Text of the story
starts-column = Next column
starts-frame = Next frame
starts-page = Next page
image-clear = See-through background
image-clear-color = Background
image-clear-near = Closeness { $percent }%
image-clear-all = Also inside the photo
