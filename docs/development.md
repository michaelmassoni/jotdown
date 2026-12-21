# Development notes

Developer reference for Jotdown. The user-facing overview is in the [README](../README.md); the plan is in [ROADMAP.md](../ROADMAP.md).

## Features in detail (Linux)


- Live preview: markdown syntax (`#`, `**`, `` ` ``, `[](url)`, `> `, fences) hides except on the
  line with the cursor. Real checkboxes (click to toggle), bullet dots, rules, quote bars,
  code-block backgrounds.
- Bases (`core::bases`, `base_view.rs`): `.base` files are listed in the sidebar
  (`vault::is_base`) and open in the "base" stack page instead of the editor. `bases::parse`
  reads the YAML subset Bases uses (its own small reader: block maps/lists, flow lists, quoted
  scalars) and the filter expressions (`file.hasTag/inFolder/hasProperty`, comparisons,
  `prop.contains/startsWith/endsWith/isEmpty`, `&&`, `||`, `!`, `and`/`or`/`not` lists);
  unsupported parts become warnings shown above the view, never errors. `load_rows` reads every
  note's frontmatter and tags on a worker thread (~45 ms for 358 notes); `evaluate` filters,
  sorts, groups, limits and summarises. Table: a `gtk::Grid` (first column opens the note),
  cards: a FlowBox (only vault images; web URLs get a placeholder), list: a boxed list. Vault
  changes refresh the open base after 700 ms.
- Table views (`bases::TableView`): a `.base` of one shape (a single `file.hasTag` filter,
  `displayName`s, one table view with `order` and at most one `sort`) that Jotdown can edit.
  `TableView::read` returns `None` for any other shape, which stays view only. New Table View…
  (`win.new-table-view`, sidebar folder menu) loads rows on a worker, asks for a tag and a
  name, and writes `TableView::new` (name + `fields_for_tag`, headings via `humanise`) with
  `vault::create_base`. In the view, headings are buttons (`sort_by`: ascending, then
  reversed) and the Columns popover (`fill_editor`, rebuilt on each change in an idle)
  changes the tag (columns restart), shows/hides and reorders fields. Each edit rewrites the
  file (`save`) without re-reading notes. Sorting keeps empty values last in both directions.
- Setup (`setup.rs`, `core::import`): an `adw::Dialog` with a NavigationView, opened on first
  launch (no folder in state.ini) and by Open Folder… (Ctrl+O) / New Notes Folder… /
  the welcome page's Get Started (`win.setup`). Create: name, location (existing
  `~/OpenCloud`, `~/Nextcloud`, `~/ownCloud`, `~/Sync`, `~/Dropbox`, then Documents, home,
  Other…), welcome note (`import::WELCOME`) and starter folders. Open: folder picker, then a
  summary from `import::detect` (Obsidian `.obsidian/`, Logseq, SilverBullet `CONFIG.md`,
  Joplin `_resources/`, Notion ID-suffixed names, markdown, empty). For Obsidian,
  `import::obsidian_settings` reads `app.json` and the new-note location is copied into
  Jotdown's `new_notes` settings; its attachments and templates folders are stored too
  (`import::guess_folder` finds unnamed ones like `4. Assets` / `3. Templates`). Screenshot it
  with `XDG_CONFIG_HOME=<empty dir>` so the real state.ini isn't used.
- Import (`import::convert`): Notion, Joplin and Bear exports are copied into a new folder
  (default `<export> (Jotdown)` beside it; never inside it, never over files) with names
  tidied (Notion page IDs stripped, Joplin `_resources` → `attachments`, clashes numbered)
  and links and images fixed by `links::rewrite_for_moves`, treating the renames as moves;
  Bear `#multi word#` tags become `#multi-word`. Logseq graphs (`import/logseq.rs`): pages to
  the top (`a___b` namespaces as folders), `journals/2026_12_09` → `Daily/2026-12-09`, `assets`
  → `attachments`, leading `key:: value` lines → frontmatter (`alias` → `aliases`), `id::` /
  `collapsed::` lines dropped, `#[[a b]]` → `#a-b`, journal links parsed with config.edn's
  `:journal/page-title-format` → `[[YYYY-MM-DD]]`; `((block refs))` kept, with a warning.
  Runs on a worker thread with a progress
  page, then a result page (notes, files, links fixed, warnings). The summary's Folder Type
  row overrides detection; Home → Import From Another App picks the type first.
- File tree sidebar: folders and notes, right-click to create, rename or move to trash.
  "Trash" means `<vault>/.trash/`; nothing is deleted. Undo is available from the notification.
- Quick switcher (**Ctrl+P**): fuzzy search on note names, then full-text matches.
- Find and replace (**Ctrl+F** / **Ctrl+H**, `find.rs`): literal, case-insensitive unless "Aa"
  is on; Enter / Shift+Enter (or Ctrl+G / Ctrl+Shift+G) step through matches; Replace, or All
  (Ctrl+Enter) as one undo step. Matches come from `core::search::find_all` (char offsets);
  highlights are drawn by `NoteView` because restyle clears tags. Edits re-search in an idle.
- Links between notes (`core/src/links.rs`): **Ctrl+click** a link. URLs open in the browser,
  relative paths (`%20` decoded, `#heading` ignored, `/` = vault root, `.md` optional) and
  `[[Name]]` / `[[dir/Name|alias]]` open the note in the app, other files open in their default
  app. Wikilinks resolve as in Obsidian: by file name, case-insensitive, the linking note's
  folder first, then the shortest path. Ctrl+click on a missing `[[Name]]` creates it next to
  the current note. **Alt+Left** or the header's Back button goes back (`win.go-back`; every note or table view opened is pushed to `back`, capped at 100, cleared on vault change). Wikilinks are parsed by pulldown-cmark
  (`ENABLE_WIKILINKS`), so they're styled like links with `[[`, `]]` and `Name|` hidden.
- `[[` suggestions: typing `[[` outside code opens a list of note names (`links::suggest`,
  fuzzy), Enter/Tab inserts `Name]]`. The window supplies the note list when the list opens.
- Renaming a note scans the vault on a worker thread (`scan_links`) and, if any links point at
  it, asks whether to update them. Each file is re-read when you confirm; the open note is saved
  first and reloaded after.
- Inline images (`images.rs`, `core::links::{image_line, resolve_image}`): a line holding only
  `![alt](path)` or `![[file.png]]` shows the image below it, fitted to the column and at most
  480 px high, never scaled up. Paths are relative to the note (`/` = vault root); `![[name]]`
  is looked for next to the note, in the attachments folder, at the vault root, then anywhere in
  the vault. Images decode on a worker thread (`gio::spawn_blocking`) into a texture cache; until
  then nothing is reserved. Layout uses the table pattern: `img-line` marks the line, a
  `pixels-below-lines` tag per height reserves the room, `img-hide` shrinks the markdown unless
  the cursor is on the line, and `NoteView::draw_images` draws into the room. Web images aren't
  fetched. `render_images_in` exits early when its range has no `![` (keeps typing cost flat).
- Pasting an image (clipboard image data with no text) saves `Pasted image <time>.png`;
  pasting or dropping image files embeds them, copying files from outside the vault first.
  Saved images go to `links::attachment_dir`: Obsidian's `attachmentFolderPath` from
  `.obsidian/app.json` if set, else `<vault>/attachments`.
- Spellcheck (`core/src/spell.rs`, `editor/spell.rs`): Hunspell dictionaries through `spellbook`
  (pure Rust). The dictionary for `LC_ALL`/`LC_MESSAGES`/`LANG` (else another of the same
  language, else en_US) is found under `<data dir>/hunspell` or `myspell` and loads on a worker
  thread; the Nix package bundles en_AU, en_US and en_GB, the Flatpak runtime has many more.
  Lines are checked in a `Priority::LOW` idle, 2 ms per run, after each restyle and cursor-line
  change; `spell-error` is reapplied there because restyle clears tags. Skipped: words in code,
  frontmatter, hidden syntax (link URLs), drawn tables and images, URLs, emails, paths and file
  names, `[[wikilinks]]`, `#tags`, words with digits or inner capitals, and the word at the
  cursor. Right-click a flagged word for up to 5 suggestions or "Add to Dictionary", which
  appends to `~/.config/jotdown/words.txt`. **Check Spelling** in the menu toggles it
  (`spellcheck` in state.ini).
- Sidebar (`sidebar.rs`): the filter box (**Ctrl+Shift+F**) swaps the tree for a flat list of
  matching notes (`core::search::filter_notes`, up to 200, folder shown dim): names containing
  the text, then notes whose text contains it, then fuzzy name/path matches; `#tag` or
  `tag:name` lists notes with that tag (frontmatter or inline, nested tags included). Note
  texts are read lower-cased on a worker thread when filtering starts (names show at once) and
  dropped when the filter is cleared. Enter
  opens the best match, Down moves into the list, Escape clears. Sort (header button, `sort` in
  state.ini): by name, or notes by last modified (folders stay first, by name); re-sorting moves
  existing rows so open folders stay open. Rows are drag sources (`gdk::FileList`); dropping on a
  folder, a note (its folder) or empty space (the root) emits `Action::Move`, which uses
  `vault::move_into` (no overwrite, not into itself) and then the same path as rename: editor
  path, sidebar refresh, and the link-update offer for notes and folders alike
  (`links::rewrite_for_moves`: links to anything under the moved path follow it, and notes
  that changed folder have their own relative links rebased; bare `[[name]]` wikilinks are
  left alone unless the file name changed). Keys: Enter/Space/Right open a folder,
  Left closes it or selects the parent, F2 renames, Delete trashes (with undo).
- Preferences (**Ctrl+comma**, `window/settings.rs`, an `adw::PreferencesDialog`); every change
  applies and saves at once, in state.ini: editor font family (`font_family`, CSS on `.note-view`
  with the zoom size; empty = gtk-font-name), text width (`column_width`, `NoteView::set_max_width`,
  default 760 px), Check Spelling and its language (`spell_lang`; Automatic = from the locale; the
  list is the dictionaries installed), attachments folder (`attachments`, overrides Obsidian's
  `attachmentFolderPath`), and where Ctrl+N creates notes (`new_notes`: notes folder, the open
  note's folder, or `new_notes_folder`). Folders must be inside the notes folder (no `..`).
- Autosave 500 ms after you stop typing, and on focus loss, note switch and quit. Saves are
  atomic (temp file + rename), so sync clients never see a half-written note.
- Accessibility: icon-only buttons get their tooltip (minus the shortcut) as an accessible
  name (`label_icon_buttons`, run on the window and on Preferences). Drawn checkboxes and tables
  aren't widgets, so moving onto a task or into a table announces it (`announce_line`, low
  priority). **Ctrl+Enter** ticks the task on the cursor line (announced) or, inside a table's
  markdown, parks the cursor after the table and opens the cell editor there, whose accessible
  name says the row, column and header. Text colours (`LIGHT_*` / `DARK_*` in `editor.rs`) are
  kept at WCAG AA by `palette_contrast`.
- File safety (`vault::read` / `vault::write_note`): notes are edited as UTF-8 with LF; a BOM
  and CRLF line endings are detected from the file on disk at each save and put back (CRLF if most
  line breaks are CRLF), and the final newline is whatever the text has. Files that aren't UTF-8
  are refused with a clear message instead of being opened lossily. Saves keep the file's
  permissions and write through symlinks. A note you can't write (file or folder not writable,
  per GIO) opens read-only with a banner; every insert/delete is stopped at the buffer. A failed
  save shows a banner with the reason in plain words and Try Again; it goes away after the next
  good save. Sync-client and editor temp files (`~syncthing~*`, `#x#`, `x~`, `~$x`, `.tmp`,
  `.part`, ...) are left out of the tree and ignored by the watcher.
- Watches the folder for changes made elsewhere (sync clients, other apps):
  - the tree updates in place;
  - an open note with no unsaved edits reloads silently;
  - if you have unsaved edits, a banner offers **Reload**.
- Sync conflict copies (`… (conflicted copy …).md`, `*.sync-conflict-*`) are flagged in the tree.
- **Frontmatter:** always shown as its YAML text (no panel since v0.12.0), styled by the normal
  restyle path: `core::frontmatter::parts` gives the `---` fences and `key:` (muted) and each
  tag in `tags:` (pill-tinted background), emitted as `Style::FmFence/FmKey/FmTag`.
  - **Completion** (`Editor::update_fm`, reusing `assist::LinkMenu`): typing on a frontmatter
    line suggests keys (common ones plus keys used in the vault; picking adds `: `) or values
    for the line's key (`core::frontmatter::completion_at` finds the context, including inside
    `[a, b]` and `  - item` lists). Values come from `frontmatter::Index`: today's date for
    date keys, `true`/`false` for boolean keys, else values used for that key across the vault.
  - The index is built on a worker thread when the vault opens and rebuilt 5 s after `.md`
    files change (`Window::schedule_fm_index`).
  - Typing `---` on the first line of a note without frontmatter adds the closing `---` and
    puts the cursor between (`Editor::maybe_open_frontmatter`; Ctrl+Z leaves a plain rule).
  - Clicking a tag pill (unless the cursor is on its line; Ctrl+click always) searches the
    sidebar for `#tag` (`Editor::open_tag_at` → `Sidebar::search_tag`).
- **`/` commands:** type `/` at the start of a word to insert a heading, list, task, quote, table,
  code block, divider, link, image, today's date, or a **Template**. Type to filter, then press Enter.
  - **Template** (`core::templates`): lists the notes in the templates folder (Preferences;
    `Templates` by default; set from Obsidian on setup) and inserts one at the cursor, filling
    `{{title}}`, `{{date}}`, `{{time}}` and `{{date:FMT}}` (Moment.js tokens) and merging its
    frontmatter into the note's (only keys the note lacks), as one undo step.
- **Formatting bar:** select text to get bold, italic, strikethrough, code, link, heading and
  quote buttons. Each button toggles (pressing Bold again removes the `**`).
- **Tables** are drawn as tables while the cursor is outside them:
  - bold header, grid lines, column alignment from `:--` / `:-:` / `--:`;
  - inline formatting inside cells;
  - clicking a cell edits it in place (`editor/table_edit.rs`): an entry over the cell. Tab /
    Shift+Tab go to the next / previous cell, Enter and Down to the cell below, Up above,
    Escape closes. Tab from the last cell or Enter on the last row adds a row. The cell is saved
    when you leave it;
  - right-click a cell: add a row above/below or a column left/right, move or delete the row
    or column, or "Edit as Markdown" (the old click behaviour: cursor into the cell's text);
  - drag grips appear on hover (left of a body row, top of a header cell). Dragging shows an
    accent drop line and moves the row or column;
  - every change goes through `Editor::edit_table`: `core::table::Table` parses the block,
    applies the change and writes it back aligned (columns padded to the widest cell; CJK and
    emoji count as two columns via `table::display_width`), as one undo step, then restyles at
    once so the next cell can be placed;
  - arrow keys still move the text cursor into the table, which shows its markdown as before.
- **Checkboxes and bullets:** hovering a checkbox shows a pointer and a highlight. As in
  Obsidian, the raw `- [ ]` or `-` shows only while the cursor is on the marker itself (from its
  start to just after `]` or `-`), not anywhere on the line (see also inline syntax below).
  The `marker` tag spans each marker (a task's hidden `- ` plus its
  `[ ]`; a bullet's `-`), `Editor::sync_markers` shows or hides it, and `active_marker` skips
  the work while the cursor stays off markers. It is revealed after the mouse button is
  released, so a click never turns into a drag-select.
- **Inline syntax** (`**`, `*`, `~~`, backticks, `[ ](url)`, `[[ ]]`, `![ ](…)`) shows only while
  the cursor is in its element or right next to it, as in Obsidian. Block syntax (`#`, `>`,
  fences) still shows anywhere on the cursor line. Each marker's element comes from core
  (`markdown::line_inline_markers`: the smallest inline element that contains the marker and
  starts or ends with it), parsing the cursor line on its own on each cursor move (~5 µs a
  keystroke). `Editor::sync_inline` hides or shows them; `active_inline` skips the work while
  the touched elements stay the same. An element spanning lines (`*a⏎b*`) isn't found by the
  one-line parse, so its markers fall back to showing on the cursor line.
- **Opening single files** (`jotdown note.md`, or Open With in a file manager): the app has
  `HANDLES_OPEN`, and `main.rs` opens one `Window::new(app, started, Some(path))` per file (a
  file already open is brought forward; a running copy receives the files). In `file_mode` the
  sidebar and its toggle are hidden, vault actions (Ctrl+N, Ctrl+P, Ctrl+O, F9, ...) are
  disabled, and the menu has only zoom, Preferences, shortcuts, spelling and About. Nothing is
  remembered as the last note. The file's folder is watched non-recursively (`watch::watch(dir,
  false, ..)`), so changes on disk still raise the reload banner. Links resolve next to the
  file: existing `.md` targets open in the same window (Alt+Left goes back), and wikilinks never
  create notes. The title's subtitle shows the folder (with `~`). `Config::set` re-reads
  `state.ini` before writing, as each window keeps its own copy.
- **Zoom:** Ctrl+plus / minus / 0, or the `−  100%  +` row in the menu. Steps are 10%, from 60%
  to 250%, and a brief indicator shows the level.
- Lists continue on Enter. **Ctrl+B / I / E / K**: bold / italic / code / link. Pressing Link
  inside a link removes the link.

## Speed

Measured on this machine (i5 laptop, niri):

| What | Time |
|---|---|
| Cold start to first frame (packaged) | ~270–370 ms |
| Restyle per keystroke, 7,500-line note | ~80 µs (worst 120 µs) |
| Cursor moving to another line (reveal/hide syntax) | ~90 µs |
| Opening a 7,500-line note | ~100 ms |

How:
- **Typing never waits on styling.** Edits mark a dirty range, and the restyle runs in an idle
  callback after the frame is drawn.
- **Only the edited block is re-parsed**, never the whole note. A randomised test checks that
  this always matches a full re-parse (`incremental_restyle_matches_full`).
- **Saving happens on a worker thread.**
- **Startup skips the GTK settings portal and the system icon theme.** On this machine they
  cost about 600 ms (mostly loading Papirus). Instead the app reads your font, button layout,
  font smoothing etc. straight from GSettings and uses the small symbolic icon set bundled with
  libadwaita. Set `JOTDOWN_SYSTEM_ICONS=1` to use your icon theme. See `linux/src/desktop.rs`.

## Build and run (NixOS)

```sh
nix run                    # build and run
nix build                  # -> ./result/bin/jotdown (+ .desktop file)
nix profile install .      # install for your user
```

Development:

```sh
nix develop                # rust (rustup), gtk4, libadwaita
cargo run -p jotdown       # debug build
cargo test                 # core + GTK widget tests (GTK tests need a display)
cargo test --release -p jotdown perf -- --ignored --nocapture   # timing check
```

Run `cargo` inside `nix develop` so the GNOME settings schemas are found. Without them the app
still works, but keeps the slower portal startup.

### Android

```sh
nix develop .#android      # SDK 37.2, build-tools 37, NDK 30, JDK 21, Gradle 9, cargo-ndk
cd android && gradle assembleDebug   # -> app/build/outputs/apk/debug/app-debug.apk
gradle assembleRelease               # minified; signed with the debug key until release signing exists
cd ffi && cargo test                 # ffi tests (UTF-16 offsets) run on the host
```

- **What the build does:** Gradle's `cargoNdk` task (`android/app/build.gradle.kts`):
  - runs `cargo ndk` for `arm64-v8a` and `x86_64`;
  - generates the Kotlin bindings with UniFFI's `uniffi-bindgen` (`ffi/uniffi-bindgen`). It reads
    the metadata from an unstripped host debug build, because the release `.so` is stripped;
  - writes both into `app/build/generated/cargo/`.
- **Supported versions:** minSdk 31 (Android 12, so Material You colours are available) and
  targetSdk 37.
- **Gradle setup:** no Gradle wrapper; the devShell provides Gradle. `GRADLE_OPTS` points AGP at
  the SDK's `aapt2`, because the Maven copy doesn't run on NixOS.
- **Emulator:** not in the devShell. A headless one was used to check milestone 1, from a
  separate `androidenv.composeAndroidPackages` with `includeEmulator`, a `default` x86_64
  system image and `emulator -no-window`.
- **Milestone 1 measurements** (emulator with a software GPU, so these are slow upper bounds):
  - the first `analyze` call takes ~43 ms (JNA loads the library);
  - a second call on the same 60-byte sample takes ~300 µs (the JIT is still cold);
  - cold start is 620–810 ms.
  - **To do:** re-measure on a phone in milestone 4, and load the library off the main thread
    before the editor needs it.
  - Milestone 2 (tree screen and icon library): cold start is 0.82–0.91 s on the same emulator,
    and the release APK is 4.9 MB.
- **Emulator UI checks:** `adb shell appops set --uid io.github.michaelmassoni.Jotdown
  MANAGE_EXTERNAL_STORAGE allow` skips the settings page. To tap by label, read node bounds
  with `uiautomator dump`, because Compose text shows up there.

#### Android features

- **First run** (`MainActivity.kt`):
  - Without All-files access, a welcome screen explains why the app needs it and opens the
    system page to allow it. Access is checked again on every resume.
  - Next, the folder chooser (`FolderChooser.kt`) asks for the notes folder:
    - it starts in phone storage, and Up stops where the parent folder can't be listed;
    - it offers shortcuts to the folders that exist: Phone, Documents, Sync, Syncthing, Notes,
      `Documents/Obsidian`, each Nextcloud account under `Android/media/com.nextcloud.client`,
      and SD cards;
    - it can create a folder.
- **Settings:** the vault path and sort order live in SharedPreferences (`Prefs.kt`).
- **Folder tree** (`VaultScreen.kt`):
  - An expandable tree from `ffi::list_dir`, which uses core's `list_dir_sorted`, so the hidden,
    temp and other-file rules match Linux. Only the root and open folders are loaded, on
    `Dispatchers.IO`.
  - It reloads on every resume and on pull-to-refresh, because a sync client may have changed
    the folder.
  - Sort by name or last modified (top bar). Back collapses open folders.
  - Conflict copies get a warning icon, and `.base` files a table icon.
  - The + button creates a note.
  - Long-press menu:
    - for folders: new note or folder inside it;
    - for all items: Rename, Move to… (the folder chooser, limited to the vault) and Move to
      trash. Trash uses `<vault>/.trash`, with Undo in the snackbar.
  - Errors from core (`VaultException`, a flat UniFFI error) show in a snackbar.
  - Tapping a note opens the editor; tapping a `.base` file opens `BaseScreen.kt`.
- **Table views** (`BaseScreen.kt`, ffi `base_table` / `edit_table_view` /
  `create_table_view` / `vault_tags`): the first view of a `.base` drawn as a ruled table
  (Compose rows; each column as wide as its widest cell, measured with a `TextMeasurer`, up to
  220 dp; scrolls both ways). The name cell opens the note, pushed on the same stack as links,
  so Back returns to the table; the table re-reads on every show and resume. Table views
  Jotdown can edit (`TableView::read`) get tappable headings (sort, then reverse) and a Columns
  dialog (tag picker, tick to show, arrows to move). "New table view" is in the ⋮ menu and a
  folder's long-press menu. Every edit rewrites the file in Rust and calls
  `SyncController.localChanged()`.
- **Editor** (`EditorScreen.kt`, `NoteSession.kt`):
  - **The text field:** a plain `EditText` inside Compose (`AndroidView`). Live preview comes in
    milestone 4. It uses simple line breaking with no hyphenation, so typing stays fast.
  - **Focus:** the field takes focus on open (no soft keyboard appears), so a hardware keyboard
    types into the note.
  - **Reading:** notes are read on `Dispatchers.IO` through `ffi::read_note`, which uses core's
    `vault::read`. Files that aren't UTF-8 show the reason (`describe_io_error`, now in core and
    shared with Linux) instead of the editor.
  - **Long notes:** EditText lays out all of its text before the first draw, at about 3 µs per
    character on the emulator. Notes over 8K characters show their first 8K at once, and the
    rest is appended 4K per frame. Typing is held (no key listener) until loading finishes.
  - **Saving:**
    - autosave runs 500 ms after typing stops, on one writer thread so writes stay in order
      (`ffi::write_note`, which is atomic and keeps the BOM and CRLF);
    - the app saves synchronously when it leaves the foreground (`ON_PAUSE`);
    - the top bar shows Saved, Edited, "Changed on another device", or "Not saved: …".
  - **Outside changes:**
    - a `FileObserver` on the note's folder watches `CLOSE_WRITE` and `MOVED_TO`. Sync clients
      rename temp files within the folder, so this catches them at once;
    - a timestamp and size check every 2 s while the note is shown, plus a check on resume,
      catches the rest. A file moved in from another folder raises no event through Android's
      storage layer.
    - A text whose hash matches one of the last 8 written or loaded is our own. Otherwise the
      note reloads, keeping the cursor, unless there are unsaved edits.
  - **Conflicts** (a sync change while there are unsaved edits):
    - saving stops, and a dialog offers Keep mine, Use theirs, or Keep both. Keep both writes
      ours to `Name (conflict YYYY-MM-DD HHmm).md` and loads theirs;
    - leaving the app while the dialog is open does Keep both, so nothing is lost;
    - every write first re-reads the file and refuses to overwrite a version it doesn't know,
      which closes the race between a sync change and a pending autosave.
  - **Activity recreation:** the activity handles configuration changes itself (rotation,
    keyboard, dark mode), so the editor and its state survive them. A
    `SaveableStateHolder` keeps the tree's open folders and scroll position while a note is
    open.
- **OpenCloud sync** (`opencloud/`; plan in ROADMAP "OpenCloud sync on Android"):
  - **Why:** the OpenCloud app's files are private to it, and its document provider can't
    share a folder. So Jotdown keeps its own copy of one remote folder in an empty local
    folder, and edits that like any other notes folder.
  - **Setup:**
    - the first-run choice (`SourceScreen` in `MainActivity.kt`) offers "A folder on this
      phone" or "OpenCloud";
    - `ConnectScreen.kt` takes the server, username and app token. It lists spaces from
      `GET /graph/v1.0/me/drives`, skipping virtual ones. A pasted WebDAV URL (anything with
      `/dav/` in it) goes straight to that folder;
    - you browse folders with `PROPFIND`, then pick where the local copy lives. A folder named
      after the remote one is made inside the folder you pick, and it must be new or empty.
  - **Credentials:** `AccountStore`, in SharedPreferences `opencloud`. The token is encrypted
    with an Android Keystore AES-GCM key (`Secrets.kt`). A restored backup can't decrypt it,
    so you sign in again.
  - **Network:**
    - HTTP uses OkHttp, because `HttpURLConnection` rejects `PROPFIND` and `MKCOL`;
    - release builds allow HTTPS only, trusting the system CAs plus CAs the user installed
      (for self-hosted servers);
    - debug builds also allow plain HTTP to `10.0.2.2`, for a local test server
      (`src/debug/res/xml/network_security_config.xml`).
  - **The engine:**
    - `SyncEngine.kt` lists the server breadth-first and skips folders whose etag matches
      the state. OpenCloud folder etags change whenever anything inside changes, so when
      nothing changed, one `PROPFIND` of the root is the whole listing;
    - `core::sync::plan` decides (see its module comment for the rules); the engine carries
      out the actions in order;
    - uploads are `PUT` with `If-Match`, or `If-None-Match: *` for new files. A 412 is
      skipped and planned again next time;
    - downloads stream to `.name.jotdown-dl` and are moved into place only if the local file
      is still as scanned, so an edit made meanwhile wins and becomes a conflict next time;
    - local deletes go through `vault::trash`;
    - folders are recorded as soon as they're made, and folder etags are saved only after a
      run with no skips.
  - **State:** `files/opencloud-sync.tsv`, a TSV of path, etag, size, mtime and FNV-1a hash
    (`core::sync::State`). Local changes are found by size and hash; the hash is reused
    while size and mtime are unchanged, so only edited files are read. Kotlin's FNV
    (`SyncEngine.fnv`) must match Rust's; unit tests on both sides check the same value.
  - **When it syncs** (`SyncController.kt`, one run at a time on its own thread, requests
    coalesced):
    - on every resume;
    - 3 s after a note save or a tree file operation;
    - on pull-to-refresh, where the spinner stays until the sync finishes;
    - when "Sync now" is pressed.

    A run that changed local files bumps `changes`, so the tree re-reads, and an open note
    reloads through its own file watching.
  - **Status:** "Syncing…", "Synced just now", or "Sync failed: …" under the folder name. The
    OpenCloud… menu item has Sync now and Disconnect; Disconnect keeps the files.
  - **Background sync** (`SyncWorker.kt`, WorkManager):
    - a periodic job every 15 minutes (Android's minimum) when online, scheduled on connect and
      on app start;
    - a one-off sync when the app goes to the background (`onStop`), so the last edits reach
      the server even if Android stops the app;
    - the job is cancelled on Disconnect;
    - the worker runs the sync on `SyncController`'s thread, so it never overlaps a sync started
      in the app.
  - **Renames and moves on the phone** are server `MOVE`s (`Action::MoveRemote`). The planner
    pairs a remote delete with a new upload that has the same size and hash on record. This
    keeps the server's file id and version history: on the test server, the file id stayed
    the same after a rename in the app. A rename that also changes the content is still a
    delete plus an upload.
  - **New app token:** OpenCloud… → "Enter a new app token…" replaces an expired or revoked
    token and keeps the rest.
  - **Test server:** nixpkgs `opencloud`, run on `127.0.0.1:9200` without TLS and with the
    `idp` service excluded (it insists on https), plus `PROXY_ENABLE_APP_AUTH=true`.
    `opencloud auth-app create --user-name admin` makes a token.
  - **Checked end to end on the emulator:**
    - first download;
    - a phone edit going up, and a server edit coming down;
    - an edit on both sides, which leaves both copies on both sides;
    - a server delete, which goes to local `.trash`;
    - a phone delete, including its folder;
    - a new folder and note.
- **Live preview** (`editor/`: `Restyler.kt`, `MdSpans.kt`, `NoteEditText.kt`,
  `NoteEditable.kt`, `FastCore.kt`). Same model as the Linux editor:
  - **Styling:** core's spans become Android spans:
    - `HeadingSpan`, bold, italic, strike, code, a code block with a full-width background,
      link, a quote with a bar in the margin, and frontmatter keys and tag pills;
    - markers for hideable syntax, tasks, bullets and rules.
  - **Off the cursor line:** syntax is shrunk to 1% (hit-testing stays exact).
    Checkboxes, bullets and rules reserve room with transparent, horizontally stretched
    text (`textScaleX`). `NoteEditText.onDraw` paints them over the visible lines only.
  - **List markers** (`MarkerDrawn`: checkbox, bullet, and a task's `- ` as
    `MarkerHiddenSpan`) follow the cursor, not the line, as on Linux: drawn unless the cursor is
    on the marker (`Restyler.caret`, `syncMarkers`). Tapping a checkbox on the cursor line
    ticks it too.
  - **Inline syntax** (`InlineHiddenSpan`, also `MarkerDrawn`) shows only while the cursor is in
    or next to its element, as on Linux. The element is found from the style spans
    (`isInlineElement`; `ownerOf`), with the same rule as core's `inline_markers`, so
    elements spanning lines work too. `caretKey` (the list marker and inline elements the
    cursor is on) decides when a same-line move must redo the line. A tap on a link opens it
    unless the cursor is in that link (`linkRevealed`).
    **Never use `ReplacementSpan`:** `DynamicLayout` re-records every block holding one on
    every frame.
  - **Taps:** tapping a checkbox ticks it, without moving the cursor or bringing up the
    keyboard.
  - **Incremental restyle:**
    - the watcher records the dirty range;
    - on the next frame, `region()` grows it with the Linux rules (blocks, glued
      code/quote/table/frontmatter, restyle to the end when a fence changes). It also grows
      it:
      - over any old span crossing its edges (a setext heading);
      - over an unclosed code block above, separated only by blank lines;
      - over the next block when a line break was added or removed, or a line turned blank;
    - a region ending in an unclosed fence restyles to the end;
    - the new spans are diffed against the old ones (`sync`), so only real changes touch
      the text.
  - **The randomised check:** `RestyleTest` (instrumented; `gradle connectedDebugAndroidTest`
    on the emulator) is the twin of `incremental_restyle_matches_full`. It found all the
    cases above. 1000 seeds × 60 random edits pass, and it runs 100 seeds routinely.
  - **The per-keystroke call:** `FastCore` goes over plain JNI (`ffi/src/jni.rs`) and returns
    packed `IntArray` quads with UTF-16 offsets. UniFFI over JNA costs ~80 µs a call even
    when empty (it marshals its status structure by reflection). Benchmark: `PerfTest`.
  - **`NoteEditable`** (set through an `Editable.Factory`):
    - **The cause:** on every keystroke, `SpannableStringBuilder` tells span watchers that
      every span after the cursor moved. `DynamicLayout` then re-laid out a paragraph per
      metric span (650 ms frames at 40 KB; found with simpleperf; the manifest has
      `<profileable android:shell="true"/>` for that).
    - **The fix:** NoteEditable wraps `DynamicLayout`'s and `TextView`'s change watchers,
      found by class name. It drops "moved" notifications for live-preview spans during a
      replace, and holds span add and remove notifications during a `batch()`, sending one
      re-layout for the range.
  - **Opening a note:**
    - spans are computed on IO (`NoteSession.spansFor`);
    - the first 8K characters arrive already styled in one `setText`;
    - the rest is appended as plain chunks;
    - `Restyler.styleLater` then styles in the background: about 5 ms of 200-character
      slices per frame, the visible part first.
  - **The size limit:** notes over 100,000 characters (`LIVE_PREVIEW_MAX`) open as plain text,
    and the status line says so. `SpannableStringBuilder` still does a span query for every
    span after the cursor on each keystroke.
- **Format bar** (`editor/FormatBar.kt`):
  - **Where:** just above the keyboard, and only while the keyboard is open
    (`WindowInsets.isImeVisible`). It is a horizontally scrolling row.
  - **Buttons:** Undo, Redo, Bold, Italic, Strikethrough, Code, Link, Heading (cycles
    H1→H2→H3→off), Quote, Bulleted list, Task list, Numbered list, Indent, Outdent.
  - **How edits are made:** they come from `core/src/format.rs` (`ffi::format_text`). These
    are pure functions: text plus selection in, one replacement plus the new selection
    out. The behaviour matches the Linux selection format bar:
    - wrap, or unwrap when the markers are already there;
    - a `*` next to `**` counts as bold;
    - a link becomes `[text](url)` with "url" selected.
  - **Lists:** the list toggles also convert one kind of list into another and number the
    items.
  - **Undo and redo:** EditText's own history (`onTextContextMenuItem(android.R.id.undo)`).
    Format edits go through the Editable, so undo, live preview and autosave see them like
    typing.
  - **Linux:** could switch its format bar to `core::format` too. It still has its own
    buffer-based copy.
- **Links** (`NoteEditText.linkAt`, `EditorScreen.openLink`; `ffi::NoteIndex.resolve_link`):
  - **Opening:** a quick tap on a rendered link (one not on the cursor line) opens it. A long
    press, a drag, or a tap on the cursor line edits as usual.
  - **Resolving:** core `links::parse`/`resolve`, the same rules as Linux: relative and
    vault-absolute markdown links, and Obsidian-style `[[wikilinks]]` (by name,
    case-insensitive, preferring the note's folder).
  - **What happens:**
    - a note opens;
    - a wikilink to a missing note creates it, then opens it;
    - a web link opens in the browser;
    - other files open in their app through a `FileProvider` (`res/xml/file_paths.xml`).
  - **Back** returns along the notes you followed: `MainActivity` keeps a stack, and each note
    gets a fresh editor with `key(note)`.
  - **`[[` suggestions:** while you type `[[name`, a row of chips above the format bar
    suggests notes (`links::suggest`, fuzzy). Picking one completes `[[Name]]`, using the path
    when two notes share a name.
- **Search and quick open** (`SearchScreen.kt`; the search icon in the tree's top bar):
  - **Rules:** one screen for both, using the Linux sidebar filter's rules
    (`core::search::filter_notes`): names containing the text, then note text containing it,
    then fuzzy name matches. `#tag` or `tag:name` lists tagged notes.
  - **Pressing Search on the keyboard** opens the top result.
  - **`ffi::NoteIndex`:**
    - lists the notes when it's made;
    - `load_texts()` reads all of them lower-cased, on IO. Until then only names match, and a
      line says the text is still loading;
    - text matches get the matching line (`matching_line`), re-read for the results shown.
  - **Core:** `filter_notes` is now generic over the text type (`AsRef<str>`). Linux still
    passes `Rc<str>`.
  - **Measured** (3,012 notes, release build, emulator):
    - listing takes 126 ms;
    - texts finish loading after 0.97 s;
    - each search takes 14–40 ms, including the snippet reads.

    The index is rebuilt each time search opens; keeping it between searches is a possible
    improvement.
- **Inline images** (`editor/Images.kt`, `ImageMark`/`ImageLineSpan` in `MdSpans.kt`):
  - **Which images:** an image alone on its line, `![alt](path)` or Obsidian's `![[name]]`. It
    is resolved by core (`links::image_line`/`resolve_image`, through `ffi::image_file`).
  - **Showing it:** off the cursor line, its markdown shrinks away. A `LineHeightSpan` makes
    the line tall enough, and `NoteEditText.onDraw` paints the bitmap. On the cursor line the
    markdown shows instead.
  - **Loading:**
    - the file is resolved and decoded off the main thread, downsampled to the screen width
      (and at most three widths tall);
    - bitmaps are kept in an `LruCache` (an eighth of the app's memory);
    - until the bitmap is ready the line shows its markdown, and when it arrives the image
      lines are restyled.
  - **Inserting** (the image button in the format bar):
    - "Choose a photo" uses the system photo picker and copies the file into the attachments
      folder (`ffi::attachment_path`: Obsidian's setting, else `Attachments`) as
      `Image <date time>.<ext>`;
    - "Take a photo" has the camera app save straight there (`TakePicture`, through the
      FileProvider);
    - the markdown (`links::image_markdown`) goes in at the cursor, on a line of its own.
  - **Core fix:** `attachment_dir` checks for an existing lower-case `attachments` folder by its
    listed name. On case-insensitive Android storage `is_dir` also matched `Attachments`, which
    gave links in the wrong case for Linux.
- **Drawn tables** (`editor/Tables.kt`):
  - **Off the cursor:** off the table the cursor is in, a table is drawn as a grid, with a
    bold header row on a tint, wrapped cells and column alignment from the delimiter row.
    Cells show inline markdown with the syntax removed (`markdown::render_inline`, through
    `ffi::parse_table`).
  - **Each source line** gets a `TableRowSpan`, a `LineHeightSpan` that sets the line to its
    drawn row's height (divided by the line spacing multiplier, which Android applies
    afterwards). The delimiter line becomes a thin gap, and the markdown is shrunk away.
    `NoteEditText.onDraw` paints each visible row.
  - **Column widths** fit the text width like HTML auto layout (`ColumnFit.kt`, unit-tested):
    narrow columns keep their natural width, and the wide ones share the rest. A wrapping
    column keeps its longest word whole when all the longest words fit. Widths are measured
    with `StaticLayout.getDesiredWidth` and rounded up, and the cell padding is whole pixels,
    so a column sized to its text never wraps it.
  - **Caching:** geometry is cached by source and width, and its identity is part of the diff
    key, so unchanged tables cost nothing on restyle.
  - **Editing in the grid** (`TableEditor.kt`, `TableBar.kt`; `ffi::edit_table`,
    `table_source_cells` over `core::table`), the touch twin of Linux's `table_edit.rs`:
    - a quick tap on a cell (`TableEditor.hitAt`, from the row's `TableRowSpan` and the column
      widths) opens the **cell bar** above the keyboard: the cell's markdown in a text field,
      previous and next (the keyboard's Next too; past the last cell it adds a row), the row
      and column menu, and Done. The cell is outlined in the grid and scrolled into view;
    - the tap is cancelled for TextView, so the cursor never enters the table's markdown. A
      tap between cells (the delimiter line) does nothing;
    - a **long press** on a cell opens the menu (add a row above or below, move a row up or
      down, delete a row; the same for columns; edit as markdown). The long-click listener
      returning true stops TextView's text selection;
    - each change replaces the table's markdown with core's aligned version in one replace
      (one undo step), then restyles at once for the new geometry. The cell is saved on Next,
      Previous, Done, Back, a tap on another cell, or a tap back in the text;
    - columns are at least 32 dp wide, so an empty one can be tapped.
  - **Editing as markdown:** with the cursor anywhere in a table (arrow keys, or "Edit as
    markdown"), the whole table shows as markdown (`Restyler.revealFor`), as on Linux.
- **Quick capture** (`ShareActivity.kt`, `CaptureWidget.kt` + `CaptureActivity.kt`; core
  `capture.rs`, `ffi::inbox_add`). Everything goes to `Inbox.md` at the top of the notes
  folder, created with an `# Inbox` heading if it's missing:
  - **"Share to Jotdown"** ("Add to Jotdown inbox" in the share sheet):
    - shared text becomes a list item (`- text`, later lines indented under it);
    - a lone URL with a title becomes `- [title](url)`;
    - a shared image is copied to the attachments folder and embedded on its own line.
    There's no screen, just a toast.
  - **The home screen widget** "Jotdown: add to Inbox" opens a one-field dialog over the home
    screen.
  - **OpenCloud:** both request a sync soon after, when connected.
- **Launcher icon** (`AppIcon.kt`, More > App icon…): Light (`#E8EEF8`) or Dark (`#1F2530`)
  background. The launcher entries are two `activity-alias`es (`.IconLight`, `.IconDark`) of
  `MainActivity`; the choice enables one and disables the other (`DONT_KILL_APP`), so
  PackageManager stores it. The foreground (`android/icon/ic_launcher_foreground.svg`) is the
  Linux SVG at 0.45 scale, about 41×45 dp of the 108 dp canvas, well inside the 66 dp safe
  zone. Re-render the PNGs with
  `nix shell nixpkgs#librsvg -c rsvg-convert -w N -h N android/icon/ic_launcher_foreground.svg -o …`
  at 108/162/216/324/432 px for mdpi to xxxhdpi.
- **Name dialogs** (`Dialogs.kt`, `NameDialog`): new note, new folder, rename and app token.
  Material 3 layout: hero icon, headline, "In <folder>" line, a labelled outlined field
  (`.md` suffix for notes, clear button), filled confirm button.
- **Tasks view** (`TasksScreen.kt`, the checklist icon in the tree's top bar; core `tasks.rs`,
  `ffi::NoteIndex.tasks`, `toggle_task`):
  - **What it lists:** every task line (`- [ ]`, `* [x]`, `1. [ ]`) in every note, skipping
    frontmatter and code blocks, grouped by note. Open tasks show by default, with
    "Show done" for the rest. Text shows with its inline markdown removed.
  - **Ticking** writes the note, but only if that line still reads the same (`tasks::toggle`
    checks it). Otherwise the list is read again.
  - **Tapping a task** opens its note with the cursor at that line (`EditorScreen(startLine)`).
    Back returns to the list.
  - **Linux:** could reuse `core::tasks` for its own tasks view.
- **Lists continue on Enter:** `format::enter` is a port of Linux `continue_list`. It inserts
  the next marker (`- `, `- [ ] `, `4. `), or removes the marker when Enter is pressed on an
  empty item. NoteSession's `InputFilter` applies it, so it works with soft and hardware
  keyboards.
- **Live-preview measurements** (release build, x86_64 emulator, 2026-12-10). Per keystroke:
  - restyle about 0.4–1 ms: 50–100 µs to analyse a paragraph, with region growth, planning
    and applying the rest;
  - frames:

    | note | typing frame time |
    |---|---|
    | 20 KB | 17 ms p90 |
    | 40 KB | 17–32 ms p90 |
    | 82 KB | 32 ms p90 |
    | 346 KB (plain) | 16 ms p90 |

  - opening, to first draw: 40–80 ms at any size.

  The Linux perf test is unchanged by the core fix (95 µs per keystroke on both main and
  this branch).
- **Editor measurements** (release build, emulator; `adb shell setprop log.tag.jotdown DEBUG`
  turns on the timing logs):
  - **Opening a note, to first draw:**
    - before progressive loading: 23 ms for 4 KB, 0.5 s for 157 KB, 1.2–1.35 s for 394 KB;
    - after: 17 ms for 4 KB, 34 ms for 157 KB, 39 ms for 394 KB. The 394 KB note finishes
      loading in the background in 1.6 s.
  - **Typing in the 394 KB note:** frame times of 16 ms at the median and 24 ms at p99
    (`dumpsys gfxinfo`).

## Layout

```
core/      shared Rust: markdown analysis for live preview, vault file operations, search,
           links between notes, tables, spellcheck, sync planning (sync.rs, Android OpenCloud)
linux/     GTK4 app
  src/editor.rs     editor, live-preview tagging, autosave, external changes
  src/note_view.rs  TextView subclass: centered column, draws checkboxes/bullets/rules/quote bars
  src/assist.rs     / command menu, selection format bar, PathIcon (drawn line icons)
  src/base_view.rs  Obsidian Bases (.base) view: table, cards, list (core::bases evaluates)
  src/table_render.rs  drawing markdown tables (layout cache, cell hit-testing)
  src/editor/table_edit.rs  editing drawn tables (cell editor, row/column menu, drag grips)
  src/editor/spell.rs  spellcheck: background dictionary load, idle checking, right-click menu
  src/setup.rs      setup dialog: create or open a notes folder, detect sources
  src/sidebar.rs    file tree (lazy, updated in place), filter, sort, drag to move, keys
  src/switcher.rs   Ctrl+P quick switcher
  src/find.rs       Ctrl+F / Ctrl+H find and replace bar
  src/images.rs     inline image texture cache and sizing
  src/watch.rs      folder watcher (inotify via `notify`)
  src/desktop.rs    fast-startup settings handling
  src/window.rs     main window, actions, dialogs, remembered state
  src/window/settings.rs  Preferences dialog (font, text width, spelling, folders)
ffi/       UniFFI wrapper over core for Android (own Cargo workspace, so Linux never builds it),
           plus a raw JNI entry point for per-keystroke analysis (src/jni.rs);
           converts UTF-8 byte ranges to UTF-16 indices
  uniffi-bindgen/   the bindings generator binary used by the Gradle build
android/   Android app (Kotlin, Compose; Gradle project)
  app/src/main/java/io/github/michaelmassoni/jotdown/
    MainActivity.kt   access check, vault choice, screen switching
    VaultScreen.kt    folder tree, create/rename/move/trash
    FolderChooser.kt  folder browser (vault setup, Move to…)
    EditorScreen.kt   note editor screen, conflict dialog
    SearchScreen.kt   search and quick open (names, text, #tags) over ffi NoteIndex
    editor/           live preview: Restyler (spans, incremental restyle), MdSpans, NoteEditText
                      (drawn checkboxes/bullets/rules), NoteEditable (watcher wrapping), FastCore (JNI)
    NoteSession.kt    load (progressive for long notes), autosave, outside changes, conflicts
    opencloud/        OpenCloud: ConnectScreen, WebDav (OkHttp), SyncEngine, SyncController,
                      AccountStore + Secrets (Keystore-encrypted app token)
    Dialogs.kt, Prefs.kt, Theme.kt, AppIcon.kt
```

State (last folder and note) is stored in `~/.config/jotdown/state.ini`.

## Debug switches

| Variable | Effect |
|---|---|
| `JOTDOWN_VAULT=/path` | Open this folder |
| `JOTDOWN_FILE=/path/note.md` | Open this note |
| `JOTDOWN_EXIT_ON_READY=1` | Print startup time and quit |
| `JOTDOWN_SCREENSHOT=out.png` | Render the window to a PNG and quit |
| `JOTDOWN_DEBUG_ACTION=quick-open` | Run a window action at startup |
| `JOTDOWN_DEBUG_TYPE=text` | Type text at the end of the note (screenshots also save open popovers) |
| `JOTDOWN_DEBUG_SELECT=word` | Select the first occurrence of a word |
| `JOTDOWN_DEBUG_TABLE=cell` / `menu` | Open the cell editor or the row/column menu on the first table |
| `JOTDOWN_SYSTEM_ICONS=1` | Use the system icon theme and GTK portals |

## Release files

- **Versions:** every PR bumps the version with `sh build-aux/bump-version.sh X.Y.Z` (minor for
  features, patch for fixes) and the merge is tagged `vX.Y.Z`. The script updates `Cargo.toml`,
  `Cargo.lock`, `flake.nix` and adds a `<release>` to the metainfo; edit that entry to add a
  one-line description of the change.

- `linux/data/`: desktop file, AppStream metainfo, app icon (`icons/hicolor/scalable/apps/`).
  `nix build` installs all three. Uninstalled builds find the icon for the About dialog by
  adding `linux/data/icons` to the icon search path when the dialog opens (not at startup).
- `.github/workflows/ci.yml`: clippy (`-D warnings`), tests under `xvfb-run`,
  `desktop-file-validate` + `appstreamcli validate`, and `nix build`. `cargo fmt` is not
  enforced (the code isn't rustfmt-formatted). On GitHub's runners the linker leaves the store
  libraries out of the test binaries' RUNPATH, so the dev shell puts them on `LD_LIBRARY_PATH`;
  add any newly linked library there too.
- `build-aux/io.github.michaelmassoni.Jotdown.json`: Flatpak manifest (GNOME 51 runtime,
  rust-stable extension, offline cargo build from `build-aux/cargo-sources.json`).
  **After any `Cargo.lock` change run `sh build-aux/gen-cargo-sources.sh`** (our own awk
  generator; crates.io deps only); CI fails if the file is stale. Local build and install:
  `nix shell nixpkgs#flatpak-builder nixpkgs#appstream -c flatpak-builder --user --install --force-clean flatpak-build build-aux/io.github.michaelmassoni.Jotdown.json`
  (needs `org.gnome.Sdk//51` and `org.freedesktop.Sdk.Extension.rust-stable//26.08` from Flathub).
  CI builds a `jotdown.flatpak` bundle as a workflow artifact.
- `.github/workflows/release.yml`: pushing a `vX.Y.Z` tag builds the release APK, signs it and
  publishes a GitHub release with `jotdown-vX.Y.Z.apk` attached. Obtainium installs and
  updates from these releases.
  - **Signing:** `android/app/build.gradle.kts` signs release builds with the key in
    `JOTDOWN_KEYSTORE` and `JOTDOWN_KEYSTORE_PASSWORD` when they are set (alias `jotdown`).
    Without them, it uses the debug key.
  - **Repository secrets:** `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD`.
  - **The keystore:** it lives outside the repo, in `~/.local/share/jotdown-signing/`, on the
    developer's machine. **Losing it means installed apps can't be updated**, so keep a backup.

## Next steps

See [ROADMAP.md](../ROADMAP.md) for the agreed plan: what goes into the Linux base release, the
optional and nice-to-have features, and Android afterwards.
