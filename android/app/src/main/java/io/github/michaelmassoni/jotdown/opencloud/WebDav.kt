package io.github.michaelmassoni.jotdown.opencloud

import android.util.Xml
import okhttp3.Credentials
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import org.json.JSONObject
import org.xmlpull.v1.XmlPullParser
import java.io.IOException
import java.util.concurrent.TimeUnit

/** One entry of a WebDAV folder listing. */
data class RemoteEntry(
    val url: HttpUrl,
    val name: String,
    val isDir: Boolean,
    val etag: String?,
    val size: Long,
    /** Server modification time, epoch ms (0 if missing). */
    val modified: Long,
)

/** An OpenCloud space (personal, project, shares) and its WebDAV root. */
data class Space(val name: String, val type: String, val webDavUrl: String)

/** The server's copy changed since we last saw it (HTTP 412); the next sync sorts it out. */
class PreconditionFailed : Exception("changed on the server meanwhile")

/** A failure to show the user, already in plain words. */
class SyncException(message: String, cause: Throwable? = null) : Exception(message, cause)

/** Blocking WebDAV and Graph calls; run them off the main thread. */
class WebDav(private val creds: Creds) {
    private val auth = Credentials.basic(creds.user, creds.token)

    private fun request(url: HttpUrl) = Request.Builder().url(url).header("Authorization", auth)

    private fun <T> call(
        req: Request,
        precondition: Boolean = false,
        missingOk: Boolean = false,
        existsOk: Boolean = false,
        read: (Response) -> T,
    ): T {
        val resp = try {
            client.newCall(req).execute()
        } catch (e: IOException) {
            throw SyncException("can't reach the server (${e.message ?: e.javaClass.simpleName})", e)
        }
        resp.use {
            when {
                it.code == 412 && precondition -> throw PreconditionFailed()
                it.code == 404 && missingOk -> return read(it)
                it.code == 405 && existsOk -> return read(it)
                it.code == 401 -> throw SyncException("the server didn't accept the username or app token")
                it.code == 403 -> throw SyncException("access denied")
                it.code == 404 -> throw SyncException("not found on the server")
            }
            if (!it.isSuccessful) throw SyncException("server error ${it.code}")
            return read(it)
        }
    }

    /** The user's spaces, from OpenCloud's Graph API. */
    fun spaces(server: HttpUrl): List<Space> {
        val url = server.resolve("graph/v1.0/me/drives") ?: throw SyncException("bad server address")
        return call(request(url).get().build()) { resp ->
            val arr = JSONObject(resp.body.string()).optJSONArray("value") ?: return@call emptyList()
            (0 until arr.length()).mapNotNull { i ->
                val d = arr.getJSONObject(i)
                val dav = d.optJSONObject("root")?.optString("webDavUrl").orEmpty()
                if (dav.isEmpty() || d.optString("driveType") == "virtual") return@mapNotNull null
                Space(d.optString("name"), d.optString("driveType"), dav.trimEnd('/') + "/")
            }.sortedWith(compareBy({ it.type != "personal" }, { it.name.lowercase() }))
        }
    }

    /** `PROPFIND` at [depth] (0 or 1): [url] itself first when present, then its children. */
    fun propfind(url: HttpUrl, depth: Int): List<RemoteEntry> {
        val req = request(url)
            .method("PROPFIND", PROPFIND_BODY.toRequestBody())
            .header("Depth", depth.toString())
            .header("Content-Type", "application/xml; charset=utf-8")
            .build()
        return call(req) { parse(url, it.body.string()) }.sortedBy { !isSelf(it, url) }
    }

    /** The entries inside folder [url]. */
    fun list(url: HttpUrl): List<RemoteEntry> = propfind(url, 1).filter { !isSelf(it, url) }

    private fun isSelf(e: RemoteEntry, url: HttpUrl) = e.url.encodedPath.trimEnd('/') == url.encodedPath.trimEnd('/')

    /** Streams [url] into [sink]; returns the etag. */
    fun get(url: HttpUrl, sink: (java.io.InputStream) -> Unit): String? =
        call(request(url).get().build()) { resp ->
            resp.body.byteStream().use(sink)
            etagOf(resp)
        }

    /**
     * `PUT` [body]. [ifMatch] is the etag the server must still have; null
     * means the file must not exist yet. Throws [PreconditionFailed] when
     * the server's copy changed meanwhile. Returns the new etag.
     */
    fun put(url: HttpUrl, body: ByteArray, ifMatch: String?): String {
        val req = request(url).put(body.toRequestBody()).apply {
            if (ifMatch != null) header("If-Match", ifMatch) else header("If-None-Match", "*")
        }.build()
        val etag = call(req, precondition = true) { etagOf(it) }
        return etag ?: propfind(url, 0).firstOrNull()?.etag ?: throw SyncException("the server sent no etag")
    }

    /** `DELETE`; a missing file counts as deleted. */
    fun delete(url: HttpUrl, ifMatch: String?) {
        val req = request(url).delete().apply { if (ifMatch != null) header("If-Match", ifMatch) }.build()
        call(req, precondition = true, missingOk = true) {}
    }

    /** `MOVE` [from] to [to] (no overwriting), if the server still has [ifMatch]. */
    fun move(from: HttpUrl, to: HttpUrl, ifMatch: String) {
        val req = request(from).method("MOVE", null)
            .header("Destination", to.toString())
            .header("Overwrite", "F")
            .header("If-Match", ifMatch)
            .build()
        call(req, precondition = true) {}
    }

    /** `MKCOL`; an existing folder is fine. */
    fun mkcol(url: HttpUrl) {
        call(request(url).method("MKCOL", null).build(), existsOk = true) {}
    }

    private fun etagOf(resp: Response) = (resp.header("OC-ETag") ?: resp.header("ETag"))?.takeIf { it.isNotBlank() }

    companion object {
        val client: OkHttpClient = OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(60, TimeUnit.SECONDS)
            .build()

        private const val PROPFIND_BODY = """<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getetag/><d:getcontentlength/><d:getlastmodified/></d:prop></d:propfind>"""

        /** "cloud.example.com" or a pasted URL, as a base URL ending in `/`. */
        fun serverUrl(input: String): HttpUrl? {
            val s = input.trim().let { if ("://" in it) it else "https://$it" }
            return s.toHttpUrlOrNull()?.newBuilder()?.query(null)?.fragment(null)?.build()?.let {
                if (it.encodedPath.endsWith("/")) it else it.newBuilder().addPathSegment("").build()
            }
        }

        /** Folder [name] inside folder [base]; both end in `/`. */
        fun childDir(base: HttpUrl, name: String): HttpUrl = base.newBuilder().apply {
            if (base.pathSegments.lastOrNull() == "") removePathSegment(base.pathSize - 1)
        }.addPathSegment(name).addPathSegment("").build()

        /** Parses a multistatus response; hrefs resolve against [base]. */
        fun parse(base: HttpUrl, xml: String): List<RemoteEntry> {
            val p = Xml.newPullParser()
            p.setFeature(XmlPullParser.FEATURE_PROCESS_NAMESPACES, true)
            p.setInput(xml.reader())
            val out = mutableListOf<RemoteEntry>()
            var href: String? = null
            var isDir = false
            var etag: String? = null
            var size = 0L
            var modified = 0L
            var text = StringBuilder()
            while (true) {
                when (p.next()) {
                    XmlPullParser.END_DOCUMENT -> break
                    XmlPullParser.START_TAG -> {
                        text = StringBuilder()
                        if (p.namespace == "DAV:") when (p.name) {
                            "response" -> { href = null; isDir = false; etag = null; size = 0; modified = 0 }
                            "collection" -> isDir = true
                        }
                    }
                    XmlPullParser.TEXT -> text.append(p.text)
                    XmlPullParser.END_TAG -> if (p.namespace == "DAV:") {
                        val t = text.toString().trim()
                        when (p.name) {
                            "href" -> href = t
                            "getetag" -> etag = t.ifEmpty { null }
                            "getcontentlength" -> size = t.toLongOrNull() ?: 0
                            "getlastmodified" -> modified = parseHttpDate(t)
                            "response" -> {
                                val url = href?.let(base::resolve)
                                if (url != null) {
                                    val name = url.pathSegments.lastOrNull { it.isNotEmpty() }.orEmpty()
                                    out += RemoteEntry(url, name, isDir, etag, size, modified)
                                }
                            }
                        }
                    }
                }
            }
            return out
        }

        private fun parseHttpDate(s: String): Long = try {
            java.time.ZonedDateTime.parse(s, java.time.format.DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli()
        } catch (_: Exception) {
            0
        }
    }
}
