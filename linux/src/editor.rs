//! The note editor: a GtkTextView with live-preview styling driven by
//! `jotdown_core::markdown`, plus autosave and external-change handling.
//!
//! Speed rules:
//! - Typing never waits on styling. Edits only record a dirty range; the
//!   restyle runs in an idle callback, which GTK schedules after the frame
//!   that shows the new character.
//! - Only the edited block (bounded by blank lines / code fences) is
//!   re-parsed and re-tagged, not the whole note.
//! - Saving happens on a worker thread.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use jotdown_core::frontmatter;
use jotdown_core::links;
use jotdown_core::markdown::{self, Style};
use jotdown_core::templates;
use jotdown_core::vault;

use crate::assist::{self, Format, FormatBar, Insert, LinkMenu, SlashMenu};
use crate::images::{self, ImageCache};

mod table_edit;
pub mod spell;
use crate::note_view::NoteView;

const AUTOSAVE_DELAY: Duration = Duration::from_millis(500);
/// Cap on how far a local restyle expands in each direction (lines).
const MAX_EXPAND: i32 = 300;
/// Scale of task/bullet marker glyphs (NoteView draws a box or dot over the
/// room their letter spacing reserves).
const MARKER_SCALE: f64 = 0.02;

/// Inline syntax on a line: (marker, element) byte ranges.
type InlineMarkers = Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>;

const LIGHT_MUTED: &str = "#5f6872";
const LIGHT_ACCENT: &str = "#3b6fd8";
const DARK_MUTED: &str = "#8b8f94";
const DARK_ACCENT: &str = "#7aa2f7";
/// Frontmatter tag pills: (text, background).
const LIGHT_TAG: (&str, &str) = ("#2a5bb8", "#e7eefa");
const DARK_TAG: (&str, &str) = (DARK_ACCENT, "#2c323f");

type Callback<T> = RefCell<Option<Box<dyn Fn(&T)>>>;
/// Supplies (vault, every note) for `[[` suggestions.
type NoteList = RefCell<Option<Box<dyn Fn() -> Option<(PathBuf, Vec<PathBuf>)>>>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Saved,
    Edited,
    Error(String),
    /// Something to tell the user that isn't about saving (a toast).
    Message(String),
}

// ---------------------------------------------------------------- tags ----

struct Tags {
    heading: [gtk::TextTag; 6],
    strong: gtk::TextTag,
    emphasis: gtk::TextTag,
    strike: gtk::TextTag,
    code: gtk::TextTag,
    code_block: gtk::TextTag,
    link: gtk::TextTag,
    image: gtk::TextTag,
    quote: gtk::TextTag,
    list_mark: gtk::TextTag,
    /// First char of a "-"/"*"/"+" bullet; drawn as a dot by NoteView.
    bullet: gtk::TextTag,
    /// Task markers; text is transparent, NoteView draws a checkbox.
    task: gtk::TextTag,
    rule: gtk::TextTag,
    frontmatter: gtk::TextTag,
    table: gtk::TextTag,
    syntax: gtk::TextTag,
    /// Created last so it has the highest priority.
    hidden: gtk::TextTag,
    /// Lines that are nothing but hidden syntax (code fences, setext
    /// underlines) shrink to almost nothing instead of leaving a gap.
    collapsed: gtk::TextTag,
    /// Frontmatter shown as styled YAML: `---` fences and `key:` muted,
    /// tags as pills.
    fm_fence: gtk::TextTag,
    fm_key: gtk::TextTag,
    fm_tag: gtk::TextTag,
    /// The task or bullet marker the cursor is on: shown as plain text
    /// (overrides their shrinking; NoteView draws no box or dot).
    reveal: gtk::TextTag,
    /// A whole list marker that reveals as a unit: a task's "- [ ]" or a
    /// bullet's "-" (no look of its own).
    marker: gtk::TextTag,
    /// Tables drawn by NoteView (cursor outside them): text shrunk away,
    /// each row line given the row height, and spacing after the last.
    table_hide: gtk::TextTag,
    table_row: gtk::TextTag,
    table_last: gtk::TextTag,
    /// Lines holding only an image: marked, and their text shrunk away
    /// while the cursor is elsewhere (NoteView draws the image below).
    img_line: gtk::TextTag,
    img_hide: gtk::TextTag,
    /// Misspelled words (wavy underline); see `editor/spell.rs`.
    spell_error: gtk::TextTag,
}

impl Tags {
    fn new(table: &gtk::TextTagTable) -> Self {
        let mk = |name: &str| {
            let t = gtk::TextTag::new(Some(name));
            table.add(&t);
            t
        };
        const SCALE: [f64; 6] = [1.75, 1.45, 1.25, 1.1, 1.0, 1.0];
        let heading = std::array::from_fn(|i| {
            let t = mk(&format!("h{}", i + 1));
            t.set_scale(SCALE[i]);
            t.set_weight(if i < 3 { 700 } else { 650 });
            t.set_pixels_above_lines(if i < 2 { 14 } else { 8 });
            t
        });
        let strong = mk("strong");
        strong.set_weight(700);
        let emphasis = mk("emphasis");
        emphasis.set_style(pango::Style::Italic);
        let strike = mk("strike");
        strike.set_strikethrough(true);
        let code = mk("code");
        code.set_family(Some("monospace"));
        code.set_scale(0.92);
        let code_block = mk("code-block");
        code_block.set_family(Some("monospace"));
        code_block.set_scale(0.92);
        let link = mk("link");
        link.set_underline(pango::Underline::Single);
        let image = mk("image");
        image.set_style(pango::Style::Italic);
        let quote = mk("quote");
        quote.set_style(pango::Style::Italic);
        let list_mark = mk("list-mark");
        let bullet = mk("bullet");
        // Glyph shrunk to nothing; letter spacing reserves room for the dot.
        bullet.set_scale(MARKER_SCALE);
        bullet.set_letter_spacing(12 * pango::SCALE);
        let task = mk("task");
        // "[ ]" shrunk to nothing; letter spacing reserves room for the box.
        task.set_scale(MARKER_SCALE);
        task.set_letter_spacing(7 * pango::SCALE);
        let rule = mk("rule");
        // Marks the whole block (body font; its parts are styled below).
        let frontmatter = mk("frontmatter");
        let table_tag = mk("table");
        table_tag.set_family(Some("monospace"));
        let syntax = mk("syntax");
        // Hidden syntax is shrunk to ~zero width rather than made
        // `invisible`: GTK's invisible text throws off iter_location and
        // click hit-testing (measured 10 px off after a hidden "- "), while
        // shrunk text stays consistent everywhere.
        let hidden = mk("hidden");
        hidden.set_scale(0.01);
        hidden.set_letter_spacing(0);
        let collapsed = mk("collapsed");
        collapsed.set_scale(0.05);
        collapsed.set_pixels_above_lines(0);
        collapsed.set_pixels_below_lines(0);
        let fm_fence = mk("fm-fence");
        let fm_key = mk("fm-key");
        // Tags in `tags:` look like pills: tinted background, accent text.
        let fm_tag = mk("fm-tag");
        let reveal = mk("reveal");
        // GTK multiplies the scales of overlapping tags, so undo the
        // marker shrink with its inverse.
        reveal.set_scale(1.0 / MARKER_SCALE);
        reveal.set_letter_spacing(0);
        let marker = mk("marker");
        let table_hide = mk("table-hide");
        table_hide.set_scale(0.01);
        table_hide.set_pixels_above_lines(0);
        table_hide.set_pixels_below_lines(0);
        table_hide.set_pixels_inside_wrap(0);
        table_hide.set_wrap_mode(gtk::WrapMode::None);
        let table_row = mk("table-row");
        let table_last = mk("table-last");
        table_last.set_pixels_below_lines(14);
        let img_line = mk("img-line");
        let img_hide = mk("img-hide");
        img_hide.set_scale(0.01);
        img_hide.set_pixels_above_lines(0);
        img_hide.set_pixels_inside_wrap(0);
        img_hide.set_wrap_mode(gtk::WrapMode::None);
        let spell_error = mk("spell-error");
        spell_error.set_underline(pango::Underline::Error);

        let tags = Tags {
            heading,
            strong,
            emphasis,
            strike,
            code,
            code_block,
            link,
            image,
            quote,
            list_mark,
            bullet,
            task,
            rule,
            frontmatter,
            table: table_tag,
            syntax,
            hidden,
            collapsed,
            fm_fence,
            fm_key,
            fm_tag,
            reveal,
            marker,
            table_hide,
            table_row,
            table_last,
            img_line,
            img_hide,
            spell_error,
        };
        tags.set_palette(adw::StyleManager::default().is_dark());
        tags
    }

    /// Text colours (muted: quotes, list markers, revealed syntax; accent:
    /// links), chosen for WCAG AA contrast (4.5:1) on Adwaita's view
    /// background; `palette_contrast` checks them.
    fn set_palette(&self, dark: bool) {
        let (muted, accent, code_bg) = if dark {
            (DARK_MUTED, DARK_ACCENT, "#ffffff12")
        } else {
            (LIGHT_MUTED, LIGHT_ACCENT, "#0000000d")
        };
        for t in [
            &self.syntax,
            &self.list_mark,
            &self.quote,
            &self.strike,
            &self.image,
            &self.fm_fence,
            &self.fm_key,
        ] {
            t.set_foreground(Some(muted));
        }
        self.rule.set_foreground(Some(muted));
        self.link.set_foreground(Some(accent));
        let (tag_fg, tag_bg) = if dark { DARK_TAG } else { LIGHT_TAG };
        self.fm_tag.set_foreground(Some(tag_fg));
        self.fm_tag.set_background(Some(tag_bg));
        self.code.set_background(Some(code_bg));
        self.code_block.set_paragraph_background(Some(code_bg));
    }

    fn for_style(&self, s: Style) -> &gtk::TextTag {
        match s {
            Style::Heading(n) => &self.heading[(n.clamp(1, 6) - 1) as usize],
            Style::Strong => &self.strong,
            Style::Emphasis => &self.emphasis,
            Style::Strike => &self.strike,
            Style::Code => &self.code,
            Style::CodeBlock => &self.code_block,
            Style::Link => &self.link,
            Style::Image => &self.image,
            Style::Quote => &self.quote,
            Style::Syntax => &self.syntax,
            Style::TaskOpen | Style::TaskDone => &self.task,
            Style::ListMark => &self.list_mark,
            Style::Rule => &self.rule,
            Style::Frontmatter => &self.frontmatter,
            Style::FmFence => &self.fm_fence,
            Style::FmKey => &self.fm_key,
            Style::FmTag => &self.fm_tag,
            Style::Table => &self.table,
        }
    }
}

// -------------------------------------------------------------- saving ----

/// Newest save sequence number written per file. A save that finishes after
/// a newer one for the same file is dropped, so the disk never goes back.
static WRITTEN: Mutex<Option<HashMap<PathBuf, u64>>> = Mutex::new(None);
static SEQ: AtomicU64 = AtomicU64::new(1);

fn write_ordered(seq: u64, path: &Path, text: &str) -> io::Result<()> {
    let mut guard = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.get(path).is_some_and(|&last| last > seq) {
        return Ok(());
    }
    vault::write_note(path, text)?;
    map.insert(path.to_path_buf(), seq);
    Ok(())
}

pub use jotdown_core::vault::describe_io_error;

/// Whether a save of `path` can succeed: the file is writable, and so is its
/// folder (saves replace the file through a temp file there).
fn can_write(path: &Path) -> bool {
    let writable = |p: &Path| {
        gio::File::for_path(p)
            .query_info(
                gio::FILE_ATTRIBUTE_ACCESS_CAN_WRITE,
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .map(|i| i.boolean(gio::FILE_ATTRIBUTE_ACCESS_CAN_WRITE))
            .unwrap_or(true)
    };
    writable(path) && path.parent().is_none_or(writable)
}

fn hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

// -------------------------------------------------------------- editor ----

pub struct Editor {
    pub view: NoteView,
    pub buffer: gtk::TextBuffer,
    tags: Tags,

    path: RefCell<Option<PathBuf>>,
    /// Suppresses edit handling while we replace the buffer programmatically.
    loading: Cell<bool>,
    /// The open note can't be saved (no write permission): edits are refused.
    read_only: Cell<bool>,

    // Live preview state
    active_line: Cell<i32>,
    /// Start offset of the list marker the cursor is on (shown as markdown).
    active_marker: Cell<Option<i32>>,
    /// Inline elements (byte ranges on the cursor line) the cursor is in.
    active_inline: RefCell<Vec<std::ops::Range<usize>>>,
    pend_start: gtk::TextMark,
    pend_end: gtk::TextMark,
    pending: Cell<bool>,
    fence_dirty: Cell<bool>,
    restyle_idle: RefCell<Option<glib::SourceId>>,

    // Saving state
    dirty: Cell<bool>,
    save_timer: RefCell<Option<glib::SourceId>>,
    /// Hashes of the last few texts we wrote or loaded; a disk change whose
    /// content matches one of these is our own write, not an external edit.
    known_disk: RefCell<VecDeque<u64>>,

    // `/` command menu and selection format bar
    slash: Rc<SlashMenu>,
    slash_mark: gtk::TextMark,
    slash_active: Cell<bool>,
    /// `[[` note-name suggestions: menu, mark after the `[[`, and the
    /// vault's notes (fetched once each time the menu opens).
    wiki: Rc<LinkMenu>,
    wiki_mark: gtk::TextMark,
    wiki_active: Cell<bool>,
    wiki_notes: RefCell<Option<(PathBuf, Vec<PathBuf>)>>,
    note_list: NoteList,
    // Frontmatter completion (keys and values)
    fm_menu: Rc<LinkMenu>,
    /// Start of the typed query.
    fm_mark: gtk::TextMark,
    fm_active: Cell<bool>,
    /// A character was typed; check for completion after the restyle.
    fm_typed: Cell<bool>,
    fm_what: RefCell<Option<frontmatter::Complete>>,
    /// Keys and values used across the vault (set by the window).
    fm_index: RefCell<Rc<frontmatter::Index>>,
    /// Editing drawn tables: cell editor, row/column menu, drag grips.
    table_ui: table_edit::TableUi,
    spell: spell::SpellUi,
    /// Inline images: textures, one reserved-space tag per height, the
    /// vault (for `/` paths and attachments) and resolved image paths.
    images: ImageCache,
    img_space: RefCell<HashMap<i32, gtk::TextTag>>,
    vault: RefCell<Option<PathBuf>>,
    attachments: RefCell<Option<String>>,
    /// Templates folder (in the vault); `Templates` if unset.
    templates: RefCell<Option<String>>,
    tpl_menu: Rc<LinkMenu>,
    /// Where the picked template goes.
    tpl_mark: gtk::TextMark,
    tpl_items: RefCell<Vec<(String, PathBuf)>>,
    img_paths: RefCell<HashMap<String, Option<PathBuf>>>,
    format_bar: RefCell<Option<FormatBar>>,
    sel_timer: RefCell<Option<glib::SourceId>>,
    /// A cursor-line change waits for the mouse button (see `button_held`).
    reveal_deferred: Cell<bool>,
    /// Primary button down in the view, tracked from its own events (the
    /// device state GDK reports can lag behind the press on Wayland).
    mouse_down: Cell<bool>,
    this: RefCell<std::rc::Weak<Editor>>,
    /// Set while a format-bar action edits the text, so the bar neither
    /// closes nor moves mid-edit.
    formatting: Cell<bool>,

    on_status: Callback<Status>,
    on_conflict: RefCell<Option<Box<dyn Fn()>>>,
    on_link: Callback<links::Link>,
    on_tag: Callback<String>,
}

impl Editor {
    pub fn new() -> Rc<Self> {
        let table = gtk::TextTagTable::new();
        let tags = Tags::new(&table);
        let buffer = gtk::TextBuffer::new(Some(&table));
        buffer.set_enable_undo(true);
        let start = buffer.start_iter();
        let pend_start = buffer.create_mark(None, &start, true);
        let pend_end = buffer.create_mark(None, &start, false);
        let view = NoteView::new(&buffer);
        let slash = SlashMenu::new(&view);
        let wiki = LinkMenu::new(&view);
        let wiki_mark = buffer.create_mark(None, &start, true);
        let fm_menu = LinkMenu::new(&view);
        let tpl_menu = LinkMenu::new(&view);
        let tpl_mark = buffer.create_mark(None, &start, true);
        let fm_mark = buffer.create_mark(None, &start, true);
        let slash_mark = buffer.create_mark(None, &start, true);

        let ed = Rc::new(Editor {
            view,
            buffer,
            tags,
            path: RefCell::new(None),
            loading: Cell::new(false),
            read_only: Cell::new(false),
            active_line: Cell::new(0),
            active_marker: Cell::new(None),
            active_inline: RefCell::new(Vec::new()),
            pend_start,
            pend_end,
            pending: Cell::new(false),
            fence_dirty: Cell::new(false),
            restyle_idle: RefCell::new(None),
            dirty: Cell::new(false),
            save_timer: RefCell::new(None),
            known_disk: RefCell::new(VecDeque::new()),
            on_status: RefCell::new(None),
            on_conflict: RefCell::new(None),
            on_link: RefCell::new(None),
            on_tag: RefCell::new(None),
            slash,
            slash_mark,
            slash_active: Cell::new(false),
            wiki,
            wiki_mark,
            wiki_active: Cell::new(false),
            wiki_notes: RefCell::new(None),
            note_list: RefCell::new(None),
            fm_menu,
            fm_mark,
            fm_active: Cell::new(false),
            fm_typed: Cell::new(false),
            fm_what: RefCell::new(None),
            fm_index: RefCell::new(Rc::new(frontmatter::Index::default())),
            table_ui: table_edit::TableUi::default(),
            spell: spell::SpellUi::default(),
            images: ImageCache::default(),
            img_space: RefCell::new(HashMap::new()),
            vault: RefCell::new(None),
            attachments: RefCell::new(None),
            templates: RefCell::new(None),
            tpl_menu,
            tpl_mark,
            tpl_items: RefCell::new(Vec::new()),
            img_paths: RefCell::new(HashMap::new()),
            format_bar: RefCell::new(None),
            sel_timer: RefCell::new(None),
            reveal_deferred: Cell::new(false),
            mouse_down: Cell::new(false),
            this: RefCell::new(std::rc::Weak::new()),
            formatting: Cell::new(false),
        });
        *ed.this.borrow_mut() = Rc::downgrade(&ed);
        ed.connect_signals();
        ed
    }

    pub fn connect_status(&self, f: impl Fn(&Status) + 'static) {
        *self.on_status.borrow_mut() = Some(Box::new(f));
    }

    /// Called when the open note changed on disk while it has unsaved edits.
    /// Ctrl+click on a link that isn't a URL (a note path or wikilink).
    pub fn connect_link(&self, f: impl Fn(&links::Link) + 'static) {
        *self.on_link.borrow_mut() = Some(Box::new(f));
    }

    pub fn connect_conflict(&self, f: impl Fn() + 'static) {
        *self.on_conflict.borrow_mut() = Some(Box::new(f));
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.path.borrow().clone()
    }

    fn emit_status(&self, s: Status) {
        if let Some(f) = &*self.on_status.borrow() {
            f(&s);
        }
    }

    fn connect_signals(self: &Rc<Self>) {
        let b = &self.buffer;

        // --- read-only notes: no edit reaches the buffer (typing, paste,
        // table and task clicks, replace...). Connected first, so it runs
        // before every other handler.
        for signal in ["insert-text", "delete-range"] {
            let w = Rc::downgrade(self);
            b.connect_local(signal, false, move |vals| {
                if let Some(ed) = w.upgrade()
                    && ed.read_only.get()
                    && !ed.loading.get()
                    && let Ok(buf) = vals[0].get::<gtk::TextBuffer>()
                {
                    buf.stop_signal_emission_by_name(signal);
                }
                None
            });
        }

        // --- edit tracking (for incremental restyle) ---
        let w = Rc::downgrade(self);
        b.connect_insert_text(move |_, iter, _| {
            // Before insert: editing a fence line may open/close a code block.
            if let Some(ed) = w.upgrade()
                && !ed.loading.get()
                && ed.is_delimiter(&ed.line_text(iter.line()))
            {
                ed.fence_dirty.set(true);
            }
        });
        let w = Rc::downgrade(self);
        b.connect_local("insert-text", true, move |vals| {
            let ed = w.upgrade()?;
            if ed.loading.get() {
                return None;
            }
            let end = vals[1].get::<gtk::TextIter>().ok()?;
            let text = vals[2].get::<String>().ok()?;
            let mut start = end;
            start.backward_chars(text.chars().count() as i32);
            if text.contains("```")
                || text.contains("~~~")
                || ed.lines_have_fence(start.line(), end.line())
            {
                ed.fence_dirty.set(true);
            }
            if text == "-" && start.line() == 0 {
                ed.maybe_open_frontmatter();
            }
            if text == "/" {
                ed.maybe_start_slash(&start);
            }
            if !text.contains('\n') && ed.frontmatter_end().is_some_and(|e| start.line() > 0 && start.line() < e) {
                ed.fm_typed.set(true);
            }
            if text == "[" {
                ed.maybe_start_wiki(&start);
            }
            ed.mark_pending(&start, &end);
            None
        });
        let w = Rc::downgrade(self);
        b.connect_delete_range(move |_, start, end| {
            if let Some(ed) = w.upgrade()
                && !ed.loading.get()
                && ed.lines_have_fence(start.line(), end.line())
            {
                ed.fence_dirty.set(true);
            }
        });
        let w = Rc::downgrade(self);
        b.connect_local("delete-range", true, move |vals| {
            let ed = w.upgrade()?;
            if ed.loading.get() {
                return None;
            }
            let at = vals[1].get::<gtk::TextIter>().ok()?;
            if ed.is_delimiter(&ed.line_text(at.line())) {
                ed.fence_dirty.set(true);
            }
            ed.mark_pending(&at, &at);
            None
        });

        // --- dirty / autosave ---
        let w = Rc::downgrade(self);
        b.connect_changed(move |_| {
            if let Some(ed) = w.upgrade()
                && !ed.loading.get()
            {
                ed.touch();
            }
        });

        // --- reveal syntax on the cursor line ---
        let w = Rc::downgrade(self);
        b.connect_notify_local(Some("cursor-position"), move |_, _| {
            if let Some(ed) = w.upgrade()
                && !ed.loading.get()
            {
                ed.update_active_line();
                if ed.slash_active.get() && !ed.pending.get() {
                    ed.update_slash();
                }
                if ed.fm_active.get() && !ed.pending.get() {
                    ed.update_fm();
                }
                if ed.wiki_active.get() && !ed.pending.get() {
                    ed.update_wiki();
                }
            }
        });

        // --- theme ---
        let w = Rc::downgrade(self);
        adw::StyleManager::default().connect_dark_notify(move |sm| {
            if let Some(ed) = w.upgrade() {
                ed.tags.set_palette(sm.is_dark());
            }
        });

        // --- click a task checkbox to toggle it ---
        // Capture phase + press: we act before the TextView moves the
        // cursor (which would reveal "- " and shift the checkbox).
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        click.connect_pressed(move |g, n, x, y| {
            if n != 1 {
                return;
            }
            let Some(ed) = w.upgrade() else { return };
            let ctrl = g
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK);
            if ed.toggle_task_at(x, y)
                || (ctrl && ed.open_link_at(x, y))
                || ed.open_tag_at(x, y, ctrl)
                || ed.click_table_cell(x, y)
            {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(click);

        // --- pointer cursor + highlight over checkboxes ---
        let motion = gtk::EventControllerMotion::new();
        let w = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(ed) = w.upgrade() {
                ed.hover_at(Some((x, y)));
            }
        });
        let w = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(ed) = w.upgrade() {
                ed.hover_at(None);
            }
        });
        self.view.add_controller(motion);

        // --- keys: list continuation on Enter ---
        let keys = gtk::EventControllerKey::new();
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(ed) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let plain = !mods.intersects(
                gdk::ModifierType::SHIFT_MASK
                    | gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK,
            );
            if ed.tpl_menu.is_open() {
                match key {
                    gdk::Key::Up => ed.tpl_menu.move_selection(-1),
                    gdk::Key::Down => ed.tpl_menu.move_selection(1),
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab => ed.tpl_menu.pick_selected(),
                    gdk::Key::Escape => ed.tpl_menu.close(),
                    _ => {
                        ed.tpl_menu.close();
                        return glib::Propagation::Proceed;
                    }
                }
                return glib::Propagation::Stop;
            }
            if ed.fm_active.get() && ed.fm_menu.is_open() {
                match key {
                    gdk::Key::Up => ed.fm_menu.move_selection(-1),
                    gdk::Key::Down => ed.fm_menu.move_selection(1),
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab => ed.fm_menu.pick_selected(),
                    gdk::Key::Escape => ed.close_fm(),
                    _ => return glib::Propagation::Proceed,
                }
                return glib::Propagation::Stop;
            }
            if ed.wiki_active.get() && ed.wiki.is_open() {
                match key {
                    gdk::Key::Up => ed.wiki.move_selection(-1),
                    gdk::Key::Down => ed.wiki.move_selection(1),
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab => ed.wiki.pick_selected(),
                    gdk::Key::Escape => ed.close_wiki(),
                    _ => return glib::Propagation::Proceed,
                }
                return glib::Propagation::Stop;
            }
            if ed.slash_active.get() {
                match key {
                    gdk::Key::Up => ed.slash.move_selection(-1),
                    gdk::Key::Down => ed.slash.move_selection(1),
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab => ed.slash.pick_selected(),
                    gdk::Key::Escape => ed.close_slash(),
                    _ => return glib::Propagation::Proceed,
                }
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape && ed.close_format_bar() {
                return glib::Propagation::Stop;
            }
            if plain && matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && ed.continue_list() {
                return glib::Propagation::Stop;
            }
            // Ctrl+Enter: tick the task on this line, or edit the table cell
            // at the cursor (keyboard access to the drawn widgets).
            if mods == gdk::ModifierType::CONTROL_MASK
                && matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                && (ed.toggle_task_on_cursor_line() || ed.edit_cell_at_cursor())
            {
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.view.add_controller(keys);

        // --- formatting shortcuts ---
        let shortcuts = gtk::ShortcutController::new();
        for (accel, marker) in [
            ("<Control>b", "**"),
            ("<Control>i", "*"),
            ("<Control>e", "`"),
        ] {
            let w = Rc::downgrade(self);
            shortcuts.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(accel),
                Some(gtk::CallbackAction::new(move |_, _| {
                    if let Some(ed) = w.upgrade() {
                        ed.wrap_selection(marker);
                    }
                    glib::Propagation::Stop
                })),
            ));
        }
        let w = Rc::downgrade(self);
        shortcuts.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>k"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(ed) = w.upgrade() {
                    ed.apply_format(Format::Link);
                }
                glib::Propagation::Stop
            })),
        ));
        self.view.add_controller(shortcuts);

        self.connect_assist_signals();
        self.connect_image_signals();
        self.connect_button_tracking();
        self.connect_table_signals();
        self.connect_spell_signals();
    }

    // ------------------------------------------------------- open/load ----

    /// Open a note (saving the current one first).
    pub fn open(self: &Rc<Self>, path: &Path) -> io::Result<()> {
        self.flush();
        let text = vault::read(path)?;
        *self.path.borrow_mut() = Some(path.to_path_buf());
        self.set_read_only(!can_write(path));
        self.img_paths.borrow_mut().clear();
        self.known_disk.borrow_mut().clear();
        self.remember_disk(&text);
        // Start below the frontmatter, so it shows as the Properties panel.
        let fm = markdown::frontmatter_len(&text);
        let cursor = if fm > 0 && text[..fm].ends_with('\n') {
            text[..fm].chars().count() as i32
        } else {
            0
        };
        self.load_text(&text, cursor);
        self.view
            .scroll_to_iter(&mut self.buffer.start_iter(), 0.0, false, 0.0, 0.0);
        Ok(())
    }

    /// Refuse (or allow again) edits to the open note.
    pub fn set_read_only(&self, on: bool) {
        self.read_only.set(on);
        self.view.set_editable(!on);
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only.get()
    }

    /// Close the current note (saving it first) and clear the editor.
    pub fn close(self: &Rc<Self>) {
        self.flush();
        *self.path.borrow_mut() = None;
        self.set_read_only(false);
        self.load_text("", 0);
    }

    /// Repoint at a renamed/moved file without reloading.
    pub fn set_path(&self, path: &Path) {
        *self.path.borrow_mut() = Some(path.to_path_buf());
    }

    fn load_text(&self, text: &str, cursor: i32) {
        self.close_cell(true);
        self.loading.set(true);
        self.buffer.begin_irreversible_action();
        self.buffer.set_text(text);
        self.buffer.end_irreversible_action();
        let it = self.buffer.iter_at_offset(cursor);
        self.buffer.place_cursor(&it);
        self.loading.set(false);

        if let Some(id) = self.restyle_idle.take() {
            id.remove();
        }
        if let Some(id) = self.save_timer.take() {
            id.remove();
        }
        self.pending.set(false);
        self.fence_dirty.set(false);
        self.dirty.set(false);
        self.close_slash();
        self.close_wiki();
        self.close_fm();
        self.close_format_bar();
        self.active_line.set(self.cursor_line());
        self.restyle_lines(0, self.buffer.line_count() - 1);
        self.emit_status(Status::Saved);
    }

    fn remember_disk(&self, text: &str) {
        let mut k = self.known_disk.borrow_mut();
        k.push_back(hash(text));
        while k.len() > 8 {
            k.pop_front();
        }
    }

    /// The file at `path` changed on disk (from the vault watcher).
    pub fn disk_changed(self: &Rc<Self>, path: &Path) {
        if self.path.borrow().as_deref() != Some(path) {
            return;
        }
        let Ok(text) = vault::read(path) else { return }; // deleted/renamed: keep buffer
        if self.known_disk.borrow().contains(&hash(&text)) {
            return; // our own write
        }
        if self.dirty.get() {
            if let Some(f) = &*self.on_conflict.borrow() {
                f();
            }
        } else {
            self.reload_from(&text);
        }
    }

    /// Replace the buffer with the on-disk version, keeping the cursor
    /// roughly in place.
    pub fn reload(self: &Rc<Self>) {
        let Some(path) = self.path() else { return };
        if let Ok(text) = vault::read(&path) {
            self.reload_from(&text);
        }
    }

    fn reload_from(&self, text: &str) {
        let cursor = self.buffer.cursor_position();
        self.remember_disk(text);
        self.load_text(text, cursor.min(text.chars().count() as i32));
    }

    // ------------------------------------------------------------ save ----

    fn touch(self: &Rc<Self>) {
        if self.path.borrow().is_none() {
            return;
        }
        if !self.dirty.replace(true) {
            self.emit_status(Status::Edited);
        }
        if let Some(id) = self.save_timer.take() {
            id.remove();
        }
        let w = Rc::downgrade(self);
        *self.save_timer.borrow_mut() =
            Some(glib::timeout_add_local_once(AUTOSAVE_DELAY, move || {
                if let Some(ed) = w.upgrade() {
                    ed.save_timer.take();
                    ed.save_async();
                }
            }));
    }

    fn snapshot(&self) -> Option<(u64, PathBuf, String)> {
        let path = self.path()?;
        let (s, e) = self.buffer.bounds();
        let text = self.buffer.text(&s, &e, true).to_string();
        self.remember_disk(&text);
        self.dirty.set(false);
        Some((SEQ.fetch_add(1, Ordering::SeqCst), path, text))
    }

    fn save_async(self: &Rc<Self>) {
        if !self.dirty.get() {
            return;
        }
        let Some((seq, path, text)) = self.snapshot() else {
            return;
        };
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || write_ordered(seq, &path, &text)).await;
            let Some(ed) = w.upgrade() else { return };
            match res {
                Ok(Ok(())) if !ed.dirty.get() => ed.emit_status(Status::Saved),
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    ed.dirty.set(true);
                    ed.emit_status(Status::Error(describe_io_error(&e)));
                }
                Err(_) => ed.emit_status(Status::Error("save thread panicked".into())),
            }
        });
    }

    /// Save now, synchronously (note switch, focus loss, quit).
    pub fn flush(&self) {
        if let Some(id) = self.save_timer.take() {
            id.remove();
        }
        if !self.dirty.get() {
            return;
        }
        if let Some((seq, path, text)) = self.snapshot() {
            match write_ordered(seq, &path, &text) {
                Ok(()) => self.emit_status(Status::Saved),
                Err(e) => {
                    self.dirty.set(true);
                    self.emit_status(Status::Error(describe_io_error(&e)));
                }
            }
        }
    }

    // ---------------------------------------------------- live preview ----

    fn cursor_line(&self) -> i32 {
        self.buffer.iter_at_mark(&self.buffer.get_insert()).line()
    }

    fn line_bounds(&self, line: i32) -> Option<(gtk::TextIter, gtk::TextIter)> {
        let start = self.buffer.iter_at_line(line)?;
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        Some((start, end))
    }

    fn line_text(&self, line: i32) -> String {
        self.line_bounds(line)
            .map(|(s, e)| self.buffer.text(&s, &e, true).to_string())
            .unwrap_or_default()
    }

    fn lines_have_fence(&self, from: i32, to: i32) -> bool {
        (from..=to).any(|l| self.is_delimiter(&self.line_text(l)))
    }

    /// Lines whose edits can restyle everything below them: code fences,
    /// and `---`/`...` when the note starts with `---` (they may open or
    /// close the frontmatter).
    fn is_delimiter(&self, line: &str) -> bool {
        markdown::is_fence(line)
            || (matches!(line.trim_end(), "---" | "...") && self.starts_with_frontmatter_marker())
    }

    fn starts_with_frontmatter_marker(&self) -> bool {
        self.line_text(0).trim_end() == "---"
    }

    fn line_has(&self, line: i32, tag: &gtk::TextTag) -> bool {
        self.buffer
            .iter_at_line(line)
            .is_some_and(|i| i.has_tag(tag))
    }

    fn mark_pending(self: &Rc<Self>, start: &gtk::TextIter, end: &gtk::TextIter) {
        let b = &self.buffer;
        if !self.pending.replace(true) {
            b.move_mark(&self.pend_start, start);
            b.move_mark(&self.pend_end, end);
        } else {
            if start.offset() < b.iter_at_mark(&self.pend_start).offset() {
                b.move_mark(&self.pend_start, start);
            }
            if end.offset() > b.iter_at_mark(&self.pend_end).offset() {
                b.move_mark(&self.pend_end, end);
            }
        }
        if self.restyle_idle.borrow().is_none() {
            let w = Rc::downgrade(self);
            *self.restyle_idle.borrow_mut() = Some(glib::idle_add_local_once(move || {
                if let Some(ed) = w.upgrade() {
                    ed.restyle_idle.take();
                    ed.restyle_pending();
                }
            }));
        }
    }

    fn restyle_pending(&self) {
        if !self.pending.replace(false) {
            return;
        }
        let b = &self.buffer;
        let last = b.line_count() - 1;
        let mut s = b.iter_at_mark(&self.pend_start).line();
        let mut e = b.iter_at_mark(&self.pend_end).line();

        // Grow the region until it is self-contained: it must never start or
        // stop inside a fenced code block, and must cover whole top-level
        // blocks (a block starts at a non-blank, non-indented line that
        // follows a blank line). The two rules can push each other, so
        // alternate until neither moves.
        let cb = &self.tags.code_block;
        // Old styling glues lines together: inside a code block, or two
        // neighbours in the same quote/table/frontmatter (lazy quote
        // continuations end where an edit inserts a blank line, and the
        // stale styling below must be redone).
        let multi = [&self.tags.quote, &self.tags.table, &self.tags.frontmatter];
        let shares = |a: i32, b: i32| {
            multi
                .iter()
                .any(|t| self.line_has(a, t) && self.line_has(b, t))
        };
        let glued_up = |l: i32| self.line_has(l - 1, cb) || shares(l - 1, l);
        let glued_down = |l: i32| self.line_has(l + 1, cb) || shares(l, l + 1);
        let top_level = |t: &str| !t.trim().is_empty() && !t.starts_with([' ', '\t']);
        let block_starts_at =
            |l: i32| self.line_text(l - 1).trim().is_empty() && top_level(&self.line_text(l));
        let fence_dirty = self.fence_dirty.replace(false);
        let mut budget = MAX_EXPAND;
        loop {
            let s0 = s;
            while s > 0 && glued_up(s) {
                s -= 1;
            }
            while s > 0 && budget > 0 && !block_starts_at(s) && !glued_up(s) {
                s -= 1;
                budget -= 1;
            }
            if s == s0 || budget == 0 {
                break;
            }
        }
        if fence_dirty {
            // A fence appeared/disappeared: everything below may change,
            // and the frontmatter (top of the note) may open or close.
            if self.starts_with_frontmatter_marker() {
                s = 0;
            }
            e = last;
        } else {
            let mut budget = MAX_EXPAND;
            loop {
                let e0 = e;
                while e < last && glued_down(e) {
                    e += 1;
                }
                while e < last && budget > 0 && !block_starts_at(e + 1) && !glued_down(e) {
                    e += 1;
                    budget -= 1;
                }
                if e == e0 || budget == 0 {
                    break;
                }
            }
        }
        self.restyle_lines(s, e);
        if self.slash_active.get() {
            self.update_slash();
        }
        if self.wiki_active.get() {
            self.update_wiki();
        }
        if self.fm_typed.replace(false) || self.fm_active.get() {
            self.update_fm();
        }
    }

    /// Re-parse lines [first, last] and re-apply all styling tags.
    fn restyle_lines(&self, first: i32, last: i32) {
        let b = &self.buffer;
        let Some(start) = b.iter_at_line(first) else {
            return;
        };
        let end = self
            .line_bounds(last)
            .map(|(_, e)| e)
            .unwrap_or_else(|| b.end_iter());
        b.remove_all_tags(&start, &end);
        let text = b.text(&start, &end, true);
        let spans = markdown::analyze_region(&text, first == 0);

        let mut line_starts = vec![0usize];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter(|&(_, c)| c == b'\n')
                .map(|(i, _)| i + 1),
        );
        let at = |byte: usize| -> Option<(i32, gtk::TextIter)> {
            let li = line_starts.partition_point(|&s| s <= byte) - 1;
            let line = first + li as i32;
            Some((
                line,
                b.iter_at_line_index(line, (byte - line_starts[li]) as i32)?,
            ))
        };

        let cursor = self.cursor_line();
        // A task's "- " (hidden syntax) ends where its "[ ]" starts.
        let task_starts: Vec<usize> = spans
            .iter()
            .filter(|s| matches!(s.style, Style::TaskOpen | Style::TaskDone))
            .map(|s| s.range.start)
            .collect();
        for s in &spans {
            let (Some((line, i0)), Some((_, i1))) = (at(s.range.start), at(s.range.end)) else {
                continue;
            };
            b.apply_tag(self.tags.for_style(s.style), &i0, &i1);
            if s.style == Style::Syntax && line != cursor {
                b.apply_tag(&self.tags.hidden, &i0, &i1);
            }
            if matches!(s.style, Style::TaskOpen | Style::TaskDone)
                || (s.style == Style::Syntax && task_starts.contains(&s.range.end))
            {
                b.apply_tag(&self.tags.marker, &i0, &i1);
            }
            if s.style == Style::ListMark && text[s.range.clone()].starts_with(['-', '*', '+']) {
                let mut dot_end = i0;
                dot_end.forward_char();
                b.apply_tag(&self.tags.bullet, &i0, &dot_end);
                b.apply_tag(&self.tags.marker, &i0, &dot_end);
            }
        }
        if (first..=last).contains(&cursor) {
            self.active_marker.set(self.marker_at_cursor());
            self.sync_markers(cursor);
            let pairs = self.inline_on(cursor);
            self.active_inline.replace(self.touched_inline(&pairs));
            self.sync_inline(cursor, &pairs);
        }
        for line in first..=last {
            if line != cursor {
                self.set_collapsed(line, true);
            }
        }
        self.render_tables_in(first, last);
        self.render_images_in(first, last);
        self.spell_queue(first, last);
    }

    fn update_active_line(&self) {
        if self.button_held() {
            // Revealing markdown now would shift the text under a click
            // that is still in progress (turning it into a drag-select).
            self.defer_active_line();
            return;
        }
        let new = self.cursor_line();
        let old = self.active_line.replace(new);
        let marker = self.marker_at_cursor();
        let old_marker = self.active_marker.replace(marker);
        let pairs = self.inline_on(new);
        let inline = self.touched_inline(&pairs);
        let old_inline = self.active_inline.replace(inline.clone());
        if new == old {
            // List markers and inline syntax show as markdown only while the
            // cursor is on them.
            if marker != old_marker {
                self.sync_markers(new);
            }
            if inline != old_inline {
                self.sync_inline(new, &pairs);
            }
            return;
        }
        let b = &self.buffer;
        // Hide syntax on the line we left...
        if let Some((mut it, end)) = self.line_bounds(old) {
            let syn = &self.tags.syntax;
            loop {
                if !it.has_tag(syn) && !it.forward_to_tag_toggle(Some(syn)) {
                    break;
                }
                if it.offset() >= end.offset() {
                    break;
                }
                let mut stop = it;
                stop.forward_to_tag_toggle(Some(syn));
                if stop.offset() > end.offset() {
                    stop = end;
                }
                b.apply_tag(&self.tags.hidden, &it, &stop);
                it = stop;
            }
        }
        self.set_collapsed(old, true);
        if let Some((s, e)) = self.line_bounds(old) {
            b.remove_tag(&self.tags.reveal, &s, &e);
        }
        // ...and reveal it on the line we entered (except list markers and
        // inline elements the cursor isn't on).
        if let Some((s, e)) = self.line_bounds(new) {
            b.remove_tag(&self.tags.hidden, &s, &e);
        }
        self.sync_markers(new);
        self.sync_inline(new, &pairs);
        self.set_collapsed(new, false);
        // Tables switch between drawn and raw as the cursor enters/leaves.
        let old_table = self.table_block(old);
        if let Some((a, z)) = old_table {
            self.render_table(a, z);
        }
        if let Some((a, z)) = self.table_block(new)
            && old_table != Some((a, z))
        {
            self.render_table(a, z);
        }
        // Image lines show their markdown only while the cursor is on them.
        for l in [old, new] {
            if self.line_has(l, &self.tags.img_line) {
                self.render_images_in(l, l);
            }
        }
        // The word just left may now be finished; the new line's cursor word
        // stops being flagged while it's edited.
        self.spell_queue(old, old);
        self.spell_queue(new, new);
        self.announce_line(old_table, new);
    }

    /// Screen readers: say what a task or table line is when the cursor
    /// moves onto it (the markdown they read doesn't say it plainly).
    fn announce_line(&self, old_table: Option<(i32, i32)>, new: i32) {
        let low = gtk::AccessibleAnnouncementPriority::Low;
        if let Some((_, marker, _)) = list_prefix(&self.line_text(new)) {
            if marker.contains("[ ]") {
                self.view.announce("Task, not done", low);
            } else if marker.contains("[x]") || marker.contains("[X]") {
                self.view.announce("Task, done", low);
            }
            return;
        }
        if let Some((a, z)) = self.table_block(new)
            && old_table != Some((a, z))
            && let Some((rows, cols)) = self.table_size(a)
        {
            self.view.announce(
                &format!("Table, {rows} rows, {cols} columns. Ctrl+Enter edits a cell."),
                low,
            );
        }
    }

    /// True while the primary mouse button is down (a click or drag in
    /// progress).
    fn button_held(&self) -> bool {
        self.mouse_down.get()
            || self
                .view
                .display()
                .default_seat()
                .and_then(|seat| seat.pointer())
                .is_some_and(|p| p.modifier_state().contains(gdk::ModifierType::BUTTON1_MASK))
    }

    /// Track the primary button from the view's own events. The capture
    /// phase sees the press before the TextView moves the cursor, so the
    /// cursor-line reveal knows to wait for the release.
    fn connect_button_tracking(self: &Rc<Self>) {
        let legacy = gtk::EventControllerLegacy::new();
        legacy.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        legacy.connect_event(move |_, ev| {
            let Some(ed) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let primary = || {
                ev.downcast_ref::<gdk::ButtonEvent>()
                    .is_some_and(|b| b.button() == gdk::BUTTON_PRIMARY)
            };
            match ev.event_type() {
                gdk::EventType::ButtonPress if primary() => ed.mouse_down.set(true),
                gdk::EventType::ButtonRelease if primary() => ed.mouse_down.set(false),
                // Self-heal if a release went elsewhere (e.g. a popover).
                gdk::EventType::MotionNotify
                    if !ev.modifier_state().contains(gdk::ModifierType::BUTTON1_MASK) =>
                {
                    ed.mouse_down.set(false)
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        self.view.add_controller(legacy);
    }

    /// Run `update_active_line` once the mouse button is released.
    fn defer_active_line(&self) {
        if self.reveal_deferred.replace(true) {
            return;
        }
        let w = self.this.borrow().clone();
        glib::timeout_add_local(Duration::from_millis(30), move || {
            let Some(ed) = w.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ed.button_held() {
                return glib::ControlFlow::Continue;
            }
            ed.reveal_deferred.set(false);
            ed.update_active_line();
            glib::ControlFlow::Break
        });
    }

    // ------------------------------------------------------------ tables ----

    /// First and last line of the table containing `line`.
    fn table_block(&self, line: i32) -> Option<(i32, i32)> {
        let t = &self.tags.table;
        if line < 0 || !self.line_has(line, t) {
            return None;
        }
        let last = self.buffer.line_count() - 1;
        let (mut a, mut z) = (line, line);
        while a > 0 && self.line_has(a - 1, t) {
            a -= 1;
        }
        while z < last && self.line_has(z + 1, t) {
            z += 1;
        }
        Some((a, z))
    }

    /// Draw the table on lines [first, last] as a table (cursor outside it)
    /// or show its markdown (cursor inside).
    fn render_table(&self, first: i32, last: i32) {
        let b = &self.buffer;
        let Some(start) = b.iter_at_line(first) else {
            return;
        };
        let stop = b.iter_at_line(last + 1).unwrap_or_else(|| b.end_iter());
        let tags = &self.tags;
        b.remove_tag(&tags.table_hide, &start, &stop);
        b.remove_tag(&tags.table_row, &start, &stop);
        b.remove_tag(&tags.table_last, &start, &stop);
        if last == first || (first..=last).contains(&self.cursor_line()) {
            return;
        }
        let h = crate::table_render::row_height(self.view.upcast_ref());
        if tags.table_row.pixels_above_lines() != h {
            tags.table_row.set_pixels_above_lines(h);
        }
        b.apply_tag(&tags.table_hide, &start, &stop);
        for l in first..=last {
            if l == first + 1 {
                continue; // delimiter row
            }
            let (Some(s), e) = (
                b.iter_at_line(l),
                b.iter_at_line(l + 1).unwrap_or_else(|| b.end_iter()),
            ) else {
                continue;
            };
            b.apply_tag(&tags.table_row, &s, &e);
            if l == last {
                b.apply_tag(&tags.table_last, &s, &e);
            }
        }
    }

    fn render_tables_in(&self, first: i32, last: i32) {
        let mut l = first;
        while l <= last {
            match self.table_block(l) {
                Some((a, z)) => {
                    self.render_table(a, z);
                    l = z + 1;
                }
                None => l += 1,
            }
        }
    }

    /// Collapse `line` (if it is nothing but syntax and not a rule) or
    /// restore it. The range includes the newline, whose font sets the
    /// height of an otherwise invisible line.
    fn set_collapsed(&self, line: i32, on: bool) {
        let Some((start, end)) = self.line_bounds(line) else {
            return;
        };
        let mut stop = end;
        stop.forward_line();
        if !on {
            self.buffer.remove_tag(&self.tags.collapsed, &start, &stop);
            return;
        }
        let syn = &self.tags.syntax;
        if start == end || !start.has_tag(syn) || start.has_tag(&self.tags.rule) {
            return;
        }
        let mut it = start;
        it.forward_to_tag_toggle(Some(syn));
        if it.offset() >= end.offset() {
            self.buffer.apply_tag(&self.tags.collapsed, &start, &stop);
        }
    }

    /// Debug (JOTDOWN_DEBUG_TYPE / JOTDOWN_DEBUG_SELECT): type `text` at the
    /// end of the note as if from the keyboard, or select the first `word`.
    pub fn debug_input(&self, text: Option<&str>, select: Option<&str>) {
        let b = &self.buffer;
        if let Some(text) = text {
            b.place_cursor(&b.end_iter());
            for c in text.chars() {
                b.insert_interactive_at_cursor(&c.to_string(), true);
            }
        }
        if let Some(word) = select
            && let Some((s, e)) = b.start_iter().forward_search(word, gtk::TextSearchFlags::empty(), None)
        {
            b.select_range(&s, &e);
        }
    }

    /// Visible popovers (for debug screenshots).
    pub fn open_popovers(&self) -> Vec<gtk::Popover> {
        self.view.popovers().into_iter().filter(|p| p.is_visible()).collect()
    }

    // ------------------------------------------------- properties panel ----

    /// Last line of the frontmatter, if the note has one.
    fn frontmatter_end(&self) -> Option<i32> {
        let fm = &self.tags.frontmatter;
        if !self.line_has(0, fm) {
            return None;
        }
        let last = self.buffer.line_count() - 1;
        let mut l = 0;
        while l < last && self.line_has(l + 1, fm) {
            l += 1;
        }
        Some(l)
    }

    /// Re-measure overlays after a style change (e.g. zoom).
    pub fn relayout(&self) {
        let h = crate::table_render::row_height(self.view.upcast_ref());
        if self.tags.table_row.pixels_above_lines() != h {
            self.tags.table_row.set_pixels_above_lines(h);
        }
        if self.has_images() {
            self.render_images_in(0, self.buffer.line_count() - 1);
        }
    }

    // ------------------------------------------------------------ images ----

    /// Folder (in the vault) for pasted and dropped images; None: Obsidian's
    /// setting or `attachments`.
    /// The templates folder (in the vault) for the `/` Template command.
    pub fn set_templates_folder(&self, folder: Option<String>) {
        *self.templates.borrow_mut() = folder;
    }

    fn templates_folder(&self) -> String {
        self.templates
            .borrow()
            .clone()
            .filter(|f| !f.trim().is_empty())
            .unwrap_or_else(|| "Templates".into())
    }

    /// `/` Template: list the templates folder's notes at the cursor.
    fn show_templates(&self) {
        let Some(vault) = self.vault.borrow().clone() else { return };
        let folder = self.templates_folder();
        let list = templates::list(&vault, &folder);
        let items: Vec<(String, String)> = if list.is_empty() {
            vec![(format!("No templates in “{folder}”"), String::new())]
        } else {
            list.iter().map(|(n, _)| (n.clone(), String::new())).collect()
        };
        *self.tpl_items.borrow_mut() = list;
        let at = self.buffer.iter_at_mark(&self.tpl_mark);
        if let Some(rect) = self.widget_rect(&at) {
            self.tpl_menu.show(items, &rect);
        }
    }

    /// Insert the template `name` at the `/` position, merging its
    /// frontmatter into the note's (missing keys only).
    fn apply_template(&self, name: &str) {
        let Some(path) = self.tpl_items.borrow().iter().find(|(n, _)| n == name).map(|(_, p)| p.clone()) else {
            return;
        };
        let Ok(raw) = vault::read(&path) else { return };
        let now = glib::DateTime::now_local().ok().map_or(
            templates::Now { year: 1970, month: 1, day: 1, weekday: 4, hour: 0, minute: 0, second: 0 },
            |d| templates::Now {
                year: d.year(),
                month: d.month() as u32,
                day: d.day_of_month() as u32,
                weekday: d.day_of_week() as u32,
                hour: d.hour() as u32,
                minute: d.minute() as u32,
                second: d.second() as u32,
            },
        );
        let title = self
            .path()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let text = templates::render(&raw, &title, &now);
        let (fm, body) = templates::split(&text);
        let b = &self.buffer;
        b.begin_user_action();
        let mut at = b.iter_at_mark(&self.tpl_mark);
        b.insert(&mut at, body);
        b.place_cursor(&at);
        if let Some(fm) = fm.filter(|f| !f.trim().is_empty()) {
            match self.frontmatter_end() {
                Some(close) => {
                    let (s, _) = b.bounds();
                    let end = b.iter_at_line(close).unwrap_or(s);
                    let have = b.text(&b.iter_at_line(1).unwrap_or(s), &end, true).to_string();
                    let add = templates::missing_properties(&have, fm);
                    if !add.is_empty() {
                        b.insert(&mut b.iter_at_line(close).unwrap_or(end), &add);
                    }
                }
                None => {
                    b.insert(&mut b.start_iter(), &format!("---\n{fm}---\n"));
                }
            }
        }
        b.end_user_action();
        self.view.scroll_mark_onscreen(&b.get_insert());
    }

    pub fn set_attachments_folder(&self, folder: Option<String>) {
        *self.attachments.borrow_mut() = folder;
    }

    /// The vault, for `/` image paths and the attachments folder.
    pub fn set_vault(&self, vault: Option<&Path>) {
        *self.vault.borrow_mut() = vault.map(Path::to_path_buf);
        self.img_paths.borrow_mut().clear();
    }

    fn vault_or_note_dir(&self, note: &Path) -> PathBuf {
        self.vault
            .borrow()
            .clone()
            .or_else(|| note.parent().map(Path::to_path_buf))
            .unwrap_or_default()
    }

    fn has_images(&self) -> bool {
        let mut it = self.buffer.start_iter();
        it.has_tag(&self.tags.img_line) || it.forward_to_tag_toggle(Some(&self.tags.img_line))
    }

    /// The image file shown by a line holding only `![...](...)` or
    /// `![[...]]` (cached per link text for the open note).
    fn line_image(&self, text: &str) -> Option<PathBuf> {
        if !text.contains("![") {
            return None;
        }
        let link = links::image_line(text)?;
        let key = text.trim().to_string();
        if let Some(p) = self.img_paths.borrow().get(&key) {
            return p.clone();
        }
        let note = self.path()?;
        let p = links::resolve_image(&link, &note, &self.vault_or_note_dir(&note));
        self.img_paths.borrow_mut().insert(key, p.clone());
        p
    }

    /// A tag reserving `h` pixels below a line (one per height).
    fn space_tag(&self, h: i32) -> gtk::TextTag {
        self.img_space
            .borrow_mut()
            .entry(h)
            .or_insert_with(|| {
                let t = gtk::TextTag::new(None);
                t.set_pixels_below_lines(h);
                self.buffer.tag_table().add(&t);
                t
            })
            .clone()
    }

    /// Lay out the image lines in [first, last]: reserve room for each loaded
    /// image and shrink its markdown unless the cursor is on it. Images not
    /// loaded yet start loading and lay themselves out when ready.
    fn render_images_in(&self, first: i32, last: i32) {
        let b = &self.buffer;
        let last = last.min(b.line_count() - 1);
        // Fast exit for the usual case: no images in the range.
        if let (Some(s), Some((_, e))) = (b.iter_at_line(first), self.line_bounds(last)) {
            let mut t = s;
            let tagged = s.has_tag(&self.tags.img_line)
                || (t.forward_to_tag_toggle(Some(&self.tags.img_line)) && t.offset() < e.offset());
            if !tagged && !b.text(&s, &e, true).contains("![") {
                return;
            }
        }
        let cursor = self.cursor_line();
        let column = self.view.text_width();
        for line in first..=last {
            let Some((s, e)) = self.line_bounds(line) else { continue };
            let next = b.iter_at_line(line + 1).unwrap_or(e);
            if s.has_tag(&self.tags.img_line) {
                b.remove_tag(&self.tags.img_line, &s, &next);
                b.remove_tag(&self.tags.img_hide, &s, &next);
                for t in self.img_space.borrow().values() {
                    b.remove_tag(t, &s, &next);
                }
            }
            let Some(path) = self.line_image(&b.text(&s, &e, true)) else {
                continue;
            };
            let w = self.this.borrow().clone();
            let Some(tex) = self.images.get(&path, move || {
                if let Some(ed) = w.upgrade() {
                    ed.render_images_in(0, ed.buffer.line_count() - 1);
                }
            }) else {
                continue;
            };
            let (_, h) = images::display_size(&tex, column);
            b.apply_tag(&self.tags.img_line, &s, &next);
            b.apply_tag(&self.space_tag(h as i32 + 2 * images::PAD), &s, &next);
            if line != cursor {
                b.apply_tag(&self.tags.img_hide, &s, &e);
            }
        }
    }

    /// For NoteView: the texture and size to draw below an image line.
    pub fn image_for_line(&self, line: &gtk::TextIter) -> Option<(gdk::Texture, f32, f32)> {
        let (s, e) = self.line_bounds(line.line())?;
        let path = self.line_image(&self.buffer.text(&s, &e, true))?;
        let tex = self.images.get(&path, || {})?;
        let (w, h) = images::display_size(&tex, self.view.text_width());
        Some((tex, w, h))
    }

    /// Insert `![](...)` lines for `files` at the end of `at`'s line. Images
    /// outside the vault are copied into the attachments folder first.
    fn insert_images(&self, files: &[PathBuf], at: &gtk::TextIter) -> usize {
        let Some(note) = self.path() else { return 0 };
        let vault = self.vault_or_note_dir(&note);
        let mut md = Vec::new();
        for f in files.iter().filter(|f| links::is_image(f)) {
            let target = if f.starts_with(&vault) {
                f.clone()
            } else {
                let dir = links::attachment_dir_with(&vault, &note, self.attachments.borrow().as_deref());
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned());
                let Some(name) = name else { continue };
                let dest = links::unique_path(&dir, &name);
                if std::fs::create_dir_all(&dir).and_then(|()| std::fs::copy(f, &dest)).is_err() {
                    continue;
                }
                dest
            };
            md.push(links::image_markdown(&note, &target));
        }
        if !md.is_empty() {
            self.insert_block(&md.join("\n"), at);
        }
        md.len()
    }

    /// Save a pasted image into the attachments folder and embed it.
    fn paste_texture(&self, tex: &gdk::Texture) -> Result<(), String> {
        let note = self.path().ok_or("no note open")?;
        let vault = self.vault_or_note_dir(&note);
        let dir = links::attachment_dir_with(&vault, &note, self.attachments.borrow().as_deref());
        let stamp = glib::DateTime::now_local()
            .and_then(|d| d.format("%Y%m%d%H%M%S"))
            .map_err(|e| e.to_string())?;
        let dest = links::unique_path(&dir, &format!("Pasted image {stamp}.png"));
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&dest, tex.save_to_png_bytes()))
            .map_err(|e| e.to_string())?;
        let at = self.buffer.iter_at_mark(&self.buffer.get_insert());
        self.insert_block(&links::image_markdown(&note, &dest), &at);
        Ok(())
    }

    /// Insert `text` as lines of its own at `at` (splitting the line if `at`
    /// is mid-line), as one undo step; the cursor ends after it.
    fn insert_block(&self, text: &str, at: &gtk::TextIter) {
        let b = &self.buffer;
        let mut it = *at;
        // `at` is invalid once the buffer changes, so decide everything first.
        let mid_line = !it.ends_line();
        let mut s = String::new();
        if !it.starts_line() {
            s.push('\n');
        }
        s.push_str(text);
        if mid_line {
            s.push('\n');
        }
        b.begin_user_action();
        b.insert(&mut it, &s);
        if mid_line {
            it.backward_char();
        }
        b.place_cursor(&it);
        b.end_user_action();
    }

    // -------------------------------------------------------- / commands ----

    /// A "/" was just typed at `at`: open the command menu if it starts a
    /// word outside code.
    fn maybe_start_slash(&self, at: &gtk::TextIter) {
        if at.has_tag(&self.tags.code_block)
            || at.has_tag(&self.tags.code)
            || at.has_tag(&self.tags.frontmatter)
        {
            return;
        }
        let mut prev = *at;
        if prev.backward_char() && !prev.char().is_whitespace() {
            return;
        }
        self.buffer.move_mark(&self.slash_mark, at);
        self.slash_active.set(true);
    }

    /// A "[" was just typed at `at`: after another "[", outside code, open
    /// the note-name suggestions.
    fn maybe_start_wiki(&self, at: &gtk::TextIter) {
        // Check the first "[": it has been styled, the one just typed not yet.
        let mut prev = *at;
        if !prev.backward_char()
            || prev.char() != '['
            || prev.has_tag(&self.tags.code_block)
            || prev.has_tag(&self.tags.code)
            || prev.has_tag(&self.tags.frontmatter)
        {
            return;
        }
        let Some(list) = self.note_list.borrow().as_ref().and_then(|f| f()) else {
            return;
        };
        *self.wiki_notes.borrow_mut() = Some(list);
        let mut after = *at;
        after.forward_char();
        self.buffer.move_mark(&self.wiki_mark, &after);
        self.wiki_active.set(true);
    }

    fn close_wiki(&self) {
        self.wiki_active.set(false);
        self.wiki.close();
        self.wiki_notes.borrow_mut().take();
    }

    /// The typed name after `[[`, if the cursor is still inside it.
    fn wiki_query(&self) -> Option<String> {
        let b = &self.buffer;
        let start = b.iter_at_mark(&self.wiki_mark);
        let cursor = b.iter_at_mark(&b.get_insert());
        let mut open = start;
        if !open.backward_chars(2)
            || b.text(&open, &start, true) != "[["
            || cursor.line() != start.line()
            || cursor.offset() < start.offset()
            || b.has_selection()
        {
            return None;
        }
        let q = b.text(&start, &cursor, true);
        (q.chars().count() <= 80 && !q.contains([']', '|', '#', '['])).then(|| q.to_string())
    }

    /// Re-filter or close the suggestions after an edit or cursor move.
    fn update_wiki(&self) {
        let Some(query) = self.wiki_query() else {
            return self.close_wiki();
        };
        if !self.view.is_mapped() {
            return; // nothing to point at (tests, hidden editor)
        }
        let items = match &*self.wiki_notes.borrow() {
            Some((vault, notes)) => links::suggest(&query, vault, notes, 8),
            None => Vec::new(),
        };
        let start = self.buffer.iter_at_mark(&self.wiki_mark);
        let Some(rect) = self.widget_rect(&start) else {
            return self.close_wiki();
        };
        if !self.wiki.show(items, &rect) {
            // No match: keep listening, so deleting a letter brings it back.
            self.wiki.close();
        }
    }

    /// Insert the picked note name and close the link with `]]`.
    fn apply_wiki(&self, name: &str) {
        let b = &self.buffer;
        if self.wiki_query().is_none() {
            return self.close_wiki();
        }
        self.close_wiki();
        let mut s = b.iter_at_mark(&self.wiki_mark);
        let mut e = b.iter_at_mark(&b.get_insert());
        let mut after = e;
        after.forward_chars(2);
        let closed = b.text(&e, &after, true) == "]]";
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, name);
        if closed {
            s.forward_chars(2);
        } else {
            b.insert(&mut s, "]]");
        }
        b.place_cursor(&s);
        b.end_user_action();
    }

    // ------------------------------------------- frontmatter completion ----

    /// A "-" was typed on the first line: if that makes it `---` and the
    /// note has no frontmatter yet, add the closing `---` and put the cursor
    /// on the empty line between (after this insert finishes).
    fn maybe_open_frontmatter(&self) {
        let w = self.this.borrow().clone();
        glib::idle_add_local_once(move || {
            let Some(ed) = w.upgrade() else { return };
            let b = &ed.buffer;
            let cursor = b.iter_at_mark(&b.get_insert());
            if cursor.line() != 0 || !cursor.ends_line() || ed.line_text(0) != "---" {
                return;
            }
            let (s, e) = b.bounds();
            if markdown::frontmatter_len(&b.text(&s, &e, true)) > 0 {
                return;
            }
            let mut at = cursor;
            b.begin_user_action();
            b.insert(&mut at, "\n\n---");
            b.end_user_action();
            if let Some(line1) = b.iter_at_line(1) {
                b.place_cursor(&line1);
            }
        });
    }

    /// Keys and values used across the vault, for frontmatter completion.
    pub fn set_frontmatter_index(&self, ix: Rc<frontmatter::Index>) {
        *self.fm_index.borrow_mut() = ix;
    }

    fn close_fm(&self) {
        self.fm_active.set(false);
        self.fm_menu.close();
        self.fm_what.borrow_mut().take();
    }

    /// After typing or a cursor move inside the frontmatter: suggest keys
    /// (at the start of a line) or values for the line's key.
    fn update_fm(&self) {
        let b = &self.buffer;
        let cursor = b.iter_at_mark(&b.get_insert());
        let line = cursor.line();
        let Some(end) = self.frontmatter_end() else {
            return self.close_fm();
        };
        if line == 0 || line >= end || b.has_selection() || !self.view.is_mapped() {
            return self.close_fm();
        }
        let text = self.line_text(line);
        // A key or value is completed only at the end of what is typed.
        if !text[cursor.line_index() as usize..].trim().is_empty() {
            return self.close_fm();
        }
        let lines: Vec<String> = (0..=line).map(|l| self.line_text(l)).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let col = cursor.line_index() as usize;
        let Some((what, start)) = frontmatter::completion_at(&refs, line as usize, col) else {
            return self.close_fm();
        };
        let query = &text[start..col];
        if what == frontmatter::Complete::Key && query.trim().is_empty() {
            return self.close_fm();
        }
        let today = assist::now("%Y-%m-%d");
        let items: Vec<(String, String)> = self
            .fm_index
            .borrow()
            .suggest(&what, query, &today, 8)
            .into_iter()
            .map(|s| (s, String::new()))
            .collect();
        let Some(at) = b.iter_at_line_index(line, start as i32) else {
            return self.close_fm();
        };
        b.move_mark(&self.fm_mark, &at);
        let Some(rect) = self.widget_rect(&at) else {
            return self.close_fm();
        };
        *self.fm_what.borrow_mut() = Some(what);
        self.fm_active.set(true);
        if !self.fm_menu.show(items, &rect) {
            self.close_fm();
        }
    }

    /// Replace the typed query with the picked key (adding `: `) or value.
    fn apply_fm(&self, pick: &str) {
        let Some(what) = self.fm_what.borrow_mut().take() else { return };
        self.close_fm();
        let b = &self.buffer;
        let mut s = b.iter_at_mark(&self.fm_mark);
        let mut e = b.iter_at_mark(&b.get_insert());
        if s.line() != e.line() || s.offset() > e.offset() {
            return;
        }
        let insert = match &what {
            frontmatter::Complete::Key => format!("{pick}: "),
            frontmatter::Complete::Value(_) => pick.to_string(),
        };
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &insert);
        b.place_cursor(&s);
        b.end_user_action();
        if matches!(what, frontmatter::Complete::Value(_)) {
            // Don't reopen on the value just inserted.
            self.fm_typed.set(false);
        }
    }

    /// Supplies the vault and its notes for `[[` suggestions.
    pub fn connect_note_list(&self, f: impl Fn() -> Option<(PathBuf, Vec<PathBuf>)> + 'static) {
        *self.note_list.borrow_mut() = Some(Box::new(f));
    }

    fn close_slash(&self) {
        self.slash_active.set(false);
        self.slash.close();
    }

    /// Re-filter or close the menu after an edit or cursor move.
    fn update_slash(&self) {
        let b = &self.buffer;
        let slash = b.iter_at_mark(&self.slash_mark);
        let cursor = b.iter_at_mark(&b.get_insert());
        if slash.char() != '/'
            || cursor.line() != slash.line()
            || cursor.offset() <= slash.offset()
            || b.has_selection()
        {
            return self.close_slash();
        }
        let mut q0 = slash;
        q0.forward_char();
        let query = b.text(&q0, &cursor, true);
        if query.chars().count() > 24 || query.starts_with(' ') || query.contains("  ") {
            return self.close_slash();
        }
        if !self.view.is_mapped() {
            return; // nothing to point at (tests, hidden editor)
        }
        let Some(rect) = self.widget_rect(&slash) else {
            return self.close_slash();
        };
        if !self.slash.show(&query.replace(' ', ""), &rect) {
            self.slash_active.set(false);
        }
    }

    /// `iter`'s location in widget coordinates, if it's on screen.
    fn widget_rect(&self, iter: &gtk::TextIter) -> Option<gdk::Rectangle> {
        let r = self.view.iter_location(iter);
        let (x, y) = self.view.buffer_to_window_coords(gtk::TextWindowType::Widget, r.x(), r.y());
        let h = r.height().max(1);
        (y + h >= 0 && y <= self.view.height()).then(|| gdk::Rectangle::new(x, y, 1, h))
    }

    fn apply_command(&self, idx: usize) {
        let cmd = &assist::COMMANDS[idx];
        let b = &self.buffer;
        self.slash_active.set(false);
        let mut s = b.iter_at_mark(&self.slash_mark);
        let mut e = b.iter_at_mark(&b.get_insert());
        if s.char() != '/' || e.line() != s.line() || e.offset() < s.offset() {
            return;
        }
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        let at = s.offset();
        let line = s.line();
        let select = |from: i32, (a, z): (usize, usize)| {
            b.select_range(
                &b.iter_at_offset(from + a as i32),
                &b.iter_at_offset(from + z as i32),
            );
        };
        match cmd.insert {
            Insert::Prefix(p) => {
                let text = self.line_text(line);
                let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
                let body = &text[indent..];
                let old = existing_prefix(body);
                let start = b.iter_at_line_index(line, indent as i32).unwrap_or(s);
                let mut ds = start;
                let mut de = start;
                de.forward_chars(old.chars().count() as i32);
                let removed = de.offset() - ds.offset();
                b.delete(&mut ds, &mut de);
                b.insert(&mut ds, p);
                let cursor = (at - removed).max(start.offset()) + p.len() as i32;
                b.place_cursor(&b.iter_at_offset(cursor));
            }
            Insert::Block(snippet, sel) => {
                let mut it = b.iter_at_offset(at);
                let line_start = b.iter_at_line(line).unwrap_or(it);
                let before = b.text(&line_start, &it, true);
                let mut lead = String::new();
                if !before.trim().is_empty() {
                    lead.push('\n');
                }
                // Blank line before a block that follows a paragraph
                // (a "---" right under text would make a heading).
                let prev_line = if before.trim().is_empty() { line - 1 } else { line };
                if prev_line >= 0 && !self.line_text(prev_line).trim().is_empty() {
                    lead.push('\n');
                }
                let mut end = it;
                if !end.ends_line() {
                    end.forward_to_line_end();
                }
                let trail = if b.text(&it, &end, true).trim().is_empty() { "" } else { "\n" };
                b.insert(&mut it, &format!("{lead}{snippet}{trail}"));
                select(at + lead.len() as i32, sel);
            }
            Insert::Inline(snippet, sel) => {
                b.insert(&mut b.iter_at_offset(at), snippet);
                select(at, sel);
            }
            Insert::Template => {
                b.end_user_action();
                b.move_mark(&self.tpl_mark, &b.iter_at_offset(at));
                self.show_templates();
                return;
            }
            Insert::Date | Insert::Time => {
                let fmt = if cmd.insert == Insert::Date { "%Y-%m-%d" } else { "%H:%M" };
                b.insert(&mut b.iter_at_offset(at), &assist::now(fmt));
            }
        }
        b.end_user_action();
        self.view.scroll_mark_onscreen(&b.get_insert());
    }

    /// Drawing inline images, pasting images, and dropping image files.
    fn connect_image_signals(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        self.view
            .set_image_source(move |line| w.upgrade()?.image_for_line(line));

        // Paste: image files (copied in a file manager) or image data
        // (a screenshot). Text, when there is any, pastes as usual.
        let w = Rc::downgrade(self);
        self.view.connect_paste_clipboard(move |view| {
            let Some(ed) = w.upgrade() else { return };
            if ed.path().is_none() {
                return;
            }
            let cb = view.clipboard();
            let formats = cb.formats();
            let files = formats.contains_type(gdk::FileList::static_type());
            let image = formats.contains_type(gdk::Texture::static_type())
                && !formats.contain_mime_type("text/plain")
                && !formats.contain_mime_type("text/plain;charset=utf-8");
            if !files && !image {
                return;
            }
            view.stop_signal_emission_by_name("paste-clipboard");
            let w = Rc::downgrade(&ed);
            if files {
                cb.read_value_async(
                    gdk::FileList::static_type(),
                    glib::Priority::DEFAULT,
                    gio::Cancellable::NONE,
                    move |res| {
                        let (Some(ed), Ok(v)) = (w.upgrade(), res) else { return };
                        let Ok(list) = v.get::<gdk::FileList>() else { return };
                        let paths: Vec<PathBuf> =
                            list.files().iter().filter_map(|f| f.path()).collect();
                        let at = ed.buffer.iter_at_mark(&ed.buffer.get_insert());
                        if ed.insert_images(&paths, &at) == 0 {
                            // Not images: paste the file names as text.
                            let text = paths
                                .iter()
                                .map(|p| p.display().to_string())
                                .collect::<Vec<_>>()
                                .join("\n");
                            ed.buffer.insert_interactive_at_cursor(&text, true);
                        }
                    },
                );
            } else {
                cb.read_texture_async(gio::Cancellable::NONE, move |res| {
                    let Some(ed) = w.upgrade() else { return };
                    if let Ok(Some(tex)) = res
                        && let Err(e) = ed.paste_texture(&tex)
                    {
                        ed.emit_status(Status::Message(format!("Could not save the image: {e}")));
                    }
                });
            }
        });

        // Drop image files onto the note.
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let w = Rc::downgrade(self);
        drop.connect_drop(move |_, value, x, y| {
            let (Some(ed), Ok(list)) = (w.upgrade(), value.get::<gdk::FileList>()) else {
                return false;
            };
            let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            let (bx, by) = ed.view.window_to_buffer_coords(
                gtk::TextWindowType::Widget,
                x as i32,
                y as i32,
            );
            let mut at = ed
                .view
                .iter_at_location(bx, by)
                .unwrap_or_else(|| ed.buffer.end_iter());
            if !at.ends_line() {
                at.forward_to_line_end();
            }
            ed.insert_images(&paths, &at) > 0
        });
        self.view.add_controller(drop);
    }

    // ------------------------------------------------------- format bar ----

    fn connect_assist_signals(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        self.slash.connect_pick(move |i| {
            if let Some(ed) = w.upgrade() {
                ed.apply_command(i);
            }
        });
        let w = Rc::downgrade(self);
        self.tpl_menu.connect_pick(move |s| {
            if let Some(ed) = w.upgrade() {
                ed.apply_template(s);
            }
        });
        let w = Rc::downgrade(self);
        self.fm_menu.connect_pick(move |s| {
            if let Some(ed) = w.upgrade() {
                ed.apply_fm(s);
            }
        });
        let w = Rc::downgrade(self);
        self.wiki.connect_pick(move |name| {
            if let Some(ed) = w.upgrade() {
                ed.apply_wiki(name);
            }
        });
        let w = Rc::downgrade(self);
        *self.format_bar.borrow_mut() = Some(FormatBar::new(&self.view, move |f| {
            if let Some(ed) = w.upgrade() {
                ed.apply_format(f);
            }
        }));

        // Selection changes: show the bar once the selection settles.
        let w = Rc::downgrade(self);
        self.buffer.connect_mark_set(move |b, _, mark| {
            let Some(ed) = w.upgrade() else { return };
            if ed.loading.get() || (*mark != b.get_insert() && *mark != b.selection_bound()) {
                return;
            }
            ed.schedule_format_bar();
        });

        // Scrolling moves the text under the popovers.
        let w = Rc::downgrade(self);
        self.view.connect_notify_local(Some("vadjustment"), move |v, _| {
            let Some(adj) = v.vadjustment() else { return };
            let w = w.clone();
            adj.connect_value_changed(move |_| {
                let Some(ed) = w.upgrade() else { return };
                if ed.slash_active.get() {
                    ed.update_slash();
                }
                if ed.close_format_bar() {
                    ed.schedule_format_bar();
                }
            });
        });
    }

    fn close_format_bar(&self) -> bool {
        match &*self.format_bar.borrow() {
            Some(bar) if bar.is_open() => {
                bar.close();
                true
            }
            _ => false,
        }
    }

    fn schedule_format_bar(self: &Rc<Self>) {
        if self.formatting.get() {
            return;
        }
        if let Some(id) = self.sel_timer.take() {
            id.remove();
        }
        if !self.buffer.has_selection() {
            self.close_format_bar();
            return;
        }
        let w = Rc::downgrade(self);
        *self.sel_timer.borrow_mut() = Some(glib::timeout_add_local_once(
            Duration::from_millis(220),
            move || {
                if let Some(ed) = w.upgrade() {
                    ed.sel_timer.take();
                    ed.show_format_bar();
                }
            },
        ));
    }

    fn show_format_bar(self: &Rc<Self>) {
        let b = &self.buffer;
        let Some((s, e)) = b.selection_bounds() else {
            self.close_format_bar();
            return;
        };
        // Still dragging: wait for the button to come up.
        let dragging = self
            .view
            .display()
            .default_seat()
            .and_then(|seat| seat.pointer())
            .is_some_and(|p| p.modifier_state().contains(gdk::ModifierType::BUTTON1_MASK));
        if dragging {
            self.schedule_format_bar();
            return;
        }
        let rect = match (self.widget_rect(&s), self.widget_rect(&e)) {
            (Some(rs), Some(re)) if rs.y() == re.y() => {
                gdk::Rectangle::new(rs.x(), rs.y(), (re.x() - rs.x()).max(1), rs.height())
            }
            (Some(r), _) | (None, Some(r)) => r,
            (None, None) => {
                self.close_format_bar();
                return;
            }
        };
        if let Some(bar) = &*self.format_bar.borrow() {
            bar.show(&rect);
        }
    }

    fn apply_format(&self, f: Format) {
        self.formatting.set(true);
        self.apply_format_inner(f);
        self.formatting.set(false);
        if !self.buffer.has_selection() {
            self.close_format_bar();
        }
    }

    fn apply_format_inner(&self, f: Format) {
        match f {
            Format::Bold => self.wrap_selection("**"),
            Format::Italic => self.wrap_selection("*"),
            Format::Strike => self.wrap_selection("~~"),
            Format::Code => self.wrap_selection("`"),
            Format::Link => self.insert_link(),
            Format::Heading => self.cycle_heading(),
            Format::Quote => self.toggle_quote(),
        }
    }

    /// `[selection](url)` with "url" selected (or `[](url)` with the
    /// selection as the URL, if it looks like one).
    /// Pressed inside an existing link: remove it, keeping (and selecting)
    /// its text.
    fn unlink(&self) -> bool {
        let b = &self.buffer;
        let (s, e) = b.selection_bounds().unwrap_or_else(|| {
            let c = b.iter_at_mark(&b.get_insert());
            (c, c)
        });
        if s.line() != e.line() {
            return false;
        }
        let line = s.line();
        let text = self.line_text(line);
        let Some((ls, le, ts, te)) = link_at(&text, s.line_index() as usize, e.line_index() as usize)
        else {
            return false;
        };
        let at = |i: usize| b.iter_at_line_index(line, i as i32);
        let (Some(mut start), Some(mut end)) = (at(ls), at(le)) else {
            return false;
        };
        let label = text[ts..te].to_string();
        let off = start.offset();
        b.begin_user_action();
        b.delete(&mut start, &mut end);
        b.insert(&mut start, &label);
        b.end_user_action();
        b.select_range(
            &b.iter_at_offset(off),
            &b.iter_at_offset(off + label.chars().count() as i32),
        );
        true
    }

    fn insert_link(&self) {
        let b = &self.buffer;
        if self.unlink() {
            return;
        }
        b.begin_user_action();
        if let Some((mut s, mut e)) = b.selection_bounds() {
            let sel = b.text(&s, &e, true).to_string();
            let off = s.offset();
            b.delete(&mut s, &mut e);
            if sel.contains("://") {
                b.insert(&mut s, &format!("[]({sel})"));
                b.place_cursor(&b.iter_at_offset(off + 1));
            } else {
                b.insert(&mut s, &format!("[{sel}](url)"));
                let u = off + sel.chars().count() as i32 + 3;
                b.select_range(&b.iter_at_offset(u), &b.iter_at_offset(u + 3));
            }
        } else {
            let mut at = b.iter_at_mark(&b.get_insert());
            let off = at.offset();
            b.insert(&mut at, "[](url)");
            b.place_cursor(&b.iter_at_offset(off + 1));
        }
        b.end_user_action();
    }

    /// Lines covered by the selection (or the cursor line).
    fn selected_lines(&self) -> (i32, i32) {
        let b = &self.buffer;
        match b.selection_bounds() {
            Some((s, e)) => {
                let last = if e.starts_line() && e.line() > s.line() { e.line() - 1 } else { e.line() };
                (s.line(), last)
            }
            None => {
                let l = self.cursor_line();
                (l, l)
            }
        }
    }

    /// Replace the leading `#`s of `line` (after any indent) with `new`.
    fn set_line_prefix(&self, line: i32, old: &str, new: &str) {
        let b = &self.buffer;
        let text = self.line_text(line);
        let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
        let Some(mut s) = b.iter_at_line_index(line, indent as i32) else {
            return;
        };
        let mut e = s;
        e.forward_chars(old.chars().count() as i32);
        b.delete(&mut s, &mut e);
        b.insert(&mut s, new);
    }

    /// H1 -> H2 -> H3 -> paragraph -> H1, for every selected line.
    fn cycle_heading(&self) {
        let (first, last) = self.selected_lines();
        let level = heading_prefix(&self.line_text(first)).trim_end().len();
        let next = match level {
            0 => "# ",
            1 => "## ",
            2 => "### ",
            _ => "",
        };
        let sel = self.save_selection();
        self.buffer.begin_user_action();
        for l in first..=last {
            let text = self.line_text(l);
            if text.trim().is_empty() {
                continue;
            }
            self.set_line_prefix(l, heading_prefix(text.trim_start()), next);
        }
        self.buffer.end_user_action();
        self.restore_selection(sel, first, last);
    }

    /// Add `> ` to every selected line, or remove it if all have it.
    fn toggle_quote(&self) {
        let (first, last) = self.selected_lines();
        let all = (first..=last).all(|l| self.line_text(l).trim_start().starts_with('>'));
        let sel = self.save_selection();
        self.buffer.begin_user_action();
        for l in first..=last {
            let text = self.line_text(l);
            let body = text.trim_start();
            if all {
                let old = if body.starts_with("> ") { "> " } else { ">" };
                self.set_line_prefix(l, old, "");
            } else if !body.starts_with('>') {
                self.set_line_prefix(l, "", "> ");
            }
        }
        self.buffer.end_user_action();
        self.restore_selection(sel, first, last);
    }

    fn save_selection(&self) -> bool {
        self.buffer.has_selection()
    }

    /// After a line-prefix edit, select the edited lines again (or leave the
    /// cursor at the end of the line).
    fn restore_selection(&self, had_selection: bool, first: i32, last: i32) {
        let b = &self.buffer;
        let (Some((s, _)), Some((_, e))) = (self.line_bounds(first), self.line_bounds(last)) else {
            return;
        };
        if had_selection {
            b.select_range(&s, &e);
        } else {
            b.place_cursor(&e);
        }
    }

    // ------------------------------------------------------ editing aids ----

    /// Ctrl+click: follow the link under (x, y). URLs open in the browser;
    /// note links and wikilinks go to the `connect_link` handler.
    /// The frontmatter tag under (x, y), if any: its text and line.
    fn tag_at(&self, x: f64, y: f64) -> Option<(String, i32)> {
        let (bx, by) = self
            .view
            .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let mut start = self.view.iter_at_location(bx, by)?;
        let t = &self.tags.fm_tag;
        if !start.has_tag(t) {
            return None;
        }
        if !start.starts_tag(Some(t)) {
            start.backward_to_tag_toggle(Some(t));
        }
        let mut end = start;
        end.forward_to_tag_toggle(Some(t));
        Some((self.buffer.text(&start, &end, true).to_string(), start.line()))
    }

    /// A click on a tag pill searches for notes with that tag, unless the
    /// cursor is on its line (then the click edits, as usual), or Ctrl is held.
    fn open_tag_at(&self, x: f64, y: f64, ctrl: bool) -> bool {
        let Some((tag, line)) = self.tag_at(x, y) else { return false };
        if !ctrl && line == self.cursor_line() {
            return false;
        }
        if let Some(f) = &*self.on_tag.borrow() {
            f(&tag);
        }
        true
    }

    /// Called with a tag's text when its pill is clicked.
    pub fn connect_tag(&self, f: impl Fn(&String) + 'static) {
        *self.on_tag.borrow_mut() = Some(Box::new(f));
    }

    fn open_link_at(&self, x: f64, y: f64) -> bool {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let Some(mut start) = self.view.iter_at_location(bx, by) else {
            return false;
        };
        let link = &self.tags.link;
        if !start.has_tag(link) {
            return false;
        }
        if !start.starts_tag(Some(link)) {
            start.backward_to_tag_toggle(Some(link));
        }
        let mut end = start;
        end.forward_to_tag_toggle(Some(link));
        let Some(link) = links::parse(&self.buffer.text(&start, &end, true)) else {
            return false;
        };
        match link {
            links::Link::Url(url) if links::is_external(&url) => {
                let window = self.view.root().and_downcast::<gtk::Window>();
                gtk::UriLauncher::new(&url).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
            }
            link => {
                if let Some(f) = &*self.on_link.borrow() {
                    f(&link);
                }
            }
        }
        true
    }

    /// The list markers (`marker` tag runs) on `line`.
    fn markers_on(&self, line: i32) -> Vec<(gtk::TextIter, gtk::TextIter)> {
        let mut out = Vec::new();
        let Some((start, end)) = self.line_bounds(line) else {
            return out;
        };
        let tag = &self.tags.marker;
        let mut it = start;
        loop {
            if !it.has_tag(tag) && !it.forward_to_tag_toggle(Some(tag)) {
                break;
            }
            if it.offset() >= end.offset() {
                break;
            }
            let mut stop = it;
            stop.forward_to_tag_toggle(Some(tag));
            if stop.offset() > end.offset() {
                stop = end;
            }
            out.push((it, stop));
            it = stop;
        }
        out
    }

    /// Inline syntax on `line` as (marker, element) byte ranges, from core.
    fn inline_on(&self, line: i32) -> InlineMarkers {
        let Some((s, e)) = self.line_bounds(line) else {
            return Vec::new();
        };
        // `slice`: byte offsets must count everything iter_at_line_index does.
        markdown::line_inline_markers(&self.buffer.slice(&s, &e, true))
    }

    /// The inline elements in `pairs` (on the cursor line) that the cursor
    /// is in or right next to.
    fn touched_inline(&self, pairs: &InlineMarkers) -> Vec<std::ops::Range<usize>> {
        let c = self.buffer.iter_at_mark(&self.buffer.get_insert()).line_index() as usize;
        let mut out: Vec<_> = pairs
            .iter()
            .map(|(_, e)| e.clone())
            .filter(|e| e.start <= c && c <= e.end)
            .collect();
        out.dedup();
        out
    }

    /// As in Obsidian: inline syntax (`**`, `` ` ``, `[ ](url)`...) on
    /// `line` shows only while the cursor is in or next to its element.
    /// Block syntax (`#`, `>`) shows anywhere on the cursor line.
    fn sync_inline(&self, line: i32, pairs: &InlineMarkers) {
        let b = &self.buffer;
        let touched = if line == self.cursor_line() {
            self.touched_inline(pairs)
        } else {
            Vec::new()
        };
        for (m, e) in pairs {
            let (Some(a), Some(z)) = (
                b.iter_at_line_index(line, m.start as i32),
                b.iter_at_line_index(line, m.end as i32),
            ) else {
                continue;
            };
            // The line parsed alone can differ from its block (a code line).
            if !a.has_tag(&self.tags.syntax) {
                continue;
            }
            if touched.contains(e) {
                b.remove_tag(&self.tags.hidden, &a, &z);
            } else {
                b.apply_tag(&self.tags.hidden, &a, &z);
            }
        }
    }

    /// Start offset of the list marker the cursor touches (on it or at
    /// either end; not the space before the text).
    fn marker_at_cursor(&self) -> Option<i32> {
        let c = self.buffer.iter_at_mark(&self.buffer.get_insert()).offset();
        self.markers_on(self.cursor_line())
            .into_iter()
            .find(|(a, z)| (a.offset()..=z.offset()).contains(&c))
            .map(|(a, _)| a.offset())
    }

    /// Show the list markers on `line` as markdown if the cursor is on them,
    /// else hide them (NoteView draws a box or dot).
    fn sync_markers(&self, line: i32) {
        let b = &self.buffer;
        let c = b.iter_at_mark(&b.get_insert());
        for (a, z) in self.markers_on(line) {
            // Where the "[ ]" or "-" starts; a task's "- " comes before it.
            let mut glyph = a;
            if !glyph.has_tag(&self.tags.bullet) && !glyph.has_tag(&self.tags.task) {
                glyph.forward_to_tag_toggle(Some(&self.tags.task));
                if glyph.offset() > z.offset() {
                    glyph = z;
                }
            }
            let on = c.line() == line && (a.offset()..=z.offset()).contains(&c.offset());
            if on {
                b.remove_tag(&self.tags.hidden, &a, &glyph);
                b.apply_tag(&self.tags.reveal, &glyph, &z);
            } else {
                b.remove_tag(&self.tags.reveal, &glyph, &z);
                b.apply_tag(&self.tags.hidden, &a, &glyph);
            }
        }
    }

    /// The drawn task checkbox under widget point (x, y), as its `[ ]` range.
    fn task_at(&self, x: f64, y: f64) -> Option<(gtk::TextIter, gtk::TextIter)> {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let mut it = self.view.iter_at_location(bx, by)?;
        let task = &self.tags.task;
        if !it.has_tag(task) || it.has_tag(&self.tags.reveal) {
            return None;
        }
        if !it.starts_tag(Some(task)) {
            it.backward_to_tag_toggle(Some(task));
        }
        let mut end = it;
        end.forward_to_tag_toggle(Some(task));
        Some((it, end))
    }

    /// Pointer feedback over task checkboxes.
    fn hover_at(&self, pos: Option<(f64, f64)>) {
        if self.table_dragging() {
            return;
        }
        let grip = self.table_hover(pos);
        let hit = pos.and_then(|(x, y)| self.task_at(x, y)).map(|(s, _)| s.offset());
        let task_changed = self.view.set_hover_task(hit);
        let cursor = if grip {
            "grab"
        } else if hit.is_some()
            || pos
                .and_then(|(x, y)| self.tag_at(x, y))
                .is_some_and(|(_, l)| l != self.cursor_line())
        {
            "pointer"
        } else {
            "text"
        };
        if task_changed || self.table_ui.set_cursor(cursor) {
            self.view.set_cursor_from_name(Some(cursor));
        }
    }

    /// Ctrl+Enter: toggle the task on the cursor's line (if it is one), and
    /// announce its new state to screen readers.
    fn toggle_task_on_cursor_line(&self) -> bool {
        let line = self.cursor_line();
        let text = self.line_text(line);
        let Some((indent, marker, _)) = list_prefix(&text) else {
            return false;
        };
        let Some(box_at) = marker.find('[') else {
            return false;
        };
        let at = (indent.len() + box_at) as i32;
        let b = &self.buffer;
        let (Some(mut s), Some(mut e)) =
            (b.iter_at_line_index(line, at), b.iter_at_line_index(line, at + 3))
        else {
            return false;
        };
        let (next, said) = match b.text(&s, &e, true).as_str() {
            "[ ]" => ("[x]", "Task done"),
            "[x]" | "[X]" => ("[ ]", "Task not done"),
            _ => return false,
        };
        let cursor = b.cursor_position();
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, next);
        b.end_user_action();
        b.place_cursor(&b.iter_at_offset(cursor));
        self.view
            .announce(said, gtk::AccessibleAnnouncementPriority::Medium);
        true
    }

    /// Toggle `[ ]` <-> `[x]` if (x, y) is on a task marker.
    fn toggle_task_at(&self, x: f64, y: f64) -> bool {
        let Some((mut it, mut end)) = self.task_at(x, y) else {
            return false;
        };
        let next = match self.buffer.text(&it, &end, true).as_str() {
            "[ ]" => "[x]",
            "[x]" | "[X]" => "[ ]",
            _ => return false,
        };
        let off = it.offset();
        self.buffer.begin_user_action();
        self.buffer.delete(&mut it, &mut end);
        let mut at = self.buffer.iter_at_offset(off);
        self.buffer.insert(&mut at, next);
        self.buffer.end_user_action();
        true
    }

    /// On Enter inside a list item, start the next item; on Enter in an
    /// empty item, end the list. Returns false to let GTK handle the key.
    fn continue_list(&self) -> bool {
        let b = &self.buffer;
        if b.has_selection() {
            return false;
        }
        let cursor = b.iter_at_mark(&b.get_insert());
        let Some(line_start) = b.iter_at_line(cursor.line()) else {
            return false;
        };
        let before = b.text(&line_start, &cursor, true).to_string();
        let Some((indent, marker, rest)) = list_prefix(&before) else {
            return false;
        };

        b.begin_user_action();
        if rest.trim().is_empty() && cursor.ends_line() {
            // Empty item: remove the marker, leaving a blank line.
            let mut s = line_start;
            let mut e = cursor;
            b.delete(&mut s, &mut e);
        } else {
            let mut at = cursor;
            b.insert(&mut at, &format!("\n{indent}{}", next_marker(marker)));
        }
        b.end_user_action();
        self.view.scroll_mark_onscreen(&b.get_insert());
        true
    }

    /// Toggle `marker` around the selection: unwrap if it is already
    /// wrapped (markers just outside or just inside it), else wrap. With no
    /// selection, insert a pair and put the cursor between them.
    fn wrap_selection(&self, marker: &str) {
        let b = &self.buffer;
        let n = marker.chars().count() as i32;
        let mc = marker.chars().next().unwrap_or('*');
        // "*" next to "**" is bold, not italic.
        let fits = |run: i32| run >= n && !(n == 1 && mc == '*' && run == 2);
        b.begin_user_action();
        if let Some((s, e)) = b.selection_bounds() {
            let (so, eo) = (s.offset(), e.offset());
            let mut before = 0;
            let mut it = s;
            while it.backward_char() && it.char() == mc {
                before += 1;
            }
            let mut after = 0;
            let mut it = e;
            while it.char() == mc && it.forward_char() {
                after += 1;
            }
            let inner = b.text(&s, &e, true).to_string();
            let inner_run = inner.chars().take_while(|&c| c == mc).count() as i32;
            let inner_end = inner.chars().rev().take_while(|&c| c == mc).count() as i32;
            if fits(before) && fits(after) {
                b.delete(&mut b.iter_at_offset(eo), &mut b.iter_at_offset(eo + n));
                b.delete(&mut b.iter_at_offset(so - n), &mut b.iter_at_offset(so));
                b.select_range(&b.iter_at_offset(so - n), &b.iter_at_offset(eo - n));
            } else if inner.chars().count() as i32 >= 2 * n && fits(inner_run) && fits(inner_end) {
                b.delete(&mut b.iter_at_offset(eo - n), &mut b.iter_at_offset(eo));
                b.delete(&mut b.iter_at_offset(so), &mut b.iter_at_offset(so + n));
                b.select_range(&b.iter_at_offset(so), &b.iter_at_offset(eo - 2 * n));
            } else {
                b.insert(&mut b.iter_at_offset(eo), marker);
                b.insert(&mut b.iter_at_offset(so), marker);
                b.select_range(&b.iter_at_offset(so + n), &b.iter_at_offset(eo + n));
            }
        } else {
            let mut at = b.iter_at_mark(&b.get_insert());
            let off = at.offset();
            b.insert(&mut at, &format!("{marker}{marker}"));
            b.place_cursor(&b.iter_at_offset(off + n));
        }
        b.end_user_action();
    }
}

/// The `#`s and space starting a heading line ("" if none).
fn heading_prefix(body: &str) -> &str {
    let hashes = body.bytes().take_while(|&c| c == b'#').count();
    if (1..=6).contains(&hashes) && body[hashes..].starts_with(' ') {
        &body[..hashes + 1]
    } else if (1..=6).contains(&hashes) && body.len() == hashes {
        body
    } else {
        ""
    }
}

/// A block marker at the start of `body` (heading, list item, task,
/// quote) that a `/` block command replaces.
fn existing_prefix(body: &str) -> &str {
    let h = heading_prefix(body);
    if !h.is_empty() {
        return h;
    }
    if let Some((_, marker, _)) = list_prefix(body) {
        return &body[..marker.len()];
    }
    if body.starts_with("> ") {
        return &body[..2];
    }
    ""
}

/// The `[text](url)` link on `line` that contains the byte range `a..b`:
/// (link start, link end, text start, text end), all byte offsets.
fn link_at(line: &str, a: usize, b: usize) -> Option<(usize, usize, usize, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while let Some(open) = line[i..].find('[').map(|p| p + i) {
        i = open + 1;
        if open > 0 && bytes[open - 1] == b'!' {
            continue; // image
        }
        let Some(mid) = line[open..].find("](").map(|p| p + open) else {
            break;
        };
        let Some(close) = line[mid..].find(')').map(|p| p + mid) else {
            break;
        };
        if open <= a && b <= close + 1 {
            return Some((open, close + 1, open + 1, mid));
        }
    }
    None
}

/// Split "  - [ ] text" into (indent, marker incl. trailing space, rest).
fn list_prefix(line: &str) -> Option<(&str, &str, &str)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let (indent, body) = line.split_at(indent_len);
    let bullet_len = if body.starts_with("- ") || body.starts_with("* ") || body.starts_with("+ ") {
        2
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let after = &body[digits..];
        if after.starts_with(". ") || after.starts_with(") ") {
            digits + 2
        } else {
            return None;
        }
    };
    let task_len = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .find(|t| body[bullet_len..].starts_with(*t))
        .map_or(0, |t| t.len());
    let (marker, rest) = body.split_at(bullet_len + task_len);
    Some((indent, marker, rest))
}

/// "- [x] " -> "- [ ] ", "3. " -> "4. ", "- " -> "- ".
fn next_marker(marker: &str) -> String {
    let digits = marker.bytes().take_while(u8::is_ascii_digit).count();
    let mut out = if digits > 0 {
        let n: u64 = marker[..digits].parse().unwrap_or(0);
        format!("{}{}", n + 1, &marker[digits..digits + 2])
    } else {
        marker[..2].to_string()
    };
    if marker.contains('[') {
        out.push_str("[ ] ");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast ratio between two `#rrggbb` colours.
    fn contrast(a: &str, b: &str) -> f64 {
        let lum = |hex: &str| {
            let c = |i: usize| {
                let v = u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f64 / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * c(1) + 0.7152 * c(3) + 0.0722 * c(5)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn palette_contrast() {
        // Adwaita's view backgrounds.
        let (light_bg, dark_bg) = ("#ffffff", "#1e1e1e");
        for (fg, bg) in [
            (LIGHT_MUTED, light_bg),
            (LIGHT_ACCENT, light_bg),
            (DARK_MUTED, dark_bg),
            (DARK_ACCENT, dark_bg),
            LIGHT_TAG,
            DARK_TAG,
        ] {
            let r = contrast(fg, bg);
            assert!(r >= 4.5, "{fg} on {bg}: {r:.2}:1 is below WCAG AA");
        }
    }

    #[test]
    fn list_prefixes() {
        assert_eq!(list_prefix("- item"), Some(("", "- ", "item")));
        assert_eq!(list_prefix("  * [x] done"), Some(("  ", "* [x] ", "done")));
        assert_eq!(list_prefix("12. twelve"), Some(("", "12. ", "twelve")));
        assert_eq!(list_prefix("-not a list"), None);
        assert_eq!(list_prefix("2024 was"), None);
    }

    #[test]
    fn links_around_selection() {
        let l = "see [docs](https://x.org) and ![img](a.png)";
        assert_eq!(link_at(l, 5, 9), Some((4, 25, 5, 9))); // the text
        assert_eq!(link_at(l, 11, 24), Some((4, 25, 5, 9))); // the url
        assert_eq!(link_at(l, 4, 25), Some((4, 25, 5, 9))); // all of it
        assert_eq!(link_at(l, 0, 3), None);
        assert_eq!(link_at(l, 33, 36), None); // images aren't links
    }

    #[test]
    fn next_markers() {
        assert_eq!(next_marker("- "), "- ");
        assert_eq!(next_marker("- [x] "), "- [ ] ");
        assert_eq!(next_marker("9. "), "10. ");
        assert_eq!(next_marker("1) [ ] "), "2) [ ] ");
    }
}

/// Tests against the real GTK widgets (needs a display; run with
/// `cargo test`). `gtk::test_synced` runs them all on one GTK thread.
#[cfg(test)]
mod gtk_tests {
    use super::*;

    fn with_gtk<R: Send + 'static>(
        f: impl FnOnce() -> R + Send + std::panic::UnwindSafe + 'static,
    ) -> R {
        gtk::test_synced(move || {
            let _ = adw::init();
            f()
        })
    }

    fn settle() {
        let ctx = glib::MainContext::default();
        while ctx.iteration(false) {}
    }

    fn tmpfile(name: &str, content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "jotdown-gtk-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, content).unwrap();
        p
    }

    fn text(ed: &Editor) -> String {
        let (s, e) = ed.buffer.bounds();
        ed.buffer.text(&s, &e, true).to_string()
    }

    /// Per-character tag names, for comparing styling states.
    fn signature(ed: &Editor) -> Vec<String> {
        let mut out = Vec::new();
        let mut it = ed.buffer.start_iter();
        while !it.is_end() {
            let mut names: Vec<String> = it
                .tags()
                .iter()
                .filter_map(|t| t.name())
                .map(|n| n.to_string())
                .collect();
            names.sort();
            out.push(format!("{}:{}", it.char(), names.join(",")));
            it.forward_char();
        }
        out
    }

    fn has_tag_at(ed: &Editor, offset: i32, name: &str) -> bool {
        ed.buffer
            .iter_at_offset(offset)
            .tags()
            .iter()
            .any(|t| t.name().as_deref() == Some(name))
    }

    fn place(ed: &Editor, offset: i32) {
        ed.buffer.place_cursor(&ed.buffer.iter_at_offset(offset));
        settle();
    }

    fn insert(ed: &Editor, offset: i32, s: &str) {
        ed.buffer.insert(&mut ed.buffer.iter_at_offset(offset), s);
        settle();
    }

    #[test]
    fn syntax_hidden_except_on_cursor_line() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("# Head\n\nSome **bold** text\n", 0);
            settle();
            // Cursor on line 0: "# " visible, "**" on line 2 hidden.
            assert!(!has_tag_at(&ed, 0, "hidden"));
            let bold = text(&ed).find("**").unwrap() as i32;
            assert!(has_tag_at(&ed, bold, "hidden"));
            assert!(has_tag_at(&ed, bold + 2, "strong"));
            // Move to line 2: swaps.
            place(&ed, bold + 3);
            assert!(has_tag_at(&ed, 0, "hidden"));
            assert!(!has_tag_at(&ed, bold, "hidden"));
        });
    }

    #[test]
    fn inline_syntax_revealed_only_in_its_element() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("# Head with `code`\n\nSome **bold** and [link](u) text\n", 0);
            settle();
            let t = text(&ed);
            let at = |s: &str| t.find(s).unwrap() as i32;
            let (bold, link, tick) = (at("**"), at("[link"), at("`"));
            // In "Some", on the line but outside both elements.
            place(&ed, at("Some") + 1);
            assert!(has_tag_at(&ed, bold, "hidden"));
            assert!(has_tag_at(&ed, link, "hidden"));
            // Inside the bold: its markers show, the link's don't.
            place(&ed, bold + 4);
            assert!(!has_tag_at(&ed, bold, "hidden"));
            assert!(!has_tag_at(&ed, at("** and"), "hidden"));
            assert!(has_tag_at(&ed, link, "hidden"));
            // Right after the closing "**" still counts.
            place(&ed, at("** and") + 2);
            assert!(!has_tag_at(&ed, bold, "hidden"));
            // In the link.
            place(&ed, link + 2);
            assert!(has_tag_at(&ed, bold, "hidden"));
            assert!(!has_tag_at(&ed, link, "hidden"));
            assert!(!has_tag_at(&ed, at("](u)"), "hidden"));
            // Heading line: "# " shows anywhere on it, the code's ticks only in the code.
            place(&ed, 3);
            assert!(!has_tag_at(&ed, 0, "hidden"));
            assert!(has_tag_at(&ed, tick, "hidden"));
            place(&ed, tick + 2);
            assert!(!has_tag_at(&ed, tick, "hidden"));
            // Typing inside the bold keeps it revealed after the restyle.
            place(&ed, bold + 3);
            ed.buffer.insert_at_cursor("x");
            settle();
            assert!(!has_tag_at(&ed, bold, "hidden"));
            assert!(has_tag_at(&ed, at("[link") + 1, "hidden"));
        });
    }

    #[test]
    fn fence_lines_collapse_when_inactive() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("top\n\n```\ncode\n```\n", 0);
            settle();
            let fence = text(&ed).find("```").unwrap() as i32;
            assert!(has_tag_at(&ed, fence, "collapsed"));
            assert!(has_tag_at(&ed, fence + 4, "code-block"));
            place(&ed, fence + 1);
            assert!(!has_tag_at(&ed, fence, "collapsed"));
            assert!(!has_tag_at(&ed, fence, "hidden"));
        });
    }

    /// After any sequence of edits, the incremental restyle must produce
    /// exactly what a full restyle of the document produces.
    #[test]
    fn incremental_restyle_matches_full() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text(
                "# Title\n\nPara with **bold** and `code`.\n\n- a\n- [ ] task\n  - nested\n\n> quote\n> more\n\n```rust\nlet x = 1;\n```\n\nEnd *it*.\n",
                0,
            );
            settle();
            let snippets = [
                "**", "*", "`", "\n", "\n\n", "```", "```\n", "# ", "- ", "- [ ] ", "> ", "x",
                "word ", "[l](u)", "~~", "---\n", "    ", "1. ",
            ];
            for seed0 in [0x5eed_u64, 1, 7, 42, 2026] {
                ed.load_text("# Title\n\nPara **b** `c`.\n\n- a\n- [ ] t\n  - n\n\n> q\n\n```\nx\n```\n\nEnd *it*.\n", 0);
                settle();
                let mut seed: u64 = seed0;
                let mut rnd = |n: u64| {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (seed >> 33) % n.max(1)
                };
                let mut last_op: String;
                let mut before: String;
                for step in 0..400 {
                    let len = ed.buffer.char_count() as u64;
                    before = text(&ed);
                    match rnd(4) {
                        0 if len > 2 => {
                            // delete a short range
                            let a = rnd(len) as i32;
                            let b = (a + 1 + rnd(4) as i32).min(len as i32);
                            let (mut s, mut e) =
                                (ed.buffer.iter_at_offset(a), ed.buffer.iter_at_offset(b));
                            last_op = format!("delete {a}..{b}");
                            ed.buffer.delete(&mut s, &mut e);
                        }
                        1 => {
                            let at = rnd(len + 1) as i32;
                            last_op = format!("cursor {at}");
                            place(&ed, at)
                        }
                        _ => {
                            let at = rnd(len + 1) as i32;
                            let snip = snippets[rnd(snippets.len() as u64) as usize];
                            last_op = format!("insert {snip:?} at {at}");
                            ed.buffer.insert(&mut ed.buffer.iter_at_offset(at), snip);
                        }
                    }
                    settle();
                    let incremental = signature(&ed);
                    ed.restyle_lines(0, ed.buffer.line_count() - 1);
                    let full = signature(&ed);
                    if incremental != full {
                        let diff = incremental
                            .iter()
                            .zip(&full)
                            .position(|(a, b)| a != b)
                            .unwrap_or(0);
                        panic!(
                            "seed {seed0} step {step} ({last_op}): incremental restyle differs at char {diff}\n--- before ---\n{before}\n  incremental: {:?}\n  full:        {:?}\n--- text ---\n{}",
                            &incremental[diff.saturating_sub(3)..(diff + 4).min(incremental.len())],
                            &full[diff.saturating_sub(3)..(diff + 4).min(full.len())],
                            text(&ed)
                        );
                    }
                }
            }
        });
    }

    #[test]
    fn list_continuation() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("- [x] done", 0);
            place(&ed, 10);
            assert!(ed.continue_list());
            assert_eq!(text(&ed), "- [x] done\n- [ ] ");
            // Enter on the empty item ends the list.
            assert!(ed.continue_list());
            assert_eq!(text(&ed), "- [x] done\n");
            // Not a list: GTK handles Enter.
            ed.load_text("plain", 5);
            assert!(!ed.continue_list());
            ed.load_text("3. three", 8);
            assert!(ed.continue_list());
            assert_eq!(text(&ed), "3. three\n4. ");
        });
    }

    #[test]
    fn wrap_selection_and_empty() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("a word here", 0);
            let b = &ed.buffer;
            b.select_range(&b.iter_at_offset(2), &b.iter_at_offset(6));
            ed.wrap_selection("**");
            assert_eq!(text(&ed), "a **word** here");
            ed.load_text("x", 1);
            ed.wrap_selection("`");
            assert_eq!(text(&ed), "x``");
            assert_eq!(b.cursor_position(), 2);
        });
    }

    #[test]
    fn autosave_and_external_changes() {
        with_gtk(|| {
            let path = tmpfile("note.md", "hello\n");
            let ed = Editor::new();
            let conflicts = Rc::new(Cell::new(0));
            let c = conflicts.clone();
            ed.connect_conflict(move || c.set(c.get() + 1));
            ed.open(&path).unwrap();
            assert_eq!(text(&ed), "hello\n");

            // Edit + flush writes the file.
            insert(&ed, 5, " world");
            assert!(ed.dirty.get());
            ed.flush();
            assert!(!ed.dirty.get());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello world\n");

            // Our own write is not treated as an external change.
            ed.disk_changed(&path);
            assert_eq!(text(&ed), "hello world\n");
            assert_eq!(conflicts.get(), 0);

            // External change with no local edits: reload silently.
            std::fs::write(&path, "changed elsewhere\n").unwrap();
            ed.disk_changed(&path);
            assert_eq!(text(&ed), "changed elsewhere\n");
            assert!(!ed.dirty.get(), "reload must not mark the note dirty");

            // External change while we have unsaved edits: conflict, keep ours.
            insert(&ed, 0, "mine ");
            std::fs::write(&path, "theirs\n").unwrap();
            ed.disk_changed(&path);
            assert_eq!(conflicts.get(), 1);
            assert_eq!(text(&ed), "mine changed elsewhere\n");
            // Reload takes theirs.
            ed.reload();
            assert_eq!(text(&ed), "theirs\n");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        });
    }

    #[test]
    fn async_autosave_fires_after_delay() {
        with_gtk(|| {
            let path = tmpfile("note.md", "");
            let ed = Editor::new();
            ed.open(&path).unwrap();
            insert(&ed, 0, "typed");
            let ctx = glib::MainContext::default();
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while std::fs::read_to_string(&path).unwrap() != "typed"
                && std::time::Instant::now() < deadline
            {
                ctx.iteration(true);
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "typed");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        });
    }

    fn select(ed: &Editor, a: i32, b: i32) {
        ed.buffer
            .select_range(&ed.buffer.iter_at_offset(a), &ed.buffer.iter_at_offset(b));
        settle();
    }

    fn selected(ed: &Editor) -> String {
        let (s, e) = ed.buffer.selection_bounds().expect("selection");
        ed.buffer.text(&s, &e, true).to_string()
    }

    fn type_text(ed: &Editor, s: &str) {
        for c in s.chars() {
            ed.buffer.insert_interactive_at_cursor(&c.to_string(), true);
            settle();
        }
    }

    const FM: &str = "---\ntags:\n  - a\n  - b\ndone: false\n---\n\nBody\n";


    #[test]
    fn typing_three_dashes_on_first_line_opens_frontmatter() {
        with_gtk(|| {
            let path = tmpfile("dash.md", "Body\n");
            let ed = Editor::new();
            ed.open(&path).unwrap();
            settle();
            ed.buffer.place_cursor(&ed.buffer.start_iter());
            ed.buffer.insert_at_cursor("\n");
            ed.buffer.place_cursor(&ed.buffer.start_iter());
            for _ in 0..3 {
                ed.buffer.insert_at_cursor("-");
                settle();
            }
            assert_eq!(text(&ed), "---\n\n---\nBody\n");
            assert_eq!(ed.cursor_line(), 1);
            // Not again once the note has frontmatter.
            ed.buffer.insert_at_cursor("a: 1");
            ed.buffer.place_cursor(&ed.buffer.iter_at_line_offset(0, 3).unwrap());
            ed.buffer.insert_at_cursor("-");
            settle();
            assert_eq!(text(&ed), "----\na: 1\n---\nBody\n");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        });
    }

    #[test]
    fn template_inserted_and_frontmatter_merged() {
        with_gtk(|| {
            let path = tmpfile("Job.md", "---\ntags: [x]\n---\nIntro\n");
            let dir = path.parent().unwrap().to_path_buf();
            std::fs::create_dir_all(dir.join("3. Templates")).unwrap();
            std::fs::write(
                dir.join("3. Templates/Employment.md"),
                "---\ntags:\n  - job\ncompany: \n---\n# {{title}}\nStarted {{date:YYYY}}\n",
            )
            .unwrap();
            let ed = Editor::new();
            ed.set_vault(Some(&dir));
            ed.set_templates_folder(Some("3. Templates".into()));
            ed.open(&path).unwrap();
            settle();
            ed.buffer.move_mark(&ed.tpl_mark, &ed.buffer.end_iter());
            ed.show_templates();
            ed.apply_template("Employment");
            settle();
            let year = glib::DateTime::now_local().unwrap().year();
            assert_eq!(text(&ed), format!("---\ntags: [x]\ncompany: \n---\nIntro\n# Job\nStarted {year}\n"));
            std::fs::remove_dir_all(&dir).unwrap();
        });
    }
    #[test]
    fn frontmatter_styled_and_completed() {
        with_gtk(|| {
            let path = tmpfile("fm.md", FM);
            let ed = Editor::new();
            ed.open(&path).unwrap();
            settle();
            let has = |off: i32, t: &gtk::TextTag| ed.buffer.iter_at_offset(off).has_tag(t);
            // "---\ntags:\n  - a\n": fence, key, tag pill.
            assert!(has(0, &ed.tags.fm_fence));
            assert!(has(4, &ed.tags.fm_key));
            assert!(has(14, &ed.tags.fm_tag));
            assert!(!has(10, &ed.tags.fm_tag)); // the "- " before it
            // The raw text stays visible and editable on every line.
            assert!(!has(4, &ed.tags.hidden));

            // Picking a key adds ": "; picking a value inserts it as is.
            let mut ix = frontmatter::Index::default();
            ix.add_note("---\ncreated: 2026-01-01\n---\n");
            ed.set_frontmatter_index(Rc::new(ix));
            let at = ed.buffer.iter_at_line(5).unwrap(); // the closing fence
            ed.buffer.insert(&mut at.clone(), "cr\n");
            settle();
            let s = ed.buffer.iter_at_line(5).unwrap();
            ed.buffer.move_mark(&ed.fm_mark, &s);
            let mut e = s;
            e.forward_to_line_end();
            ed.buffer.place_cursor(&e);
            *ed.fm_what.borrow_mut() = Some(frontmatter::Complete::Key);
            ed.apply_fm("created");
            settle();
            assert!(text(&ed).contains("\ncreated: \n---\n"));
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        });
    }


    #[test]
    fn task_markers_revealed_on_cursor_line() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("- [ ] one\n\nother", 0);
            let box_at = |o| ed.buffer.iter_at_offset(o);
            // GTK multiplies the scales of all tags at a position.
            let scale = |o| {
                box_at(o)
                    .tags()
                    .iter()
                    .filter(|t| t.is_scale_set())
                    .map(|t| t.scale())
                    .product::<f64>()
            };
            assert!(box_at(2).has_tag(&ed.tags.task));
            assert!((scale(2) - 1.0).abs() < 1e-9, "revealed [ ] at normal size");
            assert!((scale(0) - 1.0).abs() < 1e-9, "revealed - at normal size");
            assert!(box_at(2).has_tag(&ed.tags.reveal));
            place(&ed, 12);
            assert!(scale(2) < 0.1, "box drawn off the cursor line");
            assert!(!box_at(2).has_tag(&ed.tags.reveal));
            assert!(!box_at(0).has_tag(&ed.tags.reveal));
            place(&ed, 3);
            assert!(box_at(2).has_tag(&ed.tags.reveal));
            // On the line but in the text: still drawn, "- " still hidden.
            place(&ed, 7);
            assert!(scale(2) < 0.1, "box drawn with the cursor in the text");
            assert!(scale(0) < 0.1, "- hidden with the cursor in the text");
            place(&ed, 5);
            assert!(box_at(2).has_tag(&ed.tags.reveal), "revealed just after ]");
            assert!((scale(0) - 1.0).abs() < 1e-9);
            place(&ed, 6);
            assert!(!box_at(2).has_tag(&ed.tags.reveal), "drawn at the text start");
        });
    }

    #[test]
    fn bullet_revealed_only_with_cursor_on_it() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("- item\n", 0);
            let dash = || ed.buffer.iter_at_offset(0);
            assert!(dash().has_tag(&ed.tags.reveal));
            place(&ed, 4);
            assert!(dash().has_tag(&ed.tags.bullet));
            assert!(!dash().has_tag(&ed.tags.reveal), "dot drawn with the cursor in the text");
            place(&ed, 1);
            assert!(dash().has_tag(&ed.tags.reveal));
            // Typing on the line keeps it drawn.
            place(&ed, 6);
            ed.buffer.insert_at_cursor("s");
            settle();
            assert!(!dash().has_tag(&ed.tags.reveal));
        });
    }

    #[test]
    fn tables_drawn_unless_cursor_inside() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("intro\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\nend", 0);
            let line = |l| ed.buffer.iter_at_line(l).unwrap();
            assert!(line(2).has_tag(&ed.tags.table_hide));
            assert!(line(2).has_tag(&ed.tags.table_row));
            assert!(!line(3).has_tag(&ed.tags.table_row), "delimiter row collapses");
            assert!(line(4).has_tag(&ed.tags.table_last));
            assert!(!line(6).has_tag(&ed.tags.table_hide));
            // Cursor into the table: raw markdown.
            place(&ed, ed.buffer.iter_at_line(4).unwrap().offset());
            assert!(!line(2).has_tag(&ed.tags.table_hide));
            // Typing inside keeps it raw; leaving draws it again.
            insert(&ed, ed.buffer.iter_at_line(4).unwrap().offset() + 2, "x");
            assert!(!line(4).has_tag(&ed.tags.table_hide));
            place(&ed, 0);
            assert!(line(4).has_tag(&ed.tags.table_hide));
            assert_eq!(ed.table_block(3), Some((2, 4)));
        });
    }

    /// Run the main loop until `done` (background image loads) or ~2 s.
    fn settle_until(done: impl Fn() -> bool) {
        for _ in 0..200 {
            settle();
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn png(w: i32, h: i32) -> gdk::Texture {
        let bytes = glib::Bytes::from_owned(vec![200u8; (w * h * 4) as usize]);
        gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, (w * 4) as usize)
            .upcast()
    }

    #[test]
    fn ctrl_enter_ticks_tasks() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("- [ ] milk\n- eggs\n  1. [x] done\n", 3);
            settle();
            assert!(ed.toggle_task_on_cursor_line());
            assert_eq!(text(&ed), "- [x] milk\n- eggs\n  1. [x] done\n");
            assert_eq!(ed.buffer.cursor_position(), 3, "cursor stays put");
            place(&ed, ed.buffer.iter_at_line(1).unwrap().offset());
            assert!(!ed.toggle_task_on_cursor_line(), "not a task");
            place(&ed, ed.buffer.iter_at_line(2).unwrap().offset());
            assert!(ed.toggle_task_on_cursor_line());
            assert_eq!(ed.line_text(2), "  1. [ ] done");
            ed.buffer.undo();
            assert_eq!(ed.line_text(2), "  1. [x] done", "one undo step");
        });
    }

    #[test]
    fn file_safety() {
        with_gtk(|| {
            use std::os::unix::fs::PermissionsExt;
            // A Windows-style note keeps its BOM and CRLF through an edit.
            let note = tmpfile("win.md", "");
            std::fs::write(&note, b"\xEF\xBB\xBF# T\r\n\r\nbody\r\n").unwrap();
            let ed = Editor::new();
            ed.open(&note).unwrap();
            settle();
            assert_eq!(text(&ed), "# T\n\nbody\n", "edited with LF");
            ed.buffer.insert(&mut ed.buffer.end_iter(), "more\n");
            ed.flush();
            assert_eq!(std::fs::read(&note).unwrap(), b"\xEF\xBB\xBF# T\r\n\r\nbody\r\nmore\r\n");

            // A read-only note: no edit gets in, from typing or from code.
            let ro = tmpfile("ro.md", "fixed\n");
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o444)).unwrap();
            ed.open(&ro).unwrap();
            settle();
            assert!(ed.is_read_only());
            assert!(!ed.view.is_editable());
            ed.buffer.insert_interactive_at_cursor("x", true);
            ed.buffer.insert(&mut ed.buffer.end_iter(), "y");
            let (mut s, mut e) = (ed.buffer.start_iter(), ed.buffer.end_iter());
            ed.buffer.delete(&mut s, &mut e);
            settle();
            assert_eq!(text(&ed), "fixed\n");
            // A writable note afterwards is editable again.
            ed.open(&note).unwrap();
            assert!(!ed.is_read_only() && ed.view.is_editable());

            // Not UTF-8: refused with a clear reason, file untouched.
            let bad = tmpfile("latin1.md", "");
            std::fs::write(&bad, b"caf\xE9\n").unwrap();
            let err = ed.open(&bad).unwrap_err();
            assert!(describe_io_error(&err).contains("isn't UTF-8"));
            assert_eq!(std::fs::read(&bad).unwrap(), b"caf\xE9\n");
            assert_eq!(ed.path().as_deref(), Some(note.as_path()), "still on the last note");
        });
    }

    #[test]
    fn inline_images() {
        with_gtk(|| {
            let note = tmpfile("n.md", "Intro\n![a pic](pic.png)\nEnd\n");
            let dir = note.parent().unwrap().to_path_buf();
            png(40, 20).save_to_png(dir.join("pic.png")).unwrap();
            let ed = Editor::new();
            ed.set_vault(Some(&dir));
            ed.open(&note).unwrap();
            place(&ed, 0);
            settle_until(|| ed.line_has(1, &ed.tags.img_line));
            assert!(ed.line_has(1, &ed.tags.img_line), "image laid out once loaded");
            assert!(ed.line_has(1, &ed.tags.img_hide), "markdown hidden off the cursor line");
            let (_, w, h) = ed.image_for_line(&ed.buffer.iter_at_line(1).unwrap()).unwrap();
            assert_eq!((w, h), (40.0, 20.0), "small images keep their size");

            // Cursor on the line: markdown shown, image still laid out.
            place(&ed, ed.buffer.iter_at_line(1).unwrap().offset() + 2);
            assert!(!ed.line_has(1, &ed.tags.img_hide));
            assert!(ed.line_has(1, &ed.tags.img_line));
            // Typing elsewhere (a restyle) keeps it laid out.
            insert(&ed, 2, "x");
            assert!(ed.line_has(1, &ed.tags.img_line));

            // Dropping a file from outside the vault copies it in.
            let outside = tmpfile("drop.png", "");
            png(10, 10).save_to_png(&outside).unwrap();
            let at = ed.buffer.iter_at_line(2).unwrap();
            assert_eq!(ed.insert_images(&[outside, dir.join("n.md")], &at), 1);
            assert!(dir.join("Attachments/drop.png").is_file());
            assert_eq!(ed.line_text(2), "![](Attachments/drop.png)");
            assert_eq!(ed.line_text(3), "End");

            // A pasted image is saved as "Pasted image <time>.png".
            place(&ed, ed.buffer.end_iter().offset());
            ed.paste_texture(&png(8, 8)).unwrap();
            let saved: Vec<_> = std::fs::read_dir(dir.join("Attachments"))
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("Pasted image "))
                .collect();
            assert_eq!(saved.len(), 1);
            assert!(text(&ed).ends_with(&format!(
                "![](Attachments/{})",
                saved[0].replace(' ', "%20")
            )));
        });
    }

    #[test]
    fn wikilink_suggestions() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.connect_note_list(|| {
                Some((PathBuf::from("/v"), vec![PathBuf::from("/v/Plan.md")]))
            });
            ed.load_text("See ", 4);
            type_text(&ed, "[[Pl");
            assert!(ed.wiki_active.get());
            assert_eq!(ed.wiki_query().as_deref(), Some("Pl"));
            ed.apply_wiki("Plan");
            assert_eq!(text(&ed), "See [[Plan]]");
            assert!(!ed.wiki_active.get());
            assert_eq!(ed.buffer.cursor_position(), 12, "cursor after ]]");

            // An existing "]]" isn't doubled.
            ed.load_text("[[]] x", 2);
            ed.buffer.move_mark(&ed.wiki_mark, &ed.buffer.iter_at_offset(2));
            ed.wiki_active.set(true);
            ed.apply_wiki("Plan");
            assert_eq!(text(&ed), "[[Plan]] x");

            // Not in code; "]" or a new line ends it.
            ed.load_text("`a [ b`", 4);
            type_text(&ed, "[");
            assert!(!ed.wiki_active.get(), "inside inline code");
            ed.load_text("```\n[\n```", 5);
            type_text(&ed, "[");
            assert!(!ed.wiki_active.get(), "inside a code block");
            ed.load_text("", 0);
            type_text(&ed, "[[x]");
            ed.update_wiki();
            assert!(!ed.wiki_active.get());
        });
    }

    #[test]
    fn slash_commands() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("Intro", 5);
            type_text(&ed, "\n/tab");
            assert!(ed.slash_active.get());
            let table = assist::COMMANDS.iter().position(|c| c.name == "Table").unwrap();
            ed.apply_command(table);
            assert!(text(&ed).starts_with("Intro\n\n| Column 1 | Column 2 |\n"));
            assert_eq!(selected(&ed), "Column 1");

            // Line prefixes replace an existing marker.
            ed.load_text("- item", 6);
            type_text(&ed, " /h2");
            let h2 = assist::COMMANDS.iter().position(|c| c.name == "Heading 2").unwrap();
            ed.apply_command(h2);
            assert_eq!(text(&ed), "## item ");

            // No menu mid-word or in code.
            ed.load_text("a", 1);
            type_text(&ed, "/");
            assert!(!ed.slash_active.get());
            ed.load_text("```\nx\n```", 5);
            type_text(&ed, " /");
            assert!(!ed.slash_active.get());

            // Typing a space or leaving the line closes it.
            ed.load_text("", 0);
            type_text(&ed, "/ ");
            assert!(!ed.slash_active.get());
        });
    }

    #[test]
    fn format_toggles() {
        with_gtk(|| {
            let ed = Editor::new();
            ed.load_text("a **word** here", 0);
            select(&ed, 4, 8);
            ed.wrap_selection("**");
            assert_eq!(text(&ed), "a word here");
            assert_eq!(selected(&ed), "word");
            ed.wrap_selection("**");
            assert_eq!(text(&ed), "a **word** here");
            // Italic inside bold adds, doesn't strip the bold.
            ed.wrap_selection("*");
            assert_eq!(text(&ed), "a ***word*** here");
            ed.wrap_selection("*");
            assert_eq!(text(&ed), "a **word** here");
            // Selection including the markers.
            select(&ed, 2, 10);
            ed.wrap_selection("**");
            assert_eq!(text(&ed), "a word here");

            ed.load_text("one\ntwo", 0);
            select(&ed, 0, 7);
            ed.apply_format(Format::Heading);
            assert_eq!(text(&ed), "# one\n# two");
            ed.apply_format(Format::Heading);
            assert_eq!(text(&ed), "## one\n## two");
            ed.load_text("one\ntwo", 0);
            select(&ed, 0, 7);
            ed.apply_format(Format::Quote);
            assert_eq!(text(&ed), "> one\n> two");
            ed.apply_format(Format::Quote);
            assert_eq!(text(&ed), "one\ntwo");

            ed.load_text("see docs", 0);
            select(&ed, 4, 8);
            ed.apply_format(Format::Link);
            assert_eq!(text(&ed), "see [docs](url)");
            assert_eq!(selected(&ed), "url");
            // Pressing Link again removes it.
            ed.apply_format(Format::Link);
            assert_eq!(text(&ed), "see docs");
            assert_eq!(selected(&ed), "docs");
        });
    }
}

/// Timing checks on a large note. Run with:
/// `cargo test --release -p jotdown perf -- --ignored --nocapture`
#[cfg(test)]
mod perf {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore]
    fn perf_large_note() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let mut doc = String::new();
            for i in 0..500 {
                doc.push_str(&format!(
                    "## Section {i}\n\nSome **bold** and *italic* text with `code` and a [link](https://example.com/{i}).\n\n- [ ] task {i}\n- [x] done\n- bullet item\n> a quote line\n\n```rust\nfn main() {{ println!(\"{i}\"); }}\n```\n\n---\n\n"
                ));
            }
            let ed = Editor::new();
            let t = Instant::now();
            ed.load_text(&doc, 0);
            eprintln!(
                "load + full restyle of {} lines: {:?}",
                ed.buffer.line_count(),
                t.elapsed()
            );

            let ctx = glib::MainContext::default();
            let mid = ed.buffer.iter_at_line(3700).unwrap().offset() + 5;
            ed.buffer.place_cursor(&ed.buffer.iter_at_offset(mid));
            while ctx.iteration(false) {}
            let mut worst = Duration::ZERO;
            let mut total = Duration::ZERO;
            let n = 200;
            for i in 0..n {
                let mut at = ed.buffer.iter_at_mark(&ed.buffer.get_insert());
                ed.buffer
                    .insert(&mut at, if i % 20 == 19 { "\n" } else { "a" });
                let t = Instant::now();
                ed.restyle_pending();
                let d = t.elapsed();
                worst = worst.max(d);
                total += d;
                while ctx.iteration(false) {}
            }
            eprintln!(
                "per-keystroke restyle: avg {:?}, worst {:?}",
                total / n,
                worst
            );

            // Typing inside a code block.
            let code_line = (3700..3800)
                .find(|&l| ed.line_text(l).starts_with("fn main"))
                .unwrap();
            let at = ed.buffer.iter_at_line(code_line).unwrap().offset() + 3;
            ed.buffer.place_cursor(&ed.buffer.iter_at_offset(at));
            let t = Instant::now();
            for _ in 0..50 {
                let mut at = ed.buffer.iter_at_mark(&ed.buffer.get_insert());
                ed.buffer.insert(&mut at, "x");
                ed.restyle_pending();
            }
            eprintln!(
                "per-keystroke restyle in code block: avg {:?}",
                t.elapsed() / 50
            );

            // Typing a fence (worst case: restyle to end of note).
            let t = Instant::now();
            let mut at = ed.buffer.iter_at_line(3700).unwrap();
            ed.buffer.insert(&mut at, "```\n");
            ed.restyle_pending();
            eprintln!(
                "typing a fence mid-note (restyle to end): {:?}",
                t.elapsed()
            );

            // Cursor movement between lines.
            let t = Instant::now();
            for l in 100..300 {
                ed.buffer.place_cursor(&ed.buffer.iter_at_line(l).unwrap());
            }
            eprintln!("cursor line change: avg {:?}", t.elapsed() / 200);
        });
    }
}
