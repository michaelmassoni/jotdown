package io.github.michaelmassoni.jotdown

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.automirrored.outlined.Sort
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.outlined.Cloud
import androidx.compose.material.icons.outlined.CreateNewFolder
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.DriveFileRenameOutline
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.NoteAdd
import androidx.compose.material.icons.outlined.Palette
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material.icons.outlined.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.jotdown_ffi.Entry
import uniffi.jotdown_ffi.SortOrder
import uniffi.jotdown_ffi.VaultException
import uniffi.jotdown_ffi.createDir
import uniffi.jotdown_ffi.createNote
import uniffi.jotdown_ffi.listDir
import uniffi.jotdown_ffi.moveInto
import uniffi.jotdown_ffi.rename
import uniffi.jotdown_ffi.trash
import android.net.Uri
import android.text.format.DateUtils
import io.github.michaelmassoni.jotdown.opencloud.Account
import io.github.michaelmassoni.jotdown.opencloud.SyncController
import io.github.michaelmassoni.jotdown.opencloud.SyncStatus
import java.io.File

private data class Row(val entry: Entry, val depth: Int)

/** A pending name prompt: create a note or folder in [dir], or rename [entry]. */
private sealed interface Naming {
    data class NewNote(val dir: String) : Naming
    data class NewFolder(val dir: String) : Naming
    data class NewTableView(val dir: String) : Naming
    data class Rename(val entry: Entry) : Naming
}

/** The notes folder as an expandable tree. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun VaultScreen(
    vault: String,
    prefs: Prefs,
    resumes: Int,
    onChangeFolder: () -> Unit,
    onSearch: () -> Unit,
    onTasks: () -> Unit,
    onOpen: (Entry) -> Unit,
) {
    var sort by remember { mutableStateOf(prefs.sort) }
    var expanded by rememberSaveable(vault) { mutableStateOf(setOf<String>()) }
    // Folder path -> its listing. Only the root and open folders are loaded.
    val children = remember(vault) { mutableStateMapOf<String, List<Entry>>() }
    var error by remember { mutableStateOf<String?>(null) }
    var refreshing by remember { mutableStateOf(false) }
    var menuFor by remember { mutableStateOf<String?>(null) }
    var naming by remember { mutableStateOf<Naming?>(null) }
    var moving by remember { mutableStateOf<Entry?>(null) }
    var sortMenu by remember { mutableStateOf(false) }
    var moreMenu by remember { mutableStateOf(false) }
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()

    suspend fun load(dirs: Collection<String>) {
        val loaded = withContext(Dispatchers.IO) {
            dirs.associateWith { d ->
                try { Result.success(listDir(d, sort)) } catch (e: VaultException) { Result.failure(e) }
            }
        }
        for ((d, r) in loaded) {
            r.onSuccess { children[d] = it }
                .onFailure {
                    if (d == vault) error = it.message else children.remove(d)
                }
        }
        if (loaded[vault]?.isSuccess == true) error = null
        // Forget folders that went away (moved or deleted by sync).
        expanded = expanded.filter { File(it).isDirectory }.toSet()
    }

    suspend fun refresh() = load(listOf(vault) + expanded)

    fun run(failMessage: String, block: suspend () -> Unit) {
        scope.launch {
            try { block() } catch (e: VaultException) { snackbar.showSnackbar(e.message ?: failMessage) }
            refresh()
            SyncController.localChanged()
        }
    }

    // OpenCloud sync, when this folder is the synced one.
    val syncStatus by SyncController.status.collectAsState()
    val syncChanges by SyncController.changes.collectAsState()
    var account by remember(vault) { mutableStateOf<Account?>(null) }
    LaunchedEffect(vault, syncStatus) {
        account = withContext(Dispatchers.IO) { SyncController.account() }?.takeIf { it.localDir == vault }
    }
    var accountDialog by remember { mutableStateOf(false) }
    var iconDialog by remember { mutableStateOf(false) }
    var tokenDialog by remember { mutableStateOf(false) }
    // Pull-to-refresh time while its sync runs; cleared when a later sync finishes.
    var pulledAt by remember { mutableStateOf(0L) }
    val pulled = pulledAt > 0 && when (val s = syncStatus) {
        is SyncStatus.Done -> s.at < pulledAt
        is SyncStatus.Failed -> s.at < pulledAt
        else -> true
    }

    LaunchedEffect(vault, sort, resumes, syncChanges) { refresh() }

    fun toggle(dir: Entry) {
        if (dir.path in expanded) {
            expanded = expanded - dir.path
        } else {
            expanded = expanded + dir.path
            scope.launch { load(listOf(dir.path)) }
        }
    }

    fun rows(dir: String, depth: Int): List<Row> = children[dir].orEmpty().flatMap { e ->
        listOf(Row(e, depth)) + if (e.isDir && e.path in expanded) rows(e.path, depth + 1) else emptyList()
    }

    if (expanded.isNotEmpty()) BackHandler { expanded = emptySet() }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text(File(vault).name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (account != null) SyncLine(syncStatus)
                    }
                },
                actions = {
                    IconButton(onClick = onSearch) { Icon(Icons.Filled.Search, "Search") }
                    IconButton(onClick = onTasks) { Icon(Icons.Filled.Checklist, "Tasks") }
                    Box {
                        IconButton(onClick = { sortMenu = true }) { Icon(Icons.AutoMirrored.Outlined.Sort, "Sort") }
                        DropdownMenu(sortMenu, onDismissRequest = { sortMenu = false }) {
                            for ((order, label) in listOf(SortOrder.NAME to "By name", SortOrder.MODIFIED to "Last modified first")) {
                                DropdownMenuItem(
                                    text = { Text(label) },
                                    leadingIcon = { RadioButton(selected = sort == order, onClick = null) },
                                    onClick = {
                                        sortMenu = false
                                        sort = order
                                        prefs.sort = order
                                    },
                                )
                            }
                        }
                    }
                    Box {
                        IconButton(onClick = { moreMenu = true }) { Icon(Icons.Filled.MoreVert, "More") }
                        DropdownMenu(moreMenu, onDismissRequest = { moreMenu = false }) {
                            DropdownMenuItem(
                                text = { Text("New folder") },
                                leadingIcon = { Icon(Icons.Outlined.CreateNewFolder, null) },
                                onClick = { moreMenu = false; naming = Naming.NewFolder(vault) },
                            )
                            DropdownMenuItem(
                                text = { Text("New table view") },
                                leadingIcon = { Icon(Icons.Outlined.TableChart, null) },
                                onClick = { moreMenu = false; naming = Naming.NewTableView(vault) },
                            )
                            if (account != null) {
                                DropdownMenuItem(
                                    text = { Text("OpenCloud…") },
                                    leadingIcon = { Icon(Icons.Outlined.Cloud, null) },
                                    onClick = { moreMenu = false; accountDialog = true },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text("Change notes folder…") },
                                leadingIcon = { Icon(Icons.Outlined.FolderOpen, null) },
                                onClick = { moreMenu = false; onChangeFolder() },
                            )
                            DropdownMenuItem(
                                text = { Text("App icon…") },
                                leadingIcon = { Icon(Icons.Outlined.Palette, null) },
                                onClick = { moreMenu = false; iconDialog = true },
                            )
                        }
                    }
                },
            )
        },
        floatingActionButton = {
            FloatingActionButton(onClick = { naming = Naming.NewNote(vault) }) {
                Icon(Icons.Filled.Add, "New note")
            }
        },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { pad ->
        PullToRefreshBox(
            isRefreshing = refreshing || pulled,
            onRefresh = {
                scope.launch {
                    refreshing = true
                    refresh()
                    refreshing = false
                }
                // Pulling down also syncs; the spinner stays until it finishes.
                if (account != null) {
                    pulledAt = System.currentTimeMillis()
                    SyncController.request()
                }
            },
            modifier = Modifier.padding(pad).fillMaxSize(),
        ) {
            val err = error
            if (err != null) {
                Column(Modifier.padding(24.dp)) {
                    Text("Can't open the notes folder", style = MaterialTheme.typography.titleMedium)
                    Text(err, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    TextButton(onClick = onChangeFolder) { Text("Choose another folder") }
                }
            } else if (children[vault]?.isEmpty() == true) {
                Text(
                    "No notes yet. Tap + to write one.",
                    Modifier.padding(24.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            LazyColumn(Modifier.fillMaxSize()) {
                items(rows(vault, 0), key = { it.entry.path }) { (e, depth) ->
                    Box {
                        EntryRow(
                            e, depth, open = e.path in expanded,
                            onClick = { if (e.isDir) toggle(e) else onOpen(e) },
                            onLongClick = { menuFor = e.path },
                        )
                        DropdownMenu(menuFor == e.path, onDismissRequest = { menuFor = null }) {
                            if (e.isDir) {
                                DropdownMenuItem(
                                    text = { Text("New note here") },
                                    leadingIcon = { Icon(Icons.Outlined.NoteAdd, null) },
                                    onClick = { menuFor = null; naming = Naming.NewNote(e.path) },
                                )
                                DropdownMenuItem(
                                    text = { Text("New folder here") },
                                    leadingIcon = { Icon(Icons.Outlined.CreateNewFolder, null) },
                                    onClick = { menuFor = null; naming = Naming.NewFolder(e.path) },
                                )
                                DropdownMenuItem(
                                    text = { Text("New table view here") },
                                    leadingIcon = { Icon(Icons.Outlined.TableChart, null) },
                                    onClick = { menuFor = null; naming = Naming.NewTableView(e.path) },
                                )
                                HorizontalDivider()
                            }
                            DropdownMenuItem(
                                text = { Text("Rename") },
                                leadingIcon = { Icon(Icons.Outlined.DriveFileRenameOutline, null) },
                                onClick = { menuFor = null; naming = Naming.Rename(e) },
                            )
                            DropdownMenuItem(
                                text = { Text("Move to…") },
                                leadingIcon = { Icon(Icons.AutoMirrored.Outlined.DriveFileMove, null) },
                                onClick = { menuFor = null; moving = e },
                            )
                            DropdownMenuItem(
                                text = { Text("Move to trash") },
                                leadingIcon = { Icon(Icons.Outlined.Delete, null) },
                                onClick = {
                                    menuFor = null
                                    trashWithUndo(vault, e, snackbar, ::run)
                                },
                            )
                        }
                    }
                }
            }
        }
    }

    when (val n = naming) {
        null -> {}
        is Naming.NewNote -> NameDialog(
            "New note", "Untitled", "Create", { naming = null },
            icon = Icons.Outlined.NoteAdd, supporting = "In ${File(n.dir).name}", suffix = ".md",
        ) { name ->
            naming = null
            run("Couldn't create the note") {
                val path = withContext(Dispatchers.IO) { createNote(n.dir, name) }
                if (n.dir != vault) expanded = expanded + n.dir
                onOpen(Entry(path, File(path).nameWithoutExtension, isDir = false, isBase = false, isConflict = false))
            }
        }
        is Naming.NewFolder -> NameDialog(
            "New folder", "", "Create", { naming = null },
            icon = Icons.Outlined.CreateNewFolder, supporting = "In ${File(n.dir).name}",
        ) { name ->
            naming = null
            run("Couldn't create the folder") {
                withContext(Dispatchers.IO) { createDir(n.dir, name) }
                if (n.dir != vault) expanded = expanded + n.dir
            }
        }
        is Naming.NewTableView -> NewTableViewDialog(vault, n.dir, onDismiss = { naming = null }) { path ->
            naming = null
            if (n.dir != vault) expanded = expanded + n.dir
            onOpen(Entry(path, File(path).nameWithoutExtension, isDir = false, isBase = true, isConflict = false))
        }
        is Naming.Rename -> NameDialog(
            "Rename", n.entry.name, "Rename", { naming = null },
            icon = Icons.Outlined.DriveFileRenameOutline,
        ) { name ->
            naming = null
            run("Couldn't rename") {
                val new = withContext(Dispatchers.IO) { rename(n.entry.path, name) }
                if (n.entry.path in expanded) expanded = expanded - n.entry.path + new
            }
        }
    }

    if (iconDialog) AppIconDialog { iconDialog = false }

    val acc = account
    if (accountDialog && acc != null) {
        AlertDialog(
            onDismissRequest = { accountDialog = false },
            title = { Text("OpenCloud") },
            text = {
                Column {
                    Text("${acc.user} on ${acc.server.removePrefix("https://").trimEnd('/')}")
                    Text(
                        "Syncs ${acc.spaceName}/${Uri.decode(acc.folderUrl.trimEnd('/').substringAfterLast('/'))} " +
                            "with this folder.",
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    SyncLine(syncStatus)
                    TextButton(onClick = { accountDialog = false; tokenDialog = true }) { Text("Enter a new app token…") }
                }
            },
            confirmButton = {
                TextButton(onClick = { accountDialog = false; SyncController.request() }) { Text("Sync now") }
            },
            dismissButton = {
                TextButton(onClick = {
                    accountDialog = false
                    SyncController.disconnect()
                }) { Text("Disconnect") }
            },
        )
    }

    if (tokenDialog) {
        // An app token that expired or was revoked: replace it, keep everything else.
        NameDialog(
            "New app token", "", "Save", { tokenDialog = false },
            icon = Icons.Outlined.Cloud, label = "App token", capitalize = false,
        ) { token ->
            tokenDialog = false
            SyncController.updateToken(token)
        }
    }

    moving?.let { e ->
        BackHandler { moving = null }
        FolderChooser(
            title = "Move ${e.name}",
            start = File(e.path).parent ?: vault,
            root = vault,
            actionLabel = "Move here",
            onChoose = { dest ->
                moving = null
                run("Couldn't move") {
                    withContext(Dispatchers.IO) { moveInto(e.path, dest) }
                    if (dest != vault) expanded = expanded + dest
                }
            },
            onCancel = { moving = null },
        )
    }
}

/** Trash goes to `<vault>/.trash`; Undo moves it back. */
private fun trashWithUndo(
    vault: String,
    e: Entry,
    snackbar: SnackbarHostState,
    run: (String, suspend () -> Unit) -> Unit,
) = run("Couldn't move to trash") {
    val parent = File(e.path).parent ?: vault
    val trashed = withContext(Dispatchers.IO) { trash(vault, e.path) }
    // Refresh now, before the snackbar waits for an answer.
    run("") {}
    val r = snackbar.showSnackbar("Moved ${e.name} to trash", "Undo", duration = SnackbarDuration.Long)
    if (r == SnackbarResult.ActionPerformed) {
        withContext(Dispatchers.IO) { moveInto(trashed, parent) }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun EntryRow(e: Entry, depth: Int, open: Boolean, onClick: () -> Unit, onLongClick: () -> Unit) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        Modifier
            .fillMaxWidth()
            .combinedClickable(onClick = onClick, onLongClick = onLongClick, onLongClickLabel = "Actions")
            .padding(start = (8 + depth * 20).dp, end = 16.dp, top = 12.dp, bottom = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (e.isDir) {
            Icon(
                if (open) Icons.Filled.KeyboardArrowDown else Icons.Filled.KeyboardArrowRight,
                null, Modifier.size(20.dp), tint = muted,
            )
        } else {
            Spacer(Modifier.width(20.dp))
        }
        Spacer(Modifier.width(8.dp))
        val (icon, tint) = when {
            e.isDir -> Icons.Outlined.Folder to MaterialTheme.colorScheme.primary
            e.isConflict -> Icons.Outlined.Warning to MaterialTheme.colorScheme.error
            e.isBase -> Icons.Outlined.TableChart to muted
            else -> Icons.Outlined.Description to muted
        }
        Icon(icon, if (e.isConflict) "Sync conflict" else null, Modifier.size(22.dp), tint = tint)
        Spacer(Modifier.width(14.dp))
        Text(e.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** "Synced 2 min ago", "Syncing…" or the last error, under the folder name. */
@Composable
private fun SyncLine(status: SyncStatus) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    val (text, color) = when (status) {
        SyncStatus.Off -> return
        SyncStatus.Running -> "Syncing…" to muted
        is SyncStatus.Done -> {
            val r = status.result
            val now = System.currentTimeMillis()
            val ago = if (now - status.at < 60_000) "just now"
            else DateUtils.getRelativeTimeSpanString(status.at, now, DateUtils.MINUTE_IN_MILLIS)
            val extra = if (r.conflicts > 0) " · ${r.conflicts} conflict copies made" else ""
            "Synced $ago$extra" to muted
        }
        is SyncStatus.Failed -> "Sync failed: ${status.message}" to MaterialTheme.colorScheme.error
    }
    Text(text, style = MaterialTheme.typography.bodySmall, color = color, maxLines = 1, overflow = TextOverflow.Ellipsis)
}
