package io.github.michaelmassoni.jotdown.editor

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Handler
import android.os.Looper
import android.util.LruCache
import uniffi.jotdown_ffi.imageFile
import java.util.concurrent.Executors

/**
 * Inline images: resolving an image line to its file and decoding it,
 * downsampled to the text width, off the main thread. Bitmaps are kept in a
 * memory-bounded cache; a line whose image isn't ready yet shows its
 * markdown, and is restyled when the image arrives.
 */
object Images {
    private val main = Handler(Looper.getMainLooper())
    private val io = Executors.newFixedThreadPool(2) { r -> Thread(r, "jotdown-images") }

    /** Decoded bitmaps by "path|width"; sized in KB, an eighth of the app's memory. */
    private val bitmaps = object : LruCache<String, Bitmap>((Runtime.getRuntime().maxMemory() / 1024 / 8).toInt()) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount / 1024
    }

    /** Image line + note → file path ("" when there's no such file). */
    private val resolved = HashMap<String, String>()
    private val pending = HashSet<String>()

    /**
     * The bitmap for image [line] in [note], at most [width] px wide, or null
     * while it loads (then [ready] runs on the main thread) or if there's no
     * image file.
     */
    fun lookup(line: String, note: String, vault: String, width: Int, ready: () -> Unit): Bitmap? {
        val key = "$note\u0000${line.trim()}"
        resolved[key]?.let { path ->
            if (path.isEmpty()) return null
            bitmaps.get("$path|$width")?.let { return it }
        }
        if (!pending.add("$key|$width")) return null
        io.execute {
            val path = imageFile(line, note, vault) ?: ""
            val bmp = if (path.isEmpty()) null else decode(path, width)
            main.post {
                resolved[key] = path
                bmp?.let { bitmaps.put("$path|$width", it) }
                pending.remove("$key|$width")
                if (bmp != null) ready()
            }
        }
        return null
    }

    /** Decodes [path] no wider than [width] (and no taller than three widths). */
    private fun decode(path: String, width: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (bounds.outWidth / (sample * 2) >= width || bounds.outHeight / (sample * 2) >= width * 3) sample *= 2
        val bmp = BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
        val scale = minOf(1f, width.toFloat() / bmp.width, width * 3f / bmp.height)
        if (scale >= 1f) return bmp
        return Bitmap.createScaledBitmap(bmp, (bmp.width * scale).toInt().coerceAtLeast(1), (bmp.height * scale).toInt().coerceAtLeast(1), true)
    }

    /** Forget resolved paths (a file was added, e.g. an inserted photo). */
    fun forgetMissing() {
        resolved.entries.removeAll { it.value.isEmpty() }
    }
}
