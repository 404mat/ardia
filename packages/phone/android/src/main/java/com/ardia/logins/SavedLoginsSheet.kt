package com.ardia.logins

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.os.CancellationSignal
import android.os.PersistableBundle
import android.view.Gravity
import android.view.WindowManager
import androidx.activity.ComponentDialog
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.browser.R

object SavedLoginsSheet {
    fun show(activity: Activity, store: LoginStore): ComponentDialog? {
        if (activity.isFinishing || activity.isDestroyed) return null
        val entries = store.allEntries().sortedWith(compareBy({ it.origin.host.lowercase() }, { it.username }, { it.profile ?: "" }))
        val dark = (activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        val dialog = ComponentDialog(activity)
        val view = ComposeView(activity).apply {
            setContent {
                MaterialTheme(colorScheme = if (dark) darkColorScheme() else lightColorScheme()) {
                    SavedLoginsContent(activity, store, entries) { dialog.dismiss() }
                }
            }
        }
        dialog.setContentView(view)
        dialog.window?.apply {
            setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
            setLayout(WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.WRAP_CONTENT)
            setGravity(Gravity.BOTTOM)
        }
        return runCatching { dialog.show() }.map { dialog }.getOrNull()
    }

    internal fun filterEntries(entries: List<LoginEntry>, query: String): List<LoginEntry> {
        val needle = query.trim().lowercase()
        if (needle.isEmpty()) return entries
        return entries.filter { entry ->
            entry.origin.host.lowercase().contains(needle) ||
                entry.origin.serialized.lowercase().contains(needle) ||
                entry.username.lowercase().contains(needle) ||
                (entry.profile?.lowercase()?.contains(needle) == true)
        }
    }

    private fun hostOf(origin: LoginOrigin): String =
        if (origin.port != null) "${origin.host}:${origin.port}" else origin.host

    private fun copyText(context: Context, label: String, text: String, sensitive: Boolean) {
        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
        val clip = ClipData.newPlainText(label, text)
        if (sensitive && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
        }
        clipboard.setPrimaryClip(clip)
    }

    @Composable
    private fun SavedLoginsContent(activity: Activity, store: LoginStore, entries: List<LoginEntry>, onClose: () -> Unit) {
        var selected by remember { mutableStateOf<LoginEntry?>(null) }
        var query by remember { mutableStateOf("") }
        val showsProfile = remember(entries) { entries.mapNotNull { it.profile?.takeIf(String::isNotEmpty) }.toSet().size > 1 }
        val visible = remember(entries, query) { filterEntries(entries, query) }

        Surface(
            shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
            tonalElevation = 6.dp,
            modifier = Modifier.fillMaxWidth().heightIn(max = 620.dp),
        ) {
            val active = selected
            if (active == null) {
                Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 18.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            activity.getString(R.string.ardia_logins_saved_title),
                            style = MaterialTheme.typography.titleLarge,
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = onClose) {
                            Text(activity.getString(android.R.string.ok))
                        }
                    }
                    OutlinedTextField(
                        value = query,
                        onValueChange = { query = it },
                        placeholder = { Text(activity.getString(R.string.ardia_logins_search_hint)) },
                        singleLine = true,
                        shape = RoundedCornerShape(24.dp),
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 12.dp),
                    )
                    if (visible.isEmpty()) {
                        Text(
                            activity.getString(R.string.ardia_logins_empty),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(vertical = 24.dp),
                        )
                    } else {
                        LazyColumn(Modifier.weight(1f, fill = false)) {
                            items(visible, key = { it.id }) { entry ->
                                val host = hostOf(entry.origin)
                                val user = LoginOrigin.shown(entry.username).ifEmpty { activity.getString(R.string.ardia_logins_no_username) }
                                val subtitle = if (showsProfile && !entry.profile.isNullOrEmpty()) "$user · ${entry.profile}" else user
                                Column(
                                    Modifier.fillMaxWidth().clickable(role = Role.Button) { selected = entry }.padding(vertical = 12.dp),
                                ) {
                                    Text(host, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(
                                        subtitle,
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                HorizontalDivider()
                            }
                        }
                    }
                }
            } else {
                SavedLoginDetail(activity, store, active, showsProfile, onBack = { selected = null }, onClose = onClose)
            }
        }
    }

    @Composable
    private fun SavedLoginDetail(
        activity: Activity,
        store: LoginStore,
        entry: LoginEntry,
        showsProfile: Boolean,
        onBack: () -> Unit,
        onClose: () -> Unit,
    ) {
        var revealed by remember(entry.id) { mutableStateOf<String?>(null) }
        var copied by remember(entry.id) { mutableStateOf<String?>(null) }
        var authInFlight by remember(entry.id) { mutableStateOf(false) }
        val activeSignal = remember(entry.id) { mutableStateOf<CancellationSignal?>(null) }

        DisposableEffect(entry.id) {
            onDispose {
                activeSignal.value?.cancel()
                activeSignal.value = null
                revealed = null
            }
        }

        val unlock = { copyOnly: Boolean ->
            if (!authInFlight) {
                val cipher = runCatching { store.keys.decrypter(entry.activation) }.getOrNull()
                if (cipher != null) {
                    authInFlight = true
                    val signal = CancellationSignal()
                    activeSignal.value = signal
                    SystemLoginAuthenticator.authenticate(
                        activity = activity,
                        site = entry.origin.serialized,
                        cipher = cipher,
                        cancellation = signal,
                        succeeded = { authorized ->
                            authInFlight = false
                            activeSignal.value = null
                            if (authorized != null) {
                                store.dispatch(entry, authorized, authorizedFor = entry.activation, countEvents = false) { chars ->
                                    val text = String(chars)
                                    if (copyOnly) {
                                        copyText(activity, "password", text, sensitive = true)
                                        copied = "password"
                                    } else {
                                        revealed = text
                                    }
                                    true
                                }
                            }
                        },
                        failed = {
                            authInFlight = false
                            activeSignal.value = null
                        },
                    )
                }
            }
        }

        val host = hostOf(entry.origin)
        val user = LoginOrigin.shown(entry.username).ifEmpty { activity.getString(R.string.ardia_logins_no_username) }

        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 18.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = {
                    revealed = null
                    onBack()
                }) {
                    Text("←")
                }
                Text(
                    host,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = onClose) {
                    Text(activity.getString(android.R.string.ok))
                }
            }
            Spacer(Modifier.height(8.dp))
            DetailRow(
                label = activity.getString(R.string.ardia_logins_website),
                value = entry.origin.serialized,
                actionLabel = activity.getString(if (copied == "origin") R.string.ardia_logins_copied else R.string.ardia_logins_copy),
                onAction = {
                    copyText(activity, "website", entry.origin.serialized, sensitive = false)
                    copied = "origin"
                },
            )
            HorizontalDivider()
            DetailRow(
                label = activity.getString(R.string.ardia_logins_username),
                value = user,
                actionLabel = if (entry.username.isEmpty()) null else activity.getString(if (copied == "username") R.string.ardia_logins_copied else R.string.ardia_logins_copy),
                onAction = {
                    if (entry.username.isNotEmpty()) {
                        copyText(activity, "username", entry.username, sensitive = false)
                        copied = "username"
                    }
                },
            )
            if (showsProfile && !entry.profile.isNullOrEmpty()) {
                HorizontalDivider()
                DetailRow(label = "Profile", value = entry.profile, actionLabel = null, onAction = {})
            }
            HorizontalDivider()
            Column(Modifier.fillMaxWidth().padding(vertical = 12.dp)) {
                Text(activity.getString(R.string.ardia_logins_password), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(
                    revealed ?: "••••••••••••",
                    style = MaterialTheme.typography.bodyLarge.copy(fontFamily = if (revealed != null) FontFamily.Monospace else FontFamily.Default),
                    modifier = Modifier.padding(top = 4.dp),
                )
                Row(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedButton(
                        onClick = {
                            if (revealed != null) revealed = null else unlock(false)
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text(activity.getString(if (revealed != null) R.string.ardia_logins_hide else R.string.ardia_logins_reveal))
                    }
                    Button(
                        onClick = {
                            val open = revealed
                            if (open != null) {
                                copyText(activity, "password", open, sensitive = true)
                                copied = "password"
                            } else {
                                unlock(true)
                            }
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text(activity.getString(if (copied == "password") R.string.ardia_logins_copied else R.string.ardia_logins_copy))
                    }
                }
            }
        }
    }

    @Composable
    private fun DetailRow(label: String, value: String, actionLabel: String?, onAction: () -> Unit) {
        Row(
            Modifier.fillMaxWidth().padding(vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(value, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (actionLabel != null) {
                TextButton(onClick = onAction) { Text(actionLabel) }
            }
        }
    }
}
