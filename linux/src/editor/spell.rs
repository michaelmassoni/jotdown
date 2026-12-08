//! Spellchecking in the editor: misspelled words get a wavy underline, and
//! right-clicking one offers suggestions and "Add to Dictionary".
//!
//! The dictionary loads on a worker thread (startup isn't delayed). Lines
//! are checked in a low-priority idle with a small time budget per run,
//! after each restyle and cursor-line change, so typing cost doesn't change.
//! The word at the cursor isn't flagged while you're still typing it.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use jotdown_core::spell::{self, Speller};

use super::Editor;

/// Time spent checking per idle run.
const BUDGET: Duration = Duration::from_millis(2);

#[derive(Default)]
pub(super) struct SpellUi {
    speller: Rc<RefCell<Option<Speller>>>,
    /// Chosen dictionary (None: from the locale), and a counter that makes
    /// a load started before a language change drop its result.
    lang: RefCell<Option<String>>,
    generation: Cell<u32>,
    enabled: Cell<bool>,
    /// Line ranges waiting to be checked.
    queue: RefCell<Vec<(i32, i32)>>,
    /// The checking idle; the callback clears it when it stops.
    idle: Rc<RefCell<Option<glib::SourceId>>>,
    /// The word a right-click menu was opened on.
    target: RefCell<Option<(gtk::TextMark, gtk::TextMark)>>,
    actions: OnceCell<gio::SimpleActionGroup>,
}

/// The user's own words, one per line.
fn words_file() -> PathBuf {
    glib::user_config_dir().join("jotdown").join("words.txt")
}

fn user_locale() -> Option<String> {
    std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LC_MESSAGES"))
        .or_else(|_| std::env::var("LANG"))
        .ok()
}

/// Installed spellcheck dictionaries (e.g. `en_AU`), and the one used when
/// the language is automatic.
pub fn spell_languages() -> (Vec<String>, Option<String>) {
    let dirs = data_dirs();
    let auto = spell::find_dictionary(&dirs, &spell::wanted_languages(user_locale().as_deref()))
        .map(|d| d.0);
    (spell::list_dictionaries(&dirs), auto)
}

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![glib::user_data_dir()];
    dirs.extend(glib::system_data_dirs());
    dirs.push(PathBuf::from("/usr/share"));
    dirs
}

impl Editor {
    /// Turn spellchecking on or off. The first time it's turned on, the
    /// dictionary for the user's locale loads in the background.
    pub fn set_spellcheck(self: &Rc<Self>, on: bool) {
        self.spell.enabled.set(on);
        if !on {
            self.spell.queue.borrow_mut().clear();
            let b = &self.buffer;
            b.remove_tag(&self.tags.spell_error, &b.start_iter(), &b.end_iter());
            return;
        }
        if self.spell.speller.borrow().is_some() {
            self.spell_queue(0, self.buffer.line_count() - 1);
            return;
        }
        let lang = self.spell.lang.borrow().clone();
        let generation = self.spell.generation.get();
        let task = gio::spawn_blocking(move || {
            let own: Vec<String> = std::fs::read_to_string(words_file())
                .map(|t| t.lines().map(str::to_string).filter(|w| !w.is_empty()).collect())
                .unwrap_or_default();
            Speller::load(&data_dirs(), lang.or_else(user_locale).as_deref(), &own)
        });
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(Some(speller)) = task.await else { return };
            let Some(ed) = w.upgrade() else { return };
            if ed.spell.generation.get() != generation {
                return; // the language changed while this loaded
            }
            *ed.spell.speller.borrow_mut() = Some(speller);
            if ed.spell.enabled.get() {
                ed.spell_queue(0, ed.buffer.line_count() - 1);
            }
        });
    }

    /// Use dictionary `lang` (e.g. `en_GB`), or the locale's when `None`.
    pub fn set_spell_language(self: &Rc<Self>, lang: Option<String>) {
        if *self.spell.lang.borrow() == lang {
            return;
        }
        *self.spell.lang.borrow_mut() = lang;
        self.spell.generation.set(self.spell.generation.get() + 1);
        self.spell.speller.borrow_mut().take();
        if self.spell.enabled.get() {
            self.set_spellcheck(true);
        }
    }

    #[cfg(test)]
    pub(super) fn set_speller(self: &Rc<Self>, s: Speller) {
        *self.spell.speller.borrow_mut() = Some(s);
        self.set_spellcheck(true);
    }

    /// Check lines [first, last] soon.
    pub(super) fn spell_queue(&self, first: i32, last: i32) {
        if !self.spell.enabled.get() || self.spell.speller.borrow().is_none() {
            return;
        }
        self.spell.queue.borrow_mut().push((first, last));
        if self.spell.idle.borrow().is_some() {
            return;
        }
        let w = self.this.borrow().clone();
        let slot = self.spell.idle.clone();
        let id = glib::idle_add_local_full(glib::Priority::LOW, move || {
            let more = w.upgrade().is_some_and(|ed| ed.spell_run());
            if more {
                glib::ControlFlow::Continue
            } else {
                slot.borrow_mut().take();
                glib::ControlFlow::Break
            }
        });
        *self.spell.idle.borrow_mut() = Some(id);
    }

    /// Check queued lines for up to `BUDGET`. True if more are waiting.
    fn spell_run(&self) -> bool {
        let start = Instant::now();
        let last_line = self.buffer.line_count() - 1;
        loop {
            let next = {
                let mut q = self.spell.queue.borrow_mut();
                let Some((a, z)) = q.pop() else { return false };
                let (a, z) = (a.clamp(0, last_line), z.clamp(0, last_line));
                if a < z {
                    q.push((a + 1, z));
                }
                a
            };
            self.spell_line(next);
            if start.elapsed() > BUDGET {
                return !self.spell.queue.borrow().is_empty();
            }
        }
    }

    /// (Re)check one line.
    fn spell_line(&self, line: i32) {
        let Some((s, e)) = self.line_bounds(line) else { return };
        let b = &self.buffer;
        b.remove_tag(&self.tags.spell_error, &s, &e);
        let speller = self.spell.speller.borrow();
        let Some(speller) = speller.as_ref() else { return };
        let t = &self.tags;
        let not_prose = [
            &t.code,
            &t.code_block,
            &t.frontmatter,
            &t.syntax,
            &t.fm_hide,
            &t.table_hide,
            &t.img_hide,
        ];
        let cursor = b.cursor_position();
        let text = b.text(&s, &e, true);
        for r in spell::candidate_words(&text) {
            let (Some(ws), Some(we)) = (
                b.iter_at_line_index(line, r.start as i32),
                b.iter_at_line_index(line, r.end as i32),
            ) else {
                continue;
            };
            if not_prose.iter().any(|tag| ws.has_tag(*tag))
                || (ws.offset() <= cursor && cursor <= we.offset())
                || speller.check(&text[r])
            {
                continue;
            }
            b.apply_tag(&t.spell_error, &ws, &we);
        }
    }

    /// The misspelled word at widget point (x, y), if any.
    fn misspelled_at(&self, x: f64, y: f64) -> Option<(gtk::TextIter, gtk::TextIter)> {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let it = self.view.iter_at_location(bx, by)?;
        let tag = &self.tags.spell_error;
        if !it.has_tag(tag) {
            return None;
        }
        let (mut s, mut e) = (it, it);
        if !s.starts_tag(Some(tag)) {
            s.backward_to_tag_toggle(Some(tag));
        }
        e.forward_to_tag_toggle(Some(tag));
        Some((s, e))
    }

    /// Right-click: put suggestions for a misspelled word into the text
    /// view's context menu (or nothing, elsewhere).
    fn spell_menu_at(self: &Rc<Self>, x: f64, y: f64) {
        let Some((s, e)) = self.misspelled_at(x, y) else {
            self.view.set_extra_menu(None::<&gio::MenuModel>);
            return;
        };
        let word = self.buffer.text(&s, &e, true).to_string();
        let suggestions = self
            .spell
            .speller
            .borrow()
            .as_ref()
            .map(|sp| sp.suggest(&word, 5))
            .unwrap_or_default();
        let b = &self.buffer;
        let marks = (b.create_mark(None, &s, true), b.create_mark(None, &e, false));
        if let Some((a, z)) = self.spell.target.replace(Some(marks)) {
            b.delete_mark(&a);
            b.delete_mark(&z);
        }
        self.spell_actions();
        let menu = gio::Menu::new();
        let fixes = gio::Menu::new();
        if suggestions.is_empty() {
            let none = gio::MenuItem::new(Some("No Suggestions"), Some("spell.none"));
            fixes.append_item(&none);
        }
        for sug in &suggestions {
            let item = gio::MenuItem::new(Some(sug), None);
            item.set_action_and_target_value(Some("spell.replace"), Some(&sug.to_variant()));
            fixes.append_item(&item);
        }
        menu.append_section(None, &fixes);
        let add = gio::Menu::new();
        add.append(Some(&format!("Add “{word}” to Dictionary")), Some("spell.add"));
        menu.append_section(None, &add);
        self.view.set_extra_menu(Some(&menu));
    }

    fn spell_actions(self: &Rc<Self>) {
        self.spell.actions.get_or_init(|| {
            let group = gio::SimpleActionGroup::new();
            let replace = gio::SimpleAction::new("replace", Some(glib::VariantTy::STRING));
            let w = Rc::downgrade(self);
            replace.connect_activate(move |_, v| {
                let (Some(ed), Some(with)) = (w.upgrade(), v.and_then(|v| v.get::<String>())) else {
                    return;
                };
                ed.spell_replace(&with);
            });
            group.add_action(&replace);
            let add = gio::SimpleAction::new("add", None);
            let w = Rc::downgrade(self);
            add.connect_activate(move |_, _| {
                if let Some(ed) = w.upgrade() {
                    ed.spell_add_target();
                }
            });
            group.add_action(&add);
            let none = gio::SimpleAction::new("none", None);
            none.set_enabled(false);
            group.add_action(&none);
            self.view.insert_action_group("spell", Some(&group));
            group
        });
    }

    fn target_range(&self) -> Option<(gtk::TextIter, gtk::TextIter)> {
        let t = self.spell.target.borrow();
        let (a, z) = t.as_ref()?;
        Some((self.buffer.iter_at_mark(a), self.buffer.iter_at_mark(z)))
    }

    /// Replace the right-clicked word with `with`.
    pub(super) fn spell_replace(&self, with: &str) {
        let Some((mut s, mut e)) = self.target_range() else { return };
        let b = &self.buffer;
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, with);
        b.end_user_action();
    }

    /// Add the right-clicked word to the user's dictionary.
    pub(super) fn spell_add_target(&self) {
        let Some((s, e)) = self.target_range() else { return };
        let word = self.buffer.text(&s, &e, true).to_string();
        if let Some(sp) = self.spell.speller.borrow_mut().as_mut() {
            sp.add_word(&word);
        }
        let path = words_file();
        let saved = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
                writeln!(f, "{word}")
            });
        if let Err(e) = saved {
            self.emit_status(super::Status::Message(format!("Could not save the word: {e}")));
        }
        self.spell_queue(0, self.buffer.line_count() - 1);
    }

    pub(super) fn connect_spell_signals(self: &Rc<Self>) {
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        click.connect_pressed(move |_, _, x, y| {
            if let Some(ed) = w.upgrade() {
                ed.spell_menu_at(x, y);
            }
        });
        self.view.add_controller(click);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AFF: &str = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz'\nSFX S Y 1\nSFX S 0 s .\n";
    const DIC: &str = "6\ncat/S\ndog\nthe\nsome\ncode\nmore\n";

    fn settle() {
        let ctx = glib::MainContext::default();
        while ctx.iteration(false) {}
    }

    fn flagged(ed: &Editor) -> Vec<String> {
        let b = &ed.buffer;
        let tag = &ed.tags.spell_error;
        let mut out = Vec::new();
        let mut it = b.start_iter();
        loop {
            if it.starts_tag(Some(tag)) {
                let mut e = it;
                e.forward_to_tag_toggle(Some(tag));
                out.push(b.text(&it, &e, true).to_string());
            }
            if !it.forward_to_tag_toggle(Some(tag)) {
                break;
            }
        }
        out
    }

    #[test]
    fn flags_prose_only_and_fixes() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let ed = Editor::new();
            ed.load_text("the cta sat\n\nsome `cta` code\n\n```\ncta\n```\n\nend", 0);
            settle();
            ed.set_speller(Speller::new("xx", AFF, DIC).unwrap());
            settle();
            // Code, the fenced block and the word at the cursor ("the") aren't
            // flagged; "sat" and "end" aren't in the tiny dictionary.
            assert_eq!(flagged(&ed), ["cta", "sat", "end"]);

            // Typing: the word being typed isn't flagged until you leave it.
            ed.buffer.place_cursor(&ed.buffer.end_iter());
            settle();
            ed.buffer.insert_interactive_at_cursor(" dgo", true);
            settle();
            assert!(!flagged(&ed).contains(&"dgo".to_string()));
            ed.buffer.place_cursor(&ed.buffer.start_iter());
            settle();
            assert!(flagged(&ed).contains(&"dgo".to_string()));

            // Right-click actions: replace the word, add one to the dictionary
            // (in memory, so the user's real word list isn't touched).
            let b = &ed.buffer;
            let (s, e) = (b.iter_at_offset(4), b.iter_at_offset(7));
            *ed.spell.target.borrow_mut() =
                Some((b.create_mark(None, &s, true), b.create_mark(None, &e, false)));
            ed.spell_replace("cat");
            settle();
            assert!(ed.line_text(0).starts_with("the cat sat"));
            if let Some(sp) = ed.spell.speller.borrow_mut().as_mut() {
                sp.add_word("sat");
            }
            ed.spell_queue(0, ed.buffer.line_count() - 1);
            settle();
            assert_eq!(flagged(&ed), ["end", "dgo"]);

            // Off clears everything.
            ed.set_spellcheck(false);
            assert!(flagged(&ed).is_empty());
        });
    }
}
