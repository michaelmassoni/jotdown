package io.github.michaelmassoni.jotdown

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.TextButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import io.github.michaelmassoni.jotdown.opencloud.AccountStore
import io.github.michaelmassoni.jotdown.opencloud.SyncController
import io.github.michaelmassoni.jotdown.opencloud.SyncWorker
import io.github.michaelmassoni.jotdown.opencloud.ConnectScreen

class MainActivity : ComponentActivity() {
    private lateinit var prefs: Prefs

    private var hasAccess by mutableStateOf(false)

    /** Bumped on every resume so screens re-read folders a sync client may have changed. */
    private var resumes by mutableIntStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        prefs = Prefs(this)
        SyncController.init(this)
        if (AccountStore(this).connected()) SyncWorker.schedule(this)
        hasAccess = Environment.isExternalStorageManager()
        setContent {
            JotdownTheme {
                Surface(Modifier.fillMaxSize()) { App() }
            }
        }
    }

    override fun onStop() {
        super.onStop()
        // Leaving the app: make sure the last edits reach the server.
        if (AccountStore(this).connected()) SyncWorker.syncSoon(this)
    }

    override fun onResume() {
        super.onResume()
        hasAccess = Environment.isExternalStorageManager()
        resumes++
        // Catch up with the server whenever the app comes back.
        SyncController.request()
    }

    @Composable
    private fun App() {
        var vault by rememberSaveable { mutableStateOf(prefs.vault) }
        // Choosing where notes live: "" (ask), "phone", "opencloud"; null when not choosing.
        var choosing by rememberSaveable { mutableStateOf<String?>(null) }
        // The open note, if any. The holder keeps the tree's open folders and scroll
        // position while the editor is showing.
        val holder = rememberSaveableStateHolder()
        // Open notes, newest last: following a link pushes, Back pops.
        var stack by rememberSaveable { mutableStateOf(listOf<String>()) }
        val note = stack.lastOrNull()
        var searching by rememberSaveable { mutableStateOf(false) }
        var tasks by rememberSaveable { mutableStateOf(false) }
        // Open the next note at this line (from the Tasks view): path to line.
        var jump by rememberSaveable { mutableStateOf<Pair<String, Int>?>(null) }
        val current = vault
        when {
            !hasAccess -> AccessScreen {
                startActivity(
                    Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName")),
                )
            }
            current == null || choosing != null -> {
                val cancel: (() -> Unit)? = if (current != null) ({ choosing = null }) else null
                fun use(dir: String) {
                    prefs.vault = dir
                    vault = dir
                    choosing = null
                }
                when (choosing) {
                    "phone" -> {
                        BackHandler { choosing = "" }
                        FolderChooser(
                            title = "Choose notes folder",
                            start = current ?: Storage.primary,
                            root = null,
                            actionLabel = "Use this folder",
                            onChoose = ::use,
                            onCancel = { choosing = "" },
                        )
                    }
                    "opencloud" -> ConnectScreen(
                        onDone = { account ->
                            SyncController.connect(account)
                            use(account.localDir)
                        },
                        onCancel = { choosing = "" },
                    )
                    else -> {
                        if (cancel != null) BackHandler(onBack = cancel)
                        SourceScreen(
                            onPhone = { choosing = "phone" },
                            onOpenCloud = { choosing = "opencloud" },
                            onCancel = cancel,
                        )
                    }
                }
            }
            note != null && note.endsWith(".base", ignoreCase = true) -> key(note) {
                BaseScreen(
                    note, current, resumes,
                    onOpenNote = { stack = stack + it },
                    onClose = { stack = stack.dropLast(1) },
                )
            }
            note != null -> key(note) {
                EditorScreen(
                    note, current,
                    startLine = jump?.takeIf { it.first == note }?.second ?: 0,
                    onClose = { stack = stack.dropLast(1) },
                    onOpenNote = { stack = stack + it },
                )
            }
            searching -> SearchScreen(current, onOpen = { stack = listOf(it); searching = false }, onClose = { searching = false })
            tasks -> TasksScreen(current, onOpen = { p, line -> jump = p to line; stack = listOf(p) }, onClose = { tasks = false })
            else -> holder.SaveableStateProvider("tree:$current") { VaultScreen(
                vault = current,
                prefs = prefs,
                resumes = resumes,
                onChangeFolder = { choosing = "" },
                onSearch = { searching = true },
                onTasks = { tasks = true },
                onOpen = { entry -> stack = listOf(entry.path) },
            ) }
        }
    }
}

/** First run: explain and ask for All-files access. */
@Composable
private fun AccessScreen(onGrant: () -> Unit) {
    Column(
        Modifier.safeDrawingPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text("Welcome to Jotdown", style = MaterialTheme.typography.headlineMedium)
        Text(
            "Jotdown edits a plain folder of Markdown notes, the same folder your sync app " +
                "(Syncthing, Nextcloud, …) keeps up to date. To read and write that folder " +
                "directly, Android needs you to allow \"All files access\".",
        )
        Text("Jotdown only touches the folder you choose next.", style = MaterialTheme.typography.bodyMedium)
        Button(onClick = onGrant) { Text("Allow access") }
    }
}

/** Where the notes live: a folder on the phone, or an OpenCloud folder Jotdown syncs. */
@Composable
private fun SourceScreen(onPhone: () -> Unit, onOpenCloud: () -> Unit, onCancel: (() -> Unit)?) {
    Column(
        Modifier.safeDrawingPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text("Where are your notes?", style = MaterialTheme.typography.headlineMedium)
        SourceCard(
            "A folder on this phone",
            "Kept up to date by your sync app (Syncthing, Nextcloud, …), or just on this phone.",
            onPhone,
        )
        SourceCard(
            "OpenCloud",
            "Jotdown keeps a copy of an OpenCloud folder on this phone and syncs it.",
            onOpenCloud,
        )
        if (onCancel != null) TextButton(onClick = onCancel) { Text("Cancel") }
    }
}

@Composable
private fun SourceCard(title: String, body: String, onClick: () -> Unit) {
    OutlinedCard(onClick = onClick, modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium)
            Text(body, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
