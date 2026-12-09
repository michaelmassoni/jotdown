package io.github.michaelmassoni.jotdown.opencloud

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

sealed interface SyncStatus {
    /** No OpenCloud folder connected. */
    data object Off : SyncStatus
    data object Running : SyncStatus
    data class Done(val at: Long, val result: SyncResult) : SyncStatus
    data class Failed(val at: Long, val message: String) : SyncStatus
}

/**
 * Runs [SyncEngine] for the connected account, one run at a time on its own
 * thread. Requests coalesce: a burst of saves gives one sync a few seconds
 * after the last.
 */
object SyncController {
    private lateinit var app: Context
    private val exec = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "jotdown-sync") }
    private var pending: ScheduledFuture<*>? = null

    private val _status = MutableStateFlow<SyncStatus>(SyncStatus.Off)
    val status: StateFlow<SyncStatus> = _status

    /** Bumped after a run that changed local files, so screens re-read folders. */
    private val _changes = MutableStateFlow(0)
    val changes: StateFlow<Int> = _changes

    fun init(context: Context) {
        app = context.applicationContext
    }

    fun account(): Account? = AccountStore(app).load()

    private fun stateFile() = File(app.filesDir, "opencloud-sync.tsv")

    /** Syncs after [delayMs], replacing any sync still waiting to start. */
    fun request(delayMs: Long = 0) {
        synchronized(this) {
            pending?.cancel(false)
            pending = exec.schedule(::runOnce, delayMs, TimeUnit.MILLISECONDS)
        }
    }

    /** A note was saved or a file changed locally. */
    fun localChanged() {
        if (_status.value != SyncStatus.Off) request(LOCAL_CHANGE_DELAY_MS)
    }

    /** Connects [account]: stores it and starts the first sync. */
    fun connect(account: Account) {
        exec.execute { stateFile().delete() }
        AccountStore(app).save(account)
        _status.value = SyncStatus.Running
        request()
        SyncWorker.schedule(app)
    }

    /** Replaces the app token (an old one expired or was revoked) and syncs. */
    fun updateToken(token: String) {
        exec.execute {
            val store = AccountStore(app)
            store.load()?.let { store.save(it.copy(token = token.trim())) }
        }
        request()
    }

    /** Stops syncing; the local files stay. */
    fun disconnect() {
        synchronized(this) { pending?.cancel(false) }
        SyncWorker.cancel(app)
        exec.execute {
            AccountStore(app).clear()
            stateFile().delete()
            _status.value = SyncStatus.Off
        }
    }

    /** Syncs now on the sync thread and waits (for the background worker). */
    fun syncNow(): SyncStatus {
        exec.submit(::runOnce).get()
        return _status.value
    }

    private fun runOnce() {
        val account = account() ?: run { _status.value = SyncStatus.Off; return }
        _status.value = SyncStatus.Running
        _status.value = try {
            val r = SyncEngine(account, stateFile()).run()
            if (r.downloaded + r.deleted + r.conflicts > 0) _changes.value++
            SyncStatus.Done(System.currentTimeMillis(), r)
        } catch (e: SyncException) {
            SyncStatus.Failed(System.currentTimeMillis(), e.message ?: "sync failed")
        } catch (e: Exception) {
            SyncStatus.Failed(System.currentTimeMillis(), e.message ?: e.javaClass.simpleName)
        }
    }

    private const val LOCAL_CHANGE_DELAY_MS = 3_000L
}
