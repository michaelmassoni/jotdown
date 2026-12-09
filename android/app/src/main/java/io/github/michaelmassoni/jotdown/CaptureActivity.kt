package io.github.michaelmassoni.jotdown

import android.os.Bundle
import android.os.Environment
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import io.github.michaelmassoni.jotdown.opencloud.AccountStore
import io.github.michaelmassoni.jotdown.opencloud.SyncWorker
import uniffi.jotdown_ffi.inboxAdd
import kotlin.concurrent.thread

/** Quick capture from the home screen widget: type a line, it's added to the Inbox note. */
class CaptureActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val vault = Prefs(this).vault
        if (vault == null || !Environment.isExternalStorageManager()) {
            Toast.makeText(this, "Open Jotdown first to choose your notes folder", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        setContent {
            JotdownTheme {
                var text by remember { mutableStateOf("") }
                val focus = remember { FocusRequester() }
                LaunchedEffect(Unit) { focus.requestFocus() }
                AlertDialog(
                    onDismissRequest = { finish() },
                    title = { Text("Add to Inbox") },
                    text = {
                        OutlinedTextField(
                            text, { text = it },
                            Modifier.fillMaxWidth().heightIn(min = 96.dp).focusRequester(focus),
                            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                        )
                    },
                    confirmButton = {
                        TextButton(onClick = { add(vault, text) }, enabled = text.isNotBlank()) { Text("Add") }
                    },
                    dismissButton = { TextButton(onClick = { finish() }) { Text("Cancel") } },
                )
            }
        }
    }

    private fun add(vault: String, text: String) {
        thread {
            val ok = try {
                inboxAdd(vault, text, null, null)
                true
            } catch (_: Exception) {
                false
            }
            runOnUiThread {
                Toast.makeText(this, if (ok) "Added to Inbox" else "Couldn't add it to the Inbox", Toast.LENGTH_SHORT).show()
                if (ok && AccountStore(this).connected()) SyncWorker.syncSoon(this)
                finish()
            }
        }
    }
}
