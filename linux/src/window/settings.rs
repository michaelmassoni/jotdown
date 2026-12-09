//! Preferences (Ctrl+comma): font, text width, spelling, attachments folder
//! and where new notes go. Every change applies and saves at once.
//!
//! Settings live in state.ini next to the remembered folder and note:
//! `font_family`, `column_width`, `spellcheck`, `spell_lang`,
//! `attachments`, `templates`, `new_notes` (`root` / `current` / `folder`) and
//! `new_notes_folder`.

use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{glib, pango};

use super::Window;
use crate::note_view::MAX_WIDTH;

const WIDTH_RANGE: (f64, f64) = (480.0, 1600.0);

/// A folder path inside the vault: relative, without `..`.
fn vault_folder(root: &Path, folder: &str) -> Option<PathBuf> {
    let rel = Path::new(folder.trim().trim_matches('/'));
    if rel.as_os_str().is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(root.join(rel))
}

impl Window {
    /// Apply saved settings (at startup, before spellcheck starts).
    pub(super) fn apply_settings(&self) {
        self.editor.view.set_max_width(self.column_width());
        self.editor.set_attachments_folder(self.config.get("attachments"));
        self.editor.set_templates_folder(self.config.get("templates"));
        self.editor.set_spell_language(self.config.get("spell_lang"));
    }

    fn column_width(&self) -> i32 {
        self.config
            .get("column_width")
            .and_then(|s| s.parse().ok())
            .unwrap_or(MAX_WIDTH)
    }

    /// The editor font: zoomed size, and the chosen family (if any).
    pub(super) fn write_font_css(&self) {
        let pt = self.font_size.get();
        let family = self
            .config
            .get("font_family")
            .map(|f| format!(" font-family: \"{}\";", f.replace(['"', '\\', ';', '}'], "")))
            .unwrap_or_default();
        self.font_css
            .load_from_string(&format!(".note-view {{ font-size: {pt}pt;{family} }}"));
    }

    /// Where Ctrl+N puts a new note.
    pub(super) fn new_note_dir(&self, root: &Path) -> PathBuf {
        match self.config.get("new_notes").as_deref() {
            Some("current") => self
                .editor
                .path()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .filter(|d| d.starts_with(root) && d.is_dir())
                .unwrap_or_else(|| root.to_path_buf()),
            Some("folder") => self
                .config
                .get("new_notes_folder")
                .and_then(|f| vault_folder(root, &f))
                .filter(|d| std::fs::create_dir_all(d).is_ok())
                .unwrap_or_else(|| root.to_path_buf()),
            _ => root.to_path_buf(),
        }
    }

    pub(super) fn show_preferences(self: &Rc<Self>) {
        let page = adw::PreferencesPage::new();
        page.add(&self.editor_group());
        page.add(&self.spelling_group());
        page.add(&self.files_group());
        let dialog = adw::PreferencesDialog::builder().title("Preferences").build();
        dialog.add(&page);
        super::label_icon_buttons(dialog.upcast_ref());
        dialog.present(Some(&self.win));
    }

    fn editor_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("Editor").build();

        // Font: the system's document font (gtk-font-name, from GSettings)
        // unless a family is chosen. A plain button + FontDialog, because
        // GtkFontDialogButton shows "None" until its family resolves.
        let system = || {
            gtk::Settings::default()
                .and_then(|s| s.gtk_font_name())
                .and_then(|n| pango::FontDescription::from_string(&n).family())
                .map(|f| f.to_string())
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| "Sans".into())
        };
        let label = move |family: Option<&str>| match family {
            Some(f) => f.to_string(),
            None => format!("{} (System)", system()),
        };
        let button = gtk::Button::builder()
            .label(label(self.config.get("font_family").as_deref()))
            .valign(gtk::Align::Center)
            .build();
        let reset = gtk::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text("Use the System Font")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .visible(self.config.get("font_family").is_some())
            .build();
        let row = adw::ActionRow::builder().title("Font").build();
        row.add_suffix(&reset);
        row.add_suffix(&button);
        row.set_activatable_widget(Some(&button));
        group.add(&row);
        // Apply a family (None: the system font) and update the row.
        let set_family = {
            let wk = Rc::downgrade(self);
            let (button, reset) = (button.clone(), reset.clone());
            Rc::new(move |family: Option<String>| {
                let Some(w) = wk.upgrade() else { return };
                button.set_label(&label(family.as_deref()));
                reset.set_visible(family.is_some());
                w.config.set("font_family", family.as_deref());
                w.write_font_css();
                let ed = w.editor.clone();
                glib::idle_add_local_once(move || ed.relayout());
            })
        };
        let set = set_family.clone();
        reset.connect_clicked(move |_| set(None));
        let wk = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            let Some(w) = wk.upgrade() else { return };
            let set = set_family.clone();
            gtk::FontDialog::builder()
                .title("Editor Font")
                .build()
                .choose_family(Some(&w.win), None::<&pango::FontFamily>, gtk::gio::Cancellable::NONE, move |r| {
                    if let Ok(f) = r {
                        set(Some(f.name().to_string()));
                    }
                });
        });

        // Text width.
        let width = adw::SpinRow::with_range(WIDTH_RANGE.0, WIDTH_RANGE.1, 20.0);
        width.set_title("Text Width");
        width.set_subtitle("Widest the text column gets, in pixels");
        width.set_value(self.column_width() as f64);
        let wk = Rc::downgrade(self);
        width.connect_value_notify(move |r| {
            let Some(w) = wk.upgrade() else { return };
            let px = r.value().round() as i32;
            w.editor.view.set_max_width(px);
            let v = (px != MAX_WIDTH).then(|| px.to_string());
            w.config.set("column_width", v.as_deref());
        });
        group.add(&width);
        group
    }

    fn spelling_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("Spelling").build();

        let check = adw::SwitchRow::builder()
            .title("Check Spelling")
            .active(self.config.get("spellcheck").as_deref() != Some("off"))
            .build();
        let wk = Rc::downgrade(self);
        check.connect_active_notify(move |r| {
            let Some(w) = wk.upgrade() else { return };
            let state = w
                .win
                .lookup_action("spellcheck")
                .and_then(|a| a.state())
                .and_then(|s| s.get::<bool>());
            if state != Some(r.is_active()) {
                WidgetExt::activate_action(&w.win, "win.spellcheck", None).ok();
            }
        });
        group.add(&check);

        let (langs, auto) = crate::editor::spell::spell_languages();
        let mut names = vec![match &auto {
            Some(a) => format!("Automatic ({a})"),
            None => "Automatic".to_string(),
        }];
        names.extend(langs.iter().cloned());
        let model = gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let lang = adw::ComboRow::builder()
            .title("Language")
            .model(&model)
            .enable_search(langs.len() > 10)
            .build();
        if langs.is_empty() {
            lang.set_subtitle("No dictionaries found");
            lang.set_sensitive(false);
        }
        let chosen = self.config.get("spell_lang");
        let index = chosen
            .as_ref()
            .and_then(|c| langs.iter().position(|l| l == c))
            .map_or(0, |i| i + 1);
        lang.set_selected(index as u32);
        if !langs.is_empty() {
            check.bind_property("active", &lang, "sensitive").sync_create().build();
        }
        let wk = Rc::downgrade(self);
        lang.connect_selected_notify(move |r| {
            let Some(w) = wk.upgrade() else { return };
            let pick = match r.selected() {
                0 | gtk::INVALID_LIST_POSITION => None,
                i => langs.get(i as usize - 1).cloned(),
            };
            w.config.set("spell_lang", pick.as_deref());
            w.editor.set_spell_language(pick);
        });
        group.add(&lang);
        group
    }

    fn files_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder()
            .title("Files")
            .description(
                "Folders are inside the notes folder. Leave the attachments folder empty to use \
                 Obsidian's setting, or “Attachments”; the templates folder defaults to “Templates”.",
            )
            .build();

        let attachments = adw::EntryRow::builder()
            .title("Attachments Folder (pasted and dropped images)")
            .text(self.config.get("attachments").unwrap_or_default())
            .show_apply_button(true)
            .build();
        let wk = Rc::downgrade(self);
        attachments.connect_apply(move |r| {
            let Some(w) = wk.upgrade() else { return };
            let text = r.text().trim().trim_matches('/').to_string();
            let ok = text.is_empty() || w.vault().is_none_or(|v| vault_folder(&v, &text).is_some());
            if !ok {
                w.toast("Use a folder inside the notes folder");
                return;
            }
            let v = (!text.is_empty()).then_some(text);
            w.config.set("attachments", v.as_deref());
            w.editor.set_attachments_folder(v);
        });
        group.add(&attachments);
        let templates = adw::EntryRow::builder()
            .title("Templates Folder (for / Template)")
            .text(self.config.get("templates").unwrap_or_default())
            .show_apply_button(true)
            .build();
        let wk = Rc::downgrade(self);
        templates.connect_apply(move |r| {
            let Some(w) = wk.upgrade() else { return };
            let text = r.text().trim().trim_matches('/').to_string();
            let ok = text.is_empty() || w.vault().is_none_or(|v| vault_folder(&v, &text).is_some());
            if !ok {
                w.toast("Use a folder inside the notes folder");
                return;
            }
            let v = (!text.is_empty()).then_some(text);
            w.config.set("templates", v.as_deref());
            w.editor.set_templates_folder(v);
        });
        group.add(&templates);

        let place = adw::ComboRow::builder()
            .title("New Notes Go In")
            .model(&gtk::StringList::new(&[
                "The Notes Folder",
                "The Open Note's Folder",
                "A Chosen Folder",
            ]))
            .build();
        place.set_selected(match self.config.get("new_notes").as_deref() {
            Some("current") => 1,
            Some("folder") => 2,
            _ => 0,
        });
        let folder = adw::EntryRow::builder()
            .title("Folder for New Notes")
            .text(self.config.get("new_notes_folder").unwrap_or_default())
            .show_apply_button(true)
            .visible(place.selected() == 2)
            .build();
        let wk = Rc::downgrade(self);
        let folder_row = folder.clone();
        place.connect_selected_notify(move |r| {
            let Some(w) = wk.upgrade() else { return };
            let v = match r.selected() {
                1 => Some("current"),
                2 => Some("folder"),
                _ => None,
            };
            folder_row.set_visible(r.selected() == 2);
            w.config.set("new_notes", v);
        });
        let wk = Rc::downgrade(self);
        folder.connect_apply(move |r| {
            let Some(w) = wk.upgrade() else { return };
            let text = r.text().trim().trim_matches('/').to_string();
            let ok = !text.is_empty()
                && w.vault().is_none_or(|v| vault_folder(&v, &text).is_some());
            if !ok {
                w.toast("Use a folder inside the notes folder");
                return;
            }
            w.config.set("new_notes_folder", Some(&text));
        });
        group.add(&place);
        group.add(&folder);
        group
    }
}

#[cfg(test)]
mod tests {
    use super::vault_folder;
    use std::path::Path;

    #[test]
    fn folders_stay_inside_the_vault() {
        let v = Path::new("/v");
        assert_eq!(vault_folder(v, "Inbox/"), Some(v.join("Inbox")));
        assert_eq!(vault_folder(v, " a/b "), Some(v.join("a/b")));
        assert_eq!(vault_folder(v, "../x"), None);
        assert_eq!(vault_folder(v, "a/../../x"), None);
        assert_eq!(vault_folder(v, ""), None);
        assert_eq!(vault_folder(v, "/"), None);
    }
}
