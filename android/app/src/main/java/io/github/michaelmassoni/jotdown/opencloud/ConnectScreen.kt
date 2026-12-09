package io.github.michaelmassoni.jotdown.opencloud

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.outlined.Cloud
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.Groups
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.michaelmassoni.jotdown.FolderChooser
import io.github.michaelmassoni.jotdown.Storage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import java.io.File

private sealed interface Step {
    data object Login : Step
    data class Spaces(val spaces: List<Space>) : Step
    /** Browsing [path] (folders below [root]) in space [space]. */
    data class Remote(val space: Space, val root: HttpUrl, val path: List<String>) : Step
    data class Local(val space: Space, val folder: HttpUrl) : Step
}

/**
 * Connect an OpenCloud folder: sign in with an app token, pick a space and
 * a folder in it, then an empty folder on the phone to keep the notes in.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectScreen(onDone: (Account) -> Unit, onCancel: () -> Unit) {
    var step by remember { mutableStateOf<Step>(Step.Login) }
    var server by remember { mutableStateOf("") }
    var user by remember { mutableStateOf("") }
    var token by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val dav = remember(user, token) { WebDav(Creds(user.trim(), token.trim())) }

    fun back() {
        error = null
        step = when (val s = step) {
            Step.Login -> { onCancel(); return }
            is Step.Spaces -> Step.Login
            is Step.Remote -> if (s.path.isNotEmpty()) s.copy(path = s.path.dropLast(1)) else Step.Login
            is Step.Local -> Step.Remote(s.space, s.folder, emptyList())
        }
    }
    BackHandler { back() }

    fun connect() {
        val url = WebDav.serverUrl(server) ?: run { error = "That doesn't look like a server address"; return }
        busy = true
        error = null
        scope.launch {
            try {
                // A pasted WebDAV URL (from "Show WebDAV information") goes straight to that folder.
                if ("/dav/" in url.encodedPath) {
                    val space = Space(url.pathSegments.lastOrNull { it.isNotEmpty() } ?: "OpenCloud", "pasted", url.toString())
                    withContext(Dispatchers.IO) { dav.list(url) }
                    step = Step.Remote(space, url, emptyList())
                } else {
                    val spaces = withContext(Dispatchers.IO) { dav.spaces(url) }
                    step = when (spaces.size) {
                        0 -> { error = "No spaces found for this account"; Step.Login }
                        1 -> Step.Remote(spaces[0], spaces[0].webDavUrl.toHttpUrlOrNull()!!, emptyList())
                        else -> Step.Spaces(spaces)
                    }
                }
            } catch (e: SyncException) {
                error = e.message
            } catch (e: Exception) {
                error = e.message ?: e.javaClass.simpleName
            }
            busy = false
        }
    }

    val s = step
    if (s is Step.Local) {
        val name = s.folder.pathSegments.lastOrNull { it.isNotEmpty() } ?: s.space.name
        FolderChooser(
            title = "Where to keep them",
            start = "${Storage.primary}/Documents".takeIf { File(it).isDirectory } ?: Storage.primary,
            root = null,
            actionLabel = "Use this folder",
            onChoose = { dir ->
                val f = File(dir)
                // A folder named after the remote one, unless the user picked or made exactly that.
                val target = if (f.name == name) f else File(f, name)
                when {
                    target.exists() && target.list()?.any { !it.startsWith(".") } == true ->
                        error = "Choose an empty folder: “${target.name}” already has files in it"
                    !target.exists() && !target.mkdirs() -> error = "Couldn't create “${target.name}”"
                    else -> onDone(
                        Account(
                            server = WebDav.serverUrl(server).toString(),
                            user = user.trim(),
                            token = token.trim(),
                            spaceName = s.space.name,
                            folderUrl = s.folder.toString(),
                            localDir = target.path,
                        ),
                    )
                }
            },
            onCancel = { back() },
            note = error ?: "Jotdown keeps the notes in a “$name” folder inside the folder you pick " +
                "here. It must be new or empty.",
        )
        return
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        when (s) {
                            Step.Login -> "Connect to OpenCloud"
                            is Step.Spaces -> "Choose a space"
                            is Step.Remote -> (listOf(s.space.name) + s.path).joinToString("/")
                            is Step.Local -> ""
                        },
                        maxLines = 1,
                        overflow = TextOverflow.StartEllipsis,
                    )
                },
                navigationIcon = { IconButton(onClick = ::back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
            )
        },
    ) { pad ->
        val mod = Modifier.padding(pad).imePadding().fillMaxSize()
        when (s) {
            Step.Login -> Column(
                mod.verticalScroll(rememberScrollState()).padding(horizontal = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    "Jotdown keeps a copy of one OpenCloud folder on this phone and syncs it, so " +
                        "notes open instantly and work offline.",
                )
                OutlinedTextField(
                    server, { server = it }, Modifier.fillMaxWidth(),
                    label = { Text("Server") }, placeholder = { Text("cloud.example.com") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next),
                )
                OutlinedTextField(
                    user, { user = it }, Modifier.fillMaxWidth(),
                    label = { Text("Username") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                )
                OutlinedTextField(
                    token, { token = it }, Modifier.fillMaxWidth(),
                    label = { Text("App token") }, singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
                )
                Text(
                    "Create an app token in OpenCloud's web page: your account menu → Preferences → " +
                        "App Tokens. Give it its own name, such as “Jotdown phone”. It's stored " +
                        "encrypted on this phone.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Button(
                        onClick = ::connect,
                        enabled = !busy && server.isNotBlank() && user.isNotBlank() && token.isNotBlank(),
                    ) { Text("Connect") }
                    if (busy) {
                        Spacer(Modifier.width(16.dp))
                        CircularProgressIndicator(Modifier.padding(4.dp))
                    }
                }
            }
            is Step.Spaces -> LazyColumn(mod) {
                items(s.spaces, key = { it.webDavUrl }) { sp ->
                    Row(
                        Modifier.fillMaxWidth().clickable {
                            step = Step.Remote(sp, sp.webDavUrl.toHttpUrlOrNull()!!, emptyList())
                        }.padding(horizontal = 16.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(if (sp.type == "personal") Icons.Outlined.Person else Icons.Outlined.Groups, null)
                        Spacer(Modifier.width(16.dp))
                        Text(if (sp.type == "personal") "Personal" else sp.name)
                    }
                }
            }
            is Step.Remote -> RemoteFolders(s, dav, mod, onOpen = { step = s.copy(path = s.path + it) }) { url ->
                step = Step.Local(s.space, url)
            }
            is Step.Local -> {}
        }
    }
}

@Composable
private fun RemoteFolders(
    s: Step.Remote,
    dav: WebDav,
    modifier: Modifier,
    onOpen: (String) -> Unit,
    onChoose: (HttpUrl) -> Unit,
) {
    val url = s.path.fold(s.root, WebDav::childDir)
    var folders by remember(url) { mutableStateOf<List<RemoteEntry>?>(null) }
    var error by remember(url) { mutableStateOf<String?>(null) }
    LaunchedEffect(url) {
        try {
            folders = withContext(Dispatchers.IO) { dav.list(url) }.filter { it.isDir }.sortedBy { it.name.lowercase() }
        } catch (e: SyncException) {
            error = e.message
        }
    }
    Column(modifier) {
        Text(
            "Open the folder with your notes, then tap “Sync this folder”.",
            Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        error?.let { Text(it, Modifier.padding(16.dp), color = MaterialTheme.colorScheme.error) }
        val list = folders
        if (list == null && error == null) CircularProgressIndicator(Modifier.padding(24.dp))
        LazyColumn(Modifier.weight(1f)) {
            items(list.orEmpty(), key = { it.url.toString() }) { e ->
                Row(
                    Modifier.fillMaxWidth().clickable { onOpen(e.name) }.padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Outlined.Folder, null, tint = MaterialTheme.colorScheme.primary)
                    Spacer(Modifier.width(16.dp))
                    Text(e.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            if (list != null && list.isEmpty()) {
                item { Text("No folders here", Modifier.padding(24.dp), color = MaterialTheme.colorScheme.onSurfaceVariant) }
            }
        }
        Row(Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp), horizontalArrangement = Arrangement.End) {
            Button(onClick = { onChoose(url) }, enabled = error == null) {
                Icon(Icons.Outlined.Cloud, null)
                Spacer(Modifier.width(8.dp))
                Text("Sync this folder")
            }
        }
    }
}
