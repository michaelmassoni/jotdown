//! Typing helpers that float over the editor:
//! - the `/` command menu (insert a heading, list, table, ...), and
//! - the formatting bar shown above a selection.
//!
//! Both are non-modal popovers that never take keyboard focus: the text view
//! keeps focus and the editor forwards Up/Down/Enter/Escape while the menu
//! is open.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use jotdown_core::search::fuzzy_score;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Insert {
    /// Prefix the current line (replacing any existing heading/list/quote
    /// marker).
    Prefix(&'static str),
    /// Insert on its own line(s); select the byte range `sel` of the text
    /// afterwards (empty range = cursor).
    Block(&'static str, (usize, usize)),
    /// Insert at the cursor; select `sel` afterwards.
    Inline(&'static str, (usize, usize)),
    Date,
    Time,
    /// Pick a note from the templates folder.
    Template,
}

pub struct Command {
    pub name: &'static str,
    /// Extra search words.
    pub keywords: &'static str,
    pub glyph: Glyph,
    pub insert: Insert,
}

pub enum Glyph {
    /// Drawn from SVG path data (see `PathIcon`).
    Path(&'static str),
    Icon(&'static str),
    Text(&'static str),
}

const TABLE: &str = "| Column 1 | Column 2 |\n| -------- | -------- |\n|          |          |";

pub const COMMANDS: &[Command] = &[
    Command { name: "Heading 1", keywords: "h1 title", glyph: Glyph::Text("H1"), insert: Insert::Prefix("# ") },
    Command { name: "Heading 2", keywords: "h2 subtitle", glyph: Glyph::Text("H2"), insert: Insert::Prefix("## ") },
    Command { name: "Heading 3", keywords: "h3", glyph: Glyph::Text("H3"), insert: Insert::Prefix("### ") },
    Command { name: "Bulleted list", keywords: "ul unordered bullet", glyph: Glyph::Icon("view-list-bullet-symbolic"), insert: Insert::Prefix("- ") },
    Command { name: "Numbered list", keywords: "ol ordered", glyph: Glyph::Icon("view-list-ordered-symbolic"), insert: Insert::Prefix("1. ") },
    Command { name: "Task", keywords: "todo checkbox check", glyph: Glyph::Icon("checkbox-checked-symbolic"), insert: Insert::Prefix("- [ ] ") },
    Command { name: "Quote", keywords: "blockquote", glyph: Glyph::Path(QUOTE_PATH), insert: Insert::Prefix("> ") },
    Command { name: "Table", keywords: "grid", glyph: Glyph::Icon("view-grid-symbolic"), insert: Insert::Block(TABLE, (2, 10)) },
    Command { name: "Code block", keywords: "fence pre", glyph: Glyph::Path(CODE_PATH), insert: Insert::Block("```\n\n```", (4, 4)) },
    Command { name: "Divider", keywords: "rule hr line separator", glyph: Glyph::Text("\u{2014}"), insert: Insert::Block("---\n", (4, 4)) },
    Command { name: "Link", keywords: "url href", glyph: Glyph::Path(LINK_PATH), insert: Insert::Inline("[](url)", (3, 6)) },
    Command { name: "Image", keywords: "picture img", glyph: Glyph::Icon("image-x-generic-symbolic"), insert: Insert::Inline("![](path)", (4, 8)) },
    Command { name: "Today's date", keywords: "now day today", glyph: Glyph::Icon("x-office-calendar-symbolic"), insert: Insert::Date },
    Command { name: "Current time", keywords: "now clock", glyph: Glyph::Icon("preferences-system-time-symbolic"), insert: Insert::Time },
    Command { name: "Template", keywords: "snippet insert boilerplate", glyph: Glyph::Icon("document-new-symbolic"), insert: Insert::Template },
];

/// Commands matching `query`, best first.
pub fn filter(query: &str) -> Vec<usize> {
    if query.is_empty() {
        return (0..COMMANDS.len()).collect();
    }
    let mut hits: Vec<(i64, usize)> = COMMANDS
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let name = fuzzy_score(query, c.name).map(|s| s + 10);
            let kw = c
                .keywords
                .split(' ')
                .filter_map(|k| fuzzy_score(query, k))
                .max();
            name.max(kw).map(|s| (s, i))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, i)| i).collect()
}

/// The markdown a command inserts, shown dimmed in the menu.
fn hint(i: Insert) -> &'static str {
    match i {
        Insert::Prefix(p) => p.trim_end(),
        Insert::Block(TABLE, _) => "| |",
        Insert::Block(s, _) | Insert::Inline(s, _) => s.lines().next().unwrap_or(""),
        Insert::Date | Insert::Time | Insert::Template => "",
    }
}

fn glyph_widget(g: &Glyph) -> gtk::Widget {
    let w: gtk::Widget = match g {
        Glyph::Icon(name) => gtk::Image::from_icon_name(name).upcast(),
        Glyph::Path(p) => PathIcon::new(p).upcast(),
        Glyph::Text(t) => gtk::Label::builder()
            .label(*t)
            .css_classes(["slash-glyph-text"])
            .build()
            .upcast(),
    };
    w.set_size_request(22, -1);
    w.add_css_class("slash-glyph");
    w
}

fn popover(parent: &crate::note_view::NoteView, pos: gtk::PositionType) -> gtk::Popover {
    let p = gtk::Popover::builder()
        .autohide(false)
        .has_arrow(false)
        .can_focus(false)
        .position(pos)
        .build();
    parent.adopt_popover(&p);
    p
}

// ------------------------------------------------------------ slash menu ----

type PickHandler = Box<dyn Fn(usize)>;

pub struct SlashMenu {
    pop: gtk::Popover,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    shown: RefCell<Vec<usize>>,
    open: Cell<bool>,
    on_pick: RefCell<Option<PickHandler>>,
}

impl SlashMenu {
    pub fn new(parent: &crate::note_view::NoteView) -> Rc<Self> {
        let pop = popover(parent, gtk::PositionType::Bottom);
        pop.add_css_class("slash-menu");
        let list = gtk::ListBox::builder()
            .width_request(320)
            .selection_mode(gtk::SelectionMode::Browse)
            .can_focus(false)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(300)
            .propagate_natural_width(true)
            .child(&list)
            .build();
        pop.set_child(Some(&scroller));
        let m = Rc::new(SlashMenu {
            pop,
            list,
            scroller,
            shown: RefCell::new(Vec::new()),
            open: Cell::new(false),
            on_pick: RefCell::new(None),
        });
        let w = Rc::downgrade(&m);
        m.list.connect_row_activated(move |_, row| {
            if let Some(m) = w.upgrade() {
                m.pick(row.index());
            }
        });
        m
    }

    pub fn connect_pick(&self, f: impl Fn(usize) + 'static) {
        *self.on_pick.borrow_mut() = Some(Box::new(f));
    }

    /// Show (or update) the menu for `query`, pointing at `at` (widget
    /// coordinates of the `/`). Returns false (and closes) if nothing
    /// matches.
    pub fn show(&self, query: &str, at: &gdk::Rectangle) -> bool {
        let hits = filter(query);
        if hits.is_empty() {
            self.close();
            return false;
        }
        if *self.shown.borrow() != hits {
            while let Some(c) = self.list.first_child() {
                self.list.remove(&c);
            }
            for &i in &hits {
                let c = &COMMANDS[i];
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                row.append(&glyph_widget(&c.glyph));
                row.append(&gtk::Label::builder().label(c.name).xalign(0.0).hexpand(true).build());
                row.append(
                    &gtk::Label::builder()
                        .label(hint(c.insert))
                        .css_classes(["slash-hint"])
                        .build(),
                );
                let lbr = gtk::ListBoxRow::builder().child(&row).can_focus(false).build();
                self.list.append(&lbr);
            }
            *self.shown.borrow_mut() = hits;
            self.select(0);
        }
        self.pop.set_pointing_to(Some(at));
        if !self.open.replace(true) {
            self.pop.popup();
        }
        true
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            self.pop.popdown();
        }
    }

    fn select(&self, i: i32) {
        if let Some(row) = self.list.row_at_index(i) {
            self.list.select_row(Some(&row));
            // Keep the selected row visible.
            let adj = self.scroller.vadjustment();
            if let Some(b) = row.compute_bounds(&self.list) {
                let (top, bottom) = (b.y() as f64, (b.y() + b.height()) as f64);
                if top < adj.value() {
                    adj.set_value(top);
                } else if bottom > adj.value() + adj.page_size() {
                    adj.set_value(bottom - adj.page_size());
                }
            }
        }
    }

    pub fn move_selection(&self, delta: i32) {
        let n = self.shown.borrow().len() as i32;
        if n == 0 {
            return;
        }
        let cur = self.list.selected_row().map_or(0, |r| r.index());
        self.select((cur + delta).rem_euclid(n));
    }

    pub fn pick_selected(&self) {
        let i = self.list.selected_row().map_or(0, |r| r.index());
        self.pick(i);
    }

    fn pick(&self, row: i32) {
        let cmd = self.shown.borrow().get(row as usize).copied();
        self.close();
        if let (Some(cmd), Some(f)) = (cmd, &*self.on_pick.borrow()) {
            f(cmd);
        }
    }
}

// ------------------------------------------------------- [[ link menu ----

type NamePickHandler = Box<dyn Fn(&str)>;

/// Note-name suggestions after `[[`: (name to insert, vault-relative path).
pub struct LinkMenu {
    pop: gtk::Popover,
    list: gtk::ListBox,
    shown: RefCell<Vec<(String, String)>>,
    open: Cell<bool>,
    on_pick: RefCell<Option<NamePickHandler>>,
}

impl LinkMenu {
    pub fn new(parent: &crate::note_view::NoteView) -> Rc<Self> {
        let pop = popover(parent, gtk::PositionType::Bottom);
        pop.add_css_class("slash-menu");
        let list = gtk::ListBox::builder()
            .width_request(320)
            .selection_mode(gtk::SelectionMode::Browse)
            .can_focus(false)
            .build();
        pop.set_child(Some(&list));
        let m = Rc::new(LinkMenu {
            pop,
            list,
            shown: RefCell::new(Vec::new()),
            open: Cell::new(false),
            on_pick: RefCell::new(None),
        });
        let w = Rc::downgrade(&m);
        m.list.connect_row_activated(move |_, row| {
            if let Some(m) = w.upgrade() {
                m.pick(row.index());
            }
        });
        m
    }

    pub fn connect_pick(&self, f: impl Fn(&str) + 'static) {
        *self.on_pick.borrow_mut() = Some(Box::new(f));
    }

    /// Show (or update) the list pointing at `at`. Closes if `items` is empty.
    pub fn show(&self, items: Vec<(String, String)>, at: &gdk::Rectangle) -> bool {
        if items.is_empty() {
            self.close();
            return false;
        }
        if *self.shown.borrow() != items {
            while let Some(c) = self.list.first_child() {
                self.list.remove(&c);
            }
            for (name, rel) in &items {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                row.append(
                    &gtk::Label::builder()
                        .label(name)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .build(),
                );
                // The folder, when the note isn't at the vault root.
                if let Some((folder, _)) = rel.rsplit_once('/') {
                    row.append(
                        &gtk::Label::builder()
                            .label(folder)
                            .css_classes(["slash-hint"])
                            .ellipsize(gtk::pango::EllipsizeMode::Start)
                            .max_width_chars(24)
                            .build(),
                    );
                }
                let lbr = gtk::ListBoxRow::builder().child(&row).can_focus(false).build();
                self.list.append(&lbr);
            }
            *self.shown.borrow_mut() = items;
            if let Some(row) = self.list.row_at_index(0) {
                self.list.select_row(Some(&row));
            }
        }
        self.pop.set_pointing_to(Some(at));
        if !self.open.replace(true) {
            self.pop.popup();
        }
        true
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            self.pop.popdown();
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn move_selection(&self, delta: i32) {
        let n = self.shown.borrow().len() as i32;
        if n == 0 {
            return;
        }
        let cur = self.list.selected_row().map_or(0, |r| r.index());
        if let Some(row) = self.list.row_at_index((cur + delta).rem_euclid(n)) {
            self.list.select_row(Some(&row));
        }
    }

    pub fn pick_selected(&self) {
        let i = self.list.selected_row().map_or(0, |r| r.index());
        self.pick(i);
    }

    fn pick(&self, row: i32) {
        let name = self.shown.borrow().get(row as usize).map(|(n, _)| n.clone());
        self.close();
        if let (Some(name), Some(f)) = (name, &*self.on_pick.borrow()) {
            f(&name);
        }
    }
}

// ------------------------------------------------------------ format bar ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Heading,
    Quote,
}

pub struct FormatBar {
    pop: gtk::Popover,
    open: Cell<bool>,
}

impl FormatBar {
    pub fn new(parent: &crate::note_view::NoteView, on: impl Fn(Format) + 'static) -> Self {
        let pop = popover(parent, gtk::PositionType::Top);
        pop.add_css_class("format-bar");
        let on = Rc::new(on);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let items: [(Format, Glyph, &str); 7] = [
            (Format::Bold, Glyph::Text("<b>B</b>"), "Bold (Ctrl+B)"),
            (Format::Italic, Glyph::Text("<i>I</i>"), "Italic (Ctrl+I)"),
            (Format::Strike, Glyph::Text("<s>S</s>"), "Strikethrough"),
            (Format::Code, Glyph::Path(CODE_PATH), "Code (Ctrl+E)"),
            (Format::Link, Glyph::Path(LINK_PATH), "Link (Ctrl+K)"),
            (Format::Heading, Glyph::Text("<b>H</b>"), "Heading (cycles H1, H2, H3, none)"),
            (Format::Quote, Glyph::Path(QUOTE_PATH), "Quote"),
        ];
        for (i, (f, glyph, tip)) in items.into_iter().enumerate() {
            if i == 5 {
                bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
            }
            let b = gtk::Button::builder()
                .focus_on_click(false)
                .focusable(false)
                .tooltip_text(tip)
                .css_classes(["flat"])
                .build();
            match glyph {
                Glyph::Icon(n) => b.set_icon_name(n),
                Glyph::Path(p) => b.set_child(Some(&PathIcon::new(p))),
                Glyph::Text(t) => {
                    let l = gtk::Label::new(None);
                    l.set_markup(t);
                    l.add_css_class("format-glyph");
                    b.set_child(Some(&l));
                }
            }
            let on = on.clone();
            b.connect_clicked(move |_| on(f));
            bar.append(&b);
        }
        pop.set_child(Some(&bar));
        FormatBar {
            pop,
            open: Cell::new(false),
        }
    }

    /// Show at `at`. While already open the bar stays where it is, so it
    /// doesn't jump as formatting changes the text under it.
    pub fn show(&self, at: &gdk::Rectangle) {
        if !self.open.replace(true) {
            self.pop.set_pointing_to(Some(at));
            self.pop.popup();
        }
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            self.pop.popdown();
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }
}

/// Today's date / the current time, for the `/` commands.
pub fn now(fmt: &str) -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|d| d.format(fmt).ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering() {
        assert_eq!(filter("").len(), COMMANDS.len());
        assert_eq!(COMMANDS[filter("tab")[0]].name, "Table");
        assert_eq!(COMMANDS[filter("todo")[0]].name, "Task");
        assert_eq!(COMMANDS[filter("h2")[0]].name, "Heading 2");
        assert!(filter("zzzz").is_empty());
        // Selections stay inside their snippets.
        for c in COMMANDS {
            if let Insert::Block(t, (a, b)) | Insert::Inline(t, (a, b)) = c.insert {
                assert!(a <= b && b <= t.len(), "{}", c.name);
            }
        }
    }
}

// ------------------------------------------------------------ path icons ----

/// Line icons drawn from SVG path data on a 24×24 grid, stroked in the
/// widget's text color (so they follow light/dark like symbolic icons).
pub const LINK_PATH: &str = "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71 \
     M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71";
pub const QUOTE_PATH: &str = "M4 5v14 M9 6h11 M9 12h11 M9 18h7";
pub const CODE_PATH: &str = "M15.5 17l5-5-5-5 M8.5 7l-5 5 5 5";

mod path_icon_imp {
    use gtk::prelude::*;
    use gtk::{glib, gsk};
    use gtk::subclass::prelude::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct PathIcon {
        pub path: RefCell<Option<gsk::Path>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PathIcon {
        const NAME: &'static str = "JdPathIcon";
        type Type = super::PathIcon;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for PathIcon {}

    impl WidgetImpl for PathIcon {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (16, 16, -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let Some(path) = &*self.path.borrow() else { return };
            let w = self.obj();
            let size = 16.0_f32;
            let x = (w.width() as f32 - size) / 2.0;
            let y = (w.height() as f32 - size) / 2.0;
            s.save();
            s.translate(&gtk::graphene::Point::new(x, y));
            s.scale(size / 24.0, size / 24.0);
            let stroke = gsk::Stroke::new(2.0);
            stroke.set_line_cap(gsk::LineCap::Round);
            stroke.set_line_join(gsk::LineJoin::Round);
            s.append_stroke(path, &stroke, &w.color());
            s.restore();
        }
    }
}

glib::wrapper! {
    pub struct PathIcon(ObjectSubclass<path_icon_imp::PathIcon>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl PathIcon {
    pub fn new(svg_path: &str) -> Self {
        let icon: Self = glib::Object::new();
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        *icon.imp().path.borrow_mut() = gtk::gsk::Path::parse(svg_path).ok();
        icon
    }
}
