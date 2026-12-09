//! Setup: create a new notes folder or open an existing one (detecting
//! Obsidian, SilverBullet and other sources). Shown on first launch and
//! from the menu (Open Folder…, New Notes Folder…). The finished choice is
//! handed to `Window` through the `on_done` callback.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use jotdown_core::import::{self, ObsidianSettings, Source};

/// What setup ended with.
pub struct Outcome {
    pub folder: PathBuf,
    /// Obsidian settings to apply, if the user kept that switch on.
    pub obsidian: Option<ObsidianSettings>,
    /// A note to open first (the welcome note of a new folder).
    pub open: Option<PathBuf>,
}

/// Which page setup starts on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Home,
    Create,
    Open,
}

type Done = Rc<dyn Fn(Outcome)>;

pub struct Setup {
    pub dialog: adw::Dialog,
    nav: adw::NavigationView,
    on_done: Done,
}

/// Folders under home that sync clients usually use, then Documents.
fn suggested_locations() -> Vec<PathBuf> {
    let home = glib::home_dir();
    let mut out: Vec<PathBuf> = ["OpenCloud", "Nextcloud", "ownCloud", "Sync", "Dropbox"]
        .iter()
        .map(|n| home.join(n))
        .filter(|p| p.is_dir())
        .collect();
    let docs = glib::user_special_dir(glib::UserDirectory::Documents).unwrap_or_else(|| home.join("Documents"));
    out.push(docs);
    out.push(home);
    out.dedup();
    out
}

/// `~/x` for paths under home.
fn pretty(p: &Path) -> String {
    match p.strip_prefix(glib::home_dir()) {
        Ok(rest) if rest.as_os_str().is_empty() => "Home".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

fn page(title: &str, tag: &str, body: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(body));
    adw::NavigationPage::builder().title(title).tag(tag).child(&tv).build()
}

fn button(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .css_classes(["pill", "suggested-action"])
        .build()
}

fn nav_row(title: &str, subtitle: &str, icon: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable(true)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name(icon));
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row
}

impl Setup {
    pub fn new(on_done: impl Fn(Outcome) + 'static) -> Rc<Self> {
        let nav = adw::NavigationView::new();
        let dialog = adw::Dialog::builder()
            .title("Set Up Jotdown")
            .content_width(520)
            .content_height(560)
            .child(&nav)
            .build();
        let s = Rc::new(Setup {
            dialog,
            nav,
            on_done: Rc::new(on_done),
        });
        s.nav.add(&s.home_page());
        s
    }

    /// Show the dialog over `parent`, starting at `start`.
    pub fn present(self: &Rc<Self>, parent: &impl IsA<gtk::Widget>, start: Start) {
        self.dialog.present(Some(parent));
        match start {
            Start::Home => {}
            Start::Create => self.nav.push(&self.create_page()),
            Start::Open => self.pick_folder(None),
        }
    }

    fn finish(&self, out: Outcome) {
        self.dialog.close();
        (self.on_done)(out);
    }

    // ------------------------------------------------------------- home ----

    fn home_page(self: &Rc<Self>) -> adw::NavigationPage {
        let pp = adw::PreferencesPage::new();
        let intro = adw::PreferencesGroup::builder()
            .title("Welcome to Jotdown")
            .description(
                "Jotdown edits a plain folder of markdown notes. Keep it in a folder your sync \
                 client watches (Nextcloud, OpenCloud, Syncthing…) to have it everywhere.",
            )
            .build();
        let create = nav_row(
            "Create a New Notes Folder",
            "Start fresh, with a welcome note",
            "folder-new-symbolic",
        );
        let open = nav_row(
            "Open an Existing Folder",
            "Markdown notes, an Obsidian vault or a SilverBullet space. Nothing is changed",
            "folder-open-symbolic",
        );
        intro.add(&create);
        intro.add(&open);
        let import_row = nav_row(
            "Import From Another App",
            "Notion, Joplin, Bear or Logseq, copied and tidied",
            "folder-download-symbolic",
        );
        intro.add(&import_row);
        let w = Rc::downgrade(self);
        import_row.connect_activated(move |_| {
            if let Some(s) = w.upgrade() {
                s.nav.push(&s.import_page());
            }
        });
        pp.add(&intro);
        let w = Rc::downgrade(self);
        create.connect_activated(move |_| {
            if let Some(s) = w.upgrade() {
                s.nav.push(&s.create_page());
            }
        });
        let w = Rc::downgrade(self);
        open.connect_activated(move |_| {
            if let Some(s) = w.upgrade() {
                s.pick_folder(None);
            }
        });
        page("Set Up Jotdown", "home", &pp)
    }

    // ----------------------------------------------------------- create ----

    fn create_page(self: &Rc<Self>) -> adw::NavigationPage {
        let pp = adw::PreferencesPage::new();
        let group = adw::PreferencesGroup::builder()
            .title("New Notes Folder")
            .description("Pick a folder your sync client watches to have your notes everywhere.")
            .build();
        let name = adw::EntryRow::builder().title("Name").text("Notes").build();
        let locations = Rc::new(RefCell::new(suggested_locations()));
        let labels = gtk::StringList::new(&[]);
        for p in locations.borrow().iter() {
            labels.append(&pretty(p));
        }
        labels.append("Other…");
        let place = adw::ComboRow::builder().title("Location").model(&labels).build();
        group.add(&name);
        group.add(&place);
        let extras = adw::PreferencesGroup::new();
        let welcome = adw::SwitchRow::builder()
            .title("Welcome Note")
            .subtitle("A short tour of what Jotdown can do")
            .active(true)
            .build();
        let starters = adw::SwitchRow::builder()
            .title("Starter Folders")
            .subtitle("Attachments, Daily and Templates")
            .active(true)
            .build();
        extras.add(&welcome);
        extras.add(&starters);
        let error = gtk::Label::builder()
            .css_classes(["error"])
            .wrap(true)
            .visible(false)
            .build();
        let go = button("Create");
        let bottom = adw::PreferencesGroup::new();
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 6);
        bx.append(&error);
        bx.append(&go);
        bottom.add(&bx);
        pp.add(&group);
        pp.add(&extras);
        pp.add(&bottom);

        // "Other…": pick a folder and add it to the list.
        let last_pick = Rc::new(std::cell::Cell::new(0u32));
        {
            let (locs, labels, dialog, last) = (locations.clone(), labels.clone(), self.dialog.clone(), last_pick.clone());
            place.connect_selected_notify(move |row| {
                let i = row.selected();
                if (i as usize) < locs.borrow().len() {
                    last.set(i);
                    return;
                }
                let fd = gtk::FileDialog::builder().title("Where to Create the Folder").modal(true).build();
                let parent = dialog.root().and_downcast::<gtk::Window>();
                let (locs, labels, row, last) = (locs.clone(), labels.clone(), row.clone(), last.clone());
                fd.select_folder(parent.as_ref(), gio::Cancellable::NONE, move |res| {
                    match res.ok().and_then(|f| f.path()) {
                        Some(p) => {
                            let at = locs.borrow().len() as u32;
                            labels.splice(at, 0, &[&pretty(&p)]);
                            locs.borrow_mut().push(p);
                            last.set(at);
                            row.set_selected(at);
                        }
                        None => row.set_selected(last.get()),
                    }
                });
            });
        }

        let w = Rc::downgrade(self);
        go.connect_clicked(move |_| {
            let Some(s) = w.upgrade() else { return };
            let Some(parent) = locations.borrow().get(place.selected() as usize).cloned() else { return };
            match import::new_folder(&parent, &name.text(), welcome.is_active(), starters.is_active()) {
                Ok(folder) => {
                    let note = folder.join("Welcome.md");
                    s.finish(Outcome {
                        open: note.is_file().then_some(note),
                        folder,
                        obsidian: None,
                    });
                }
                Err(e) => {
                    error.set_label(&format!("Could not create the folder: {}", describe(&e)));
                    error.set_visible(true);
                }
            }
        });
        page("New Folder", "create", &pp)
    }

    // ------------------------------------------------------------- open ----

    /// Pick a folder, then show what's in it. `kind` overrides detection
    /// (chosen on the import page).
    fn pick_folder(self: &Rc<Self>, kind: Option<Source>) {
        let title = match kind {
            Some(k) if !k.opens_in_place() => format!("Choose the {}", k.name()),
            _ => "Open Notes Folder".into(),
        };
        let fd = gtk::FileDialog::builder().title(title).modal(true).build();
        let parent = self.dialog.root().and_downcast::<gtk::Window>();
        let w = Rc::downgrade(self);
        fd.select_folder(parent.as_ref(), gio::Cancellable::NONE, move |res| {
            let (Some(s), Some(p)) = (w.upgrade(), res.ok().and_then(|f| f.path())) else {
                return;
            };
            let summary = s.summary_page(&p, kind);
            s.nav.push(&summary);
        });
    }

    /// What's in `folder`, and what opening (or converting) it will do.
    pub fn summary_page(self: &Rc<Self>, folder: &Path, kind: Option<Source>) -> adw::NavigationPage {
        let found = import::detect(folder);
        let source = kind.unwrap_or(found.source);
        let pp = adw::PreferencesPage::new();
        let notes = match found.notes {
            1 => "1 note".to_string(),
            n => format!("{n} notes"),
        };
        let group = adw::PreferencesGroup::builder()
            .title(source.name())
            .description(format!("{} · {notes}", pretty(folder)))
            .build();
        pp.add(&group);

        // Detection can't always tell exports apart: let the type be changed.
        const KINDS: [Source; 7] = [
            Source::Markdown,
            Source::Obsidian,
            Source::SilverBullet,
            Source::Notion,
            Source::Joplin,
            Source::Bear,
            Source::Logseq,
        ];
        let names = gtk::StringList::new(&KINDS.map(|k| k.name()));
        let type_row = adw::ComboRow::builder().title("Folder Type").model(&names).build();
        if let Some(i) = KINDS.iter().position(|k| *k == source) {
            type_row.set_selected(i as u32);
        } else {
            type_row.set_selected(0);
        }
        let w = Rc::downgrade(self);
        let at = folder.to_path_buf();
        type_row.connect_selected_notify(move |r| {
            let (Some(s), Some(k)) = (w.upgrade(), KINDS.get(r.selected() as usize)) else { return };
            if *k == source {
                return;
            }
            let next = s.summary_page(&at, Some(*k));
            s.nav.pop();
            s.nav.push(&next);
        });

        let mut obsidian_switch = None;
        let obsidian = (source == Source::Obsidian).then(|| import::obsidian_settings(folder));
        let mut dest_row = None;
        match source {
            Source::Obsidian => {
                let s = obsidian.clone().unwrap_or_default();
                let sw = adw::SwitchRow::builder()
                    .title("Use Obsidian's Settings")
                    .subtitle("Notes stay as they are; Obsidian keeps working alongside")
                    .active(true)
                    .build();
                group.add(&sw);
                let new_notes = match (s.new_notes.as_deref(), s.new_notes_folder.as_deref()) {
                    (Some("folder"), Some(f)) => format!("In “{f}”"),
                    (Some("current"), _) => "Next to the open note".into(),
                    _ => "At the top of the folder".into(),
                };
                let info = |title: &str, value: &str| {
                    let r = adw::ActionRow::builder().title(title).subtitle(value).build();
                    group.add(&r);
                };
                info("New Notes", &new_notes);
                info(
                    "Attachments",
                    &match s.attachments.as_deref() {
                        None => "In “Attachments”".into(),
                        Some("./") | Some(".") => "Next to each note".into(),
                        Some("/") | Some("") => "At the top of the folder".into(),
                        Some(f) => format!("In “{f}”"),
                    },
                );
                info(
                    "Templates",
                    &match s.templates_folder.as_deref() {
                        Some(f) => format!("In “{f}” (use / Template in a note)"),
                        None => "In “Templates” (use / Template in a note)".into(),
                    },
                );
                obsidian_switch = Some(sw);
            }
            Source::SilverBullet | Source::Markdown => {}
            Source::Empty | Source::NoNotes => {
                group.set_description(Some(&format!(
                    "{} · no notes yet. New notes will be created here.",
                    pretty(folder)
                )));
            }
            Source::Notion | Source::Joplin | Source::Bear | Source::Logseq => {
                let what = match source {
                    Source::Notion => "Page IDs are removed from file and folder names, and links are fixed to match.",
                    Source::Joplin => "The _resources folder becomes Attachments, and links to it are fixed.",
                    Source::Bear => "Multi-word tags like #two words# become #two-words.",
                    _ => "Pages become notes (namespaces as folders), journals go in Daily as YYYY-MM-DD, page properties become frontmatter and assets become Attachments.",
                };
                group.set_description(Some(&format!(
                    "{} · {notes}. The notes are copied into a new folder and tidied; the export \
                     itself isn't changed. {what}",
                    pretty(folder)
                )));
                let dest = Rc::new(RefCell::new(default_dest(folder)));
                let row = adw::ActionRow::builder()
                    .title("New Folder")
                    .subtitle(pretty(&dest.borrow()))
                    .build();
                let change = gtk::Button::builder()
                    .label("Change…")
                    .valign(gtk::Align::Center)
                    .build();
                row.add_suffix(&change);
                let (d, r, dialog) = (dest.clone(), row.clone(), self.dialog.clone());
                change.connect_clicked(move |_| {
                    let fd = gtk::FileDialog::builder().title("Where to Put the New Folder").modal(true).build();
                    let parent = dialog.root().and_downcast::<gtk::Window>();
                    let (d, r) = (d.clone(), r.clone());
                    fd.select_folder(parent.as_ref(), gio::Cancellable::NONE, move |res| {
                        if let Some(p) = res.ok().and_then(|f| f.path()) {
                            let name = d.borrow().file_name().map(|n| n.to_owned()).unwrap_or_default();
                            *d.borrow_mut() = p.join(name);
                            r.set_subtitle(&pretty(&d.borrow()));
                        }
                    });
                });
                group.add(&row);
                dest_row = Some(dest);
            }
        }
        group.add(&type_row);

        let label = match source {
            Source::Notion | Source::Joplin | Source::Bear | Source::Logseq => "Convert",
            _ => "Open",
        };
        let go = button(label);
        let bottom = adw::PreferencesGroup::new();
        bottom.add(&go);
        pp.add(&bottom);
        let w = Rc::downgrade(self);
        let folder = folder.to_path_buf();
        go.connect_clicked(move |_| {
            let Some(s) = w.upgrade() else { return };
            if let Some(dest) = &dest_row {
                let dest = dest.borrow().clone();
                s.convert(&folder, &dest, source);
                return;
            }
            let use_obsidian = obsidian_switch.as_ref().is_none_or(|sw| sw.is_active());
            s.finish(Outcome {
                folder: folder.clone(),
                obsidian: obsidian.clone().filter(|_| use_obsidian),
                open: None,
            });
        });
        page("Open Folder", "summary", &pp)
    }

    // ----------------------------------------------------------- import ----

    fn import_page(self: &Rc<Self>) -> adw::NavigationPage {
        let pp = adw::PreferencesPage::new();
        let group = adw::PreferencesGroup::builder()
            .title("Import From Another App")
            .description("Exports are copied into a new folder and tidied; the originals aren't changed.")
            .build();
        let apps: [(Source, &str, &str); 5] = [
            (Source::Notion, "Notion", "Settings → Export → Markdown & CSV, then unzip the download"),
            (Source::Joplin, "Joplin", "File → Export all → Markdown + Front Matter"),
            (Source::Bear, "Bear", "Select notes → File → Export Notes → Markdown"),
            (Source::Obsidian, "Obsidian", "Choose the vault folder; it opens as it is"),
            (Source::Logseq, "Logseq", "Choose the graph folder (the one with pages and journals)"),
        ];
        for (kind, title, hint) in apps {
            let row = nav_row(title, hint, "folder-download-symbolic");
            let w = Rc::downgrade(self);
            row.connect_activated(move |_| {
                if let Some(s) = w.upgrade() {
                    s.pick_folder(Some(kind));
                }
            });
            group.add(&row);
        }
        pp.add(&group);
        page("Import", "import", &pp)
    }

    // ---------------------------------------------------------- convert ----

    /// Copy and convert `src` into `dest` on a worker thread, showing
    /// progress, then the result.
    fn convert(self: &Rc<Self>, src: &Path, dest: &Path, source: Source) {
        let bar = gtk::ProgressBar::builder().show_text(true).valign(gtk::Align::Center).build();
        let status = adw::StatusPage::builder()
            .title("Converting…")
            .description(format!("Copying into {}", pretty(dest)))
            .child(&bar)
            .build();
        let pg = page("Converting", "converting", &status);
        pg.set_can_pop(false);
        self.nav.push(&pg);

        enum Msg {
            Progress(usize, usize),
            Done(Result<import::Report, String>),
        }
        let (tx, rx) = async_channel::unbounded::<Msg>();
        let (src, dest) = (src.to_path_buf(), dest.to_path_buf());
        let d = dest.clone();
        std::thread::spawn(move || {
            let mut last = 0;
            let mut progress = |done: usize, total: usize| {
                // About a hundred updates at most.
                if done * 100 / total.max(1) != last || done == total {
                    last = done * 100 / total.max(1);
                    let _ = tx.send_blocking(Msg::Progress(done, total));
                }
            };
            let r = import::convert(&src, &d, source, &mut progress).map_err(|e| describe(&e));
            let _ = tx.send_blocking(Msg::Done(r));
        });
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                match msg {
                    Msg::Progress(done, total) => {
                        bar.set_fraction(done as f64 / total.max(1) as f64);
                        bar.set_text(Some(&format!("{done} of {total} files")));
                    }
                    Msg::Done(r) => {
                        let Some(s) = w.upgrade() else { return };
                        let next = s.result_page(&dest, r);
                        s.nav.push(&next);
                        return;
                    }
                }
            }
        });
    }

    fn result_page(self: &Rc<Self>, dest: &Path, r: Result<import::Report, String>) -> adw::NavigationPage {
        let pp = adw::PreferencesPage::new();
        let group = adw::PreferencesGroup::new();
        pp.add(&group);
        let report = match r {
            Ok(rep) => rep,
            Err(e) => {
                group.set_title("Couldn't Convert");
                group.set_description(Some(&format!("{e}. Nothing in the export was changed.")));
                return page("Import", "result", &pp);
            }
        };
        group.set_title("Converted");
        group.set_description(Some(&pretty(dest)));
        let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
        for (t, v) in [
            ("Notes", plural(report.notes, "note")),
            ("Other Files", plural(report.files, "file")),
            ("Links Fixed", plural(report.links, "link")),
        ] {
            group.add(&adw::ActionRow::builder().title(t).subtitle(v).build());
        }
        if !report.warnings.is_empty() {
            let ex = adw::ExpanderRow::builder()
                .title("Warnings")
                .subtitle(plural(report.warnings.len(), "warning"))
                .build();
            for w in &report.warnings {
                ex.add_row(&adw::ActionRow::builder().title(glib::markup_escape_text(w)).build());
            }
            group.add(&ex);
        }
        let go = button("Open Folder");
        let bottom = adw::PreferencesGroup::new();
        bottom.add(&go);
        pp.add(&bottom);
        let w = Rc::downgrade(self);
        let dest = dest.to_path_buf();
        go.connect_clicked(move |_| {
            if let Some(s) = w.upgrade() {
                s.finish(Outcome {
                    folder: dest.clone(),
                    obsidian: None,
                    open: None,
                });
            }
        });
        let pg = page("Import", "result", &pp);
        pg.set_can_pop(false);
        pg
    }
}

/// `<export> (Jotdown)` next to the export, numbered if taken.
fn default_dest(src: &Path) -> PathBuf {
    let parent = src.parent().unwrap_or(src);
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Notes".into());
    let mut n = 1;
    loop {
        let cand = if n == 1 {
            parent.join(format!("{name} (Jotdown)"))
        } else {
            parent.join(format!("{name} (Jotdown {n})"))
        };
        if !cand.exists() {
            return cand;
        }
        n += 1;
    }
}

fn describe(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::AlreadyExists => e.to_string(),
        _ => crate::editor::describe_io_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<T: IsA<gtk::Widget>>(root: &gtk::Widget) -> Vec<T> {
        let mut out = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(w) = stack.pop() {
            if let Some(t) = w.downcast_ref::<T>() {
                out.push(t.clone());
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                c = x.next_sibling();
                stack.push(x);
            }
        }
        out
    }

    #[test]
    fn summary_detects_and_opens() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let root = std::env::temp_dir().join(format!("jotdown-setup-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join(".obsidian")).unwrap();
            std::fs::write(root.join(".obsidian/app.json"), r#"{"newFileLocation":"folder","newFileFolderPath":"Inbox"}"#).unwrap();
            std::fs::write(root.join("a.md"), "x").unwrap();
            let got: Rc<RefCell<Option<Outcome>>> = Rc::default();
            let g = got.clone();
            let s = Setup::new(move |o| *g.borrow_mut() = Some(o));
            let pg = s.summary_page(&root, None);
            let groups = find::<adw::PreferencesGroup>(pg.upcast_ref());
            assert!(groups.iter().any(|g| g.title() == "Obsidian vault"));
            let rows = find::<adw::ActionRow>(pg.upcast_ref());
            assert!(rows.iter().any(|r| r.subtitle().as_deref() == Some("In “Inbox”")));
            find::<gtk::Button>(pg.upcast_ref())
                .into_iter()
                .find(|b| b.label().as_deref() == Some("Open"))
                .unwrap()
                .emit_clicked();
            let out = got.borrow_mut().take().unwrap();
            assert_eq!(out.folder, root);
            assert_eq!(out.obsidian.unwrap().new_notes_folder.as_deref(), Some("Inbox"));
            let _ = std::fs::remove_dir_all(&root);
        });
    }

    #[test]
    fn convert_flow_opens_new_folder() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let base = std::env::temp_dir().join(format!("jotdown-setup-conv-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let src = base.join("Export");
            std::fs::create_dir_all(&src).unwrap();
            std::fs::write(src.join("Home 0123456789abcdef0123456789abcdef.md"), "# Home").unwrap();
            let got: Rc<RefCell<Option<Outcome>>> = Rc::default();
            let g = got.clone();
            let s = Setup::new(move |o| *g.borrow_mut() = Some(o));
            let pg = s.summary_page(&src, None);
            s.nav.push(&pg);
            let click = |root: &gtk::Widget, label: &str| {
                find::<gtk::Button>(root)
                    .into_iter()
                    .find(|b| b.label().as_deref() == Some(label))
                    .unwrap()
                    .emit_clicked();
            };
            click(pg.upcast_ref(), "Convert");
            let ctx = glib::MainContext::default();
            for _ in 0..200 {
                while ctx.iteration(false) {}
                if s.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some("result") {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let result = s.nav.visible_page().unwrap();
            click(result.upcast_ref(), "Open Folder");
            let out = got.borrow_mut().take().unwrap();
            assert_eq!(out.folder, base.join("Export (Jotdown)"));
            assert!(out.folder.join("Home.md").is_file());
            let _ = std::fs::remove_dir_all(&base);
        });
    }
}
