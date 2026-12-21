# Roadmap

Plan agreed on 2026-12-08:
1. Get the Linux app ready for a base release.
2. Then build Android, choosing which features a mobile app needs.

The app is named Jotdown (decided 2026-12-08).

## Where we are (2026-12-08, v0.11.0)

All 11 Linux base-release items are built and merged (PRs #1–#17, tags v0.6.0–v0.11.0). Most
features released on 2026-12-08 have only been checked by automated tests and headless
screenshots, not used by hand. What's left before 1.0 is hand testing, fixing what it finds, and
the release itself.

### How to work from here

- **Fix bugs one per session.**
  - Start a session with the bug's title from the list below, or a new bug in your own words.
  - Each fix gets its own branch and PR, plus a **patch** version bump
    (`sh build-aux/bump-version.sh 0.11.1`).
  - Claude merges the PR once CI passes and tags it.
  - Tick the item here in the same PR.
- **Start with one hand-testing pass.** Work through the checklist below in the real app (or use
  it normally for a few days). Add each problem as a line under "Bugs found", then fix them one
  per session.
- **Update first** to get the latest build:
  `cd ~/Projects/jotdown && git pull && nix profile upgrade jotdown`. About shows the
  version.

### Hand-testing checklist (not yet tried in a real window)

- [ ] **Wayland click fix (#11):** click mid-line on text with bold or links. It should place
  the cursor, with no selection. Code: `Editor::connect_button_tracking`, `button_held`
  (`linux/src/editor.rs`). This couldn't be reproduced headlessly.
- [ ] **Links (#5):**
  - Ctrl+click a relative `.md` link, a `[[wikilink]]` and a missing `[[New note]]` (this
    creates it).
  - Alt+Left goes back.
  - Rename a linked note: the "Update Links?" dialog should appear.
  - Code: `core/src/links.rs`, `Window::follow_link` / `offer_link_update`.
- [ ] **`[[` suggestions (#5):** type `[[` and part of a name; Up/Down, then Enter or Tab.
  Code: `assist::LinkMenu`, `Editor::update_wiki`.
- [ ] **Images (#6):**
  - Paste a screenshot (it should be saved as `Pasted image …` in the attachments folder).
  - Paste image files copied in Files, and drag images in from Files.
  - Check that large images scale down.
  - Code: `Editor::connect_image_signals`, `linux/src/images.rs`.
- [ ] **Tables (#10):**
  - Click a cell to edit it; Tab, Shift+Tab, Enter and Escape.
  - Right-click menu: every item.
  - Drag the row grip (left of a row) and the column grip (top of a header cell).
  - Ctrl+Enter inside a table's markdown.
  - Code: `linux/src/editor/table_edit.rs`, `core/src/table.rs`.
- [ ] **Spelling (#13):** typos underlined; right-click for suggestions and "Add to Dictionary";
  turn it off in the menu. Code: `linux/src/editor/spell.rs`, `core/src/spell.rs`.
- [ ] **Preferences (#14):**
  - Font picker and its reset button.
  - Text width.
  - Spelling language.
  - Attachments folder.
  - New-notes location with Ctrl+N.
  - Code: `linux/src/window/settings.rs`.
- [ ] **Sidebar (#15):**
  - Drag a note onto a folder and onto empty space, and drag a folder.
  - Filter box (Ctrl+Shift+F), Enter on the first match.
  - Sort by last modified.
  - Arrow keys, Enter/Right/Left on folders, F2, Delete.
  - Code: `linux/src/sidebar.rs`.
- [ ] **File safety (#16):**
  - Open a CRLF note from Windows, edit it, and check the endings are kept.
  - A read-only note (`chmod 444`) shows the banner.
  - A save error shows the banner and Try Again (e.g. `chmod 555` the folder while editing).
  - Code: `core/src/vault.rs`, `Window` save/read-only banners.
- [ ] **Accessibility (#17):** with Orca, check button names, the task and table
  announcements, and Ctrl+Enter on a task.

### Bugs found

(Add one line per bug: what you did, what happened, what you expected.)

- [x] **Android: drawn tables wrap words mid-word while space is left over** (found taking README
  screenshots, 2026-12-19, 1080×1920 at 420 dpi). A 4-column table (Crop / Bed / Sow / Harvest)
  drew about 80% of the screen wide, yet split "Bed" into "Be/d" and "Tomatoes" into "Tomatoe/s".
  Fixed in v0.36.4: column widths were rounded down, so a column sized to its text was a pixel too
  narrow for it. A wrapping column now also keeps its longest word whole when the words fit.

- [x] **Big empty gap between the Properties panel and the note body** (random, never
  reproduced). Gone with the panel: v0.12.0 shows frontmatter as styled YAML with completion
  (decided 2026-12-09; if it doesn't work out, fall back to plain unstyled YAML + completion).
  Hand-test: tags pills, typing a key (`cr` → `created: `), values (today's date, vault tags,
  true/false), Up/Down/Enter/Tab/Escape in the menu.
- [x] Typing `---` at the top made a rule instead of frontmatter; tags weren't clickable; the
  sidebar filter only matched names ("Pixel" didn't find "GrapheneOS Switch Audit"). Fixed in
  v0.13.0: `---` opens a frontmatter block, clicking a tag pill filters by `#tag`, and the
  filter searches note text and `#tags`.
- [x] Starter folder "attachments" should be capitalised; welcome-note words (Jotdown,
  Nextcloud, Syncthing, frontmatter, Ctrl...) flagged as misspelt; Esc didn't close quick open;
  Obsidian setup ignored the vault's Templates and Assets folders. Fixed in v0.17.0 (new
  default `Attachments`, an existing lower-case `attachments` still wins; built-in dictionary
  words; folders guessed from names like `4. Assets`; `/` Template).
- [x] Table markdown misaligned with CJK or emoji (was a known limitation; fixed in v0.11.1).
- [x] Renaming or moving a folder didn't offer to update links to the notes in it (was a known
  limitation; fixed in v0.11.2). Hand-test: rename a linked folder, and drag one into another.

### Known limitations (deliberate for now; each could be its own session)

- **Line endings:** a note with mixed endings is saved with whichever kind it uses most.
- **Images:** web images (`https://…`) aren't downloaded. Obsidian's size suffix
  (`![[img.png|300]]`) is accepted but the size is ignored.
- **Spelling:** the Nix package bundles only en_AU, en_US and en_GB dictionaries; other
  languages need system Hunspell dictionaries. The Flatpak runtime has many.
- **Speed baseline:** typing measures ~90–150 µs per keystroke on this machine depending on
  load. Always compare a change against `main` measured in the same session.

### Release steps (after the checklist and bug fixes)

1. Decide the version scheme from 1.0.0 on (the user wants to decide this then).
2. Add screenshots and a release note to the metainfo
   (`linux/data/io.github.michaelmassoni.Jotdown.metainfo.xml`).
3. Tag v1.0.0, then submit to Flathub with a manifest that uses a git source at the tag.
4. Then Android (see below).

## Linux base release (necessary)

- [x] **Name the app:** Jotdown, app ID `io.github.michaelmassoni.Jotdown` (renamed throughout).
- [ ] **Release basics:**
  - [x] CI (`.github/workflows/ci.yml`: clippy, tests under xvfb, desktop/metainfo validation, `nix build`);
  - [x] app icon, AppStream metainfo and About dialog;
  - [x] Flatpak: manifest and `cargo-sources.json` in `build-aux/`, built and smoke-run locally; CI builds a bundle;
  - [ ] submit to Flathub (at release time: needs a tagged release, screenshots in the metainfo, and a PR to flathub/flathub).
- [x] **Open single files** (`jotdown note.md`, Open With) in a minimal window without the sidebar.
- [x] **Find and replace in a note** (Ctrl+F / Ctrl+H), with matches highlighted.
- [x] **Links between notes:**
  - relative `.md` links open inside the app;
  - `[[wikilinks]]` work: open, `[[` suggests note names, and renaming a note offers to update links to it. Not used often, but supported for Obsidian vaults.
- [x] **Images:**
  - relative images show inline;
  - pasting or dropping an image saves it to an attachments folder.
- [x] **Table editing in table view.** Edit cells directly in the drawn table instead of switching to the markdown:
  - right-click menu: add a row above/below, add a column left/right, move or delete a row or column (as in Obsidian);
  - drag rows and columns to reorder them;
  - Tab / Shift+Tab move between cells, and Enter adds a row;
  - the markdown is rewritten neatly aligned after each change.
- [x] **Spellcheck** with a toggle. Built on spellbook (pure-Rust Hunspell) in `core/` instead of libspelling, so code, URLs and frontmatter are skipped (decided 2026-12-08).
- [x] **Settings dialog:** font, column width, spellcheck language, attachments folder, where new notes go.
- [x] **Sidebar:**
  - drag notes to move them;
  - filter box;
  - sort by name or last modified;
  - highlight the open note;
  - keyboard navigation.
- [x] **File safety:**
  - keep the file's line endings (CRLF), final newline and BOM;
  - refuse to edit files that aren't valid UTF-8;
  - show write and permission errors clearly;
  - ignore temporary files from sync clients.
- [x] **Accessibility:**
  - screen-reader labels for drawn checkboxes and tables. They are drawn, not widgets, so this is
    done as announcements ("Task, not done", "Table, 3 rows, 2 columns") when the cursor reaches
    them, an accessible name on the table cell editor, and names for all icon-only buttons;
  - Ctrl+Enter ticks a task (and on a table line, edits the cell at the cursor);
  - check the light theme's contrast (muted text darkened to 5.7:1; a test keeps all text
    colours at WCAG AA, 4.5:1).
- [x] **Setup and import** (planned 2026-12-09; conversions copy into a new folder, the
  original is never touched):
  - [x] setup dialog on first launch and from the menu: create a notes folder (sync-folder
    suggestions, welcome note, starter folders) or open one, with detection of Obsidian,
    SilverBullet, Logseq, Notion, Joplin and plain markdown, and Obsidian's new-note
    settings applied (v0.14.0);
  - [x] copy-and-convert framework with Notion, Joplin and Bear exports (v0.15.0);
  - [x] Logseq converter (v0.16.0).
- [x] **Obsidian Bases** (view only, v0.18.0): `.base` files in the sidebar open as table, card
  or list views (filters, sort, groupBy, limit, summaries, displayName). Not yet: formulas,
  editing cells, web images on cards, embedded `![[x.base]]` / ```base blocks.
- [x] **Table views** (v0.37.0): New Table View… makes a `.base` of the notes with one tag, its
  frontmatter fields as columns; click headings to sort, Columns popover for tag, show/hide
  and order. Empty values sort last both ways. Replaces the SilverBullet `${query}` blocks
  (Vehicles, Addresses, Education, Employment converted 2026-12-21).
  - [x] Back button in the header (any opened note or table, not just links) and ruled table cells (v0.38.0).
  - [x] Android: `.base` files open as ruled tables; table views can be sorted, have their tag and columns changed, and be made with "New table view" (v0.39.0).

## Optional (1.x)

- Syntax colouring in code blocks, measured to keep typing fast.
- Outline or heading-jump panel.
- `#tags` styled in the text, plus a tag browser.
- Backlinks panel.
- Daily notes (templates done in v0.17.0: `/` Template).
- Export to HTML/PDF.
- Callouts (`> [!note]`), footnotes, `[text][ref]` links.
- Focus and typewriter modes.
- Word count.
- Recent and pinned notes.
- Tabs.

## Nice to have

- Math formulas.
- Mermaid diagrams.
- Accent colour and theme choice.
- Global quick-capture shortcut.
- todo.txt view.
- Multiple windows.

## Possible standout features

- Speed as the headline, with published benchmarks: cold start, typing latency, search over 10,000 notes.
- Side-by-side merge of sync-conflict copies.
- Opens an Obsidian vault in about 0.3 s, with no lock-in.
- A tasks view of every open `- [ ]` across all notes.
- Android: native live preview, plus a share-to target and quick-capture widget that append to an inbox note.

## Android (after the Linux release)

Planned 2026-12-09. Kotlin/Compose app reusing the Rust `core/` via UniFFI.

Decisions:
- **File access:** All-files access (`MANAGE_EXTERNAL_STORAGE`), so the notes folder is a real
  path and core's `std::fs` code runs unchanged. No Storage Access Framework.
- **Distribution:** signed APKs on GitHub releases, installed with Obtainium. F-Droid and Play
  come later; avoid proprietary libraries so F-Droid stays possible.
- **Editor:** a classic `EditText` with spans, hosted in Compose. It uses the same approach as
  Linux:
  - an incremental restyle of the dirty block;
  - syntax hidden by shrinking it; block syntax (`#`, `>`) shown on the cursor line, inline syntax and list markers only with the cursor in them (as in Obsidian);
  - checkboxes, tables and images drawn by the editor.
- **Layout:**
  - `ffi/` is a new crate, `jotdown-ffi`. It is a thin UniFFI wrapper over core, so core and the
    Linux build stay free of UniFFI. It converts UTF-8 byte ranges to UTF-16 indices.
  - `android/` holds the Gradle project.
- **Toolchain:**
  - an `android` devShell in `flake.nix` with androidenv, the NDK, JDK 17 and `cargo-ndk`. The
    SDK licence needs the user's OK first;
  - an `android` CI job;
  - a release job that attaches the signed APK on tags.

MVP milestones (one PR each):
- [x] 1. Skeleton: devShell, `ffi/` crate with `analyze`, Gradle project loading the `.so`, debug
  build in CI (v0.19.0). minSdk 31.
- [x] 2. Vault (v0.20.0): first-run All-files access and folder choice; folder tree with create, rename,
  move and trash.
- [x] 3. Plain editor (v0.21.0): open, edit and autosave (keeping CRLF and the BOM), refuse non-UTF-8 files,
  reload on external changes.
- [x] 4. Live preview (v0.23.0): inline styles, hidden syntax, the cursor line revealed, tappable
  checkboxes, an incremental-equals-full test, and a perf measurement.
- [x] 5. Search and quick open (v0.25.0): one screen with the Linux sidebar filter rules
  (`filter_notes`): names, then text with a snippet, then fuzzy; `#tag`.
- [x] 6. Links (v0.26.0): tapping relative links and `[[wikilinks]]` opens notes (Back returns),
  web links and files open externally, missing wikilink targets are created; `[[` suggests names.
- [x] 7. Images (v0.27.0): inline relative and `![[name]]` images; insert from the gallery or camera into the attachments
  folder.
- [x] 8. Tables (v0.28.0): drawn tables (wrapped cells, header, alignment); the cursor in a table
  shows its markdown for editing.
- [ ] 9. First Android release: a signed APK, Obtainium instructions in the README, and docs.
  (Signed APK releases on every tag and the README Obtainium steps done early, in v0.20.1;
  launcher icon from the Linux SVG; adaptive + monochrome icon in v0.31.0; light or dark icon choice and a smaller foreground in v0.35.0. Still to do: a 1.0 release.)

- [x] 4b. Format bar above the keyboard (bold, italic, strike, code, link, heading, quote, lists,
  indent, undo/redo) and list continuation on Enter (v0.24.0), from `core/src/format.rs`.

- [x] Share target and quick-capture widget (v0.30.0): shares and widget entries go to `Inbox.md`.

- [x] Tasks view (v0.31.0): every task across notes, tick in place, tap to open at the line
  (`core/src/tasks.rs`).

- [x] Table editing in the drawn view (v0.33.0): tap a cell to edit it in the cell bar (next past the
  last cell adds a row); long-press for the row and column menu (add, move, delete, edit as markdown).

### OpenCloud sync on Android (decided 2026-12-09)

**Why it's built in:** the OpenCloud Android app keeps files in its private storage. Its
document provider can't hand a folder to another app: it has no `isChildDocument`, so
`ACTION_OPEN_DOCUMENT_TREE` can't pick its folders (opencloud-eu/android issue #99; PR #202
was closed unmerged). The user doesn't want a second sync app. So Jotdown will sync one
OpenCloud folder itself into a local folder, and edit that at full speed and offline.
Linux doesn't need this; the desktop client syncs a real folder.

Design sketch:
- **Login:** server URL, username and an OpenCloud **app token** (Account settings → App
  Tokens) over WebDAV basic auth, with no OIDC flow. The token is stored encrypted with an
  Android Keystore key.
- **Folder choice:** browse the remote folder with WebDAV `PROPFIND` (personal space first),
  then pick a local folder that the existing vault code uses unchanged.
- **Sync plan in `core/`:** plain Rust with unit tests. It takes the last-sync state (path →
  etag, size, mtime, hash), the local listing and the remote listing, and decides upload,
  download, delete, rename or conflict. Kotlin does the HTTP (`PROPFIND`, `GET`, `PUT` with
  `If-Match`, `MOVE`, `DELETE`) and stores the state.
- **When it syncs:** on app start and resume, a few seconds after a save, on pull-to-refresh,
  and every 15 minutes in the background with WorkManager (Android's floor).
- **Conflicts:** when both sides changed, keep both. The phone's version becomes
  `Name (conflict …).md`, as in the editor. Deletes go to `.trash` locally and are never
  forced remotely without a matching etag.
- **Status:** a sync indicator and errors in the tree's top bar.

Milestones (O1 and O2 shipped together in v0.22.0, so the first release can actually sync):
- [x] O1. Login: app-token login, spaces from the Graph API, remote folder browsing, and an
  empty local folder. Checked against a real OpenCloud 9.2 server (nixpkgs `opencloud`).
  Still to confirm on the user's own server.
- [x] O2. Sync engine:
  - the plan in `core/src/sync.rs`, with tests;
  - the executor in Kotlin (`opencloud/SyncEngine.kt`), syncing every file type, conflict
    copies and deletes (to `.trash` locally, `If-Match` on the server);
  - triggers on start and resume, 3 s after a save or file operation, and on pull-to-refresh;
  - a status line under the folder name, and an OpenCloud… dialog (Sync now, Disconnect).
- [x] O3. Background and polish (v0.29.0):
  - WorkManager periodic sync (every 15 min);
  - renames and moves as server `MOVE`s (done: the planner pairs delete + same-content upload);
  - a new app token can be entered from the OpenCloud dialog;
  - not done: showing a sync error in the editor too (it shows in the tree).

## Out of scope

Built-in sync (except the Android OpenCloud sync above), encryption, AI, plugins, graph view,
Canvas, Bases-style database views.
