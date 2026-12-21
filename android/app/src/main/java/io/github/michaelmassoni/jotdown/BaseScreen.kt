package io.github.michaelmassoni.jotdown

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material.icons.outlined.ViewColumn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.michaelmassoni.jotdown.opencloud.SyncController
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.jotdown_ffi.BaseTable
import uniffi.jotdown_ffi.TableEdit
import uniffi.jotdown_ffi.TagCount
import uniffi.jotdown_ffi.VaultException
import uniffi.jotdown_ffi.baseTable
import uniffi.jotdown_ffi.createTableView
import uniffi.jotdown_ffi.editTableView
import uniffi.jotdown_ffi.humanise
import uniffi.jotdown_ffi.vaultTags
import java.io.File

/**
 * A `.base` file's first view as a ruled table (core `bases`). Tapping a
 * note's name opens it. Table views made in Jotdown (one tag) can be
 * sorted by tapping a heading, and their tag and columns changed.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BaseScreen(path: String, vault: String, resumes: Int, onOpenNote: (String) -> Unit, onClose: () -> Unit) {
    var table by remember { mutableStateOf<BaseTable?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var editing by remember { mutableStateOf(false) }
    // Bumped after each edit to read the file again.
    var version by remember { mutableIntStateOf(0) }
    val scope = rememberCoroutineScope()

    BackHandler(onBack = onClose)
    LaunchedEffect(path, version, resumes) {
        try {
            table = withContext(Dispatchers.IO) { baseTable(path, vault) }
            error = null
        } catch (e: VaultException) {
            error = e.message
        }
    }

    fun edit(change: TableEdit) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { editTableView(path, vault, change) }
                SyncController.localChanged()
            } catch (e: VaultException) {
                error = e.message
            }
            version++
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(File(path).nameWithoutExtension, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                actions = {
                    if (table?.editable == true) {
                        IconButton(onClick = { editing = true }) { Icon(Icons.Outlined.ViewColumn, "Columns") }
                    }
                },
            )
        },
    ) { pad ->
        val t = table
        Column(Modifier.padding(pad).fillMaxSize()) {
            error?.let { Text(it, Modifier.padding(16.dp), color = MaterialTheme.colorScheme.error) }
            if (t == null) {
                if (error == null) CircularProgressIndicator(Modifier.padding(24.dp))
                return@Column
            }
            val muted = MaterialTheme.colorScheme.onSurfaceVariant
            Text(
                (if (t.rows.size == 1) "1 note" else "${t.rows.size} notes") +
                    (if (t.editable) " tagged #${t.tag}" else ""),
                Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                style = MaterialTheme.typography.bodySmall,
                color = muted,
            )
            for (w in t.warnings) {
                Text(w, Modifier.padding(horizontal = 16.dp), style = MaterialTheme.typography.bodySmall, color = muted)
            }
            Table(t, onOpenNote, onSort = if (t.editable) ({ edit(TableEdit.SortBy(it)) }) else null)
        }
    }

    val t = table
    if (editing && t != null) ColumnsDialog(t, onEdit = ::edit, onDismiss = { editing = false })
}

/** Cell padding and the widest a column gets before its text is cut. */
private val CELL_H = 10.dp
private val CELL_V = 8.dp
private val MAX_COLUMN = 220.dp

@Composable
private fun Table(t: BaseTable, onOpenNote: (String) -> Unit, onSort: ((String) -> Unit)?) {
    val line = MaterialTheme.colorScheme.outlineVariant
    val head = MaterialTheme.colorScheme.surfaceVariant
    val body = MaterialTheme.typography.bodyMedium
    val bold = body.copy(fontWeight = FontWeight.SemiBold)
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    // Each column as wide as its widest cell (plus the sort arrow), up to MAX_COLUMN.
    val widths: List<Dp> = remember(t) {
        t.columns.indices.map { c ->
            val texts = listOf(t.labels[c]) + t.rows.map { it.cells[c] } + t.summaries[c]
            val px = texts.maxOf { s -> measurer.measure(s, if (c == 0) bold else body).size.width }
            with(density) { px.toDp() } + CELL_H * 2 + 20.dp
        }.map { minOf(it, MAX_COLUMN) }
    }
    val cell = Modifier.border(0.5.dp, line)
    Box(Modifier.fillMaxSize().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
            Row {
                for (c in t.columns.indices) {
                    val sorted = onSort != null && t.sortProp == t.columns[c]
                    Row(
                        cell.width(widths[c]).heightIn(min = 40.dp)
                            .let { m -> if (onSort != null) m.clickable { onSort(t.columns[c]) } else m }
                            .background(head)
                            .padding(horizontal = CELL_H, vertical = CELL_V),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            t.labels[c], Modifier.weight(1f, fill = false),
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                        if (sorted) {
                            Icon(
                                if (t.sortAsc) Icons.Filled.ArrowUpward else Icons.Filled.ArrowDownward,
                                if (t.sortAsc) "Sorted A to Z" else "Sorted Z to A",
                                Modifier.size(16.dp),
                            )
                        }
                    }
                }
            }
            for (r in t.rows) {
                r.group?.let { g ->
                    Text(
                        g.ifEmpty { "(none)" },
                        cell.width(widths.fold(0.dp) { a, b -> a + b }).padding(horizontal = CELL_H, vertical = 10.dp),
                        style = MaterialTheme.typography.titleSmall,
                    )
                }
                Row {
                    for (c in t.columns.indices) {
                        val text = r.cells[c]
                        val m = cell.width(widths[c])
                        if (c == 0) {
                            Text(
                                text.ifEmpty { "(untitled)" },
                                m.clickable { onOpenNote(r.path) }.padding(horizontal = CELL_H, vertical = CELL_V),
                                style = bold, color = MaterialTheme.colorScheme.primary,
                                maxLines = 1, overflow = TextOverflow.Ellipsis,
                            )
                        } else {
                            Text(
                                text, m.padding(horizontal = CELL_H, vertical = CELL_V),
                                style = body, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
            if (t.summaries.any { it.isNotEmpty() }) {
                Row {
                    for (c in t.columns.indices) {
                        Text(
                            t.summaries[c],
                            cell.width(widths[c]).padding(horizontal = CELL_H, vertical = CELL_V),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            if (t.rows.isEmpty()) {
                Text("No notes match.", Modifier.padding(vertical = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

/** A tag picker: a button showing the chosen tag that opens the list. */
@Composable
private fun TagPicker(tags: List<TagCount>, chosen: String, onChoose: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        OutlinedButton(onClick = { open = true }) {
            Text(if (chosen.isEmpty()) "Choose a tag" else "#$chosen")
        }
        DropdownMenu(open, onDismissRequest = { open = false }, modifier = Modifier.heightIn(max = 360.dp)) {
            for (t in tags) {
                DropdownMenuItem(
                    text = { Text("#${t.tag} (${t.count})") },
                    onClick = { open = false; onChoose(t.tag) },
                )
            }
        }
    }
}

/** The tag of a table view, then its fields: tick to show, arrows to move. */
@Composable
private fun ColumnsDialog(t: BaseTable, onEdit: (TableEdit) -> Unit, onDismiss: () -> Unit) {
    val shown = t.fields.count { it.shown }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.ViewColumn, null) },
        title = { Text("Columns") },
        text = {
            Column {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Notes tagged", Modifier.weight(1f))
                    TagPicker(t.tags, t.tag) { if (it != t.tag) onEdit(TableEdit.SetTag(it)) }
                }
                HorizontalDivider(Modifier.padding(vertical = 8.dp))
                LazyColumn(Modifier.heightIn(max = 400.dp)) {
                    itemsIndexed(t.fields, key = { _, f -> f.prop }) { i, f ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(
                                checked = f.shown,
                                onCheckedChange = { on -> onEdit(if (on) TableEdit.Show(f.prop) else TableEdit.Hide(f.prop)) },
                            )
                            Text(f.label, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            if (f.shown) {
                                // Column index counts the name column as 0.
                                IconButton(onClick = { onEdit(TableEdit.Move((i + 1).toUInt(), -1)) }, enabled = i > 0) {
                                    Icon(Icons.Filled.KeyboardArrowUp, "Move up")
                                }
                                IconButton(onClick = { onEdit(TableEdit.Move((i + 1).toUInt(), 1)) }, enabled = i + 1 < shown) {
                                    Icon(Icons.Filled.KeyboardArrowDown, "Move down")
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Done") } },
    )
}

/**
 * New table view: pick a tag and a name, and Jotdown writes `name.base` in
 * [dir] with the tagged notes' fields as columns.
 */
@Composable
fun NewTableViewDialog(vault: String, dir: String, onDismiss: () -> Unit, onCreated: (String) -> Unit) {
    var tags by remember { mutableStateOf<List<TagCount>?>(null) }
    var tag by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    var typed by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(vault) {
        val all = withContext(Dispatchers.IO) { vaultTags(vault) }
        tags = all
        all.maxByOrNull { it.count }?.let { tag = it.tag; name = humanise(it.tag.substringAfterLast('/')) }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.TableChart, null) },
        title = { Text("New table view") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    "A table of every note with this tag, with their properties as columns. It updates as notes change.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                val all = tags
                when {
                    all == null -> CircularProgressIndicator()
                    all.isEmpty() -> Text("No notes have tags yet. Tag some notes, for example #vehicle, then make a table of them.")
                    else -> {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("Notes tagged", Modifier.weight(1f))
                            TagPicker(all, tag) {
                                tag = it
                                if (!typed) name = humanise(it.substringAfterLast('/'))
                            }
                        }
                        OutlinedTextField(
                            value = name,
                            onValueChange = { name = it; typed = true },
                            label = { Text("Name") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            Button(
                enabled = tag.isNotEmpty() && name.isNotBlank(),
                onClick = {
                    scope.launch {
                        try {
                            val p = withContext(Dispatchers.IO) { createTableView(dir, vault, name.trim(), tag) }
                            SyncController.localChanged()
                            onCreated(p)
                        } catch (e: VaultException) {
                            error = e.message
                        }
                    }
                },
            ) { Text("Create") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
