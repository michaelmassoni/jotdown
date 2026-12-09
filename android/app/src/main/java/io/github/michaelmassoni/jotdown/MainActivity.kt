package io.github.michaelmassoni.jotdown

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import android.provider.Settings
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

class MainActivity : ComponentActivity() {
    private lateinit var prefs: Prefs
    private var hasAccess by mutableStateOf(false)

    /** Bumped on every resume so screens re-read folders a sync client may have changed. */
    private var resumes by mutableIntStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        prefs = Prefs(this)
        hasAccess = Environment.isExternalStorageManager()
        setContent {
            JotdownTheme {
                Surface(Modifier.fillMaxSize()) { App() }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        hasAccess = Environment.isExternalStorageManager()
        resumes++
    }

    @Composable
    private fun App() {
        var vault by rememberSaveable { mutableStateOf(prefs.vault) }
        var choosing by rememberSaveable { mutableStateOf(false) }
        // The open note, if any. The holder keeps the tree's open folders and scroll
        // position while the editor is showing.
        val holder = rememberSaveableStateHolder()
        var note by rememberSaveable { mutableStateOf<String?>(null) }
        val current = vault
        when {
            !hasAccess -> AccessScreen {
                startActivity(
                    Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName")),
                )
            }
            current == null || choosing -> {
                if (current != null) BackHandler { choosing = false }
                FolderChooser(
                    title = "Choose notes folder",
                    start = current ?: Storage.primary,
                    root = null,
                    actionLabel = "Use this folder",
                    onChoose = {
                        prefs.vault = it
                        vault = it
                        choosing = false
                    },
                    onCancel = if (current != null) ({ choosing = false }) else null,
                )
            }
            note != null -> EditorScreen(note!!, onClose = { note = null })
            else -> holder.SaveableStateProvider("tree:$current") { VaultScreen(
                vault = current,
                prefs = prefs,
                resumes = resumes,
                onChangeFolder = { choosing = true },
                onOpen = { entry ->
                    if (entry.isBase) {
                        Toast.makeText(this, "Bases views aren't on Android yet", Toast.LENGTH_SHORT).show()
                    } else {
                        note = entry.path
                    }
                },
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
