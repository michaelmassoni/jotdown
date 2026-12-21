<div align="center">

<img src="linux/data/icons/hicolor/scalable/apps/io.github.michaelmassoni.Jotdown.svg" width="128" height="128" alt="Jotdown icon">

Jotdown
===

[![Linux][linux badge]](#install)
[![Android: preview][android badge]](#android)
[![Built with Rust][rust badge]][rust]
[![License: GPL-3.0][license badge]][license]

A fast, minimal markdown notes app. Your notes are a plain folder of `.md` files, so they stay
yours: sync them with OpenCloud, Nextcloud or Syncthing, and open them in any other editor.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark.png">
  <img src="docs/screenshots/light.png" width="800" alt="Jotdown showing a note with a heading, tasks and a table, with the notes folder in the sidebar">
</picture>

</div>

## Why I built it

- **I wanted Obsidian's editing without its weight.** Obsidian is a great app, but it isn't
  open source, and because it's built on Electron it carries a whole web browser with it. It also
  does a huge amount, and I only ever used a small part of it. Jotdown keeps the part I use:
  fast, clean writing in markdown.
- **Notes should be plain files.** Many open-source note apps keep your notes in a database.
  Jotdown keeps them as ordinary `.md` files in an ordinary folder. Any editor can open them,
  any sync or backup tool can copy them, git can track their history, and they stay readable
  decades from now, whether or not Jotdown is still around.
- **Sync should be built in, free and self-hosted.** I use OpenCloud, so Jotdown can sync with
  it directly on Android, with no subscription, plugin or workaround (on Linux, the desktop sync
  client already keeps a real folder up to date). I'd like to build in more self-hosted
  providers over time.
- **It should feel at home on your system.** On Linux, Jotdown is a native GTK 4 and libadwaita
  app, so it looks and behaves like the rest of your GNOME desktop. The Android app is just as
  native, built with Jetpack Compose and Material You.

## Why Jotdown?

- **Fast.** A native GTK 4 app, not a web page in a window. It is ready to type in about a third of
  a second, and typing stays instant even in notes thousands of lines long.
- **Clean live preview.** Markdown renders as you write. Headings, bold, links, checkboxes,
  quotes and tables look like the finished note. As in Obsidian, markdown appears only where the
  cursor is: `**` when it is in the bold text, `- [ ]` when it is on the checkbox, `#` on the heading line.
- **Just files.** No database, account or lock-in. Each note is a `.md` file in an ordinary
  folder, saved safely (never half-written) about half a second after you stop typing.
- **Syncs the way you already do.** Jotdown notices when a sync client changes a note. It reloads
  the note, or asks first if you have unsaved edits, and it flags sync-conflict copies in the
  sidebar.
- **Works with Obsidian vaults.** Frontmatter stays plain YAML, styled (muted keys, tag
  pills) with completion for keys, tags and values used across the vault, and the notes stay
  readable in Obsidian.

## Features

- **Writing:**
  - type `/` to insert a heading, list, task, table, code block, divider, link, date or a
    template from your templates folder (Obsidian-style `{{title}}` and `{{date}}` filled in);
  - select text for a formatting bar (bold, italic, strikethrough, code, link, heading, quote);
  - **Ctrl+B / I / E / K** for bold, italic, code and link.
- **Tasks and lists:** clickable checkboxes, and lists continue when you press Enter.
- **Tables:** drawn as real tables, with alignment and formatting inside cells. Click a cell to
  edit it (Tab moves on, Enter adds rows), right-click to add, move or delete rows and columns,
  or drag the grips to reorder them. The markdown is rewritten neatly aligned.
- **Finding notes:** **Ctrl+P** finds a note by name or by what's in it.
- **Find and replace:** **Ctrl+F** finds in the open note, with every match highlighted; **Ctrl+H** replaces one or all.
- **Links between notes:** **Ctrl+click** a relative `.md` link or a `[[wikilink]]` to open the
  note, and **Alt+Left** or the Back button to go back to the previous note or table. Typing `[[` suggests note names. Renaming or moving a note or
  folder offers to update the links to it. Works with Obsidian vaults.
- **Images:** images on their own line show inline, including Obsidian's `![[image.png]]`.
  Paste a screenshot or drop image files onto a note to save them in the attachments folder
  and embed them.
- **Spellcheck:** misspelled words get a wavy underline; right-click for suggestions or "Add to
  Dictionary". Code, links and URLs are left alone. Turn it off with **Check Spelling** in the
  menu.
- **Preferences** (**Ctrl+comma**): editor font, text width, spelling language, attachments folder
  and where new notes go.
- **Accessible:** every button has a name for screen readers, Ctrl+Enter ticks a task or edits
  the table cell at the cursor, tasks and tables are announced, and text colours meet WCAG AA.
- **Safe with your files:** Windows line endings and BOMs are kept, non-UTF-8 files are refused
  rather than damaged, read-only notes open read-only, and save problems are shown with a retry.
- **Table views:** New Table View… (main menu, or a folder's right-click menu) makes a table of
  every note with a tag, with their properties as columns, and keeps it up to date as notes
  change. Click a heading to sort; the Columns button picks the tag and which columns show, in
  what order. Saved as an Obsidian-compatible `.base` file.
- **Obsidian Bases:** `.base` files open as table, card or list views of your notes (filters,
  sorting, grouping and summaries); click a note to open it. View only for now.
- **Setup:** on first launch, create a notes folder (in your sync folder, with a welcome note)
  or open an existing one; Obsidian vaults are detected and their settings followed, and
  Notion, Joplin, Bear and Logseq are copied into a tidy new folder with their links fixed.
- **Organising:** a file tree for creating, renaming and moving notes to the trash, with undo.
  Drag notes and folders onto a folder to move them (links are offered an update), sort by name
  or last modified, and type in the filter box (**Ctrl+Shift+F**) to find notes by name or text,
  or `#tag` for notes with a tag.
  Keyboard: arrows, Enter/Right to open a folder, Left to close it, F2 to rename, Delete to trash.
- **Zoom:** **Ctrl+plus / minus** zooms the text.
- **Open any markdown file:** `jotdown note.md`, or Open With in a file manager, opens it in a
  minimal window with just the editor.

**Ctrl+P** finds a note by name or by what's in it:

<img src="docs/screenshots/quick-open.png" width="700" alt="The quick open dialog listing notes, in dark mode">

See [ROADMAP.md](ROADMAP.md) for what's coming before the first release.

## Install

### Linux

Jotdown is not released yet. To try it now, run it with [Nix](https://nixos.org/):

```sh
nix run github:michaelmassoni/jotdown
```

A Flatpak manifest is in `build-aux/`, and it will go to Flathub at the first release. Each CI
run also builds a `jotdown.flatpak` bundle that you can install with
`flatpak install --user jotdown.flatpak`.

### Android

**Early preview.** The Android app is in progress: so far it can choose a notes folder and
browse, create, rename, move and trash notes, and edit them as plain text with autosave and
sync-conflict handling, with live preview (styled markdown, tappable checkboxes), a formatting bar above the keyboard,
lists that continue on Enter, search by name, text or #tag, links and `[[wikilinks]]` you can tap, inline images (add from the gallery or camera), drawn tables, a share target and home screen widget that add to an Inbox note, a light or dark app icon, table views of tagged notes (sortable, with a column chooser), a tasks view of every open
`- [ ]` across notes, and sync an
OpenCloud folder. It reuses the same Rust
core as the Linux app and works on the same folder of notes. You need Android 12 or newer.

<p align="center">
  <img src="docs/screenshots/android-notes.png" width="200" alt="The note list on Android, with folders and notes">
  <img src="docs/screenshots/android-editor.png" width="200" alt="A note in the Android editor with live preview, tasks and frontmatter tags">
  <img src="docs/screenshots/android-editor-dark.png" width="200" alt="The same note in dark mode">
  <img src="docs/screenshots/android-tasks.png" width="200" alt="The tasks view listing open tasks from every note">
</p>

Install and update it with [Obtainium](https://github.com/ImranR98/Obtainium):

1. In Obtainium, tap **Add App**.
2. Paste `https://github.com/michaelmassoni/jotdown` as the source URL, then tap **Add**.
3. Tap **Install**. Obtainium checks this repository's releases for updates.

You can also download the APK from [Releases](../../releases) and install it by hand.

On first launch Jotdown asks for **All files access**. Android needs it so Jotdown can edit
the real folder your sync app (Syncthing, Nextcloud, …) keeps up to date. Jotdown only works
inside the folder you choose.

**OpenCloud:** the OpenCloud Android app doesn't share its folders with other apps, so Jotdown
can sync an OpenCloud folder itself. On first launch choose **OpenCloud**, then enter your
server, username and an **app token**. To make a token, open the OpenCloud web page and go
to your account menu → Preferences → App Tokens. Pick the folder with your notes, and
Jotdown keeps a copy of it on the phone. It syncs when you open the app, a few seconds after
you save, and when you pull down the note list. If a note changed on both sides, both
versions are kept.

## Good to know

- **Deleting a note moves it to a `.trash` folder** inside your notes folder. Nothing is
  permanently deleted.
- **Jotdown remembers your last folder and note** in `~/.config/jotdown/state.ini`.
- **Your icon theme isn't used.** To start fast, Jotdown uses the Adwaita icons and reads your
  font and window settings directly. Set `JOTDOWN_SYSTEM_ICONS=1` to use your icon theme instead.

## Building

`nix develop` gives you the Rust toolchain, GTK 4 and libadwaita.

```sh
nix develop -c cargo run -p jotdown     # the app
nix develop -c cargo test               # tests
```

A Rust core (`core/`) handles markdown analysis, frontmatter, tables, files and search, and is
shared by both apps. The GTK app (`linux/`) draws the editor around it, and the Android app
(`android/`, Kotlin and Compose) calls the core through `ffi/`; build it with
`nix develop .#android -c sh -c 'cd android && gradle assembleDebug'`. For speed
figures, code layout and debug switches, see [docs/development.md](docs/development.md).

## Contributing

Bug reports and ideas are welcome in [Issues](../../issues).

## License

[GNU GPL v3.0 or later](LICENSE).

[linux badge]: https://img.shields.io/badge/Linux-GTK_4-4A86CF?style=for-the-badge&logo=gtk&logoColor=white
[android badge]: https://img.shields.io/badge/Android-preview-3DDC84?style=for-the-badge&logo=android&logoColor=white
[rust badge]: https://img.shields.io/badge/Built%20with-Rust-B7410E?style=for-the-badge&logo=rust&logoColor=white
[rust]: https://www.rust-lang.org/
[license badge]: https://img.shields.io/badge/License-GPL--3.0-blue.svg?style=for-the-badge
[license]: LICENSE
