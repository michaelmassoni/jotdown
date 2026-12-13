package io.github.michaelmassoni.jotdown

import android.os.Environment
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.CreateNewFolder
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.jotdown_ffi.Entry
import uniffi.jotdown_ffi.VaultException
import uniffi.jotdown_ffi.createDir
import uniffi.jotdown_ffi.listSubdirs
import java.io.File

/** Where notes folders usually live on a phone. */
object Storage {
    val primary: String = Environment.getExternalStorageDirectory().path

    /** Shortcuts that exist on this phone: common sync folders and SD cards. */
    fun shortcuts(): List<Pair<String, String>> {
        val p = primary
        val nextcloud = File("$p/Android/media/com.nextcloud.client/nextcloud")
        val candidates = buildList {
            add("Phone" to p)
            add("Documents" to "$p/Documents")
            add("Sync" to "$p/Sync")
            add("Syncthing" to "$p/Syncthing")
            add("Notes" to "$p/Notes")
            add("Obsidian" to "$p/Documents/Obsidian")
            // Nextcloud keeps one folder per account here.
            nextcloud.listFiles()?.filter { it.isDirectory }?.forEach { add("Nextcloud: ${it.name.substringBefore('@')}" to it.path) }
            File("/storage").listFiles()
                ?.filter { it.isDirectory && it.name != "emulated" && it.name != "self" && it.canRead() }
                ?.forEach { add("SD card ${it.name}" to it.path) }
        }
        return candidates.filter { File(it.second).isDirectory }
    }
}

/**
 * Browse folders and pick one. With [root] set (moving notes), browsing
 * stays inside it; without, it covers the whole phone storage.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FolderChooser(
    title: String,
    start: String,
    root: String?,
    actionLabel: String,
    onChoose: (String) -> Unit,
    onCancel: (() -> Unit)?,
    /** Shown above the folder list (an explanation, or an error). */
    note: String? = null,
) {
    var dir by rememberSaveable { mutableStateOf(start) }
    var subdirs by remember { mutableStateOf<List<Entry>>(emptyList()) }
    var reload by remember { mutableStateOf(0) }
    var naming by remember { mutableStateOf(false) }
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    val shortcuts = remember(root) { if (root == null) Storage.shortcuts() else emptyList() }
    val top = root ?: "/storage"

    LaunchedEffect(dir, reload) {
        subdirs = withContext(Dispatchers.IO) {
            try { listSubdirs(dir) } catch (_: VaultException) { emptyList() }
        }
    }

    fun up() { dir = File(dir).parent ?: dir }
    // Stop at [root], or (choosing a vault) where the parent can't be listed, e.g. /storage/emulated.
    val canGoUp = dir != top && dir.startsWith(top) && File(dir).parentFile?.list() != null

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            displayPath(dir, root),
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 1,
                            overflow = TextOverflow.StartEllipsis,
                        )
                    }
                },
                navigationIcon = {
                    when {
                        canGoUp -> IconButton(onClick = ::up) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Up one folder") }
                        onCancel != null -> IconButton(onClick = onCancel) { Icon(Icons.Filled.Close, "Cancel") }
                    }
                },
                actions = {
                    IconButton(onClick = { naming = true }) { Icon(Icons.Outlined.CreateNewFolder, "New folder") }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
        bottomBar = {
            Row(
                Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp),
                horizontalArrangement = Arrangement.End,
            ) {
                if (onCancel != null) TextButton(onClick = onCancel) { Text("Cancel") }
                Spacer(Modifier.width(8.dp))
                Button(onClick = { onChoose(dir) }) { Text(actionLabel) }
            }
        },
    ) { pad ->
        Column(Modifier.padding(pad).fillMaxSize()) {
            note?.let {
                Text(it, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (shortcuts.isNotEmpty()) {
                Row(
                    Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    shortcuts.forEach { (label, path) ->
                        SuggestionChip(onClick = { dir = path }, label = { Text(label) })
                    }
                }
            }
            if (subdirs.isEmpty()) {
                Text(
                    "No folders here",
                    Modifier.padding(24.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            LazyColumn(Modifier.fillMaxSize()) {
                items(subdirs, key = { it.path }) { e ->
                    Row(
                        Modifier.fillMaxWidth().clickable { dir = e.path }.padding(horizontal = 16.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Outlined.Folder, null, tint = MaterialTheme.colorScheme.primary)
                        Spacer(Modifier.width(16.dp))
                        Text(e.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }

    if (naming) {
        NameDialog(
            title = "New folder",
            initial = "",
            confirm = "Create",
            onDismiss = { naming = false },
            icon = Icons.Outlined.CreateNewFolder,
        ) { name ->
            naming = false
            scope.launch {
                try {
                    dir = withContext(Dispatchers.IO) { createDir(dir, name) }
                    reload++
                } catch (e: VaultException) {
                    snackbar.showSnackbar(e.message ?: "Couldn't create the folder")
                }
            }
        }
    }
}

/** A path for display: relative to [root] when given, else with the storage prefix shortened. */
fun displayPath(path: String, root: String?): String = when {
    root != null && path == root -> File(root).name
    root != null && path.startsWith("$root/") -> File(root).name + "/" + path.removePrefix("$root/")
    path.startsWith(Storage.primary) -> "Phone" + path.removePrefix(Storage.primary)
    else -> path
}
