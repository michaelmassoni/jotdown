//! Main window: sidebar (file tree) + editor, actions, vault watching,
//! and remembered state (last vault and note).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk::{gio, glib};
use jotdown_core::links::{self, Target};
use jotdown_core::vault;
use jotdown_core::frontmatter;

use crate::editor::{Editor, Status};
use crate::find::FindBar;

mod settings;
use crate::sidebar::{Action, Sidebar};
use crate::watch;

const DEFAULT_FONT_PT: f64 = 12.5;
/// Zoom range, in percent of the default size.
const MIN_ZOOM: i32 = 60;
const MAX_ZOOM: i32 = 250;

// ------------------------------------------------------------- config ----

struct Config {
    file: PathBuf,
    kf: glib::KeyFile,
    /// Debug runs (JOTDOWN_VAULT / JOTDOWN_FILE / screenshots) must not
    /// overwrite the user's remembered folder and note.
    read_only: bool,
}

impl Config {
    const GROUP: &'static str = "state";

    fn load() -> Self {
        let file = glib::user_config_dir().join("jotdown").join("state.ini");
        let kf = glib::KeyFile::new();
        let _ = kf.load_from_file(&file, glib::KeyFileFlags::NONE);
        let read_only = ["JOTDOWN_VAULT", "JOTDOWN_FILE", "JOTDOWN_SCREENSHOT", "JOTDOWN_EXIT_ON_READY"]
            .iter()
            .any(|v| std::env::var_os(v).is_some());
        Config { file, kf, read_only }
    }
    fn get(&self, key: &str) -> Option<String> {
        self.kf
            .string(Self::GROUP, key)
            .ok()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
    }
    fn set(&self, key: &str, value: Option<&str>) {
        // Re-read first: other windows (single-file ones) keep their own copy.
        if !self.read_only {
            let _ = self.kf.load_from_file(&self.file, glib::KeyFileFlags::NONE);
        }
        match value {
            Some(v) => self.kf.set_string(Self::GROUP, key, v),
            None => {
                let _ = self.kf.remove_key(Self::GROUP, key);
            }
        }
        if self.read_only {
            return;
        }
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = self.kf.save_to_file(&self.file);
    }
}

// ------------------------------------------------------------- window ----

pub struct Window {
    pub win: adw::ApplicationWindow,
    editor: Rc<Editor>,
    /// Obsidian Bases (`.base` files), shown instead of the editor.
    bases: Rc<crate::base_view::BaseView>,
    find: Rc<FindBar>,
    sidebar: Rc<Sidebar>,
    split: adw::OverlaySplitView,
    vault_title: adw::WindowTitle,
    title: adw::WindowTitle,
    stack: gtk::Stack,
    banner: adw::Banner,
    save_banner: adw::Banner,
    ro_banner: adw::Banner,
    toasts: adw::ToastOverlay,
    vault: RefCell<Option<PathBuf>>,
    watcher: RefCell<Option<notify::RecommendedWatcher>>,
    config: Config,
    /// Editor font size (pt), adjustable with Ctrl+plus/minus/0.
    font_size: std::cell::Cell<f64>,
    font_css: gtk::CssProvider,
    /// Zoom percentage in the menu, and the brief on-screen indicator.
    zoom_label: gtk::Label,
    zoom_osd: gtk::Label,
    /// Shared with the timeout so it can forget itself once it has fired
    /// (removing a finished source panics).
    zoom_osd_timer: Rc<RefCell<Option<glib::SourceId>>>,
    /// Debounces rebuilding the frontmatter completion index after changes.
    fm_index_timer: Rc<RefCell<Option<glib::SourceId>>>,
    /// The setup dialog while it is open.
    setup: RefCell<Option<Rc<crate::setup::Setup>>>,
    /// Notes and table views shown before, for Back (Alt+Left).
    back: RefCell<Vec<PathBuf>>,
    /// A single file opened from the command line or a file manager: no
    /// sidebar or notes folder, and nothing remembered as the last note.
    file_mode: bool,
}

impl Window {
    /// The main window, or with `file` a minimal window editing just that file.
    pub fn new(app: &adw::Application, started: Instant, file: Option<&Path>) -> Rc<Self> {
        let file_mode = file.is_some();
        let editor = Editor::new();
        let sidebar = Sidebar::new();

        // --- sidebar pane ---
        let vault_title = adw::WindowTitle::new("", "");
        let menu = gio::Menu::new();
        let zoom_item = gio::MenuItem::new(None, None);
        zoom_item.set_attribute_value("custom", Some(&"zoom".to_variant()));
        let zoom_section = gio::Menu::new();
        zoom_section.append_item(&zoom_item);
        menu.append_section(None, &zoom_section);
        let items = gio::Menu::new();
        if !file_mode {
            items.append(Some("Find Note…"), Some("win.quick-open"));
        items.append(Some("Open Folder…"), Some("win.open-vault"));
        items.append(Some("New Table View…"), Some("win.new-table-view"));
        items.append(Some("New Notes Folder…"), Some("win.new-vault"));
        }
        items.append(Some("Preferences"), Some("win.preferences"));
        items.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
        items.append(Some("Check Spelling"), Some("win.spellcheck"));
        items.append(Some("About Jotdown"), Some("win.about"));
        menu.append_section(None, &items);
        // Zoom row: − [percentage, click to reset] +
        let zoom_label = gtk::Label::new(Some("100%"));
        let zoom_btn = |icon: &str, action: &str, tip: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .action_name(action)
                .tooltip_text(tip)
                .css_classes(["flat", "circular"])
                .build()
        };
        let zoom_reset = gtk::Button::builder()
            .child(&zoom_label)
            .action_name("win.zoom-reset")
            .tooltip_text("Reset Zoom (Ctrl+0)")
            .css_classes(["flat", "zoom-level"])
            .hexpand(true)
            .build();
        let zoom_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        zoom_row.add_css_class("zoom-row");
        zoom_row.append(&zoom_btn("zoom-out-symbolic", "win.zoom-out", "Zoom Out (Ctrl+−)"));
        zoom_row.append(&zoom_reset);
        zoom_row.append(&zoom_btn("zoom-in-symbolic", "win.zoom-in", "Zoom In (Ctrl+plus)"));
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.add_child(&zoom_row, "zoom");
        let menu_btn = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .popover(&popover)
            .tooltip_text("Menu")
            .build();
        let new_note_btn = gtk::Button::builder()
            .icon_name("document-new-symbolic")
            .action_name("win.new-note")
            .tooltip_text("New Note (Ctrl+N)")
            .build();
        let new_folder_btn = gtk::Button::builder()
            .icon_name("folder-new-symbolic")
            .action_name("win.new-folder")
            .tooltip_text("New Folder")
            .build();
        let side_header = adw::HeaderBar::builder()
            .title_widget(&vault_title)
            .show_end_title_buttons(false)
            .build();
        // Sidebar toggle at the top left: in the sidebar header while the
        // sidebar shows, in the content header while it is hidden.
        let side_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Toggle Sidebar (F9)")
            .active(true)
            .build();
        side_header.pack_start(&side_toggle);
        side_header.pack_end(&new_folder_btn);
        side_header.pack_end(&new_note_btn);
        let sort_menu = gio::Menu::new();
        sort_menu.append(Some("Sort by Name"), Some("win.sort::name"));
        sort_menu.append(Some("Sort by Last Modified"), Some("win.sort::modified"));
        let sort_btn = gtk::MenuButton::builder()
            .icon_name("view-sort-descending-symbolic")
            .tooltip_text("Sort Notes")
            .menu_model(&sort_menu)
            .build();
        side_header.pack_end(&sort_btn);
        let side_view = adw::ToolbarView::new();
        side_view.add_top_bar(&side_header);
        side_view.set_content(Some(&sidebar.widget));

        // --- content pane ---
        let title = adw::WindowTitle::new("", "");
        let toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Toggle Sidebar (F9)")
            .active(true)
            .build();
        let content_header = adw::HeaderBar::builder().title_widget(&title).build();
        content_header.pack_start(&toggle);
        content_header.pack_start(
            &gtk::Button::builder()
                .icon_name("go-previous-symbolic")
                .action_name("win.go-back")
                .tooltip_text("Back (Alt+Left)")
                .build(),
        );
        content_header.pack_end(&menu_btn);
        let banner = adw::Banner::builder()
            .title("This note changed on disk. Reload to see the new version, or keep editing to overwrite it.")
            .button_label("Reload")
            .build();
        // Saving failed (stays until a save works), and read-only notes.
        let save_banner = adw::Banner::builder().button_label("Try Again").build();
        save_banner.add_css_class("error");
        let ro_banner = adw::Banner::builder()
            .title("Read-only: you don't have permission to change this note.")
            .build();

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&editor.view)
            .build();
        let open_btn = gtk::Button::builder()
            .label("Get Started")
            .action_name("win.setup")
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let welcome = adw::StatusPage::builder()
            .icon_name("folder-documents-symbolic")
            .title("Welcome to Jotdown")
            .description("Create a notes folder, or open one you already have.")
            .child(&open_btn)
            .build();
        let empty = adw::StatusPage::builder()
            .icon_name("document-edit-symbolic")
            .title("No Note Open")
            .description("Choose a note in the sidebar, or press Ctrl+N for a new one.")
            .build();
        let stack = gtk::Stack::new();
        stack.add_named(&welcome, Some("welcome"));
        stack.add_named(&empty, Some("empty"));
        // Zoom indicator floating over the editor.
        let zoom_osd = gtk::Label::builder()
            .css_classes(["osd", "zoom-osd"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_top(12)
            .margin_end(16)
            .can_target(false)
            .visible(false)
            .build();
        let editor_overlay = gtk::Overlay::builder().child(&scroller).build();
        editor_overlay.add_overlay(&zoom_osd);
        let find = FindBar::new(editor.clone());
        let editor_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        editor_page.append(&find.widget);
        editor_page.append(&editor_overlay);
        editor_overlay.set_vexpand(true);
        stack.add_named(&editor_page, Some("editor"));
        let bases = crate::base_view::BaseView::new();
        stack.add_named(&bases.widget, Some("base"));

        let content_view = adw::ToolbarView::new();
        content_view.add_top_bar(&content_header);
        content_view.add_top_bar(&banner);
        content_view.add_top_bar(&save_banner);
        content_view.add_top_bar(&ro_banner);
        content_view.set_content(Some(&stack));

        let split = adw::OverlaySplitView::builder()
            .sidebar(&side_view)
            .content(&content_view)
            .min_sidebar_width(200.0)
            .max_sidebar_width(300.0)
            .build();
        split
            .bind_property("show-sidebar", &toggle, "active")
            .bidirectional()
            .sync_create()
            .build();
        split
            .bind_property("show-sidebar", &side_toggle, "active")
            .bidirectional()
            .sync_create()
            .build();
        if file_mode {
            split.set_show_sidebar(false);
            toggle.set_visible(false);
            empty.set_title("File Not Open");
            empty.set_description(None);
        } else {
            // The content header toggle only shows while the sidebar is hidden.
            split
                .bind_property("show-sidebar", &toggle, "visible")
                .invert_boolean()
                .sync_create()
                .build();
        }

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&split));

        let win = adw::ApplicationWindow::builder()
            .application(app)
            .title("Jotdown")
            .default_width(if file_mode { 800 } else { 1100 })
            .default_height(760)
            .content(&toasts)
            .build();
        let bp = adw::Breakpoint::new(
            adw::BreakpointCondition::parse("max-width: 600sp").expect("condition"),
        );
        bp.add_setter(&split, "collapsed", Some(&true.to_value()));
        win.add_breakpoint(bp);

        let w = Rc::new(Window {
            win,
            editor,
            bases,
            find,
            sidebar,
            split,
            vault_title,
            title,
            stack,
            banner,
            save_banner,
            ro_banner,
            toasts,
            vault: RefCell::new(None),
            watcher: RefCell::new(None),
            config: Config::load(),
            font_size: std::cell::Cell::new(DEFAULT_FONT_PT),
            font_css: gtk::CssProvider::new(),
            zoom_label,
            zoom_osd,
            zoom_osd_timer: Rc::default(),
            fm_index_timer: Rc::default(),
            setup: RefCell::new(None),
            back: RefCell::default(),
            file_mode,
        });
        gtk::style_context_add_provider_for_display(
            &WidgetExt::display(&w.win),
            &w.font_css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        let size = w
            .config
            .get("font_size")
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_FONT_PT);
        w.connect(started); // actions exist before set_font_size updates them
        w.set_font_size(size);
        label_icon_buttons(w.win.upcast_ref());
        match file {
            Some(f) => w.open_file(f),
            None => w.restore(),
        }
        w
    }

    /// Single-file mode: watch the file's folder (not recursively) and open it.
    fn open_file(self: &Rc<Self>, path: &Path) {
        for name in [
            "new-note", "new-folder", "new-table-view", "quick-open", "open-vault", "new-vault", "setup",
            "toggle-sidebar", "filter-notes", "sort",
        ] {
            if let Some(a) = self.win.lookup_action(name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(false);
            }
        }
        self.open(path);
        if self.editor.path().is_none() {
            self.stack.set_visible_child_name("empty");
        }
    }

    /// Single-file mode: watch the open file's folder, not recursively.
    fn watch_file_dir(self: &Rc<Self>, path: &Path) {
        if let Some(dir) = path.parent() {
            let wk = Rc::downgrade(self);
            let watcher = watch::watch(dir, false, move |paths| {
                let Some(w) = wk.upgrade() else { return };
                if let Some(open) = w.editor.path()
                    && paths.contains(&open)
                {
                    if open.exists() {
                        w.editor.disk_changed(&open);
                    } else {
                        w.open_note_vanished();
                    }
                }
            });
            *self.watcher.borrow_mut() = watcher.ok();
        }
    }

    fn connect(self: &Rc<Self>, started: Instant) {
        // Sidebar actions.
        let wk = Rc::downgrade(self);
        self.sidebar.connect_action(move |a| {
            if let Some(w) = wk.upgrade() {
                w.sidebar_action(a);
            }
        });

        // Editor status.
        let wk = Rc::downgrade(self);
        self.editor.connect_status(move |s| {
            let Some(w) = wk.upgrade() else { return };
            match s {
                Status::Error(e) => {
                    w.title.set_subtitle("Not saved");
                    let name = w
                        .editor
                        .path()
                        .map(|p| vault::display_name(&p, false))
                        .unwrap_or_default();
                    w.save_banner.set_title(&format!(
                        "Couldn't save “{name}”: {e}. Your changes are still here."
                    ));
                    w.save_banner.set_revealed(true);
                }
                Status::Message(m) => w.toast(m),
                Status::Saved => {
                    w.save_banner.set_revealed(false);
                    w.update_title();
                }
                _ => w.update_title(),
            }
        });
        let wk = Rc::downgrade(self);
        self.save_banner.connect_button_clicked(move |_| {
            if let Some(w) = wk.upgrade() {
                w.editor.flush();
            }
        });
        let wl = Rc::downgrade(self);
        self.editor.connect_note_list(move || {
            let root = wl.upgrade()?.vault()?;
            let notes = vault::all_notes(&root);
            Some((root, notes))
        });
        let wl = Rc::downgrade(self);
        self.bases.connect_open(move |p| {
            if let Some(w) = wl.upgrade() {
                w.open(p);
            }
        });
        let wl = Rc::downgrade(self);
        self.editor.connect_tag(move |tag| {
            if let Some(w) = wl.upgrade()
                && !w.file_mode
            {
                w.split.set_show_sidebar(true);
                w.sidebar.search_tag(tag);
            }
        });
        let wl = Rc::downgrade(self);
        self.editor.connect_link(move |link| {
            if let Some(w) = wl.upgrade() {
                w.follow_link(link.clone());
            }
        });
        let wk = Rc::downgrade(self);
        self.editor.connect_conflict(move || {
            if let Some(w) = wk.upgrade() {
                w.banner.set_revealed(true);
            }
        });
        let wk = Rc::downgrade(self);
        self.banner.connect_button_clicked(move |b| {
            b.set_revealed(false);
            if let Some(w) = wk.upgrade() {
                w.editor.reload();
            }
        });

        // Save when the window loses focus or closes.
        let wk = Rc::downgrade(self);
        self.win.connect_is_active_notify(move |win| {
            if !win.is_active()
                && let Some(w) = wk.upgrade()
            {
                w.editor.flush();
            }
        });
        let wk = Rc::downgrade(self);
        self.win.connect_close_request(move |_| {
            if let Some(w) = wk.upgrade() {
                w.editor.flush();
            }
            glib::Propagation::Proceed
        });

        // Actions.
        let action = |name: &str, f: fn(&Rc<Window>)| {
            let a = gio::SimpleAction::new(name, None);
            let wk = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(w) = wk.upgrade() {
                    f(&w);
                }
            });
            self.win.add_action(&a);
        };
        action("new-note", |w| {
            if let Some(root) = w.vault() {
                w.new_note_in(&w.new_note_dir(&root));
            }
        });
        action("new-folder", |w| {
            if let Some(root) = w.vault() {
                w.new_folder_in(&root);
            }
        });
        action("new-table-view", |w| {
            if let Some(root) = w.vault() {
                w.new_table_view_in(&root);
            }
        });
        action("open-vault", |w| w.show_setup(crate::setup::Start::Open));
        action("new-vault", |w| w.show_setup(crate::setup::Start::Create));
        action("setup", |w| w.show_setup(crate::setup::Start::Home));
        action("toggle-sidebar", |w| {
            w.split.set_show_sidebar(!w.split.shows_sidebar())
        });
        action("shortcuts", |w| w.show_shortcuts());
        action("about", |w| w.show_about());
        action("preferences", |w| w.show_preferences());
        action("quick-open", |w| w.quick_open());
        action("find", |w| w.open_find(false));
        action("find-replace", |w| w.open_find(true));
        action("go-back", |w| w.go_back());
        self.update_back();
        action("filter-notes", |w| {
            w.split.set_show_sidebar(true);
            w.sidebar.focus_filter();
        });

        // Sidebar sort order (remembered).
        let sort = self.config.get("sort").unwrap_or_else(|| "name".into());
        let sort_action = gio::SimpleAction::new_stateful(
            "sort",
            Some(glib::VariantTy::STRING),
            &sort.to_variant(),
        );
        let wk = Rc::downgrade(self);
        sort_action.connect_activate(move |a, v| {
            let (Some(w), Some(v)) = (wk.upgrade(), v) else { return };
            a.set_state(v);
            let by = v.get::<String>().unwrap_or_default();
            w.sidebar.set_sort(if by == "modified" {
                vault::Sort::Modified
            } else {
                vault::Sort::Name
            });
            w.config.set("sort", (by == "modified").then_some("modified"));
        });
        self.win.add_action(&sort_action);
        if sort == "modified" {
            self.sidebar.set_sort(vault::Sort::Modified);
        }
        action("zoom-in", |w| w.zoom_step(1));
        action("zoom-out", |w| w.zoom_step(-1));
        action("zoom-reset", |w| w.zoom_to(100));

        // Check Spelling (remembered; on by default). The dictionary loads in
        // the background.
        let spell_on = self.config.get("spellcheck").as_deref() != Some("off");
        let spell = gio::SimpleAction::new_stateful("spellcheck", None, &spell_on.to_variant());
        let wk = Rc::downgrade(self);
        spell.connect_activate(move |a, _| {
            let on = !a.state().and_then(|s| s.get::<bool>()).unwrap_or(true);
            a.set_state(&on.to_variant());
            if let Some(w) = wk.upgrade() {
                w.editor.set_spellcheck(on);
                w.config.set("spellcheck", Some(if on { "on" } else { "off" }));
            }
        });
        self.win.add_action(&spell);
        self.apply_settings();
        self.editor.set_spellcheck(spell_on);

        // Startup timing (first frame drawn), for performance tracking.
        let frames = std::cell::Cell::new(0);
        self.win.add_tick_callback(move |_, _| {
            frames.set(frames.get() + 1);
            if frames.get() < 2 {
                return glib::ControlFlow::Continue;
            }
            eprintln!("[jotdown] ready in {} ms", started.elapsed().as_millis());
            if std::env::var_os("JOTDOWN_EXIT_ON_READY").is_some() {
                std::process::exit(0);
            }
            glib::ControlFlow::Break
        });

        // Debug: JOTDOWN_SCREENSHOT=out.png renders the window to a PNG
        // after it settles, then quits (for checking the UI headlessly).
        // Debug: JOTDOWN_DEBUG_ACTION=quick-open (etc.) runs a window action
        // shortly after startup (after the debug typing/selection below),
        // e.g. to screenshot a dialog.
        if let Ok(name) = std::env::var("JOTDOWN_DEBUG_ACTION") {
            let win = self.win.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                let _ = WidgetExt::activate_action(&win, &format!("win.{name}"), None);
            });
        }

        // Debug: JOTDOWN_DEBUG_TYPE=text types at the end of the note;
        // JOTDOWN_DEBUG_SELECT=word selects a word.
        let dbg_type = std::env::var("JOTDOWN_DEBUG_TYPE").ok();
        let dbg_select = std::env::var("JOTDOWN_DEBUG_SELECT").ok();
        if dbg_type.is_some() || dbg_select.is_some() {
            let ed = self.editor.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                ed.view.grab_focus();
                ed.debug_input(dbg_type.as_deref(), dbg_select.as_deref());
            });
        }
        // Debug: JOTDOWN_DEBUG_TABLE=cell|menu opens the table cell editor or
        // the row/column menu on the first table.
        if let Ok(what) = std::env::var("JOTDOWN_DEBUG_TABLE") {
            let ed = self.editor.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                ed.debug_table(&what);
            });
        }

        if let Some(out) = std::env::var_os("JOTDOWN_SCREENSHOT") {
            let win = self.win.clone();
            let editor = self.editor.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
                if let Err(e) = render_png(&win, Path::new(&out)) {
                    eprintln!("[jotdown] screenshot failed: {e}");
                }
                let ed_pops = editor.open_popovers();
                for (i, p) in ed_pops.iter().enumerate() {
                    let path = format!("{}.popover{i}.png", Path::new(&out).display());
                    if let Err(e) = render_png(p, Path::new(&path)) {
                        eprintln!("[jotdown] popover screenshot failed: {e}");
                    }
                }
                std::process::exit(0);
            });
        }
    }

    fn restore(self: &Rc<Self>) {
        let vault = std::env::var("JOTDOWN_VAULT")
            .ok()
            .or_else(|| self.config.get("vault"));
        match vault.map(PathBuf::from).filter(|p| p.is_dir()) {
            Some(v) => self.set_vault(&v),
            None => {
                self.stack.set_visible_child_name("welcome");
                self.set_vault_actions_enabled(false);
                // First launch (or the folder is gone): open setup.
                let wk = Rc::downgrade(self);
                glib::idle_add_local_once(move || {
                    if let Some(w) = wk.upgrade() {
                        w.show_setup(crate::setup::Start::Home);
                    }
                });
            }
        }
        let note = std::env::var("JOTDOWN_FILE")
            .ok()
            .or_else(|| self.config.get("last_note"));
        if let (Some(note), Some(root)) = (note.map(PathBuf::from), self.vault())
            && note.starts_with(&root)
            && note.is_file()
        {
            self.open(&note);
        }
    }

    fn vault(&self) -> Option<PathBuf> {
        self.vault.borrow().clone()
    }

    fn toast(&self, msg: &str) {
        self.toasts.add_toast(adw::Toast::new(msg));
    }

    // -------------------------------------------------------------- vault ----

    fn set_vault(self: &Rc<Self>, root: &Path) {
        self.editor.close();
        self.banner.set_revealed(false);
        *self.vault.borrow_mut() = Some(root.to_path_buf());
        self.back.borrow_mut().clear();
        self.update_back();
        self.editor.set_vault(Some(root));
        self.config.set("vault", Some(&root.to_string_lossy()));
        self.set_vault_actions_enabled(true);
        self.vault_title.set_title(
            &root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        self.sidebar.set_root(Some(root));
        self.schedule_fm_index(0);
        self.stack.set_visible_child_name("empty");
        self.update_title();

        let wk = Rc::downgrade(self);
        let watcher = watch::watch(root, true, move |paths| {
            let Some(w) = wk.upgrade() else { return };
            w.sidebar.paths_changed(&paths);
            if w.bases.path().is_some() && paths.iter().any(|p| vault::is_note(p) || vault::is_base(p)) {
                w.bases.refresh_later();
            }
            if paths.iter().any(|p| p.extension().is_some_and(|e| e == "md")) {
                w.schedule_fm_index(5);
            }
            if let Some(open) = w.editor.path()
                && paths.contains(&open)
            {
                if open.exists() {
                    w.editor.disk_changed(&open);
                } else {
                    w.open_note_vanished();
                }
            }
        });
        match watcher {
            Ok(wt) => *self.watcher.borrow_mut() = Some(wt),
            Err(e) => {
                *self.watcher.borrow_mut() = None;
                self.toast(&format!("Not watching for changes: {e}"));
            }
        }
    }


    /// Rebuild the frontmatter completion index (keys and values used in
    /// the vault) on a worker thread, `delay_s` seconds from now. Repeated
    /// calls within the delay restart it.
    fn schedule_fm_index(self: &Rc<Self>, delay_s: u32) {
        if let Some(id) = self.fm_index_timer.take() {
            id.remove();
        }
        let slot = self.fm_index_timer.clone();
        let wk = Rc::downgrade(self);
        let id = glib::timeout_add_seconds_local_once(delay_s, move || {
            slot.take();
            let Some(w) = wk.upgrade() else { return };
            let Some(root) = w.vault() else { return };
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let mut ix = frontmatter::Index::default();
                for note in vault::all_notes(&root) {
                    if let Ok(text) = vault::read(&note) {
                        ix.add_note(&text);
                    }
                }
                let _ = tx.send_blocking(ix);
            });
            glib::spawn_future_local(async move {
                if let (Ok(ix), Some(w)) = (rx.recv().await, wk.upgrade()) {
                    w.editor.set_frontmatter_index(Rc::new(ix));
                }
            });
        });
        *self.fm_index_timer.borrow_mut() = Some(id);
    }
    /// Actions that need an open folder.
    fn set_vault_actions_enabled(&self, on: bool) {
        for name in ["new-note", "new-folder", "new-table-view", "quick-open"] {
            if let Some(a) = self
                .win
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                a.set_enabled(on);
            }
        }
    }

    /// The setup dialog: create a notes folder or open one (detecting
    /// Obsidian and other sources), starting at `start`.
    fn show_setup(self: &Rc<Self>, start: crate::setup::Start) {
        let wk = Rc::downgrade(self);
        let setup = crate::setup::Setup::new(move |out| {
            if let Some(w) = wk.upgrade() {
                w.setup_done(out);
            }
        });
        let wk = Rc::downgrade(self);
        setup.dialog.connect_closed(move |_| {
            if let Some(w) = wk.upgrade() {
                w.setup.borrow_mut().take();
            }
        });
        setup.present(&self.win, start);
        *self.setup.borrow_mut() = Some(setup);
    }

    fn setup_done(self: &Rc<Self>, out: crate::setup::Outcome) {
        if let Some(s) = out.obsidian {
            // Same keys and values as Preferences' "New notes" setting.
            if let Some(place) = s.new_notes.as_deref() {
                self.config.set("new_notes", Some(place));
            }
            if let Some(folder) = s.new_notes_folder.as_deref() {
                self.config.set("new_notes_folder", Some(folder));
            }
            // Obsidian's (or the guessed) folders for images and templates.
            if let Some(a) = s.attachments.as_deref() {
                self.config.set("attachments", Some(a));
                self.editor.set_attachments_folder(Some(a.to_string()));
            }
            if let Some(t) = s.templates_folder.as_deref() {
                self.config.set("templates", Some(t));
                self.editor.set_templates_folder(Some(t.to_string()));
            }
        }
        self.set_vault(&out.folder);
        if let Some(note) = out.open {
            self.open(&note);
        }
    }

    // -------------------------------------------------------------- notes ----

    /// Show a note or table view, remembering the one shown before for Back.
    fn open(self: &Rc<Self>, path: &Path) {
        if let Some(cur) = self.editor.path().or_else(|| self.bases.path())
            && cur != path
            && !self.file_mode
        {
            let mut back = self.back.borrow_mut();
            back.retain(|p| p != &cur);
            back.push(cur);
            if back.len() > 100 {
                back.remove(0);
            }
        }
        self.show(path);
        self.update_back();
    }

    /// Back is usable while there is somewhere to go back to.
    fn update_back(&self) {
        if let Some(a) = self.win.lookup_action("go-back").and_downcast::<gio::SimpleAction>() {
            a.set_enabled(self.back.borrow().iter().any(|p| p.is_file()));
        }
    }

    fn show(self: &Rc<Self>, path: &Path) {
        if vault::is_base(path) && !self.file_mode {
            return self.open_base(path);
        }
        self.bases.close();
        if self.editor.path().as_deref() == Some(path) {
            self.collapse_if_narrow();
            return;
        }
        match self.editor.open(path) {
            Ok(()) => {
                self.banner.set_revealed(false);
                self.save_banner.set_revealed(false);
                self.ro_banner.set_revealed(self.editor.is_read_only());
                self.stack.set_visible_child_name("editor");
                if self.file_mode {
                    self.watch_file_dir(path);
                } else {
                    self.config.set("last_note", Some(&path.to_string_lossy()));
                }
                self.sidebar.select(path);
                self.update_title();
                self.collapse_if_narrow();
                self.editor.view.grab_focus();
            }
            Err(e) => self.toast(&format!(
                "Can't open “{}”: {}",
                vault::display_name(path, false),
                crate::editor::describe_io_error(&e)
            )),
        }
    }

    /// Show an Obsidian Bases file in place of the editor.
    fn open_base(self: &Rc<Self>, path: &Path) {
        let Some(root) = self.vault() else { return };
        self.editor.close();
        match self.bases.open(path, &root) {
            Ok(()) => {
                self.banner.set_revealed(false);
                self.save_banner.set_revealed(false);
                self.ro_banner.set_revealed(false);
                self.stack.set_visible_child_name("base");
                self.config.set("last_note", Some(&path.to_string_lossy()));
                self.sidebar.select(path);
                self.update_title();
                self.collapse_if_narrow();
            }
            Err(e) => self.toast(&format!(
                "Can't open “{}”: {}",
                vault::display_name(path, false),
                crate::editor::describe_io_error(&e)
            )),
        }
    }

    fn collapse_if_narrow(&self) {
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }

    fn close_note(self: &Rc<Self>) {
        self.editor.close();
        self.bases.close();
        self.banner.set_revealed(false);
        self.save_banner.set_revealed(false);
        self.ro_banner.set_revealed(false);
        if !self.file_mode {
            self.config.set("last_note", None);
        }
        self.stack.set_visible_child_name("empty");
        self.update_title();
    }

    fn open_note_vanished(self: &Rc<Self>) {
        self.close_note();
        self.toast("The open note was moved or deleted outside jotdown");
    }

    fn update_title(&self) {
        match self.editor.path().or_else(|| self.bases.path()) {
            Some(p) => {
                self.title.set_title(&vault::display_name(&p, false));
                let folder = if self.file_mode {
                    p.parent().map(home_relative).unwrap_or_default()
                } else {
                    self.vault()
                        .and_then(|root| {
                            p.parent()?
                                .strip_prefix(root)
                                .ok()
                                .map(|r| r.to_string_lossy().into_owned())
                        })
                        .unwrap_or_default()
                };
                self.title.set_subtitle(&folder);
                self.win.set_title(Some(&format!(
                    "{} – Jotdown",
                    vault::display_name(&p, false)
                )));
            }
            None => {
                self.title.set_title("");
                self.title.set_subtitle("");
                self.win.set_title(Some("Jotdown"));
            }
        }
    }

    fn new_note_in(self: &Rc<Self>, dir: &Path) {
        match vault::create_note(dir, "Untitled") {
            Ok(p) => {
                self.sidebar.paths_changed(&[p.clone()].into());
                self.open(&p);
            }
            Err(e) => self.toast(&format!("Could not create note: {}", crate::editor::describe_io_error(&e))),
        }
    }

    fn new_folder_in(self: &Rc<Self>, dir: &Path) {
        let dir = dir.to_path_buf();
        let wk = Rc::downgrade(self);
        prompt(&self.win, "New Folder", "", "Create", move |name| {
            let Some(w) = wk.upgrade() else { return };
            match vault::create_dir(&dir, &name) {
                Ok(p) => w.sidebar.paths_changed(&[p].into()),
                Err(e) => w.toast(&format!("Could not create folder: {}", crate::editor::describe_io_error(&e))),
            }
        });
    }

    /// Ask for a tag and a name, then make a table of the notes with that
    /// tag (a `.base` file in `dir`) and open it.
    fn new_table_view_in(self: &Rc<Self>, dir: &Path) {
        let Some(root) = self.vault() else { return };
        let dir = dir.to_path_buf();
        let wk = Rc::downgrade(self);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(jotdown_core::bases::load_rows(&root));
        });
        glib::spawn_future_local(async move {
            let (Ok(rows), Some(w)) = (rx.recv().await, wk.upgrade()) else { return };
            w.table_view_dialog(dir, rows);
        });
    }

    fn table_view_dialog(self: &Rc<Self>, dir: PathBuf, rows: Vec<jotdown_core::bases::Row>) {
        use jotdown_core::bases::{TableView, humanise, tag_counts};
        let tags = tag_counts(&rows);
        if tags.is_empty() {
            self.toast("No notes have tags yet. Tag some notes, for example #vehicle, then make a table of them.");
            return;
        }
        let labels: Vec<String> = tags.iter().map(|(t, n)| format!("#{t} ({n})")).collect();
        let tag = gtk::DropDown::from_strings(&labels.iter().map(String::as_str).collect::<Vec<_>>());
        tag.set_enable_search(true);
        tag.set_expression(Some(gtk::PropertyExpression::new(
            gtk::StringObject::static_type(),
            None::<gtk::Expression>,
            "string",
        )));
        // Start on the tag with the most notes.
        let most = tags.iter().enumerate().max_by_key(|(_, (_, n))| *n).map_or(0, |(i, _)| i);
        tag.set_selected(most as u32);
        let name = gtk::Entry::builder().text(humanise(&tags[most].0)).activates_default(true).build();
        // The name follows the tag until it is typed in.
        let typed = Rc::new(std::cell::Cell::new(false));
        let auto = Rc::new(std::cell::Cell::new(false));
        {
            let (typed, auto) = (typed.clone(), auto.clone());
            name.connect_changed(move |_| {
                if !auto.get() {
                    typed.set(true);
                }
            });
        }
        {
            let (name, tags) = (name.clone(), tags.clone());
            tag.connect_selected_notify(move |d| {
                if let (false, Some((t, _))) = (typed.get(), tags.get(d.selected() as usize)) {
                    auto.set(true);
                    name.set_text(&humanise(t.rsplit('/').next().unwrap_or(t)));
                    auto.set(false);
                }
            });
        }
        let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let line = |label: &str, w: &gtk::Widget| {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            b.append(&gtk::Label::builder().label(label).hexpand(true).xalign(0.0).build());
            b.append(w);
            form.append(&b);
        };
        line("Notes tagged", tag.upcast_ref());
        line("Name", name.upcast_ref());
        let d = adw::AlertDialog::new(
            Some("New Table View"),
            Some("A table of every note with this tag, with their properties as columns. It updates as notes change."),
        );
        d.add_response("cancel", "Cancel");
        d.add_response("ok", "Create");
        d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("ok"));
        d.set_close_response("cancel");
        d.set_extra_child(Some(&form));
        let wk = Rc::downgrade(self);
        let n = name.clone();
        d.connect_response(None, move |_, r| {
            let (Some(w), Some((t, _))) = (wk.upgrade(), tags.get(tag.selected() as usize)) else { return };
            if r != "ok" {
                return;
            }
            let text = TableView::new(t, &rows).write();
            let title = n.text().trim().to_string();
            match vault::create_base(&dir, if title.is_empty() { t } else { &title }, &text) {
                Ok(p) => {
                    w.sidebar.paths_changed(&[p.clone()].into());
                    w.open(&p);
                }
                Err(e) => w.toast(&format!("Could not create table view: {}", crate::editor::describe_io_error(&e))),
            }
        });
        d.present(Some(&self.win));
        name.grab_focus();
        name.select_region(0, -1);
    }

    fn sidebar_action(self: &Rc<Self>, a: Action) {
        match a {
            Action::Open(p) => self.open(&p),
            Action::NewNote(dir) => self.new_note_in(&dir),
            Action::NewFolder(dir) => self.new_folder_in(&dir),
            Action::NewTableView(dir) => self.new_table_view_in(&dir),
            Action::Rename(p) => self.rename(&p),
            Action::Trash(p) => self.trash(&p),
            Action::Move(p, dest) => self.move_into(&p, &dest),
        }
    }

    fn rename(self: &Rc<Self>, path: &Path) {
        let is_dir = path.is_dir();
        let current = vault::display_name(path, is_dir);
        let path = path.to_path_buf();
        let wk = Rc::downgrade(self);
        prompt(
            &self.win,
            if is_dir {
                "Rename Folder"
            } else {
                "Rename Note"
            },
            &current,
            "Rename",
            move |name| {
                let Some(w) = wk.upgrade() else { return };
                w.editor.flush();
                match vault::rename(&path, &name) {
                    Ok(new) => w.moved(&path, &new),
                    Err(e) => w.toast(&format!("Could not rename: {}", crate::editor::describe_io_error(&e))),
                }
            },
        );
    }

    // -------------------------------------------------------------- links ----

    /// Ctrl+click on a note link or wikilink in the open note.
    fn follow_link(self: &Rc<Self>, link: links::Link) {
        if self.file_mode {
            // No notes folder: resolve next to the file, open notes that
            // exist here, and never create one.
            let Some(from) = self.editor.path() else { return };
            let dir = from.parent().unwrap_or(Path::new("/")).to_path_buf();
            let target = match links::resolve(&link, &from, &dir, &[]) {
                Some(Target::File(p) | Target::NewNote(p) | Target::Note(p))
                    if vault::is_note(&p) && p.is_file() =>
                {
                    Some(Target::Note(p))
                }
                Some(Target::NewNote(_)) => None,
                t => t,
            };
            return self.follow_target(target, from, &dir);
        }
        let (Some(root), Some(from)) = (self.vault(), self.editor.path()) else {
            return;
        };
        let notes = vault::all_notes(&root);
        let target = links::resolve(&link, &from, &root, &notes);
        self.follow_target(target, from, &root);
    }

    fn follow_target(self: &Rc<Self>, target: Option<Target>, from: PathBuf, root: &Path) {
        match target {
            Some(Target::Note(p)) => {
                if p != from {
                    self.open(&p);
                }
            }
            Some(Target::NewNote(p)) if p.starts_with(root) && !p.exists() => {
                let created = p
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| vault::write_atomic(&p, ""));
                match created {
                    Ok(()) => {
                        let mut changed = std::collections::HashSet::from([p.clone()]);
                        // The topmost folder created, so the sidebar shows it.
                        let mut dir = p.parent();
                        while let Some(d) = dir.filter(|d| *d != root) {
                            changed.insert(d.to_path_buf());
                            dir = d.parent();
                        }
                        self.sidebar.paths_changed(&changed);
                        self.open(&p);
                        self.toast(&format!("Created “{}”", vault::display_name(&p, false)));
                    }
                    Err(e) => self.toast(&format!("Could not create note: {}", crate::editor::describe_io_error(&e))),
                }
            }
            Some(Target::File(p)) => {
                gtk::FileLauncher::new(Some(&gio::File::for_path(p))).launch(
                    Some(&self.win),
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }
            Some(Target::External(url)) => {
                gtk::UriLauncher::new(&url).launch(Some(&self.win), gio::Cancellable::NONE, |_| {});
            }
            _ => self.toast("Link target not found"),
        }
    }

    /// Back (Alt+Left): to the note or table view shown before.
    fn go_back(self: &Rc<Self>) {
        loop {
            let Some(p) = self.back.borrow_mut().pop() else {
                break;
            };
            if p.is_file() {
                self.show(&p);
                break;
            }
        }
        self.update_back();
    }

    /// After renaming note `old` to `new`, find links to it in the vault
    /// (on a worker thread) and offer to update them.
    fn offer_link_update(self: &Rc<Self>, old: &Path, new: &Path) {
        let Some(root) = self.vault() else { return };
        let (old, new) = (old.to_path_buf(), new.to_path_buf());
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn({
            let (root, old, new) = (root.clone(), old.clone(), new.clone());
            move || {
                let _ = tx.send_blocking(scan_links(&root, &old, &new));
            }
        });
        let wk = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok((files, count)) = rx.recv().await else {
                return;
            };
            let Some(w) = wk.upgrade() else { return };
            if count == 0 {
                return;
            }
            let is_dir = new.is_dir();
            let name = vault::display_name(&old, is_dir);
            let what = if is_dir { format!("the notes in “{name}”") } else { format!("“{name}”") };
            let body = format!(
                "{count} link{} in {} note{} need{} updating so they still lead to and from {what}.",
                if count == 1 { "" } else { "s" },
                files.len(),
                if files.len() == 1 { "" } else { "s" },
                if count == 1 { "s" } else { "" },
            );
            let d = adw::AlertDialog::new(Some("Update Links?"), Some(&body));
            d.add_responses(&[("keep", "Don't Update"), ("update", "Update Links")]);
            d.set_response_appearance("update", adw::ResponseAppearance::Suggested);
            d.set_default_response(Some("update"));
            d.set_close_response("keep");
            let wk = Rc::downgrade(&w);
            d.connect_response(None, move |_, r| {
                if r != "update" {
                    return;
                }
                if let Some(w) = wk.upgrade() {
                    w.apply_link_update(&root, &old, &new, &files);
                }
            });
            d.present(Some(&w.win));
        });
    }

    /// Rewrite the links in `files`, re-reading each one so edits made
    /// since the scan are kept.
    fn apply_link_update(self: &Rc<Self>, root: &Path, old: &Path, new: &Path, files: &[PathBuf]) {
        self.editor.flush();
        let notes = notes_before_rename(root, old, new);
        let (mut changed, mut failed) = (0, 0);
        for f in files {
            let result = vault::read(f).and_then(|text| {
                match updated_text(&text, f, root, &notes, old, new) {
                    Some((out, n)) => vault::write_note(f, &out).map(|()| n),
                    None => Ok(0),
                }
            });
            match result {
                Ok(n) => changed += n,
                Err(_) => failed += 1,
            }
            if self.editor.path().as_deref() == Some(f.as_path()) {
                self.editor.reload();
            }
        }
        if failed > 0 {
            self.toast(&format!("Updated {changed} links; {failed} notes could not be changed"));
        } else {
            self.toast(&format!("Updated {changed} link{}", if changed == 1 { "" } else { "s" }));
        }
    }

    /// Drag and drop in the sidebar: move a note or folder into `dest`.
    fn move_into(self: &Rc<Self>, path: &Path, dest: &Path) {
        self.editor.flush();
        match vault::move_into(path, dest) {
            Ok(new) => self.moved(path, &new),
            Err(e) => self.toast(&format!("Could not move: {}", crate::editor::describe_io_error(&e))),
        }
    }

    /// After a rename or move from `old` to `new`: keep the editor on the
    /// open note, refresh the sidebar, and offer to update links.
    fn moved(self: &Rc<Self>, old: &Path, new: &Path) {
        if new == old {
            return;
        }
        if let Some(open) = self.editor.path()
            && let Ok(rest) = open.strip_prefix(old)
        {
            let moved = if rest.as_os_str().is_empty() {
                new.to_path_buf()
            } else {
                new.join(rest)
            };
            self.editor.set_path(&moved);
            self.config.set("last_note", Some(&moved.to_string_lossy()));
            self.update_title();
        }
        self.sidebar
            .paths_changed(&[old.to_path_buf(), new.to_path_buf()].into());
        self.offer_link_update(old, new);
        if let Some(open) = self.editor.path() {
            self.sidebar.select(&open);
        }
    }

    fn trash(self: &Rc<Self>, path: &Path) {
        let Some(root) = self.vault() else { return };
        if self
            .editor
            .path()
            .is_some_and(|open| open.starts_with(path))
        {
            self.close_note();
        }
        match vault::trash(&root, path) {
            Ok(dest) => {
                self.sidebar.paths_changed(&[path.to_path_buf()].into());
                let toast = adw::Toast::builder()
                    .title(format!(
                        "Moved “{}” to trash",
                        vault::display_name(path, dest.is_dir())
                    ))
                    .button_label("Undo")
                    .build();
                let wk = Rc::downgrade(self);
                let original = path.to_path_buf();
                toast.connect_button_clicked(move |_| {
                    let Some(w) = wk.upgrade() else { return };
                    if original.exists() || std::fs::rename(&dest, &original).is_err() {
                        w.toast("Could not restore it");
                        return;
                    }
                    w.sidebar.paths_changed(&[original.clone()].into());
                });
                self.toasts.add_toast(toast);
            }
            Err(e) => self.toast(&format!("Could not move to trash: {}", crate::editor::describe_io_error(&e))),
        }
    }

    /// Current zoom in percent of the default text size.
    fn zoom_percent(&self) -> i32 {
        (self.font_size.get() / DEFAULT_FONT_PT * 100.0).round() as i32
    }

    /// Zoom in/out to the next multiple of 10%.
    fn zoom_step(&self, dir: i32) {
        self.zoom_to(next_zoom(self.zoom_percent(), dir));
    }

    fn zoom_to(&self, pct: i32) {
        let pct = pct.clamp(MIN_ZOOM, MAX_ZOOM);
        self.set_font_size(DEFAULT_FONT_PT * pct as f64 / 100.0);
        // Flash the level over the editor.
        self.zoom_osd.set_label(&format!("{pct}%"));
        self.zoom_osd.set_visible(true);
        if let Some(id) = self.zoom_osd_timer.take() {
            id.remove();
        }
        let osd = self.zoom_osd.clone();
        let slot = self.zoom_osd_timer.clone();
        let timer = glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
            slot.take();
            osd.set_visible(false);
        });
        *self.zoom_osd_timer.borrow_mut() = Some(timer);
    }

    fn set_font_size(&self, pt: f64) {
        let min = DEFAULT_FONT_PT * MIN_ZOOM as f64 / 100.0;
        let max = DEFAULT_FONT_PT * MAX_ZOOM as f64 / 100.0;
        let pt = pt.clamp(min, max);
        self.font_size.set(pt);
        let pct = self.zoom_percent();
        self.zoom_label.set_label(&format!("{pct}%"));
        for (name, on) in [("zoom-in", pct < MAX_ZOOM), ("zoom-out", pct > MIN_ZOOM)] {
            if let Some(a) = self.win.lookup_action(name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(on);
            }
        }
        self.write_font_css();
        // The Properties panel's height follows the font size.
        let ed = self.editor.clone();
        glib::idle_add_local_once(move || ed.relayout());
        if (pt - DEFAULT_FONT_PT).abs() < f64::EPSILON {
            self.config.set("font_size", None);
        } else {
            self.config.set("font_size", Some(&pt.to_string()));
        }
    }

    fn quick_open(self: &Rc<Self>) {
        let Some(root) = self.vault() else { return };
        let wk = Rc::downgrade(self);
        crate::switcher::show(&self.win, &root, move |p| {
            if let Some(w) = wk.upgrade() {
                w.open(&p);
            }
        });
    }

    /// Ctrl+F / Ctrl+H: only while a note is open.
    fn open_find(&self, replace: bool) {
        if self.stack.visible_child_name().as_deref() == Some("editor") {
            self.find.open(replace);
        }
    }

    fn show_shortcuts(&self) {
        let rows = [
            ("Ctrl+P", "Find and open a note"),
            ("Ctrl+F / Ctrl+H", "Find / replace in the note"),
            ("Enter / Shift+Enter", "Next / previous match"),
            ("Ctrl+N", "New note"),
            ("Ctrl+O", "Open folder"),
            ("Ctrl+plus / Ctrl+minus / Ctrl+0", "Text size"),
            ("Ctrl+click a link", "Open it (notes open here, web links in the browser)"),
            ("Alt+Left", "Back to the note you came from"),
            ("Ctrl+comma", "Preferences"),
            ("Ctrl+Shift+F", "Filter notes in the sidebar"),
            ("Ctrl+Enter", "Tick the task on this line, or edit the table cell here"),
            ("[[ in the text", "Link to a note (suggests names)"),
            ("Click a table cell", "Edit it; Tab / Enter move on, right-click for rows and columns"),
            ("F9", "Toggle sidebar"),
            ("Ctrl+B / Ctrl+I / Ctrl+E", "Bold / italic / inline code"),
            ("Ctrl+K", "Link"),
            ("/ at the start of a word", "Insert a heading, list, table, …"),
            ("Ctrl+Z / Ctrl+Shift+Z", "Undo / redo"),
            ("Enter in a list", "Continue the list"),
        ];
        let list = gtk::ListBox::builder()
            .css_classes(["boxed-list"])
            .selection_mode(gtk::SelectionMode::None)
            .build();
        for (keys, what) in rows {
            let row = adw::ActionRow::builder().title(what).build();
            row.add_suffix(
                &gtk::Label::builder()
                    .label(keys)
                    .css_classes(["dim-label"])
                    .build(),
            );
            list.append(&row);
        }
        let d = adw::AlertDialog::new(Some("Keyboard Shortcuts"), None);
        d.set_extra_child(Some(&list));
        d.add_response("close", "Close");
        d.present(Some(&self.win));
    }

    fn show_about(&self) {
        // Uninstalled (cargo run) builds: find the icon in the source tree.
        // Only done here, so it costs nothing at startup.
        let dev_icons = concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons");
        if Path::new(dev_icons).is_dir() {
            let theme = gtk::IconTheme::for_display(&WidgetExt::display(&self.win));
            if !theme.search_path().iter().any(|p| p == Path::new(dev_icons)) {
                theme.add_search_path(dev_icons);
            }
        }
        let d = adw::AboutDialog::builder()
            .application_name("Jotdown")
            .application_icon(crate::APP_ID)
            .developer_name("Michael Massoni")
            .version(env!("CARGO_PKG_VERSION"))
            .comments("Fast, minimal markdown notes for a plain folder of .md files.")
            .website("https://github.com/michaelmassoni/jotdown")
            .issue_url("https://github.com/michaelmassoni/jotdown/issues")
            .license_type(gtk::License::Gpl30)
            .build();
        d.present(Some(&self.win));
    }
}

/// The vault's notes as they were before `old` (a note or folder) was
/// renamed or moved to `new`.
/// A folder for display, with the home folder shown as `~`.
fn home_relative(dir: &Path) -> String {
    match dir.strip_prefix(glib::home_dir()) {
        Ok(rel) if rel.as_os_str().is_empty() => "~".into(),
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => dir.display().to_string(),
    }
}

fn notes_before_rename(root: &Path, old: &Path, new: &Path) -> Vec<PathBuf> {
    let back = [(new.to_path_buf(), old.to_path_buf())];
    vault::all_notes(root)
        .into_iter()
        .map(|n| links::moved_path(&n, &back).unwrap_or(n))
        .collect()
}

/// Notes with links to fix after `old` (a note or folder) became `new`,
/// and the link count.
fn scan_links(root: &Path, old: &Path, new: &Path) -> (Vec<PathBuf>, usize) {
    let before = notes_before_rename(root, old, new);
    let (mut files, mut count) = (Vec::new(), 0);
    for note in vault::all_notes(root) {
        let Ok(text) = vault::read(&note) else { continue };
        if let Some((_, n)) = updated_text(&text, &note, root, &before, old, new) {
            files.push(note);
            count += n;
        }
    }
    (files, count)
}

/// `text` of `note` (its path now) with its links fixed after `old` (a note
/// or folder) became `new`: links to whatever moved, and, in notes that
/// moved to another folder, their own relative links.
fn updated_text(
    text: &str,
    note: &Path,
    root: &Path,
    before: &[PathBuf],
    old: &Path,
    new: &Path,
) -> Option<(String, usize)> {
    let note_old = links::moved_path(note, &[(new.to_path_buf(), old.to_path_buf())])
        .unwrap_or_else(|| note.to_path_buf());
    links::rewrite_for_moves(text, &note_old, note, root, before, &[(old.to_path_buf(), new.to_path_buf())])
}

/// Give every icon-only button under `root` its tooltip as an accessible
/// name, so screen readers say what it does rather than just "button".
fn label_icon_buttons(root: &gtk::Widget) {
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        let icon_only = if let Some(b) = w.downcast_ref::<gtk::Button>() {
            b.label().is_none() && b.icon_name().is_some()
        } else if let Some(b) = w.downcast_ref::<gtk::MenuButton>() {
            b.label().is_none() && b.icon_name().is_some()
        } else {
            false
        };
        if icon_only && let Some(tip) = w.tooltip_text() {
            // "New Note (Ctrl+N)" -> "New Note": the shortcut isn't part of the name.
            let tip = tip.split(" (").next().unwrap_or(&tip).to_string();
            w.update_property(&[gtk::accessible::Property::Label(&tip)]);
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
}

/// Ask for a name. `on_ok` runs with the entered text.
fn prompt(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    initial: &str,
    ok: &str,
    on_ok: impl Fn(String) + 'static,
) {
    let entry = gtk::Entry::builder()
        .text(initial)
        .activates_default(true)
        .build();
    let d = adw::AlertDialog::new(Some(heading), None);
    d.add_response("cancel", "Cancel");
    d.add_response("ok", ok);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    d.set_extra_child(Some(&entry));
    let e = entry.clone();
    d.connect_response(None, move |_, r| {
        let text = e.text().trim().to_string();
        if r == "ok" && !text.is_empty() {
            on_ok(text);
        }
    });
    d.present(Some(parent));
    entry.grab_focus();
    entry.select_region(0, -1);
}

/// Render a widget (normally the window) to a PNG file.
fn render_png(widget: &impl IsA<gtk::Widget>, out: &Path) -> Result<(), String> {
    let widget = widget.as_ref();
    let (w, h) = (widget.width() as f64, widget.height() as f64);
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w, h);
    let node = snapshot.to_node().ok_or("nothing to render")?;
    let renderer = widget
        .native()
        .ok_or("widget not realized")?
        .renderer()
        .ok_or("no renderer")?;
    let texture = renderer.render_texture(node, None);
    texture.save_to_png(out).map_err(|e| e.to_string())
}

/// The next zoom level (a multiple of 10%) above (`dir` > 0) or below `pct`.
fn next_zoom(pct: i32, dir: i32) -> i32 {
    let below = pct.div_euclid(10) * 10;
    if dir > 0 {
        below + 10
    } else if below < pct {
        below
    } else {
        below - 10
    }
}

#[cfg(test)]
mod tests {
    use super::{next_zoom, notes_before_rename, scan_links, updated_text};

    #[test]
    fn zoom_steps() {
        assert_eq!(next_zoom(100, 1), 110);
        assert_eq!(next_zoom(100, -1), 90);
        // Old 1 pt steps (e.g. 108%) snap to the grid.
        assert_eq!(next_zoom(108, 1), 110);
        assert_eq!(next_zoom(108, -1), 100);
    }

    #[test]
    fn rename_scan_finds_links() {
        let root = std::env::temp_dir().join(format!("jotdown-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let w = |p: &str, s: &str| std::fs::write(root.join(p), s).unwrap();
        w("Plan.md", "self: [[Plan]]");
        w("a.md", "[[Plan]] and [[plan|alias]]");
        w("sub/b.md", "[x](../Plan.md)");
        w("c.md", "no links");
        // The rename has already happened on disk.
        let (old, new) = (root.join("Plan.md"), root.join("Roadmap.md"));
        std::fs::rename(&old, &new).unwrap();
        let (mut files, count) = scan_links(&root, &old, &new);
        files.sort();
        assert_eq!(count, 4);
        assert_eq!(files, [root.join("Roadmap.md"), root.join("a.md"), root.join("sub/b.md")]);

        // Moving a note to another folder: links to it, and its own relative
        // links, are both rewritten.
        w("Roadmap.md", "see [b](sub/b.md) and [[a]]");
        let (old, new) = (root.join("Roadmap.md"), root.join("sub/Roadmap.md"));
        std::fs::rename(&old, &new).unwrap();
        let (mut files, count) = scan_links(&root, &old, &new);
        files.sort();
        // a.md links to "Plan" (gone), not Roadmap; only the moved note's own
        // relative link needs changing.
        assert_eq!(files, [root.join("sub/Roadmap.md")]);
        assert_eq!(count, 1);
        let before = notes_before_rename(&root, &old, &new);
        let (text, _) = updated_text("see [b](sub/b.md) and [[a]]", &new, &root, &before, &old, &new).unwrap();
        assert_eq!(text, "see [b](b.md) and [[a]]");

        // Renaming a folder: links into it from outside, and links out of it
        // from notes inside, are rewritten; links within it are kept.
        let _ = std::fs::remove_dir_all(root.join("sub"));
        std::fs::create_dir_all(root.join("proj")).unwrap();
        w("proj/x.md", "[y](y.md) [a](../a.md)");
        w("proj/y.md", "");
        w("a.md", "[x](proj/x.md) [[x]] [[proj/y]]");
        let (old, new) = (root.join("proj"), root.join("old/proj"));
        std::fs::create_dir_all(root.join("old")).unwrap();
        std::fs::rename(&old, &new).unwrap();
        let (mut files, count) = scan_links(&root, &old, &new);
        files.sort();
        assert_eq!(files, [root.join("a.md"), root.join("old/proj/x.md")]);
        assert_eq!(count, 3);
        let before = notes_before_rename(&root, &old, &new);
        let (text, _) =
            updated_text("[x](proj/x.md) [[x]] [[proj/y]]", &root.join("a.md"), &root, &before, &old, &new).unwrap();
        assert_eq!(text, "[x](old/proj/x.md) [[x]] [[old/proj/y]]");
        let _ = std::fs::remove_dir_all(&root);
    }
}
