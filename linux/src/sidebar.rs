//! File tree sidebar: folders and `.md` notes of the vault, loaded lazily
//! per folder, updated in place when the watcher reports changes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use jotdown_core::vault;

#[derive(Debug, Clone)]
pub enum Action {
    Open(PathBuf),
    NewNote(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    Trash(PathBuf),
}

type ActionHandler = RefCell<Option<Box<dyn Fn(Action)>>>;

pub struct Sidebar {
    pub widget: gtk::ScrolledWindow,
    list: gtk::ListView,
    selection: gtk::SingleSelection,
    root: RefCell<Option<PathBuf>>,
    /// Live child stores per folder, so changes can be applied in place.
    stores: Rc<RefCell<HashMap<PathBuf, glib::WeakRef<gio::ListStore>>>>,
    on_action: ActionHandler,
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

fn make_store(dir: &Path) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    if let Ok(entries) = vault::list_dir(dir) {
        let items: Vec<gtk::StringObject> = entries
            .iter()
            .map(|e| gtk::StringObject::new(&e.path.to_string_lossy()))
            .collect();
        store.extend_from_slice(&items);
    }
    store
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

        let widget = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();

        let sb = Rc::new(Sidebar {
            widget,
            list,
            selection,
            root: RefCell::new(None),
            stores: Rc::new(RefCell::new(HashMap::new())),
            on_action: RefCell::new(None),
        });
        sb.setup_factory(&factory);
        sb.setup_actions();

        // Keyboard Enter (also fires on double-click, so folders are left to
        // the click handler and the expander arrow).
        let w = Rc::downgrade(&sb);
        sb.list.connect_activate(move |_, pos| {
            if let Some(sb) = w.upgrade()
                && let Some(row) = sb.selection.item(pos).and_downcast::<gtk::TreeListRow>()
                && !row.is_expandable()
            {
                sb.emit(Action::Open(row_path(&row)));
            }
        });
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
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.append(&icon);
            row.append(&label);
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
        });

        factory.connect_bind(|_, obj| {
            let li = obj.downcast_ref::<gtk::ListItem>().expect("ListItem");
            let Some(row) = li.item().and_downcast::<gtk::TreeListRow>() else {
                return;
            };
            let Some(expander) = li.child().and_downcast::<gtk::TreeExpander>() else {
                return;
            };
            expander.set_list_row(Some(&row));
            let path = row_path(&row);
            let is_dir = row.is_expandable();
            let rowbox = expander.child().expect("row box");
            let icon = rowbox
                .first_child()
                .and_downcast::<gtk::Image>()
                .expect("icon");
            let label = rowbox
                .last_child()
                .and_downcast::<gtk::Label>()
                .expect("label");
            label.set_label(&vault::display_name(&path, is_dir));
            if is_dir {
                icon.set_icon_name(Some("folder-symbolic"));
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
        add("rename", Action::Rename);
        add("trash", Action::Trash);
        self.list.insert_action_group("sidebar", Some(&group));
    }

    /// Show the folder at `root` (or nothing).
    pub fn set_root(&self, root: Option<&Path>) {
        *self.root.borrow_mut() = root.map(Path::to_path_buf);
        self.stores.borrow_mut().clear();
        let Some(root) = root else {
            self.selection.set_model(None::<&gio::ListModel>);
            return;
        };
        let top = make_store(root);
        self.stores
            .borrow_mut()
            .insert(root.to_path_buf(), top.downgrade());
        let stores = self.stores.clone();
        let tree = gtk::TreeListModel::new(top, false, false, move |obj| {
            let p = path_of(obj);
            if !p.is_dir() {
                return None;
            }
            let store = make_store(&p);
            stores.borrow_mut().insert(p, store.downgrade());
            Some(store.upcast())
        });
        self.selection.set_model(Some(&tree));
    }

    /// Re-read the folders containing `paths` and update their listings in
    /// place (keeps scroll position and expanded folders).
    pub fn paths_changed(&self, paths: &HashSet<PathBuf>) {
        let dirs: HashSet<PathBuf> = paths
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        for dir in dirs {
            let store = self.stores.borrow().get(&dir).and_then(|w| w.upgrade());
            if let Some(store) = store {
                sync_store(&store, &dir);
            }
        }
        self.stores
            .borrow_mut()
            .retain(|_, w| w.upgrade().is_some());
    }

    /// Highlight `path`, expanding its parent folders.
    pub fn select(&self, path: &Path) {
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
fn sync_store(store: &gio::ListStore, dir: &Path) {
    let wanted: Vec<PathBuf> = vault::list_dir(dir)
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
    // Insert new entries at their sorted position.
    for (i, p) in wanted.iter().enumerate() {
        let i = i as u32;
        let same = store.item(i).is_some_and(|o| &path_of(&o) == p);
        if !same {
            store.insert(i, &gtk::StringObject::new(&p.to_string_lossy()));
        }
    }
    // Anything past the wanted length is a leftover from reordering.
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
