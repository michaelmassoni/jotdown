//! Quick switcher (Ctrl+P): type to find a note by name, or by content.
//! Empty query lists recently modified notes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use adw::prelude::*;
use gtk::{gdk, glib, pango};
use jotdown_core::{search, vault};

const LIMIT: usize = 50;

struct State {
    root: PathBuf,
    notes: Vec<PathBuf>,
    recent: Vec<PathBuf>,
    contents: RefCell<HashMap<PathBuf, Option<String>>>,
    shown: RefCell<Vec<PathBuf>>,
}

pub fn show(parent: &impl IsA<gtk::Widget>, root: &Path, on_pick: impl Fn(PathBuf) + 'static) {
    let notes = vault::all_notes(root);
    let mut by_mtime: Vec<(SystemTime, PathBuf)> = notes
        .iter()
        .map(|p| {
            (
                std::fs::metadata(p)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH),
                p.clone(),
            )
        })
        .collect();
    by_mtime.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let state = Rc::new(State {
        root: root.to_path_buf(),
        recent: by_mtime.into_iter().take(LIMIT).map(|(_, p)| p).collect(),
        notes,
        contents: RefCell::new(HashMap::new()),
        shown: RefCell::new(Vec::new()),
    });

    let entry = gtk::SearchEntry::builder()
        .placeholder_text("Find a note…")
        .search_delay(20)
        .hexpand(true)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Browse)
        .css_classes(["navigation-sidebar"])
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.set_margin_top(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.set_margin_bottom(6);
    content.append(&entry);
    content.append(&scroller);

    let dialog = adw::Dialog::builder()
        .title("Open Note")
        .content_width(560)
        .content_height(460)
        .child(&content)
        .build();

    let on_pick = Rc::new(on_pick);
    let pick = {
        let dialog = dialog.clone();
        let state = state.clone();
        let on_pick = on_pick.clone();
        move |index: i32| {
            let path = state.shown.borrow().get(index.max(0) as usize).cloned();
            if let Some(p) = path {
                dialog.close();
                on_pick(p);
            }
        }
    };

    let refresh = {
        let list = list.clone();
        let state = state.clone();
        move |query: &str| {
            let hits: Vec<search::Hit> = if query.trim().is_empty() {
                state
                    .recent
                    .iter()
                    .map(|p| search::Hit {
                        path: p.clone(),
                        score: 0,
                        snippet: None,
                    })
                    .collect()
            } else {
                search::rank(
                    &state.root,
                    &state.notes,
                    query,
                    |p| {
                        state
                            .contents
                            .borrow_mut()
                            .entry(p.to_path_buf())
                            .or_insert_with(|| std::fs::read_to_string(p).ok())
                            .clone()
                    },
                    LIMIT,
                )
            };
            list.remove_all();
            for h in &hits {
                list.append(&row(&state.root, h));
            }
            *state.shown.borrow_mut() = hits.into_iter().map(|h| h.path).collect();
            if let Some(first) = list.row_at_index(0) {
                list.select_row(Some(&first));
            }
        }
    };
    refresh("");

    let r = refresh.clone();
    entry.connect_search_changed(move |e| r(&e.text()));
    let p = pick.clone();
    let l = list.clone();
    entry.connect_activate(move |_| p(l.selected_row().map_or(0, |r| r.index())));
    let p = pick.clone();
    list.connect_row_activated(move |_, row| p(row.index()));

    // Up/Down move the selection while typing.
    let keys = gtk::EventControllerKey::new();
    // Escape closes (the search entry would only clear its text).
    let d = dialog.clone();
    entry.connect_stop_search(move |_| {
        d.close();
    });
    let l = list.clone();
    let sc = scroller.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        let step = match key {
            gdk::Key::Down => 1,
            gdk::Key::Up => -1,
            _ => return glib::Propagation::Proceed,
        };
        let current = l.selected_row().map_or(-1, |r| r.index());
        if let Some(next) = l.row_at_index((current + step).max(0)) {
            l.select_row(Some(&next));
            // Scroll the row into view; focus stays in the entry.
            if let Some(b) = next.compute_bounds(&l) {
                let adj = sc.vadjustment();
                let (y, h) = (b.y() as f64, b.height() as f64);
                if y < adj.value() {
                    adj.set_value(y);
                } else if y + h > adj.value() + adj.page_size() {
                    adj.set_value(y + h - adj.page_size());
                }
            }
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);

    dialog.present(Some(parent));
    entry.grab_focus();
}

fn row(root: &Path, hit: &search::Hit) -> gtk::ListBoxRow {
    let name = gtk::Label::builder()
        .label(vault::display_name(&hit.path, false))
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    let detail = hit.snippet.clone().unwrap_or_else(|| {
        hit.path
            .parent()
            .and_then(|d| d.strip_prefix(root).ok())
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
    b.set_margin_top(4);
    b.set_margin_bottom(4);
    b.append(&name);
    if !detail.is_empty() {
        b.append(
            &gtk::Label::builder()
                .label(detail)
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
    }
    gtk::ListBoxRow::builder().child(&b).build()
}
