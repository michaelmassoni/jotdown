package io.github.michaelmassoni.jotdown

import android.content.Context
import uniffi.jotdown_ffi.SortOrder

/** Remembered settings. SharedPreferences: loads in microseconds, no extra library. */
class Prefs(context: Context) {
    private val sp = context.getSharedPreferences("jotdown", Context.MODE_PRIVATE)

    /** The notes folder, an absolute path; null until chosen. */
    var vault: String?
        get() = sp.getString("vault", null)
        set(v) = sp.edit().putString("vault", v).apply()

    var sort: SortOrder
        get() = if (sp.getString("sort", "name") == "modified") SortOrder.MODIFIED else SortOrder.NAME
        set(v) = sp.edit().putString("sort", if (v == SortOrder.MODIFIED) "modified" else "name").apply()
}
