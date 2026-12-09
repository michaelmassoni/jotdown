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
            Start::Open => self.pick_folder(),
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
                s.pick_folder();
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
            .subtitle("attachments, Daily and Templates")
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

    fn pick_folder(self: &Rc<Self>) {
        let fd = gtk::FileDialog::builder().title("Open Notes Folder").modal(true).build();
        let parent = self.dialog.root().and_downcast::<gtk::Window>();
        let w = Rc::downgrade(self);
        fd.select_folder(parent.as_ref(), gio::Cancellable::NONE, move |res| {
            let (Some(s), Some(p)) = (w.upgrade(), res.ok().and_then(|f| f.path())) else {
                return;
            };
            let summary = s.summary_page(&p);
            s.nav.push(&summary);
        });
    }

    /// What's in `folder`, and what opening it will do.
    pub fn summary_page(self: &Rc<Self>, folder: &Path) -> adw::NavigationPage {
        let found = import::detect(folder);
        let pp = adw::PreferencesPage::new();
        let notes = match found.notes {
            1 => "1 note".to_string(),
            n => format!("{n} notes"),
        };
        let group = adw::PreferencesGroup::builder()
            .title(found.source.name())
            .description(format!("{} · {notes}", pretty(folder)))
            .build();
        pp.add(&group);

        let mut obsidian_switch = None;
        let obsidian = (found.source == Source::Obsidian).then(|| import::obsidian_settings(folder));
        match found.source {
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
                        None => "In “attachments” (Obsidian's setting is followed automatically)".into(),
                        Some("./") | Some(".") => "Next to each note".into(),
                        Some("/") | Some("") => "At the top of the folder".into(),
                        Some(f) => format!("In “{f}”"),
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
            Source::Logseq | Source::Notion | Source::Joplin | Source::Bear => {
                group.set_description(Some(&format!(
                    "{} · {notes}. Converting a {} into tidy markdown comes in a later update; \
                     it can be opened as it is (nothing is changed).",
                    pretty(folder),
                    found.source.name()
                )));
            }
        }
        let go = button(if found.source.opens_in_place() { "Open" } else { "Open As It Is" });
        let bottom = adw::PreferencesGroup::new();
        bottom.add(&go);
        pp.add(&bottom);
        let w = Rc::downgrade(self);
        let folder = folder.to_path_buf();
        go.connect_clicked(move |_| {
            let Some(s) = w.upgrade() else { return };
            let use_obsidian = obsidian_switch.as_ref().is_none_or(|sw| sw.is_active());
            s.finish(Outcome {
                folder: folder.clone(),
                obsidian: obsidian.clone().filter(|_| use_obsidian),
                open: None,
            });
        });
        page("Open Folder", "summary", &pp)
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
            let pg = s.summary_page(&root);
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
}
