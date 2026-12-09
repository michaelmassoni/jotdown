package io.github.michaelmassoni.jotdown

import android.os.FileObserver
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.Editable
import android.text.TextWatcher
import android.util.Log
import android.view.ViewTreeObserver
import android.widget.EditText
import io.github.michaelmassoni.jotdown.opencloud.SyncController
import uniffi.jotdown_ffi.VaultException
import uniffi.jotdown_ffi.readNote
import uniffi.jotdown_ffi.writeNote
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors

sealed interface SaveStatus {
    data object Saved : SaveStatus
    data object Edited : SaveStatus
    /** Changed on disk too; saving waits until the user picks a version. */
    data object Conflict : SaveStatus
    data class Error(val message: String) : SaveStatus
}

/**
 * One open note in an [EditText]: autosave shortly after typing stops, a
 * synchronous save when the app leaves the foreground, and reloads when a
 * sync client changes the file.
 *
 * As on Linux (`linux/src/editor.rs`), a disk text matching one we wrote or
 * loaded is our own. Any other change reloads the note, unless there are
 * unsaved edits: then it's a conflict and nothing is written until the user
 * chooses. Every write first checks that the disk still holds a known
 * version, so a sync change that lands just before an autosave is never
 * overwritten.
 */
class NoteSession(
    val path: String,
    private val edit: EditText,
    private val onStatus: (SaveStatus) -> Unit,
    private val onConflict: () -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())
    private val file = File(path)

    /** Hashes of the last few texts written or loaded. Read on the writer thread too. */
    private val known = ArrayDeque<Int>()
    private var dirty = false
    private var loading = false
    private var inConflict = false
    /** Bumped by each [setText], so a long note still loading stops when replaced. */
    private var loadGen = 0
    private val saveLater = Runnable { save() }

    private val watcher = object : TextWatcher {
        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
        override fun afterTextChanged(s: Editable?) {
            if (loading) return
            if (!dirty && !inConflict) onStatus(SaveStatus.Edited)
            dirty = true
            main.removeCallbacks(saveLater)
            main.postDelayed(saveLater, AUTOSAVE_DELAY_MS)
        }
    }

    // Sync clients write a temp file and rename it over the note (MOVED_TO);
    // others rewrite in place (CLOSE_WRITE). Our own saves land here too and
    // are recognised by their hash.
    private val observer = object : FileObserver(file.parentFile ?: file, CLOSE_WRITE or MOVED_TO) {
        override fun onEvent(event: Int, name: String?) {
            if (name == file.name) main.post { checkDisk() }
        }
    }

    // FileObserver misses some changes (a file moved in from another folder
    // raises no event through Android's storage layer), so also compare the
    // file's timestamp and size every couple of seconds while it's shown.
    private var stamp = 0L to 0L
    private var polling = false
    private val poll = object : Runnable {
        override fun run() {
            val now = file.lastModified() to file.length()
            if (now != stamp) {
                stamp = now
                checkDisk()
            }
            if (polling) main.postDelayed(this, POLL_MS)
        }
    }

    /** Shows [text] (as read from disk) and starts autosave and watching. */
    fun start(text: String) {
        remember(text)
        setText(text, 0)
        edit.addTextChangedListener(watcher)
        observer.startWatching()
        stamp = file.lastModified() to file.length()
        startPolling()
    }

    fun stop() {
        pause()
        observer.stopWatching()
        edit.removeTextChangedListener(watcher)
    }

    /** App back in front: catch up on changes made meanwhile. */
    fun resume() {
        checkDisk()
        startPolling()
    }

    /** App leaving the foreground (it may be killed): save now. */
    fun pause() {
        polling = false
        main.removeCallbacks(poll)
        if (inConflict) keepBoth() else flush()
    }

    private fun startPolling() {
        if (polling) return
        polling = true
        main.postDelayed(poll, POLL_MS)
    }

    private fun remember(text: String) = synchronized(known) {
        known.addLast(text.hashCode())
        while (known.size > 8) known.removeFirst()
    }

    private fun isKnown(text: String) = synchronized(known) { text.hashCode() in known }

    /**
     * Shows [text]. EditText lays out the whole text before its first draw
     * (about 3 µs a character on the emulator, so ~1 s for a 400 KB note), so
     * long notes show their start at once and the rest is appended a chunk
     * per frame; appending at the end only lays out the new part. Typing waits
     * until it's all in (no edit can land in the wrong place, and nothing
     * saves a partial note).
     */
    private fun setText(text: String, cursor: Int) {
        val gen = ++loadGen
        val t0 = SystemClock.elapsedRealtimeNanos()
        loading = true
        dirty = false
        fun done() {
            edit.setSelection(cursor.coerceIn(0, edit.length()))
            loading = false
            perf { "loaded ${text.length} chars in ${(SystemClock.elapsedRealtimeNanos() - t0) / 1000} µs" }
        }
        perfFirstDraw(t0)
        if (text.length <= FIRST_CHUNK) {
            edit.setText(text)
            done()
            return
        }
        var end = lineEnd(text, FIRST_CHUNK)
        val inputType = edit.inputType
        edit.setText(text.substring(0, end))
        edit.keyListener = null
        fun step() {
            if (gen != loadGen) return // a newer text replaced this one
            val next = lineEnd(text, end + CHUNK)
            edit.text.append(text, end, next)
            end = next
            if (end < text.length) {
                main.post(::step)
            } else {
                edit.inputType = inputType // restores the key listener
                done()
            }
        }
        main.post(::step)
    }

    /** Just past the line break at or after [from], or the text's end. */
    private fun lineEnd(text: String, from: Int): Int {
        if (from >= text.length) return text.length
        val nl = text.indexOf('\n', from)
        return if (nl < 0) text.length else nl + 1
    }

    private fun perfFirstDraw(t0: Long) {
        if (!PERF) return
        edit.viewTreeObserver.addOnPreDrawListener(object : ViewTreeObserver.OnPreDrawListener {
            override fun onPreDraw(): Boolean {
                edit.viewTreeObserver.removeOnPreDrawListener(this)
                perf { "first draw after ${(SystemClock.elapsedRealtimeNanos() - t0) / 1000} µs" }
                return true
            }
        })
    }

    /** The text to write, or null when there's nothing to save (or a conflict is open). */
    private fun snapshot(): String? {
        main.removeCallbacks(saveLater)
        if (!dirty || inConflict) return null
        val text = edit.text.toString()
        remember(text)
        dirty = false
        return text
    }

    /** Runs on the writer thread: writes unless the disk holds a version we don't know. */
    private fun writeChecked(text: String): Boolean {
        val disk = try { readNote(path) } catch (_: VaultException) { null } // missing: (re)create it
        if (disk != null && !isKnown(disk)) return false
        writeNote(path, text)
        return true
    }

    private fun failed(e: VaultException) {
        dirty = true
        onStatus(SaveStatus.Error(e.message ?: "couldn't save"))
    }

    private fun conflict() {
        dirty = true
        if (inConflict) return
        inConflict = true
        main.removeCallbacks(saveLater)
        onStatus(SaveStatus.Conflict)
        onConflict()
    }

    /** Saves on the writer thread; writes stay in order. */
    fun save() {
        val text = snapshot() ?: return
        io.execute {
            try {
                val wrote = writeChecked(text)
                if (wrote) SyncController.localChanged()
                main.post {
                    when {
                        !wrote -> conflict()
                        !dirty -> onStatus(SaveStatus.Saved)
                    }
                }
            } catch (e: VaultException) {
                main.post { failed(e) }
            }
        }
    }

    /** Saves now and waits. */
    fun flush() {
        val text = snapshot() ?: return
        try {
            if (io.submit<Boolean> { writeChecked(text) }.get()) {
                onStatus(SaveStatus.Saved)
                SyncController.localChanged()
            } else {
                conflict()
            }
        } catch (e: ExecutionException) {
            (e.cause as? VaultException)?.let(::failed) ?: throw e
        }
    }

    /** Looks for a change made outside Jotdown (watcher event, poll, or app resumed). */
    fun checkDisk() {
        io.execute {
            val text = try { readNote(path) } catch (_: VaultException) { return@execute } // gone: keep ours
            main.post {
                when {
                    isKnown(text) -> {}
                    dirty || inConflict -> conflict()
                    else -> reload(text)
                }
            }
        }
    }

    /** Replaces the text with the disk version, keeping the cursor roughly in place. */
    private fun reload(text: String) {
        main.removeCallbacks(saveLater)
        inConflict = false
        remember(text)
        setText(text, edit.selectionStart)
        onStatus(SaveStatus.Saved)
    }

    private fun loadDisk() {
        io.execute {
            val text = try { readNote(path) } catch (_: VaultException) { return@execute }
            main.post { reload(text) }
        }
    }

    /** Conflict answer: overwrite the other version with ours. */
    fun keepMine() {
        if (!inConflict) return
        inConflict = false
        // The disk version becomes "known", so the checked write goes ahead.
        io.execute {
            try { readNote(path).let(::remember) } catch (_: VaultException) {}
            main.post { save() }
        }
    }

    /** Conflict answer: drop our unsaved edits. */
    fun useTheirs() {
        if (!inConflict) return
        dirty = false
        loadDisk()
    }

    /** Conflict answer: ours goes to a conflict copy beside the note, then theirs loads. */
    fun keepBoth() {
        if (!inConflict) return
        val text = edit.text.toString()
        val stampText = SimpleDateFormat("yyyy-MM-dd HHmm", Locale.ROOT).format(Date())
        try {
            io.submit {
                val dir = file.parentFile ?: file
                var copy = File(dir, "${file.nameWithoutExtension} (conflict $stampText).md")
                var n = 2
                while (copy.exists()) copy = File(dir, "${file.nameWithoutExtension} (conflict $stampText $n).md").also { n++ }
                writeNote(copy.path, text)
            }.get()
        } catch (e: ExecutionException) {
            (e.cause as? VaultException)?.let(::failed) ?: throw e
            return
        }
        dirty = false
        loadDisk()
    }

    companion object {
        const val AUTOSAVE_DELAY_MS = 500L
        const val POLL_MS = 2000L
        /** Characters shown at once, then appended per frame, when opening a long note. */
        const val FIRST_CHUNK = 8_000
        const val CHUNK = 4_000

        /** Timing logs: `adb shell setprop log.tag.jotdown DEBUG`. */
        val PERF get() = Log.isLoggable("jotdown", Log.DEBUG)
        inline fun perf(msg: () -> String) { if (PERF) Log.d("jotdown", msg()) }

        /** One writer for all notes, so saves land in the order they were made. */
        private val io = Executors.newSingleThreadExecutor { r -> Thread(r, "jotdown-io") }
    }
}
