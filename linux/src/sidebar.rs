//! File tree sidebar: folders and `.md` notes of the vault, loaded lazily
//! per folder, updated in place when the watcher reports changes.
//!
//! Also: a filter box (typing shows a flat list of matching notes), sorting
//! by name or last modified, dragging notes and folders onto folders to move
//! them, and keyboard navigation (Enter/Right open a folder, Left closes it or
//! goes to its parent, F2 renames, Delete moves to the trash).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use jotdown_core::search;
use jotdown_core::vault::{self, Sort};

#[derive(Debug, Clone)]
pub enum Action {
    Open(PathBuf),
    NewNote(PathBuf),
    NewFolder(PathBuf),
    NewTableView(PathBuf),
    Rename(PathBuf),
    Trash(PathBuf),
    /// Move a note or folder (first) into a folder (second).
    Move(PathBuf, PathBuf),
}

type ActionHandler = RefCell<Option<Box<dyn Fn(Action)>>>;

/// Most matches the filter lists.
const MAX_MATCHES: usize = 200;

/// Lower-cased note texts by path.
type Contents = Rc<HashMap<PathBuf, Rc<str>>>;

pub struct Sidebar {
    pub widget: gtk::Box,
    filter: gtk::SearchEntry,
    list: gtk::ListView,
    selection: gtk::SingleSelection,
    root: RefCell<Option<PathBuf>>,
    /// The folder tree (kept while a filter shows a flat list instead).
    tree: RefCell<Option<gtk::TreeListModel>>,
    /// Notes the filter searches (read when filtering starts).
    all_notes: RefCell<Option<Vec<PathBuf>>>,
    /// Lower-cased note texts for content and tag filtering, read on a
    /// worker thread when filtering starts.
    contents: RefCell<Option<Contents>>,
    contents_loading: Cell<bool>,
    /// Set while replacing the filter text, which empties it for a moment.
    replacing: Cell<bool>,
    sort: Rc<Cell<Sort>>,
    /// The open note, highlighted in the tree.
    current: RefCell<Option<PathBuf>>,
    /// Live child stores per folder, so changes can be applied in place.
    stores: Rc<RefCell<HashMap<PathBuf, glib::WeakRef<gio::ListStore>>>>,
    on_action: ActionHandler,
    this: RefCell<std::rc::Weak<Sidebar>>,
}

fn path_of(obj: &glib::Object) -> PathBuf {
    PathBuf::from(
        obj.downcast_ref::<gtk::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default(),
    )
}

fn row_path(row: &gtk::TreeListRow) -> PathBuf {
    row.item().map(|o| path_of(&o)).unwrap_or_default()
}

fn make_store(dir: &Path, sort: Sort) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    if let Ok(entries) = vault::list_dir_sorted(dir, sort) {
        let items: Vec<gtk::StringObject> = entries
            .iter()
            .map(|e| gtk::StringObject::new(&e.path.to_string_lossy()))
            .collect();
        store.extend_from_slice(&items);
    }
    store
}

/// Paths being dragged (from the sidebar or a file manager).
fn dropped_paths(value: &glib::Value) -> Vec<PathBuf> {
    value
        .get::<gdk::FileList>()
        .map(|l| l.files().iter().filter_map(|f| f.path()).collect())
        .unwrap_or_default()
}

impl Sidebar {
    pub fn new() -> Rc<Self> {
        let selection = gtk::SingleSelection::new(None::<gio::ListModel>);
        selection.set_autoselect(false);
        selection.set_can_unselect(true);

        let factory = gtk::SignalListItemFactory::new();
        let list = gtk::ListView::new(Some(selection.clone()), Some(factory.clone()));
        list.add_css_class("navigation-sidebar");
        list.set_tab_behavior(gtk::ListTabBehavior::Item);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        let filter = gtk::SearchEntry::builder()
            .placeholder_text("Filter notes")
            .margin_start(8)
            .margin_end(8)
            .margin_top(2)
            .margin_bottom(4)
            .build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&filter);
        widget.append(&scroller);

        let sb = Rc::new(Sidebar {
            widget,
            filter,
            list,
            selection,
            root: RefCell::new(None),
            tree: RefCell::new(None),
            all_notes: RefCell::new(None),
            contents: RefCell::new(None),
            contents_loading: Cell::new(false),
            replacing: Cell::new(false),
            sort: Rc::new(Cell::new(Sort::Name)),
            current: RefCell::new(None),
            stores: Rc::new(RefCell::new(HashMap::new())),
            on_action: RefCell::new(None),
            this: RefCell::new(std::rc::Weak::new()),
        });
        *sb.this.borrow_mut() = Rc::downgrade(&sb);
        sb.setup_factory(&factory);
        sb.setup_actions();
        sb.setup_filter();
        sb.setup_keys();

        // Keyboard Enter (also fires on double-click, so folders are left to
        // the click handler, the expander arrow and the key handler).
        let w = Rc::downgrade(&sb);
        sb.list.connect_activate(move |_, pos| {
            if let Some(sb) = w.upgrade()
                && let Some(row) = sb.selection.item(pos).and_downcast::<gtk::TreeListRow>()
                && !row.is_expandable()
            {
                sb.emit(Action::Open(row_path(&row)));
            }
        });

        // Dropping on empty space below the tree moves into the root.
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::MOVE);
        let w = Rc::downgrade(&sb);
        drop.connect_drop(move |_, value, _, _| {
            let Some(sb) = w.upgrade() else { return false };
            let Some(root) = sb.root.borrow().clone() else { return false };
            sb.drop_into(&dropped_paths(value), &root)
        });
        scroller.add_controller(drop);
        sb
    }

    pub fn connect_action(&self, f: impl Fn(Action) + 'static) {
        *self.on_action.borrow_mut() = Some(Box::new(f));
    }

    fn emit(&self, a: Action) {
        if let Some(f) = &*self.on_action.borrow() {
            f(a);
        }
    }

    fn activate_row(&self, row: &gtk::TreeListRow) {
        let path = row_path(row);
        if row.is_expandable() {
            row.set_expanded(!row.is_expanded());
        } else {
            self.emit(Action::Open(path));
        }
    }

    /// Move dropped `paths` (inside the vault) into folder `dest`.
    fn drop_into(&self, paths: &[PathBuf], dest: &Path) -> bool {
        let Some(root) = self.root.borrow().clone() else { return false };
        let mut any = false;
        for p in paths {
            if p.starts_with(&root) && p.parent() != Some(dest) && !dest.starts_with(p) {
                self.emit(Action::Move(p.clone(), dest.to_path_buf()));
                any = true;
            }
        }
        any
    }

    fn setup_factory(self: &Rc<Self>, factory: &gtk::SignalListItemFactory) {
        let w = Rc::downgrade(self);
        factory.connect_setup(move |_, obj| {
            let li = obj.downcast_ref::<gtk::ListItem>().expect("ListItem");
            let icon = gtk::Image::new();
            let label = gtk::Label::builder()
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            // The folder of a filter match.
            let hint = gtk::Label::builder()
                .css_classes(["dim-label", "caption"])
                .ellipsize(pango::EllipsizeMode::Start)
                .max_width_chars(18)
                .visible(false)
                .build();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.append(&icon);
            row.append(&label);
            row.append(&hint);
            let expander = gtk::TreeExpander::new();
            expander.set_child(Some(&row));
            expander.set_indent_for_icon(true);
            li.set_child(Some(&expander));

            // Left click: open note / toggle folder.
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let wl = li.downgrade();
            let ws = w.clone();
            click.connect_released(move |_, n, _, _| {
                let (Some(li), Some(sb)) = (wl.upgrade(), ws.upgrade()) else {
                    return;
                };
                if n == 1
                    && let Some(r) = li.item().and_downcast::<gtk::TreeListRow>()
                {
                    sb.selection.set_selected(li.position());
                    sb.activate_row(&r);
                }
            });
            row.add_controller(click);

            // Right click: context menu.
            let menu_click = gtk::GestureClick::new();
            menu_click.set_button(gdk::BUTTON_SECONDARY);
            let wl = li.downgrade();
            let we = expander.downgrade();
            menu_click.connect_pressed(move |g, _, x, y| {
                let (Some(li), Some(exp)) = (wl.upgrade(), we.upgrade()) else {
                    return;
                };
                let Some(r) = li.item().and_downcast::<gtk::TreeListRow>() else {
                    return;
                };
                g.set_state(gtk::EventSequenceState::Claimed);
                let p = row_path(&r);
                show_menu(&exp, &p, r.is_expandable(), x, y);
            });
            expander.add_controller(menu_click);

            // Drag a row to move it.
            let drag = gtk::DragSource::new();
            drag.set_actions(gdk::DragAction::MOVE);
            let wl = li.downgrade();
            drag.connect_prepare(move |src, _, _| {
                let li = wl.upgrade()?;
                let r = li.item().and_downcast::<gtk::TreeListRow>()?;
                let file = gio::File::for_path(row_path(&r));
                if let Some(child) = li.child() {
                    let icon = gtk::WidgetPaintable::new(Some(&child));
                    src.set_icon(Some(&icon), 0, 0);
                }
                Some(gdk::ContentProvider::for_value(&gdk::FileList::from_array(&[file]).to_value()))
            });
            expander.add_controller(drag);

            // Drop on a folder (or on a note: into that note's folder).
            let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::MOVE);
            let wl = li.downgrade();
            let ws = w.clone();
            drop.connect_drop(move |_, value, _, _| {
                let (Some(li), Some(sb)) = (wl.upgrade(), ws.upgrade()) else {
                    return false;
                };
                let Some(r) = li.item().and_downcast::<gtk::TreeListRow>() else {
                    return false;
                };
                let p = row_path(&r);
                let dest = if r.is_expandable() {
                    p
                } else {
                    p.parent().map(Path::to_path_buf).unwrap_or(p)
                };
                sb.drop_into(&dropped_paths(value), &dest)
            });
            expander.add_controller(drop);
        });

        let w = Rc::downgrade(self);
        factory.connect_bind(move |_, obj| {
            let li = obj.downcast_ref::<gtk::ListItem>().expect("ListItem");
            let Some(row) = li.item().and_downcast::<gtk::TreeListRow>() else {
                return;
            };
            let Some(expander) = li.child().and_downcast::<gtk::TreeExpander>() else {
                return;
            };
            expander.set_list_row(Some(&row));
            let path = row_path(&row);
            let is_dir = row.is_expandable() || path.is_dir();
            let rowbox = expander.child().expect("row box");
            let icon = rowbox.first_child().and_downcast::<gtk::Image>().expect("icon");
            let label = icon.next_sibling().and_downcast::<gtk::Label>().expect("label");
            let hint = rowbox.last_child().and_downcast::<gtk::Label>().expect("hint");
            label.set_label(&vault::display_name(&path, is_dir));
            // In a filter's flat list, show where each match lives.
            let folder = w.upgrade().filter(|sb| sb.filtering()).and_then(|sb| {
                let root = sb.root.borrow().clone()?;
                let rel = path.parent()?.strip_prefix(&root).ok()?.to_string_lossy().into_owned();
                (!rel.is_empty()).then_some(rel)
            });
            hint.set_visible(folder.is_some());
            hint.set_label(folder.as_deref().unwrap_or(""));
            if is_dir {
                icon.set_icon_name(Some("folder-symbolic"));
                icon.set_visible(true);
            } else if vault::is_base(&path) {
                icon.set_icon_name(Some("view-grid-symbolic"));
                icon.set_visible(true);
            } else if vault::is_conflict(&path) {
                icon.set_icon_name(Some("dialog-warning-symbolic"));
                icon.set_visible(true);
            } else {
                icon.set_visible(false);
            }
            if vault::is_conflict(&path) {
                rowbox.add_css_class("warning");
                rowbox.set_tooltip_text(Some("Sync conflict copy"));
            } else {
                rowbox.remove_css_class("warning");
                rowbox.set_tooltip_text(None);
            }
        });
    }

    fn setup_actions(self: &Rc<Self>) {
        let group = gio::SimpleActionGroup::new();
        let add = |name: &str, make: fn(PathBuf) -> Action| {
            let a = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let w = Rc::downgrade(self);
            a.connect_activate(move |_, v| {
                let (Some(sb), Some(p)) = (w.upgrade(), v.and_then(|v| v.get::<String>())) else {
                    return;
                };
                sb.emit(make(PathBuf::from(p)));
            });
            group.add_action(&a);
        };
        add("new-note", Action::NewNote);
        add("new-folder", Action::NewFolder);
        add("new-table-view", Action::NewTableView);
        add("rename", Action::Rename);
        add("trash", Action::Trash);
        self.list.insert_action_group("sidebar", Some(&group));
    }

    // ------------------------------------------------------------ filter ----

    fn filtering(&self) -> bool {
        !self.filter.text().trim().is_empty()
    }

    fn setup_filter(self: &Rc<Self>) {
        self.filter.set_search_delay(80);
        let w = Rc::downgrade(self);
        self.filter.connect_search_changed(move |_| {
            if let Some(sb) = w.upgrade() {
                sb.apply_filter();
            }
        });
        // Enter opens the best match; Down moves into the list; Escape clears.
        let w = Rc::downgrade(self);
        self.filter.connect_activate(move |_| {
            if let Some(sb) = w.upgrade()
                && sb.filtering()
                && let Some(row) = sb.selection.item(0).and_downcast::<gtk::TreeListRow>()
            {
                sb.emit(Action::Open(row_path(&row)));
            }
        });
        let w = Rc::downgrade(self);
        self.filter.connect_stop_search(move |e| {
            e.set_text("");
            if let Some(sb) = w.upgrade() {
                sb.list.grab_focus();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Down
                && let Some(sb) = w.upgrade()
                && sb.selection.n_items() > 0
            {
                sb.list.scroll_to(0, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT, None);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.filter.add_controller(keys);
    }

    /// Focus the filter box (Ctrl+Shift+F).
    pub fn focus_filter(&self) {
        self.filter.grab_focus();
    }

    /// Show notes matching the filter text (a flat list), or the tree.
    /// Names match at once; contents and `#tags` once the notes are read.
    fn apply_filter(&self) {
        let query = self.filter.text().trim().to_string();
        if query.is_empty() {
            if self.replacing.get() {
                return;
            }
            self.all_notes.borrow_mut().take();
            self.contents.borrow_mut().take();
            let tree = self.tree.borrow().clone();
            self.selection.set_model(tree.as_ref());
            let current = self.current.borrow().clone();
            if let Some(p) = current {
                self.select(&p);
            }
            return;
        }
        let Some(root) = self.root.borrow().clone() else { return };
        let mut notes = self.all_notes.borrow_mut();
        let notes = notes.get_or_insert_with(|| vault::all_notes(&root));
        let contents = self.contents.borrow().clone();
        if contents.is_none() {
            self.load_contents(notes.clone());
        }
        let hits = search::filter_notes(
            &root,
            notes,
            &query,
            |p| contents.as_ref().and_then(|c| c.get(p).cloned()),
            MAX_MATCHES,
        );
        let store = gio::ListStore::new::<gtk::StringObject>();
        let items: Vec<gtk::StringObject> = hits
            .iter()
            .map(|p| gtk::StringObject::new(&p.to_string_lossy()))
            .collect();
        store.extend_from_slice(&items);
        let flat = gtk::TreeListModel::new(store, false, false, |_| None);
        self.selection.set_model(Some(&flat));
        self.selection.set_selected(gtk::INVALID_LIST_POSITION);
    }

    /// Read every note's text (lower-cased) on a worker thread, then filter
    /// again with contents and tags.
    fn load_contents(&self, notes: Vec<PathBuf>) {
        if self.contents_loading.replace(true) {
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let texts: Vec<(PathBuf, String)> = notes
                .into_iter()
                .filter_map(|p| {
                    let t = std::fs::read_to_string(&p).ok()?.to_lowercase();
                    Some((p, t))
                })
                .collect();
            let _ = tx.send_blocking(texts);
        });
        let w = self.this.borrow().clone();
        glib::spawn_future_local(async move {
            let Ok(texts) = rx.recv().await else { return };
            let Some(sb) = w.upgrade() else { return };
            sb.contents_loading.set(false);
            if !sb.filtering() {
                return;
            }
            let map: HashMap<PathBuf, Rc<str>> = texts.into_iter().map(|(p, t)| (p, Rc::from(t))).collect();
            *sb.contents.borrow_mut() = Some(Rc::new(map));
            sb.apply_filter();
        });
    }

    /// Show notes with `tag` in the filter (a tag pill was clicked).
    pub fn search_tag(&self, tag: &str) {
        self.replacing.set(true);
        self.filter.set_text(&format!("#{}", tag.trim_start_matches('#')));
        self.replacing.set(false);
        self.filter.grab_focus();
        self.filter.set_position(-1);
    }

    // -------------------------------------------------------------- keys ----

    fn selected_row(&self) -> Option<gtk::TreeListRow> {
        self.selection.selected_item().and_downcast::<gtk::TreeListRow>()
    }

    fn setup_keys(self: &Rc<Self>) {
        let keys = gtk::EventControllerKey::new();
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(sb) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let Some(row) = sb.selected_row() else {
                return glib::Propagation::Proceed;
            };
            let path = row_path(&row);
            match key {
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space if row.is_expandable() => {
                    row.set_expanded(!row.is_expanded());
                }
                gdk::Key::Right if row.is_expandable() => {
                    if row.is_expanded() {
                        sb.move_selection(1);
                    } else {
                        row.set_expanded(true);
                    }
                }
                gdk::Key::Left => {
                    if row.is_expandable() && row.is_expanded() {
                        row.set_expanded(false);
                    } else if let Some(parent) = row.parent() {
                        sb.select_row(&parent);
                    }
                }
                gdk::Key::F2 => sb.emit(Action::Rename(path)),
                gdk::Key::Delete | gdk::Key::KP_Delete => sb.emit(Action::Trash(path)),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.list.add_controller(keys);
    }

    fn move_selection(&self, by: i32) {
        let n = self.selection.n_items() as i32;
        let i = self.selection.selected() as i32 + by;
        if (0..n).contains(&i) {
            self.list
                .scroll_to(i as u32, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT, None);
        }
    }

    fn select_row(&self, row: &gtk::TreeListRow) {
        let target = row_path(row);
        let Some(model) = self.selection.model() else { return };
        for i in 0..model.n_items() {
            if model
                .item(i)
                .and_downcast::<gtk::TreeListRow>()
                .is_some_and(|r| row_path(&r) == target)
            {
                self.list
                    .scroll_to(i, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT, None);
                return;
            }
        }
    }

    // ------------------------------------------------------------- model ----

    /// How notes are ordered within each folder.
    pub fn set_sort(&self, sort: Sort) {
        if self.sort.replace(sort) == sort {
            return;
        }
        // Folders stay in name order either way, so re-sorting the live
        // listings in place keeps expanded folders open.
        let stores: Vec<(PathBuf, gio::ListStore)> = self
            .stores
            .borrow()
            .iter()
            .filter_map(|(d, w)| w.upgrade().map(|s| (d.clone(), s)))
            .collect();
        for (dir, store) in stores {
            sync_store(&store, &dir, sort);
        }
        let current = self.current.borrow().clone();
        if let Some(p) = current {
            self.select(&p);
        }
    }

    /// Show the folder at `root` (or nothing).
    pub fn set_root(&self, root: Option<&Path>) {
        *self.root.borrow_mut() = root.map(Path::to_path_buf);
        self.stores.borrow_mut().clear();
        self.all_notes.borrow_mut().take();
        self.filter.set_text("");
        let Some(root) = root else {
            self.tree.borrow_mut().take();
            self.selection.set_model(None::<&gio::ListModel>);
            return;
        };
        let top = make_store(root, self.sort.get());
        self.stores
            .borrow_mut()
            .insert(root.to_path_buf(), top.downgrade());
        let stores = self.stores.clone();
        let sort = self.sort.clone();
        let tree = gtk::TreeListModel::new(top, false, false, move |obj| {
            let p = path_of(obj);
            if !p.is_dir() {
                return None;
            }
            let store = make_store(&p, sort.get());
            stores.borrow_mut().insert(p, store.downgrade());
            Some(store.upcast())
        });
        *self.tree.borrow_mut() = Some(tree.clone());
        self.selection.set_model(Some(&tree));
    }

    /// Re-read the folders containing `paths` and update their listings in
    /// place (keeps scroll position and expanded folders).
    pub fn paths_changed(&self, paths: &HashSet<PathBuf>) {
        // The filter's note list is out of date; re-run it.
        if self.all_notes.borrow_mut().take().is_some() && self.filtering() {
            self.apply_filter();
        }
        let dirs: HashSet<PathBuf> = paths
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        for dir in dirs {
            let store = self.stores.borrow().get(&dir).and_then(|w| w.upgrade());
            if let Some(store) = store {
                sync_store(&store, &dir, self.sort.get());
            }
        }
        self.stores
            .borrow_mut()
            .retain(|_, w| w.upgrade().is_some());
    }

    /// Highlight `path` (the open note), expanding its parent folders.
    pub fn select(&self, path: &Path) {
        *self.current.borrow_mut() = Some(path.to_path_buf());
        let Some(model) = self.selection.model() else {
            return;
        };
        let mut i = 0;
        while i < model.n_items() {
            let Some(row) = model.item(i).and_downcast::<gtk::TreeListRow>() else {
                break;
            };
            let p = row_path(&row);
            if p == path {
                self.selection.set_selected(i);
                self.list.scroll_to(i, gtk::ListScrollFlags::NONE, None);
                return;
            }
            if row.is_expandable() && path.starts_with(&p) {
                row.set_expanded(true);
            }
            i += 1;
        }
        self.selection.set_selected(gtk::INVALID_LIST_POSITION);
    }
}

/// Make `store` match the current listing of `dir` with minimal edits, so
/// the tree keeps existing rows (and their expanded state).
fn sync_store(store: &gio::ListStore, dir: &Path, sort: Sort) {
    let wanted: Vec<PathBuf> = vault::list_dir_sorted(dir, sort)
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.path)
        .collect();
    let wanted_set: HashSet<&PathBuf> = wanted.iter().collect();
    // Remove entries that are gone (backwards so indices stay valid).
    for i in (0..store.n_items()).rev() {
        if let Some(obj) = store.item(i)
            && !wanted_set.contains(&path_of(&obj))
        {
            store.remove(i);
        }
    }
    // Put each wanted entry in place, moving an existing row object rather
    // than creating a new one (a folder's row keeps its expanded state).
    for (i, p) in wanted.iter().enumerate() {
        let i = i as u32;
        if store.item(i).is_some_and(|o| &path_of(&o) == p) {
            continue;
        }
        let existing = (i + 1..store.n_items()).find(|&j| store.item(j).is_some_and(|o| &path_of(&o) == p));
        match existing {
            Some(j) => {
                let obj = store.item(j).expect("item");
                store.remove(j);
                store.insert(i, &obj);
            }
            None => store.insert(i, &gtk::StringObject::new(&p.to_string_lossy())),
        }
    }
    // Anything past the wanted length is a leftover.
    while store.n_items() > wanted.len() as u32 {
        store.remove(store.n_items() - 1);
    }
}

fn show_menu(anchor: &gtk::TreeExpander, path: &Path, is_dir: bool, x: f64, y: f64) {
    let target = path.to_string_lossy().to_variant();
    let menu = gio::Menu::new();
    let item = |label: &str, action: &str| {
        let it = gio::MenuItem::new(Some(label), None);
        it.set_action_and_target_value(Some(action), Some(&target));
        it
    };
    if is_dir {
        let section = gio::Menu::new();
        section.append_item(&item("New Note", "sidebar.new-note"));
        section.append_item(&item("New Folder", "sidebar.new-folder"));
        section.append_item(&item("New Table View…", "sidebar.new-table-view"));
        menu.append_section(None, &section);
    }
    let section = gio::Menu::new();
    section.append_item(&item("Rename…", "sidebar.rename"));
    section.append_item(&item("Move to Trash", "sidebar.trash"));
    menu.append_section(None, &section);

    let pop = gtk::PopoverMenu::from_model(Some(&menu));
    pop.set_parent(anchor);
    pop.set_has_arrow(false);
    pop.set_halign(gtk::Align::Start);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop.popup();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle() {
        let ctx = glib::MainContext::default();
        while ctx.iteration(false) {}
    }

    fn names(sb: &Sidebar) -> Vec<String> {
        let model = sb.selection.model().unwrap();
        (0..model.n_items())
            .filter_map(|i| model.item(i).and_downcast::<gtk::TreeListRow>())
            .map(|r| {
                let p = row_path(&r);
                vault::display_name(&p, p.is_dir())
            })
            .collect()
    }

    #[test]
    fn filter_sort_keys_and_drop() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let root = std::env::temp_dir().join(format!("jotdown-sidebar-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("Projects")).unwrap();
            let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
            for (n, aged) in [("Apple.md", true), ("Banana.md", false), ("Projects/Plan.md", false)] {
                let f = std::fs::File::create(root.join(n)).unwrap();
                if aged {
                    f.set_modified(old).unwrap();
                }
            }
            let sb = Sidebar::new();
            let moves = Rc::new(RefCell::new(Vec::new()));
            let m = moves.clone();
            sb.connect_action(move |a| {
                if let Action::Move(p, d) = a {
                    m.borrow_mut().push((p, d));
                }
            });
            sb.set_root(Some(&root));
            settle();
            assert_eq!(names(&sb), ["Projects", "Apple", "Banana"]);

            // Sort by last modified: newest note first, folders stay first.
            sb.set_sort(Sort::Modified);
            assert_eq!(names(&sb), ["Projects", "Banana", "Apple"]);
            sb.set_sort(Sort::Name);

            // Expanding the selected folder shows its notes in place. (The
            // Left/Right/Enter key handling itself isn't simulated here.)
            sb.selection.set_selected(0);
            let row = sb.selected_row().unwrap();
            row.set_expanded(true);
            assert_eq!(names(&sb), ["Projects", "Plan", "Apple", "Banana"]);
            row.set_expanded(false);

            // Filter: a flat list of matches, folder shown; clearing restores.
            std::fs::write(root.join("Banana.md"), "---\ntags: [fruit]\n---\nA yellow Pixel phone.").unwrap();
            sb.filter.set_text("pla");
            sb.apply_filter();
            assert_eq!(names(&sb), ["Plan"]);
            // Contents and #tags match once the notes have been read.
            sb.filter.set_text("pixel");
            sb.apply_filter();
            for _ in 0..100 {
                settle();
                if !names(&sb).is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(names(&sb), ["Banana"]);
            sb.search_tag("Fruit");
            sb.apply_filter();
            assert_eq!(names(&sb), ["Banana"]);
            sb.filter.set_text("");
            sb.apply_filter();
            assert_eq!(names(&sb), ["Projects", "Apple", "Banana"]);

            // Drop: inside-vault paths move; into their own folder or into
            // themselves they don't.
            assert!(sb.drop_into(&[root.join("Apple.md")], &root.join("Projects")));
            assert!(!sb.drop_into(&[root.join("Apple.md")], &root));
            assert!(!sb.drop_into(&[root.join("Projects")], &root.join("Projects")));
            assert!(!sb.drop_into(&[PathBuf::from("/elsewhere/x.md")], &root));
            assert_eq!(*moves.borrow(), [(root.join("Apple.md"), root.join("Projects"))]);
            let _ = std::fs::remove_dir_all(&root);
        });
    }
}
