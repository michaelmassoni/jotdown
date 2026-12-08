//! Find and replace in the open note (Ctrl+F / Ctrl+H).
//!
//! Matching is `jotdown_core::search::find_all`; the highlights are drawn by
//! `NoteView` (not TextTags, which the live-preview restyle clears). While the
//! bar is open, edits re-run the search from an idle callback.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, glib};
use jotdown_core::search::find_all;

use crate::editor::Editor;

pub struct FindBar {
    pub widget: gtk::SearchBar,
    find: gtk::SearchEntry,
    replace: gtk::Entry,
    replace_row: gtk::Box,
    replace_btn: gtk::ToggleButton,
    case_btn: gtk::ToggleButton,
    count: gtk::Label,
    editor: Rc<Editor>,
    matches: RefCell<Vec<(i32, i32)>>,
    /// Index into `matches` of the current match (-1: none).
    current: Cell<i32>,
    /// Buffer offset the current match is chosen from (first match at or
    /// after it, wrapping round).
    anchor: Cell<i32>,
    /// Pending re-search after an edit; the callback clears it when it runs.
    refresh: RefCell<Option<glib::SourceId>>,
}

impl FindBar {
    pub fn new(editor: Rc<Editor>) -> Rc<Self> {
        let find = gtk::SearchEntry::builder()
            .placeholder_text("Find")
            .search_delay(0)
            .hexpand(true)
            .build();
        let count = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .width_chars(9)
            .xalign(1.0)
            .build();
        let icon_btn = |icon: &str, tip: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .css_classes(["flat"])
                .build()
        };
        let prev = icon_btn("go-up-symbolic", "Previous Match (Shift+Enter)");
        let next = icon_btn("go-down-symbolic", "Next Match (Enter)");
        let case_btn = gtk::ToggleButton::builder()
            .label("Aa")
            .tooltip_text("Match Case")
            .css_classes(["flat"])
            .build();
        let replace_btn = gtk::ToggleButton::builder()
            .icon_name("edit-find-replace-symbolic")
            .tooltip_text("Replace (Ctrl+H)")
            .css_classes(["flat"])
            .build();
        let close = icon_btn("window-close-symbolic", "Close (Escape)");

        let find_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        find_row.append(&find);
        find_row.append(&count);
        find_row.append(&prev);
        find_row.append(&next);
        find_row.append(&case_btn);
        find_row.append(&replace_btn);
        find_row.append(&close);

        let replace = gtk::Entry::builder()
            .placeholder_text("Replace")
            .hexpand(true)
            .build();
        let one = gtk::Button::builder().label("Replace").build();
        let all = gtk::Button::builder().label("All").build();
        let replace_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        replace_row.append(&replace);
        replace_row.append(&one);
        replace_row.append(&all);
        replace_row.set_visible(false);

        let rows = gtk::Box::new(gtk::Orientation::Vertical, 6);
        rows.set_width_request(360);
        rows.append(&find_row);
        rows.append(&replace_row);
        let clamp = adw::Clamp::builder().maximum_size(640).child(&rows).build();

        let widget = gtk::SearchBar::builder()
            .child(&clamp)
            .show_close_button(false)
            .build();
        widget.connect_entry(&find);

        let bar = Rc::new(FindBar {
            widget,
            find,
            replace,
            replace_row,
            replace_btn,
            case_btn,
            count,
            editor,
            matches: RefCell::new(Vec::new()),
            current: Cell::new(-1),
            anchor: Cell::new(0),
            refresh: RefCell::new(None),
        });

        let w = Rc::downgrade(&bar);
        let with = move |f: fn(&Rc<FindBar>)| {
            let w = w.clone();
            move || {
                if let Some(b) = w.upgrade() {
                    f(&b);
                }
            }
        };
        let f = with(|b| b.research(true));
        bar.find.connect_search_changed(move |_| f());
        let f = with(|b| b.step(1));
        bar.find.connect_activate(move |_| f());
        let f = with(|b| b.step(1));
        bar.find.connect_next_match(move |_| f());
        let f = with(|b| b.step(-1));
        bar.find.connect_previous_match(move |_| f());
        let f = with(|b| b.close());
        bar.find.connect_stop_search(move |_| f());
        let f = with(|b| b.step(-1));
        next.connect_clicked({
            let g = with(|b| b.step(1));
            move |_| g()
        });
        prev.connect_clicked(move |_| f());
        let f = with(|b| b.close());
        close.connect_clicked(move |_| f());
        let f = with(|b| b.research(true));
        bar.case_btn.connect_toggled(move |_| f());
        let f = with(|b| b.replace_one());
        bar.replace.connect_activate(move |_| f());
        let f = with(|b| b.replace_one());
        one.connect_clicked(move |_| f());
        let f = with(|b| b.replace_all());
        all.connect_clicked(move |_| f());
        let f = with(|b| {
            let on = b.replace_btn.is_active();
            b.replace_row.set_visible(on);
            if on {
                b.replace.grab_focus();
            }
        });
        bar.replace_btn.connect_toggled(move |_| f());

        // Shift+Enter: previous match. Escape in the replace entry: close.
        for entry in [bar.find.upcast_ref::<gtk::Widget>(), bar.replace.upcast_ref()] {
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let w = Rc::downgrade(&bar);
            keys.connect_key_pressed(move |_, key, _, mods| {
                let Some(b) = w.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
                if enter && mods.contains(gdk::ModifierType::SHIFT_MASK) {
                    b.step(-1);
                } else if enter && mods.contains(gdk::ModifierType::CONTROL_MASK) {
                    b.replace_all();
                } else if key == gdk::Key::Escape {
                    b.close();
                } else {
                    return glib::Propagation::Proceed;
                }
                glib::Propagation::Stop
            });
            entry.add_controller(keys);
        }

        // Edits (typing, undo, another note loaded) re-run the search.
        let w = Rc::downgrade(&bar);
        bar.editor.buffer.connect_changed(move |_| {
            if let Some(b) = w.upgrade() {
                b.schedule_refresh();
            }
        });
        bar
    }

    pub fn is_open(&self) -> bool {
        self.widget.is_search_mode()
    }

    /// Open the bar (with the replace row if `replace`), seeded with the
    /// selected text when it is on one line.
    pub fn open(&self, replace: bool) {
        let b = &self.editor.buffer;
        if let Some((s, e)) = b.selection_bounds() {
            let sel = b.slice(&s, &e, true);
            if !sel.contains('\n') {
                self.find.set_text(&sel);
            }
            self.anchor.set(s.offset());
        } else {
            self.anchor.set(b.iter_at_mark(&b.get_insert()).offset());
        }
        self.widget.set_search_mode(true);
        if replace {
            self.replace_btn.set_active(true);
        }
        self.find.grab_focus();
        self.find.select_region(0, -1);
        self.research(true);
    }

    pub fn close(&self) {
        self.widget.set_search_mode(false);
        self.replace_btn.set_active(false);
        self.matches.borrow_mut().clear();
        self.current.set(-1);
        self.editor.view.set_matches(Vec::new(), -1);
        self.editor.view.grab_focus();
    }

    fn schedule_refresh(self: &Rc<Self>) {
        if !self.is_open() || self.refresh.borrow().is_some() {
            return;
        }
        let w: Weak<Self> = Rc::downgrade(self);
        let id = glib::idle_add_local_once(move || {
            if let Some(b) = w.upgrade() {
                b.refresh.borrow_mut().take();
                b.research(false);
            }
        });
        *self.refresh.borrow_mut() = Some(id);
    }

    fn cancel_refresh(&self) {
        // Safe: the callback takes the id out before it finishes, so a stored
        // id is always a live source.
        if let Some(id) = self.refresh.borrow_mut().take() {
            id.remove();
        }
    }

    /// Search again; the current match is the first at or after `anchor`.
    /// With `jump`, move the cursor to it and scroll it into view.
    fn research(&self, jump: bool) {
        let b = &self.editor.buffer;
        let needle = self.find.text();
        let mut found = Vec::new();
        if !needle.is_empty() {
            let text = b.slice(&b.start_iter(), &b.end_iter(), true);
            // Matches in frontmatter hidden behind the Properties panel
            // can't be shown, so leave them out.
            let fm = b.tag_table().lookup("fm-hide");
            found = find_all(&text, &needle, self.case_btn.is_active())
                .into_iter()
                .map(|(a, z)| (a as i32, z as i32))
                .filter(|&(a, _)| fm.as_ref().is_none_or(|t| !b.iter_at_offset(a).has_tag(t)))
                .collect();
        }
        let cur = if found.is_empty() {
            -1
        } else {
            let i = found.partition_point(|m| m.0 < self.anchor.get());
            if i == found.len() { 0 } else { i as i32 }
        };
        *self.matches.borrow_mut() = found;
        self.set_current(cur, jump);
    }

    fn set_current(&self, cur: i32, jump: bool) {
        let matches = self.matches.borrow();
        self.current.set(cur);
        let n = matches.len();
        self.count.set_label(&match (n, cur) {
            (0, _) if self.find.text().is_empty() => String::new(),
            (0, _) => "No results".into(),
            (n, c) if c >= 0 => format!("{} of {}", c + 1, n),
            (n, _) => format!("{n} found"),
        });
        if n == 0 && !self.find.text().is_empty() {
            self.find.add_css_class("error");
        } else {
            self.find.remove_css_class("error");
        }
        self.editor.view.set_matches(matches.clone(), cur);
        if jump && cur >= 0 {
            let (a, _) = matches[cur as usize];
            self.anchor.set(a);
            let b = &self.editor.buffer;
            b.place_cursor(&b.iter_at_offset(a));
            self.editor
                .view
                .scroll_to_mark(&b.get_insert(), 0.15, false, 0.0, 0.0);
        }
    }

    /// Go to the next (`dir` = 1) or previous (-1) match, wrapping round.
    fn step(&self, dir: i32) {
        let n = self.matches.borrow().len() as i32;
        if n == 0 {
            return;
        }
        let cur = self.current.get();
        let next = if cur < 0 { 0 } else { (cur + dir).rem_euclid(n) };
        self.set_current(next, true);
    }

    fn replace_one(&self) {
        // Re-search first so offsets match the text after any recent edit.
        self.research(false);
        let cur = self.current.get();
        if cur < 0 {
            return;
        }
        let (a, z) = self.matches.borrow()[cur as usize];
        let with = self.replace.text();
        let b = &self.editor.buffer;
        b.begin_user_action();
        b.delete(&mut b.iter_at_offset(a), &mut b.iter_at_offset(z));
        b.insert(&mut b.iter_at_offset(a), &with);
        b.end_user_action();
        self.cancel_refresh(); // searched again just below
        self.anchor.set(a + with.chars().count() as i32);
        self.research(true);
    }

    fn replace_all(&self) {
        self.research(false);
        let matches = self.matches.borrow().clone();
        if matches.is_empty() {
            return;
        }
        let with = self.replace.text();
        let b = &self.editor.buffer;
        // One undo step; back to front so earlier offsets stay valid.
        b.begin_user_action();
        for &(a, z) in matches.iter().rev() {
            b.delete(&mut b.iter_at_offset(a), &mut b.iter_at_offset(z));
            b.insert(&mut b.iter_at_offset(a), &with);
        }
        b.end_user_action();
        self.cancel_refresh(); // searched again just below
        self.research(false);
        self.count.set_label(&format!("Replaced {}", matches.len()));
        self.find.remove_css_class("error");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::subclass::prelude::ObjectSubclassIsExt;

    fn settle() {
        let ctx = glib::MainContext::default();
        while ctx.iteration(false) {}
    }

    fn text(ed: &Editor) -> String {
        let b = &ed.buffer;
        b.text(&b.start_iter(), &b.end_iter(), true).to_string()
    }

    #[test]
    fn find_step_replace_undo() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let ed = Editor::new();
            ed.buffer.set_text("cat one\nCat two\ncat three");
            settle();
            let bar = FindBar::new(ed.clone());
            bar.open(false);
            bar.find.set_text("cat");
            settle();
            assert_eq!(*bar.matches.borrow(), vec![(0, 3), (8, 11), (16, 19)]);
            assert_eq!(bar.current.get(), 0);
            assert_eq!(bar.count.label(), "1 of 3");
            assert_eq!(ed.view.imp().matches.borrow().len(), 3, "view gets highlights");

            bar.step(1);
            assert_eq!(bar.current.get(), 1);
            let cursor = ed.buffer.iter_at_mark(&ed.buffer.get_insert()).offset();
            assert_eq!(cursor, 8, "cursor moves to the match");
            bar.step(-1);
            bar.step(-1);
            assert_eq!(bar.current.get(), 2, "wraps round");

            bar.case_btn.set_active(true);
            settle();
            assert_eq!(bar.matches.borrow().len(), 2, "match case");
            bar.case_btn.set_active(false);
            settle();

            // Replace the current match, then all; each is one undo step.
            bar.set_current(1, true);
            bar.replace.set_text("dog");
            bar.replace_one();
            assert_eq!(text(&ed), "cat one\ndog two\ncat three");
            assert_eq!(bar.matches.borrow().len(), 2);
            bar.replace_all();
            settle();
            assert_eq!(text(&ed), "dog one\ndog two\ndog three");
            assert_eq!(bar.count.label(), "Replaced 2");
            ed.buffer.undo();
            settle();
            assert_eq!(text(&ed), "cat one\ndog two\ncat three");

            // Edits while open re-run the search.
            ed.buffer.insert(&mut ed.buffer.end_iter(), " cat");
            settle();
            assert_eq!(bar.matches.borrow().len(), 3);

            bar.close();
            assert!(ed.view.imp().matches.borrow().is_empty());
        });
    }
}
