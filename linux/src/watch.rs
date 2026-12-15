//! Watch the vault for changes made by sync clients or other apps, and
//! deliver them to the GTK main loop in debounced batches.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gtk::glib;
use notify::{EventKind, RecursiveMode, Watcher};

/// Keep the returned watcher alive for as long as you want events.
/// `on_batch` gets the set of changed paths; hidden paths (our temp files,
/// `.trash`, `.obsidian`, ...) are dropped.
pub fn watch(
    root: &Path,
    recursive: bool,
    mut on_batch: impl FnMut(HashSet<PathBuf>) + 'static,
) -> notify::Result<notify::RecommendedWatcher> {
    let (tx, rx) = async_channel::unbounded::<notify::Event>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            let _ = tx.send_blocking(ev);
        }
    })?;
    let mode = if recursive { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };
    watcher.watch(root, mode)?;

    let root = root.to_path_buf();
    glib::spawn_future_local(async move {
        while let Ok(first) = rx.recv().await {
            // Debounce: gather everything that arrives within 150 ms.
            let mut batch = HashSet::new();
            let mut add = |ev: notify::Event| {
                if matches!(ev.kind, EventKind::Access(_)) {
                    return;
                }
                for p in ev.paths {
                    let rel = p.strip_prefix(&root).unwrap_or(&p);
                    let hidden = rel
                        .components()
                        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
                    if !hidden && !jotdown_core::vault::is_temp(&p) {
                        batch.insert(p);
                    }
                }
            };
            add(first);
            glib::timeout_future(Duration::from_millis(150)).await;
            while let Ok(ev) = rx.try_recv() {
                add(ev);
            }
            if !batch.is_empty() {
                on_batch(batch);
            }
        }
    });
    Ok(watcher)
}
