package io.github.michaelmassoni.jotdown

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.core.content.IntentCompat
import io.github.michaelmassoni.jotdown.opencloud.AccountStore
import io.github.michaelmassoni.jotdown.opencloud.SyncWorker
import uniffi.jotdown_ffi.attachmentPath
import uniffi.jotdown_ffi.imageMarkdown
import uniffi.jotdown_ffi.inboxAdd
import uniffi.jotdown_ffi.inboxPath
import java.io.File
import kotlin.concurrent.thread

/**
 * "Share to Jotdown": shared text, links and images are added to the
 * notes folder's Inbox note (core `capture`), with no screen of its own,
 * just a confirmation toast. Images go to the attachments folder.
 */
class ShareActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val vault = Prefs(this).vault
        if (vault == null || !Environment.isExternalStorageManager()) {
            Toast.makeText(this, "Open Jotdown first to choose your notes folder", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        val share = intent
        thread {
            val ok = try {
                add(vault, share)
                true
            } catch (e: Exception) {
                false
            }
            runOnUiThread {
                Toast.makeText(this, if (ok) "Added to Inbox" else "Couldn't add it to the Inbox", Toast.LENGTH_SHORT).show()
                if (ok && AccountStore(this).connected()) SyncWorker.syncSoon(this)
                finish()
            }
        }
    }

    private fun add(vault: String, share: Intent) {
        val image = if (share.type?.startsWith("image/") == true) {
            IntentCompat.getParcelableExtra(share, Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            null
        }
        if (image != null) {
            val inbox = inboxPath(vault)
            val ext = android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(contentResolver.getType(image)) ?: "jpg"
            val stamp = java.text.SimpleDateFormat("yyyy-MM-dd HHmmss", java.util.Locale.ROOT).format(java.util.Date())
            val target = attachmentPath(vault, inbox, "Image $stamp.$ext")
            contentResolver.openInputStream(image)?.use { input -> File(target).outputStream().use { input.copyTo(it) } }
            inboxAdd(vault, "", null, imageMarkdown(inbox, target))
            return
        }
        val text = share.getStringExtra(Intent.EXTRA_TEXT) ?: share.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
            ?: throw IllegalArgumentException("nothing shared")
        inboxAdd(vault, text, share.getStringExtra(Intent.EXTRA_SUBJECT), null)
    }
}
