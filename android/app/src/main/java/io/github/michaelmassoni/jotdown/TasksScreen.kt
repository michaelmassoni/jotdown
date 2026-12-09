package io.github.michaelmassoni.jotdown

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.michaelmassoni.jotdown.opencloud.SyncController
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.jotdown_ffi.NoteIndex
import uniffi.jotdown_ffi.TaskItem
import uniffi.jotdown_ffi.VaultException
import uniffi.jotdown_ffi.toggleTask

/**
 * Every task (`- [ ] …`) in the notes folder, grouped by note (core
 * `tasks::scan`). Ticking one writes its note; tapping the text opens the
 * note at that line.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TasksScreen(vault: String, onOpen: (path: String, line: Int) -> Unit, onClose: () -> Unit) {
    var tasks by remember { mutableStateOf<List<TaskItem>?>(null) }
    var showDone by rememberSaveable { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val muted = MaterialTheme.colorScheme.onSurfaceVariant

    BackHandler(onBack = onClose)
    LaunchedEffect(vault) {
        tasks = withContext(Dispatchers.IO) { NoteIndex(vault).tasks() }
    }

    fun toggle(t: TaskItem) {
        scope.launch {
            val changed = withContext(Dispatchers.IO) {
                try { toggleTask(t.path, t.line, t.raw) } catch (_: VaultException) { false }
            }
            if (changed) {
                tasks = tasks?.map { if (it == t) it.copy(done = !it.done) else it }
                SyncController.localChanged()
            } else {
                // The note changed since the list was made: read it again.
                tasks = withContext(Dispatchers.IO) { NoteIndex(vault).tasks() }
            }
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Tasks") },
                navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                actions = {
                    FilterChip(selected = showDone, onClick = { showDone = !showDone }, label = { Text("Show done") })
                },
            )
        },
    ) { pad ->
        val all = tasks
        if (all == null) {
            CircularProgressIndicator(Modifier.padding(pad).padding(24.dp))
            return@Scaffold
        }
        val shown = all.filter { showDone || !it.done }
        if (shown.isEmpty()) {
            Text(
                if (all.isEmpty()) "No tasks in your notes yet. Write one as “- [ ] something”." else "All done.",
                Modifier.padding(pad).padding(24.dp),
                color = muted,
            )
            return@Scaffold
        }
        val groups = shown.groupBy { it.path }
        LazyColumn(Modifier.padding(pad).fillMaxSize()) {
            for ((path, items) in groups) {
                val first = items.first()
                item(key = "h:$path") {
                    Column(Modifier.fillMaxWidth().clickable { onOpen(path, first.line.toInt()) }.padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 2.dp)) {
                        Text(first.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (first.folder.isNotEmpty()) Text(first.folder, style = MaterialTheme.typography.bodySmall, color = muted)
                    }
                }
                items(items, key = { "${it.path}:${it.line}" }) { t ->
                    Row(
                        Modifier.fillMaxWidth().padding(start = (4 + (t.indent.toInt() / 2) * 16).dp, end = 16.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Checkbox(checked = t.done, onCheckedChange = { toggle(t) })
                        Text(
                            t.shown,
                            Modifier.weight(1f).clickable { onOpen(t.path, t.line.toInt()) }.padding(vertical = 10.dp),
                            color = if (t.done) muted else MaterialTheme.colorScheme.onSurface,
                            textDecoration = if (t.done) TextDecoration.LineThrough else null,
                        )
                    }
                }
            }
        }
    }
}
