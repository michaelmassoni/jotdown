package io.github.michaelmassoni.jotdown.opencloud

import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import uniffi.jotdown_ffi.SyncAction
import uniffi.jotdown_ffi.SyncRemote
import uniffi.jotdown_ffi.SyncState
import uniffi.jotdown_ffi.VaultException
import uniffi.jotdown_ffi.trash
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** What one sync run did. */
data class SyncResult(val uploaded: Int, val downloaded: Int, val deleted: Int, val conflicts: Int, val skipped: Int, val moved: Int = 0)

/**
 * One two-way sync of [account]'s folder: list the server (skipping folders
 * whose etag hasn't changed), let the Rust planner (`core/src/sync.rs`)
 * decide, then carry out each action and record it in the state file.
 * Blocking: run it on a background thread, one at a time.
 */
class SyncEngine(private val account: Account, private val stateFile: File) {
    private val dav = WebDav(account.creds)
    private val root = account.folderUrl.toHttpUrl()
    private val local = File(account.localDir)

    fun run(): SyncResult {
        if (!local.isDirectory) throw SyncException("the folder ${local.path} is missing")
        val state = try {
            SyncState(stateFile.path)
        } catch (e: VaultException) {
            throw SyncException("can't read the sync state (${e.message})")
        }
        val (remote, dirEtags) = listRemote(state)
        val label = SimpleDateFormat("yyyy-MM-dd HHmm", Locale.ROOT).format(Date())
        val actions = state.plan(local.path, remote, label)

        var up = 0
        var down = 0
        var del = 0
        var moved = 0
        var conflicts = 0
        var skipped = 0
        val removed = mutableSetOf<String>()
        for (a in actions) {
            try {
                when (a) {
                    // Recorded at once (etag unknown, so it's listed next time): a folder
                    // deleted later on one side must not look new on the other.
                    is SyncAction.MkdirRemote -> {
                        dav.mkcol(dirUrl(a.path))
                        state.recordDir(a.path, "")
                    }
                    is SyncAction.MkdirLocal -> if (File(local, a.path).let { it.isDirectory || it.mkdirs() }) state.recordDir(a.path, "")
                    is SyncAction.RenameLocal -> {
                        if (!File(local, a.from).renameTo(File(local, a.to))) skipped++
                        conflicts++
                    }
                    is SyncAction.Upload -> if (upload(state, a.path, a.ifMatch)) up++ else skipped++
                    is SyncAction.Download -> if (download(state, a.path, a.expectSize, a.expectMtime)) down++ else skipped++
                    is SyncAction.Adopt -> if (!adopt(state, a.path, a.copy)) conflicts++
                    is SyncAction.MoveRemote -> {
                        dav.move(fileUrl(a.from), fileUrl(a.to), a.ifMatch)
                        state.forgetFile(a.from)
                        // Record the new place: the server's etag there and the file as it is.
                        val etag = dav.propfind(fileUrl(a.to), 0).firstOrNull()?.etag.orEmpty()
                        val f = File(local, a.to)
                        val bytes = f.readBytes()
                        state.recordFile(a.to, etag, bytes.size.toULong(), f.lastModified(), hashOf(bytes))
                        moved++
                    }
                    is SyncAction.DeleteRemote -> {
                        dav.delete(fileUrl(a.path), a.ifMatch)
                        state.forgetFile(a.path)
                        del++
                    }
                    is SyncAction.DeleteLocal -> {
                        val f = File(local, a.path)
                        if (f.length() == a.expectSize && f.lastModified() == a.expectMtime) {
                            trash(local.path, f.path)
                            state.forgetFile(a.path)
                            del++
                        } else {
                            skipped++
                        }
                    }
                    is SyncAction.RmdirRemote -> {
                        val url = dirUrl(a.path)
                        if (dav.propfind(url, 1).size <= 1) {
                            dav.delete(url, null)
                            state.forgetDir(a.path)
                            removed += a.path
                        }
                    }
                    is SyncAction.RmdirLocal -> {
                        val d = File(local, a.path)
                        if (d.list()?.isEmpty() == true && d.delete()) {
                            state.forgetDir(a.path)
                            removed += a.path
                        }
                    }
                    is SyncAction.ForgetFile -> state.forgetFile(a.path)
                    is SyncAction.ForgetDir -> state.forgetDir(a.path)
                }
            } catch (_: PreconditionFailed) {
                skipped++ // changed on the server meanwhile: the next sync plans again
            } catch (e: VaultException) {
                state.save()
                throw SyncException(e.message ?: "a file operation failed")
            } catch (e: SyncException) {
                state.save() // keep what already finished
                throw e
            }
        }
        // Folder etags are only trusted once everything inside synced; after a
        // skip, the next run lists them again.
        if (skipped == 0) dirEtags.forEach { (path, etag) -> if (path !in removed) state.recordDir(path, etag) }
        state.save()
        return SyncResult(up, down, del, conflicts, skipped, moved)
    }

    /**
     * The server listing below the root. Folders whose etag matches the
     * state aren't opened (nothing inside changed); if the root's own etag
     * matches, nothing is listed at all.
     */
    private fun listRemote(state: SyncState): Pair<List<SyncRemote>, Map<String, String>> {
        val out = mutableListOf<SyncRemote>()
        val etags = mutableMapOf<String, String>()
        val rootEntries = dav.propfind(root, 1)
        val self = rootEntries.firstOrNull()
        val rootEtag = self?.etag
        if (rootEtag != null && rootEtag == state.dirEtag("")) {
            return listOf(SyncRemote("", true, rootEtag, 0u, false)) to emptyMap()
        }
        rootEtag?.let { etags[""] = it }
        val queue = ArrayDeque<List<RemoteEntry>>()
        queue.add(rootEntries.drop(1))
        while (queue.isNotEmpty()) {
            for (e in queue.removeFirst()) {
                val path = relPath(e.url) ?: continue
                if (path.split('/').any { it.startsWith(".") }) continue
                val etag = e.etag.orEmpty()
                if (e.isDir) {
                    val unchanged = etag.isNotEmpty() && etag == state.dirEtag(path)
                    out += SyncRemote(path, true, etag, 0u, !unchanged)
                    if (!unchanged) {
                        if (etag.isNotEmpty()) etags[path] = etag
                        queue.add(dav.list(dirUrl(path)))
                    }
                } else {
                    out += SyncRemote(path, false, etag, e.size.toULong(), true)
                }
            }
        }
        return out to etags
    }

    /** The path of [url] relative to the root, or null if it isn't below it. */
    private fun relPath(url: HttpUrl): String? {
        val base = root.pathSegments.filter { it.isNotEmpty() }
        val segs = url.pathSegments.filter { it.isNotEmpty() }
        if (segs.size <= base.size || segs.subList(0, base.size) != base) return null
        return segs.drop(base.size).joinToString("/")
    }

    private fun fileUrl(path: String): HttpUrl = root.newBuilder().apply {
        if (root.pathSegments.lastOrNull() == "") removePathSegment(root.pathSize - 1)
        path.split('/').forEach { addPathSegment(it) }
    }.build()

    private fun dirUrl(path: String): HttpUrl =
        if (path.isEmpty()) root else fileUrl(path).newBuilder().addPathSegment("").build()

    /** Uploads the local file; records what was sent. False if it's gone or changed underneath. */
    private fun upload(state: SyncState, path: String, ifMatch: String?): Boolean {
        val f = File(local, path)
        val mtime = f.lastModified()
        val bytes = try { f.readBytes() } catch (_: java.io.IOException) { return false }
        val etag = dav.put(fileUrl(path), bytes, ifMatch)
        state.recordFile(path, etag, bytes.size.toULong(), mtime, hashOf(bytes))
        return true
    }

    /**
     * Downloads into a temp file beside the target, then moves it into place
     * if the local file is still as planned (absent when [expectSize] < 0).
     * An edit made meanwhile wins; the next sync sees both changed.
     */
    private fun download(state: SyncState, path: String, expectSize: Long, expectMtime: Long): Boolean {
        val f = File(local, path)
        fun asPlanned() = if (expectSize < 0) !f.exists() else f.length() == expectSize && f.lastModified() == expectMtime
        if (!asPlanned()) return false
        f.parentFile?.mkdirs()
        val tmp = File(f.parentFile, ".${f.name}.jotdown-dl")
        var hash = FNV_OFFSET
        var size = 0L
        val etag = try {
            dav.get(fileUrl(path)) { input ->
                tmp.outputStream().use { out ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        out.write(buf, 0, n)
                        hash = fnv(buf, n, hash)
                        size += n
                    }
                    out.fd.sync()
                }
            }
        } catch (e: Exception) {
            tmp.delete()
            throw e
        }
        if (!asPlanned() || !tmp.renameTo(f)) {
            tmp.delete()
            return false
        }
        state.recordFile(path, etag ?: "", size.toULong(), f.lastModified(), hash.toULong())
        return true
    }

    /** Same path on both sides with no record: equal means adopt it, else keep both. */
    private fun adopt(state: SyncState, path: String, copy: String): Boolean {
        val f = File(local, path)
        val mine = f.readBytes()
        val bytes = java.io.ByteArrayOutputStream()
        val etag = dav.get(fileUrl(path)) { it.copyTo(bytes) } ?: ""
        val theirs = bytes.toByteArray()
        if (theirs.contentEquals(mine)) {
            state.recordFile(path, etag, mine.size.toULong(), f.lastModified(), hashOf(mine))
            return true
        }
        val c = File(local, copy)
        if (!f.renameTo(c)) return true
        upload(state, copy, null)
        f.writeBytes(theirs)
        state.recordFile(path, etag, theirs.size.toULong(), f.lastModified(), hashOf(theirs))
        return false
    }

    companion object {
        // FNV-1a 64, identical to core::sync::content_hash (checked by a test on both sides).
        private const val FNV_OFFSET = -0x340d631b7bdddcdbL // 0xcbf29ce484222325
        private const val FNV_PRIME = 0x100000001b3L

        fun fnv(bytes: ByteArray, len: Int = bytes.size, start: Long = FNV_OFFSET): Long {
            var h = start
            for (i in 0 until len) {
                h = h xor (bytes[i].toLong() and 0xff)
                h *= FNV_PRIME
            }
            return h
        }

        fun hashOf(bytes: ByteArray): ULong = fnv(bytes).toULong()
    }
}
