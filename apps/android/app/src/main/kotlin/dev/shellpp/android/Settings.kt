package dev.shellpp.android

import androidx.compose.ui.res.stringResource

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.DragHandle
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * The phone's own terminal settings (device settings, not synced, [decision]):
 * the extra-keys row, pinch to zoom, the cursor speed, the screen kept on.
 */
object TerminalPrefs {
    const val NAME = "terminal"
    const val PINCH = "pinch_zoom"
    const val CURSOR_SPEED = "cursor_speed"
    const val KEEP_ON = "keep_screen_on"
    const val DOUBLE_ROW = "double_key_row"
    const val TAP_CURSOR = "tap_cursor"
    const val COMPACT_SESSIONS = "compact_sessions"
    const val KEYS = "extra_keys"
    const val FONT = "font_size"
    /** The bell vibrates (a setting of this device; the sound is the core's, D223). */
    const val BELL_VIBRATE = "bell_vibrate"

    /** The terminal's font size until one is chosen on this device (D223 item 7). */
    const val DEFAULT_FONT_SP = 11
    const val THEME = "theme"

    /** The theme of new terminals (a built-in slug), or Graphite / Paper with the system's mode. */
    fun theme(context: Context, dark: Boolean): TerminalTheme =
        terminalTheme(of(context).getString(THEME, null)) ?: terminalTheme(if (dark) "graphite" else "paper") ?: TERMINAL_THEMES.first()

    fun of(context: Context) = context.getSharedPreferences(NAME, Context.MODE_PRIVATE)
}

/** The bell's writes, one at a time in the order of the taps. */
@OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
private val BELL_WRITES = Dispatchers.IO.limitedParallelism(1)

/** The core's settings (UI 12) as JSON, empty when they cannot be read. */
fun coreSettings(): JSONObject = runCatching { Core.obj("settings_get") }.getOrDefault(JSONObject())

fun setCoreSetting(key: String, value: Any?) {
    Core.call("settings_set", JSONObject().put("values", JSONObject().put(key, value ?: JSONObject.NULL)))
}

/** A section header of Settings: large and bold, a full-width line above it (reference-1 4). */
@Composable
private fun SettingsHeader(text: String, first: Boolean = false) {
    if (!first) HorizontalDivider(color = Tokens.border.copy(alpha = 0.4f))
    Text(text, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold, modifier = Modifier.padding(start = 20.dp, top = 20.dp, bottom = 4.dp))
}

/** Android persists this choice and recreates the activity on a change. */
@androidx.annotation.RequiresApi(33)
@Composable
private fun LanguageRow() {
    val manager = LocalContext.current.getSystemService(android.app.LocaleManager::class.java) ?: return
    var open by remember { mutableStateOf(false) }
    val choices = mapOf(
        "" to stringResource(R.string.language_system),
        "en" to stringResource(R.string.language_en),
        "ru" to stringResource(R.string.language_ru),
    )
    val locales = manager.applicationLocales
    val current = if (locales.isEmpty) "" else locales[0]?.language.orEmpty()
    SettingsRow(stringResource(R.string.language), choices[current], "settings_language") { open = true }
    if (open) AlertDialog(
        onDismissRequest = { open = false },
        title = { Text(stringResource(R.string.language)) },
        text = {
            Column {
                for ((code, title) in choices) {
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable {
                            open = false
                            manager.applicationLocales = android.os.LocaleList.forLanguageTags(code)
                        }.testTag("language_" + code.ifEmpty { "system" }),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        androidx.compose.material3.RadioButton(selected = code == current, onClick = null)
                        Text(title, modifier = Modifier.padding(start = 12.dp))
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = { open = false }) { Text(stringResource(R.string.cancel)) } },
    )
}

/** A two-line row: the title, the current value muted under it, a toggle or a chevron. */
@Composable
private fun SettingsRow(title: String, value: String?, tag: String, toggle: Boolean? = null, chevron: Boolean = true, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(onClick = onClick).padding(horizontal = 20.dp, vertical = 8.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title)
            if (!value.isNullOrEmpty()) Text(value, color = Tokens.textSecondary, style = MaterialTheme.typography.bodyMedium)
        }
        if (toggle != null) {
            Switch(toggle, onCheckedChange = { onClick() }, colors = SwitchDefaults.colors(checkedTrackColor = Tokens.accent))
        } else if (chevron) {
            Text("›", color = Tokens.textMuted, fontSize = 22.sp)
        }
    }
}

/**
 * Settings (reference-1 4, D220 item 8): one long page of sections with
 * only the rows whose setting works on the phone.
 */
@Composable
fun SettingsScreen(app: App, activity: MainActivity, nav: Nav) {
    val context = LocalContext.current
    val prefs = remember { TerminalPrefs.of(context) }
    val changes by app.changes.collectAsState()
    var refresh by remember { mutableStateOf(0) }
    var editing by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val values by produceState(JSONObject(), changes, refresh) { value = withContext(Dispatchers.IO) { coreSettings() } }
    val account by produceState<JSONObject?>(null, changes) { value = withContext(Dispatchers.IO) { runCatching { Core.obj("sync_status") }.getOrNull() } }
    var pinch by remember { mutableStateOf(prefs.getBoolean(TerminalPrefs.PINCH, true)) }
    var keepOn by remember { mutableStateOf(prefs.getBoolean(TerminalPrefs.KEEP_ON, false)) }
    var cursorSpeed by remember { mutableStateOf(prefs.getInt(TerminalPrefs.CURSOR_SPEED, 2)) }
    var bell by remember { mutableStateOf<Bell.Mode?>(null) }
    LaunchedEffect(refresh) { bell = withContext(Dispatchers.IO) { Bell.mode(context) } }

    fun set(key: String, value: Any?) {
        scope.launch {
            withContext(Dispatchers.IO) { runCatching { setCoreSetting(key, value) } }
            refresh += 1
        }
    }

    Page(top = { TopBar(stringResource(R.string.settings)) }) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            SettingsHeader(stringResource(R.string.account), first = true)
            val signedIn = account?.optBoolean("signed_in") == true
            SettingsRow(
                stringResource(R.string.account_sync),
                if (signedIn) account?.text("email") ?: stringResource(R.string.signed_in) else stringResource(R.string.local_only),
                "settings_account",
            ) { nav.push(Page.Account) }

            if (android.os.Build.VERSION.SDK_INT >= 33) LanguageRow()
            SettingsHeader(stringResource(R.string.terminal_description))
            val theme = terminalTheme(prefs.getString(TerminalPrefs.THEME, null))?.name ?: "Graphite / Paper"
            SettingsRow(stringResource(R.string.font_colors), "$theme / ${prefs.getInt(TerminalPrefs.FONT, TerminalPrefs.DEFAULT_FONT_SP)} / JetBrains Mono", "settings_font") { nav.push(Page.FontColours) }
            SettingsRow(stringResource(R.string.terminal_type), values.text("terminal.term") ?: "xterm-256color", "settings_term") { editing = "terminal.term" }
            SettingsRow(stringResource(R.string.keyboard_custom), stringResource(R.string.extra_keys_info), "settings_keyboard") { nav.push(Page.CustomizeKeyboard) }
            SettingsRow(stringResource(R.string.pinch_zoom), stringResource(R.string.pinch_info), "settings_pinch", toggle = pinch) {
                pinch = !pinch
                prefs.edit().putBoolean(TerminalPrefs.PINCH, pinch).apply()
            }
            SettingsRow(stringResource(R.string.cursor_speed), listOf(stringResource(R.string.slow), stringResource(R.string.normal), stringResource(R.string.fast))[cursorSpeed - 1], "settings_cursor_speed") {
                cursorSpeed = cursorSpeed % 3 + 1
                prefs.edit().putInt(TerminalPrefs.CURSOR_SPEED, cursorSpeed).apply()
            }
            SettingsRow(stringResource(R.string.keep_screen), stringResource(R.string.keep_screen_info), "settings_keep_on", toggle = keepOn) {
                keepOn = !keepOn
                prefs.edit().putBoolean(TerminalPrefs.KEEP_ON, keepOn).apply()
            }
            // Off, Vibrate, Sound in turn (D223 item 11).
            // Not before the stored value is read; writes go one after another
            // (review of run 16).
            SettingsRow(stringResource(R.string.bell_label), bell?.let { listOf(stringResource(R.string.off), stringResource(R.string.vibrate), stringResource(R.string.sound))[it.ordinal] } ?: "", "settings_bell") {
                val shown = bell ?: return@SettingsRow
                val next = Bell.Mode.entries[(shown.ordinal + 1) % Bell.Mode.entries.size]
                bell = next
                scope.launch { withContext(BELL_WRITES) { runCatching { Bell.set(context, next) } } }
            }
            val confirmPaste = values.optBoolean("terminal.confirm_multiline_paste", true)
            SettingsRow(
                stringResource(R.string.confirm_paste), stringResource(R.string.confirm_paste_info), "settings_confirm_paste",
                toggle = confirmPaste,
            ) { set("terminal.confirm_multiline_paste", !confirmPaste) }

            SettingsHeader(stringResource(R.string.session))
            val keepalive = if (values.isNull("terminal.keepalive_s")) null else values.optInt("terminal.keepalive_s", -1).takeIf { it >= 0 }
            SettingsRow(stringResource(R.string.keepalive), keepalive?.let { if (it == 0) stringResource(R.string.off) else "$it s" } ?: stringResource(R.string.default_value), "settings_keepalive") { editing = "terminal.keepalive_s" }
            val detect = values.optBoolean("terminal.os_detection_enabled", true)
            SettingsRow(stringResource(R.string.detect_os), stringResource(R.string.detect_info), "settings_detect_os", toggle = detect) { set("terminal.os_detection_enabled", !detect) }
            val reconnect = values.optBoolean("terminal.autoreconnect", true)
            SettingsRow(stringResource(R.string.reconnect), stringResource(R.string.reconnect_info), "settings_reconnect", toggle = reconnect) { set("terminal.autoreconnect", !reconnect) }

            SettingsHeader(stringResource(R.string.security_privacy))
            SettingsRow(stringResource(R.string.lock_fingerprint), stringResource(R.string.lock_fingerprint_info), "settings_security") { nav.push(Page.Security) }
            SettingsRow(stringResource(R.string.lock_now), stringResource(R.string.lock_info), "more_lock") {
                scope.launch {
                    withContext(Dispatchers.IO) {
                        runCatching { app.setLock(LockStatus.from(Core.obj("lock"))) }
                        app.refreshLock()
                    }
                }
            }

            SettingsHeader(stringResource(R.string.about))
            val version = remember { runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull() ?: "" }
            SettingsRow("Shell++", stringResource(R.string.version_label, version, BuildConfig.COMMIT), "settings_about", chevron = false) {}
            SettingsRow(stringResource(R.string.project), PROJECT_PAGE, "settings_project") {
                runCatching { context.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(PROJECT_PAGE))) }
            }
            SettingsRow(stringResource(R.string.licenses), stringResource(R.string.licenses_info), "settings_licenses") { nav.push(Page.Licenses) }
        }
    }

    editing?.let { key ->
        var text by remember(key) { mutableStateOf(if (key == "terminal.term") values.text(key) ?: "xterm-256color" else values.opt(key)?.takeIf { it != JSONObject.NULL }?.toString() ?: "") }
        AlertDialog(
            onDismissRequest = { editing = null },
            title = { Text(if (key == "terminal.term") stringResource(R.string.terminal_type) else stringResource(R.string.keepalive_hint)) },
            text = { OutlinedTextField(text, { text = it.trim() }, singleLine = true, modifier = Modifier.fillMaxWidth().testTag("settings_value")) },
            confirmButton = {
                TextButton(onClick = {
                    editing = null
                    if (key == "terminal.term") set(key, text.ifBlank { null }) else set(key, text.toIntOrNull()?.coerceIn(0, 3600))
                }, modifier = Modifier.testTag("settings_value_ok")) { Text(stringResource(R.string.ok)) }
            },
            dismissButton = { TextButton(onClick = { editing = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

/**
 * Settings → Customize keyboard (reference-2 9.2): the extra-keys row's
 * groups as cards, each with a delete button, its keys and a drag handle;
 * "+" adds a group, the circular arrow puts back the default set. Changes
 * apply at once and stay on this device (D220 [decision]).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun CustomizeKeyboardScreen(app: App, onClose: () -> Unit) {
    val context = LocalContext.current
    val prefs = remember { TerminalPrefs.of(context) }
    var twoRows by remember { mutableStateOf(prefs.getBoolean(TerminalPrefs.DOUBLE_ROW, false)) }
    var tapCursor by remember { mutableStateOf(prefs.getBoolean(TerminalPrefs.TAP_CURSOR, true)) }
    // Each group with an id of this screen, so its card (and a drag on its
    // handle) stays while the group moves (review of 3.4).
    val made = remember { intArrayOf(0) }
    fun numbered(list: List<List<String>>): List<Pair<Int, List<String>>> = list.map { made[0] += 1; made[0] to it }
    var groups by remember { mutableStateOf(numbered(XKey.groups(context).map { group -> group.map { it.id } })) }
    var editing by remember { mutableStateOf<Pair<Int, List<String>>?>(null) }
    var resetting by remember { mutableStateOf(false) }
    fun store(next: List<Pair<Int, List<String>>>) {
        groups = next
        XKey.save(context, next.map { it.second })
    }
    BackHandler(onBack = onClose)
    Box(Modifier.fillMaxSize()) {
        Page(top = {
            TopBar(
                stringResource(R.string.keyboard_custom),
                left = { BackButton(onClose) },
                actions = { BarIcon(Icons.Filled.RestartAlt, stringResource(R.string.default_keys), "keys_reset") { resetting = true } },
            )
        }) {
            LazyColumn(Modifier.fillMaxSize()) {
                item {
                    SettingsRow(stringResource(R.string.key_rows), stringResource(R.string.key_rows_info), "key_rows", toggle = twoRows) {
                        twoRows = !twoRows
                        prefs.edit().putBoolean(TerminalPrefs.DOUBLE_ROW, twoRows).apply()
                    }
                    SettingsRow(stringResource(R.string.tap_cursor), stringResource(R.string.tap_cursor_info), "tap_cursor", toggle = tapCursor) {
                        tapCursor = !tapCursor
                        prefs.edit().putBoolean(TerminalPrefs.TAP_CURSOR, tapCursor).apply()
                    }
                    Text(
                        stringResource(R.string.key_groups_help),
                        color = Tokens.textSecondary, style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp),
                    )
                }
                itemsIndexed(groups, key = { _, group -> group.first }) { index, group ->
                    KeyGroupCard(
                        group.second,
                        tag = "keys_group_$index",
                        onEdit = { editing = group },
                        onDelete = { store(groups.filter { it.first != group.first }) },
                        onMove = { step ->
                            val at = groups.indexOfFirst { it.first == group.first }
                            val target = (at + step).coerceIn(0, groups.size - 1)
                            if (at >= 0 && target != at) {
                                val list = groups.toMutableList()
                                list.add(target, list.removeAt(at))
                                store(list)
                            }
                        },
                    )
                }
                item { Spacer(Modifier.height(96.dp)) }
            }
        }
        FloatingActionButton(
            onClick = { editing = 0 to emptyList() }, containerColor = Tokens.accent, contentColor = Tokens.onAccent,
            shape = RoundedCornerShape(16.dp), modifier = Modifier.align(Alignment.BottomEnd).padding(24.dp).testTag("keys_add"),
        ) { Icon(Icons.Filled.Add, contentDescription = stringResource(R.string.add_group)) }
    }
    editing?.let { group ->
        val adding = group.first == 0
        var chosen by remember(group) { mutableStateOf(group.second) }
        AlertDialog(
            onDismissRequest = { editing = null },
            title = {
                Column {
                    Text(stringResource(if (adding) R.string.key_group_new else R.string.key_group_edit))
                    Text(
                        stringResource(R.string.key_group_order, chosen.joinToString("  ") { XKey.ALL[it]?.label?.ifEmpty { it } ?: it }),
                        style = MaterialTheme.typography.bodySmall, color = Tokens.textSecondary,
                    )
                }
            },
            text = {
                FlowRow(Modifier.verticalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (key in XKey.ALL.values) {
                        val on = key.id in chosen
                        KeyLabel(key, selected = on, modifier = Modifier.clickable {
                            chosen = XKey.toggle(chosen, key.id)
                        }.testTag("keys_pick_" + key.id))
                    }
                }
            },
            confirmButton = {
                TextButton(enabled = chosen.isNotEmpty(), onClick = {
                    editing = null
                    if (adding) store(groups + numbered(listOf(chosen)))
                    else store(groups.map { if (it.first == group.first) it.first to chosen else it })
                }, modifier = Modifier.testTag("keys_add_ok")) { Text(stringResource(if (adding) R.string.add else R.string.save)) }
            },
            dismissButton = { TextButton(onClick = { editing = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    if (resetting) {
        AlertDialog(
            onDismissRequest = { resetting = false },
            title = { Text(stringResource(R.string.default_keys_confirm)) },
            text = { Text(stringResource(R.string.keyboard_reset_info)) },
            confirmButton = {
                TextButton(onClick = {
                    resetting = false
                    twoRows = false
                    prefs.edit().remove(TerminalPrefs.DOUBLE_ROW).apply()
                    XKey.save(context, null)
                    groups = numbered(XKey.DEFAULT)
                }, modifier = Modifier.testTag("keys_reset_ok")) { Text(stringResource(R.string.reset)) }
            },
            dismissButton = { TextButton(onClick = { resetting = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

/** A key as its chip shows it: its label, or the icon keys' names. */
@Composable
private fun KeyLabel(key: XKey, selected: Boolean = false, modifier: Modifier = Modifier) {
    val label = when (key) {
        XKey.Password -> "password"
        XKey.Cursor -> "cursor"
        XKey.Attach -> "file"
        else -> key.label
    }
    Box(
        modifier.heightIn(min = 40.dp).widthIn(min = 40.dp).clip(RoundedCornerShape(10.dp))
            .background(if (selected) Tokens.accent else Tokens.bgInput).padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = if (selected) Tokens.onAccent else Tokens.accent, fontFamily = FontFamily.Monospace, fontSize = 14.sp)
    }
}

/** A group's card: delete, its keys, and a handle that moves it one place per drag step. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KeyGroupCard(group: List<String>, tag: String, onEdit: () -> Unit, onDelete: () -> Unit, onMove: (Int) -> Unit) {
    val density = LocalDensity.current
    val step = with(density) { 64.dp.toPx() }
    var dragged by remember { mutableStateOf(0f) }
    // The gesture outlives recompositions: it calls the newest onMove.
    val move by rememberUpdatedState(onMove)
    Row(
        Modifier.padding(horizontal = 16.dp, vertical = 4.dp).fillMaxWidth().clip(CardShape).background(Tokens.bgRaised)
            .heightIn(min = 64.dp).padding(horizontal = 4.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BarIcon(Icons.Filled.DeleteOutline, stringResource(R.string.remove_group), tag + "_delete", onClick = onDelete)
        FlowRow(
            Modifier.weight(1f).clickable(onClickLabel = stringResource(R.string.key_group_edit), onClick = onEdit).testTag(tag + "_edit"),
            horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
        ) {
            for (id in group) XKey.ALL[id]?.let { KeyLabel(it) }
        }
        Box(
            Modifier.size(48.dp).pointerInput(Unit) {
                detectVerticalDragGestures(onDragEnd = { dragged = 0f }) { _, amount ->
                    dragged += amount
                    if (dragged > step) {
                        dragged = 0f
                        move(1)
                    } else if (dragged < -step) {
                        dragged = 0f
                        move(-1)
                    }
                }
            }.testTag(tag + "_handle"),
            contentAlignment = Alignment.Center,
        ) { Icon(Icons.Filled.DragHandle, contentDescription = stringResource(R.string.move_group_action), tint = Tokens.textSecondary) }
    }
}

/** The font sizes of the stepper (sp). */
private val FONT_SIZES = listOf(8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24, 28)

/**
 * Settings → Font & colours (reference-2 9.3): the font size stepper and
 * the font above a grid of the terminal themes; a tap applies at once.
 * The phone ships JetBrains Mono only.
 */
@Composable
fun FontColoursScreen(app: App, onClose: () -> Unit) {
    val context = LocalContext.current
    val prefs = remember { TerminalPrefs.of(context) }
    var size by remember { mutableStateOf(prefs.getInt(TerminalPrefs.FONT, TerminalPrefs.DEFAULT_FONT_SP)) }
    var theme by remember { mutableStateOf(prefs.getString(TerminalPrefs.THEME, "") ?: "") }
    fun setSize(next: Int) {
        size = next
        prefs.edit().putInt(TerminalPrefs.FONT, next).apply()
    }
    BackHandler(onBack = onClose)
    Page(top = { TopBar(stringResource(R.string.font_title), left = { BackButton(onClose) }) }) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            BarIcon(Icons.Filled.Remove, stringResource(R.string.smaller), "font_smaller", enabled = size > FONT_SIZES.first()) {
                setSize(FONT_SIZES.lastOrNull { it < size } ?: size)
            }
            Box(
                Modifier.widthIn(min = 48.dp).clip(RoundedCornerShape(8.dp)).background(Tokens.bgInput).padding(horizontal = 12.dp, vertical = 8.dp).testTag("font_size"),
                contentAlignment = Alignment.Center,
            ) { Text(size.toString()) }
            BarIcon(Icons.Filled.Add, stringResource(R.string.larger), "font_larger", enabled = size < FONT_SIZES.last()) {
                setSize(FONT_SIZES.firstOrNull { it > size } ?: size)
            }
            Spacer(Modifier.width(12.dp))
            // The one font of the first version: a value, not a menu.
            Text(
                "JetBrains Mono", Modifier.weight(1f).padding(horizontal = 12.dp),
                color = Tokens.textSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
        }
        LazyVerticalGrid(GridCells.Fixed(2), Modifier.fillMaxSize().padding(horizontal = 10.dp)) {
            item {
                // Graphite in dark mode, Paper in light mode: the app's own default.
                ThemeTile(terminalTheme(if (isSystemInDarkTheme()) "graphite" else "paper"), stringResource(R.string.system_theme), theme.isEmpty(), "theme_system") {
                    theme = ""
                    prefs.edit().remove(TerminalPrefs.THEME).apply()
                    runCatching { Native.setTheme("") }
                }
            }
            items(TERMINAL_THEMES.size) { index ->
                val shown = TERMINAL_THEMES[index]
                ThemeTile(shown, shown.name, theme == shown.id, "theme_" + shown.id) {
                    theme = shown.id
                    prefs.edit().putString(TerminalPrefs.THEME, shown.id).apply()
                    runCatching { Native.setTheme(shown.id) }
                }
            }
        }
    }
}
