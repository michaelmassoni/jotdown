# Roadmap

Plan agreed on 2026-12-08:
1. Get the Linux app ready for a base release.
2. Then build Android, choosing which features a mobile app needs.

The app is named Jotdown (decided 2026-12-08).

## Where we are (2026-12-08)

Linux base release: all 11 items done (v0.11.0); what's left is the release itself.

- **Done:**
  - naming;
  - release basics: CI, icon, About, metainfo and Flatpak (PRs #1–#3). Only the Flathub
    submission is left, at release time;
  - find and replace (#4);
  - links between notes (#5);
  - images (#6);
  - table editing in table view (#10);
  - click fix on Wayland (#11);
  - spellcheck (#13);
  - settings dialog (#14);
  - sidebar: filter, sort, drag to move, keyboard (#15);
  - file safety (#16);
  - accessibility (#17).
- **Next:** the release: try the untested items below by hand, decide the 1.0 version scheme,
  add screenshots to the metainfo, tag, and submit to Flathub.
- **Not yet tried by hand in a real window:**
  - Ctrl+click links, Alt+Left and the rename-links dialog (#5);
  - pasting and dropping images (#6);
  - table cell editing, the row/column menu and drag grips (#10);
  - the Wayland click fix (#11, can't be reproduced headlessly);
  - the spellcheck right-click menu (#13);
  - choosing a font in Preferences (#14);
  - dragging notes and folders in the sidebar, and its arrow-key handling (#15);
  - the save-error banner's Try Again (#16; covered by tests, not a real full disk);
  - with a screen reader (Orca): button names, task/table announcements, Ctrl+Enter (#17).

  Tests and headless screenshots cover them.
- **Speed:** the per-keystroke cost is unchanged by all of the above (measured against `main`
  each time). On this machine it now measures ~90–150 µs depending on load, so the 80 µs
  baseline in CLAUDE.md is out of date. Compare against `main` measured in the same session.

## Linux base release (necessary)

- [x] **Name the app:** Jotdown, app ID `io.github.michaelmassoni.Jotdown` (renamed throughout).
- [ ] **Release basics:**
  - [x] CI (`.github/workflows/ci.yml`: clippy, tests under xvfb, desktop/metainfo validation, `nix build`);
  - [x] app icon, AppStream metainfo and About dialog;
  - [x] Flatpak: manifest and `cargo-sources.json` in `build-aux/`, built and smoke-run locally; CI builds a bundle;
  - [ ] submit to Flathub (at release time: needs a tagged release, screenshots in the metainfo, and a PR to flathub/flathub).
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

## Optional (1.x)

- Syntax colouring in code blocks, measured to keep typing fast.
- Outline or heading-jump panel.
- `#tags` styled in the text, plus a tag browser.
- Backlinks panel.
- Daily notes and templates.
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

Kotlin/Compose app reusing the Rust `core/` via UniFFI. The feature list will be picked from the lists above.

## Out of scope

Built-in sync, encryption, AI, plugins, graph view, Canvas, Bases-style database views.
