# CLAUDE.md

A fast, minimal markdown notes app that edits a plain folder of `.md` files. Sync is handled by an
external client such as Nextcloud, OpenCloud or Syncthing. The app is called **Jotdown**
(app ID `io.github.michaelmassoni.Jotdown`, binary `jotdown`).

- **Read first:** `docs/development.md` (features in detail, speed, layout, debug switches) and `ROADMAP.md` (the agreed plan
  and to-dos).
- **Work style:** one feature per session, picked from ROADMAP.md. Tick it off in ROADMAP.md and
  update docs/development.md (and the README feature list if user-visible) when it's done.

## Working with the user

- **Keep token use low:**
  - Keep output brief.
  - Read only the parts of files you need (use grep/sed ranges, not whole files).
  - Don't narrate routine steps, and don't re-read files after editing them.
  - Be fuller only when asking the user for a decision or explaining a trade-off.
- **Speed is the top requirement,** and the user judges it by feel against native GTK apps. Back
  claims with measured numbers, and re-run the perf test after any editor change.
- **The user may be using the desktop while you work:**
  - Screenshot or debug launches open real windows on their screen. Prefer GTK unit tests, and
    batch screenshot runs, warning the user before them.
  - The user has interrupted screenshot runs before.
  - Debug env vars make the app single-run (`NON_UNIQUE`) and stop it saving state. Keep it that
    way.
- **Commit, push and merge** finished, checked work without asking: open a PR, wait for CI to pass, then `gh pr merge --merge` (never push straight to main, never force-push).
- **Bump the version in every PR** with `sh build-aux/bump-version.sh X.Y.Z`: minor for a feature, patch for a fix (pre-1.0; the user will decide the scheme after 1.0.0). After merging, tag the merge commit `vX.Y.Z` and push the tag. If another PR merged first, take the next number. Each tag publishes a GitHub release with the signed APK (the user installs it with Obtainium).
- **Wait for the user before:**
  - Android work;
  - anything that installs SDKs or accepts licences.

## Environment

- **System:** NixOS, niri (Wayland), fish shell. No global Rust or python3.
- **Build:** run everything through the flake: `nix develop -c cargo ...`.
- **Test:** `nix develop -c cargo test -q`. The GTK tests run against real widgets via
  `gtk::test_synced` but open no windows.
- **Lint:** `nix develop -c cargo clippy -q --all-targets`. It must stay clean.
- **Perf:** `nix develop -c cargo test -q --release -p jotdown perf -- --ignored --nocapture`.
  Speed varies with machine load (~90–150 µs per keystroke on 2026-12-08), so compare a change
  against `main` measured in the same session (`git archive origin/main` into a scratch folder),
  not against a fixed number.
- **Android:**
  - Build with `nix develop .#android -c sh -c 'cd android && gradle assembleDebug'`.
  - Test and lint the ffi crate with `cd ffi && nix develop ..#android -c cargo test -q` (and
    `clippy`). `ffi/` is its own Cargo workspace.
  - See "Android" in docs/development.md.
- **Package:** `nix build` produces `./result/bin/jotdown`. Startup baseline: ~270–370 ms
  (`JOTDOWN_EXIT_ON_READY=1`).

## Hard-won rules

- **Never use `perl -0pi` replacements that contain non-ASCII text.** They double-encode the whole
  file; this broke the menu text twice. Use the Edit tool. Also avoid `|` inside perl patterns
  that use `|` as the delimiter.
- **GTK multiplies the `scale` of overlapping tags.** Undoing a shrink needs the inverse scale
  (see `MARKER_SCALE` and the `reveal` tag in `editor.rs`).
- **Hide text by shrinking it, not with `invisible`.** Invisible text breaks hit-testing. Use a
  tiny `scale` plus letter spacing; NoteView draws checkboxes, bullets and tables into the room
  that leaves.
- **Store a GLib `SourceId` only if the callback clears it when it fires.** Removing a source that
  has already finished panics; that caused the zoom crash.
- **Changing a size request inside `size_allocate` upsets GTK.** Defer it to an idle callback,
  (The old Properties panel overlay did this; it was replaced by styled YAML in v0.12.0.)
- **TextView overlay children count towards its minimum width.** `NoteView::measure` caps it.
- **Startup speed relies on `desktop.rs`:**
  - `GDK_DEBUG=no-portals`;
  - GSettings synced by hand;
  - an Adwaita icon theme installed before GtkApplication starts, so the user's Papirus theme
    is never loaded.
  If startup regresses, strace for icon-theme file opens first.
- **Incremental restyle must match a full restyle.** `incremental_restyle_matches_full` is a
  randomised check of this. New tags must be applied the same way by both paths.

## Hard-won rules (Android)

- **Never use `ReplacementSpan` in the editor.** `DynamicLayout` redraws every block holding
  one on every frame. Hide by shrinking, and draw elements in `NoteEditText.onDraw`.
- **Keep `NoteEditable` (the `Editable.Factory`).** Without it, every keystroke re-lays out a
  paragraph for each metric span after the cursor: seconds per frame on long notes.
- **The per-keystroke core call goes over raw JNI (`FastCore`), not UniFFI.** JNA costs about
  80 µs a call.
- **Find slowness with simpleperf; don't guess.** Run it on the emulator against the
  profileable release build. `docs/development.md` has the measurements and method.
- **`RestyleTest` must pass after any restyle change.** It's the randomised incremental-vs-full
  check (`gradle connectedDebugAndroidTest` with the emulator running).

## Architecture

- **Code layout:** see docs/development.md, section "Layout".
- **`core/`** is plain Rust shared with the future Android app (via UniFFI): markdown analysis,
  frontmatter, tables, vault file operations, search. Keep UI-free logic there, with unit tests.
- **Live preview** (`linux/src/editor.rs`):
  - Edits record a dirty range, and an idle callback re-parses only the affected block.
  - Styling is done with TextTags. Syntax is hidden except on the cursor line.
  - Updating the cursor line waits until the mouse button is released.
- **Drawn elements:**
  - **Tables:** drawn by `table_render.rs` into row lines whose text is shrunk away.
  - **Checkboxes, bullets, rules and quote bars:** drawn in `NoteView::snapshot_layer`.
