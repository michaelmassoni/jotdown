package io.github.michaelmassoni.jotdown.opencloud

import android.content.Context

/**
 * The OpenCloud folder Jotdown syncs: [folderUrl] is the remote folder's
 * full WebDAV URL (ending in `/`), [localDir] the folder on the phone that
 * mirrors it and that Jotdown edits.
 */
data class Account(
    val server: String,
    val user: String,
    val token: String,
    val spaceName: String,
    val folderUrl: String,
    val localDir: String,
) {
    val creds get() = Creds(user, token)
}

data class Creds(val user: String, val token: String)

/** Stored beside [io.github.michaelmassoni.jotdown.Prefs]; the token encrypted. */
class AccountStore(context: Context) {
    private val sp = context.getSharedPreferences("opencloud", Context.MODE_PRIVATE)

    fun load(): Account? {
        val token = sp.getString("token", null)?.let(Secrets::decrypt) ?: return null
        return Account(
            server = sp.getString("server", null) ?: return null,
            user = sp.getString("user", null) ?: return null,
            token = token,
            spaceName = sp.getString("space", "") ?: "",
            folderUrl = sp.getString("folder", null) ?: return null,
            localDir = sp.getString("local", null) ?: return null,
        )
    }

    fun save(a: Account) {
        sp.edit()
            .putString("server", a.server)
            .putString("user", a.user)
            .putString("token", Secrets.encrypt(a.token))
            .putString("space", a.spaceName)
            .putString("folder", a.folderUrl)
            .putString("local", a.localDir)
            .apply()
    }

    fun clear() = sp.edit().clear().apply()

    /** Whether a folder is connected (cheap: no token decryption). */
    fun connected() = sp.contains("folder")
}
