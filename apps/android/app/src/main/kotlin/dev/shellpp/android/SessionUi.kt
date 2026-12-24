package dev.shellpp.android

import androidx.compose.ui.res.stringResource

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.OpenWith
import androidx.compose.material.icons.filled.Password
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription

/** The bar's colors: the terminal theme's on a terminal session, the app's on SFTP (reference-2 11.2). */
data class BarColors(val background: Color, val surface: Color, val content: Color, val accent: Color, val muted: Color)

/** A session as the bar shows it. */
data class BarSession(val id: Long, val title: String, val state: String, val sftp: Boolean, val mark: OsMark)

/**
 * The session bar (reference-1 5, reference-2 7.5-7.6): "<", the strip of
 * session chips (the active one with its ×, the others a tap away), "+",
 * and the keyboard button on terminal sessions. The × stands apart from the
 * buttons beside it and no pop-up covers it (D220).
 */
@Composable
fun SessionBar(
    sessions: List<BarSession>,
    active: Long,
    colors: BarColors,
    keyboardShown: Boolean,
    showKeyboardButton: Boolean,
    onBack: () -> Unit,
    onSwitch: (Long) -> Unit,
    onClose: (Long) -> Unit,
    onConnect: () -> Unit,
    onSftp: () -> Unit,
    onKeyboard: () -> Unit,
    onSearch: () -> Unit,
    onMonitor: (() -> Unit)?,
    recoveryLabel: String?,
    onRecovery: () -> Unit,
) {
    var plus by remember { mutableStateOf(false) }
    val strip = rememberLazyListState()
    val index = sessions.indexOfFirst { it.id == active }
    LaunchedEffect(active, sessions.size) { if (index >= 0) strip.animateScrollToItem(index) }
    Row(
        Modifier.fillMaxWidth().background(colors.background).padding(horizontal = 8.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SquareButton(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back_lists), "session_back", colors, onBack)
        Spacer(Modifier.width(8.dp))
        BoxWithConstraints(Modifier.weight(1f)) {
            // The active chip fits the strip, so its x is always in view.
            val widest = maxWidth
            // 16 dp between chips: a tap that misses the next chip does not
            // land on the active chip's x (D220).
            LazyRow(Modifier.fillMaxWidth(), state = strip, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                items(sessions, key = { it.id }) { session ->
                    SessionChip(
                        session, session.id == active, colors, widest, closable = !plus,
                        onSwitch = { onSwitch(session.id) }, onClose = { onClose(session.id) },
                        recoveryLabel = recoveryLabel, onRecovery = onRecovery,
                    )
                }
            }
        }
        // Set apart from the chip's ×, so that a miss does not close a session.
        Spacer(Modifier.width(12.dp))
        Box {
            SquareButton(Icons.Filled.Add, stringResource(R.string.connect_again), "session_plus", colors) { plus = true }
            // Opens above the bar, anchored to "+": never over the chip's × (D220).
            DropdownMenu(expanded = plus, onDismissRequest = { plus = false }, containerColor = Tokens.bgRaised) {
                if (showKeyboardButton) {
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.find_terminal)) },
                        onClick = { plus = false; onSearch() }, modifier = Modifier.testTag("plus_search"),
                    )
                    if (onMonitor != null) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.linux_monitor)) },
                            onClick = { plus = false; onMonitor() }, modifier = Modifier.testTag("plus_monitor"),
                        )
                    }
                }
                DropdownMenuItem(text = { Text(stringResource(R.string.connect)) }, onClick = { plus = false; onConnect() }, modifier = Modifier.testTag("plus_connect"))
                DropdownMenuItem(text = { Text(stringResource(R.string.connect_sftp)) }, onClick = { plus = false; onSftp() }, modifier = Modifier.testTag("plus_sftp"))
                if (sessions.size > 1) {
                    androidx.compose.material3.HorizontalDivider()
                    for (session in sessions) {
                        val protocol = if (session.sftp) "SFTP" else "SSH"
                        DropdownMenuItem(
                            text = {
                                Text(
                                    (if (session.id == active) "● " else "") + session.title + " · " + protocol,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                                )
                            },
                            enabled = session.id != active,
                            onClick = { plus = false; onSwitch(session.id) },
                            modifier = Modifier.testTag("switch_session_" + session.id),
                        )
                    }
                }
            }
        }
        if (showKeyboardButton) {
            Spacer(Modifier.width(6.dp))
            SquareButton(
                if (keyboardShown) Icons.Filled.Apps else Icons.Filled.Keyboard,
                if (keyboardShown) stringResource(R.string.hide_keyboard) else stringResource(R.string.show_keyboard),
                "session_keyboard", colors, onKeyboard,
            )
        }
    }
}

@Composable
private fun SquareButton(icon: ImageVector, description: String, tag: String, colors: BarColors, onClick: () -> Unit) {
    Box(
        Modifier.size(48.dp).clip(RoundedCornerShape(12.dp)).background(colors.surface).clickable(onClick = onClick).testTag(tag),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, contentDescription = description, tint = colors.accent) }
}

/** A chip of the strip: the active one in full with its ×, the others faded, a tap switches. */
@Composable
private fun SessionChip(
    session: BarSession,
    active: Boolean,
    colors: BarColors,
    widest: androidx.compose.ui.unit.Dp,
    closable: Boolean,
    onSwitch: () -> Unit,
    onClose: () -> Unit,
    recoveryLabel: String?,
    onRecovery: () -> Unit,
) {
    val summary = recoveryLabel?.takeIf { active }
    Row(
        Modifier.height(48.dp).widthIn(max = if (active) widest else minOf(widest, 140.dp))
            .clip(RoundedCornerShape(12.dp)).background(colors.surface)
            .alpha(if (active) 1f else 0.55f)
            .clickable(enabled = !active || summary != null, onClick = if (active) onRecovery else onSwitch)
            .padding(start = 6.dp, end = if (active) 0.dp else 10.dp)
            .testTag((if (active) "chip_active_" else "chip_") + session.title),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        OsTile(session.mark, 32.dp, sftp = session.sftp, active = session.state == "connected")
        Spacer(Modifier.width(8.dp))
        Column(Modifier.weight(1f, fill = false)) {
            Text(
                session.title + if (session.state.isNotEmpty() && session.state != "connected") " · ${stateText(session.state)}" else "",
                color = colors.content, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            if (summary != null) {
                Text(
                    "$summary ›", color = colors.accent, fontSize = 12.sp, lineHeight = 16.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.testTag("recovery_summary"),
                )
            }
        }
        // No x while the "+" menu is open: a menu never lies over a x (D220).
        if (active && closable) {
            Box(
                Modifier.size(48.dp).clickable(onClick = onClose).testTag("chip_close"),
                contentAlignment = Alignment.Center,
            ) { Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.close_session), tint = colors.muted, modifier = Modifier.size(20.dp)) }
        } else if (active) {
            Spacer(Modifier.width(48.dp))
        }
    }
}

@Composable
fun stateText(state: String): String = when (state) {
    "connecting" -> stringResource(R.string.session_connecting)
    "dropped" -> stringResource(R.string.session_dropped)
    "reconnecting" -> stringResource(R.string.session_reconnecting)
    "ended" -> stringResource(R.string.session_ended)
    "failed" -> stringResource(R.string.session_failed)
    else -> state
}

/** What the extra-keys row does with a key. */
interface KeySink {
    /** The session a key pressed now goes to. */
    fun target(): Long

    /** [key] for [session] (gone or not shown any more: nothing is sent). */
    fun key(key: XKey, session: Long)
    val ctrlState: StickyModifier.State
    val altState: StickyModifier.State
    val shiftState: StickyModifier.State
    val cursorMode: Boolean
}

/**
 * The extra-keys row (reference-2 7.3-7.4): the groups of Customize
 * keyboard one after another, scrolling sideways, keys without borders in
 * the accent; held arrows and Delete repeat.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ExtraKeysRow(tag: String, groups: List<List<XKey>>, colors: BarColors, sink: KeySink, version: Int, password: Boolean, passwordWhy: String?, attach: Boolean) {
    LazyRow(
        Modifier.fillMaxWidth().background(colors.background).heightIn(min = 48.dp).testTag(tag),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        items(groups.size) { index ->
            Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                for (key in groups[index]) KeyChip(key, colors, sink, version, password, passwordWhy, attach)
            }
        }
    }
}

@Composable
private fun KeyChip(key: XKey, colors: BarColors, sink: KeySink, @Suppress("UNUSED_PARAMETER") version: Int, password: Boolean, passwordWhy: String?, attach: Boolean) {
    val scope = rememberCoroutineScope()
    // The password key looks disabled when it cannot send, but a tap still
    // says why (D223 item 13).
    val enabled = when (key) {
        XKey.Password -> password
        XKey.Attach -> attach
        else -> true
    }
    val tappable = enabled || key == XKey.Password
    val lit = when (key) {
        XKey.Ctrl -> sink.ctrlState != StickyModifier.State.OFF
        XKey.Shift -> sink.shiftState != StickyModifier.State.OFF
        XKey.Alt -> sink.altState != StickyModifier.State.OFF
        XKey.Cursor -> sink.cursorMode
        else -> false
    }
    val locked = (key == XKey.Ctrl && sink.ctrlState == StickyModifier.State.LOCKED) ||
        (key == XKey.Shift && sink.shiftState == StickyModifier.State.LOCKED) ||
        (key == XKey.Alt && sink.altState == StickyModifier.State.LOCKED)
    // TalkBack (plan of run 16, 3.3): a button with the key's spoken name, its
    // state, and a double tap that sends it to the session in front.
    val spoken = if (key == XKey.Password && passwordWhy != null) "${key.spoken}, unavailable: $passwordWhy" else key.spoken
    val state = when {
        locked -> "locked"
        lit -> "on"
        else -> null
    }
    val repeats = key is XKey.Code && key.repeats
    Box(
        Modifier.heightIn(min = 48.dp).widthIn(min = 44.dp).clip(RoundedCornerShape(10.dp))
            .background(if (locked) colors.accent else if (lit) colors.accent.copy(alpha = 0.25f) else Color.Transparent)
            .semantics {
                role = Role.Button
                contentDescription = spoken
                if (state != null) stateDescription = state
                if (!enabled && key != XKey.Password) disabled()
                onClick {
                    if (tappable) sink.key(key, sink.target())
                    tappable
                }
            }
            .pointerInput(key, tappable) {
                if (!tappable) return@pointerInput
                awaitEachGesture {
                    // The row scrolls sideways: a key goes on release, and
                    // only when the touch stayed a tap (review of 3.3). The
                    // session is the one shown when the key was pressed.
                    val down = awaitFirstDown(requireUnconsumed = false)
                    val target = sink.target()
                    val slop = viewConfiguration.touchSlop
                    var fired = false
                    // A held arrow or Delete repeats after a still hold.
                    val repeat = if (repeats) {
                        scope.launch {
                            delay(400)
                            fired = true
                            while (true) {
                                sink.key(key, target)
                                delay(60)
                            }
                        }
                    } else {
                        null
                    }
                    var released = false
                    while (true) {
                        val event = awaitPointerEvent()
                        val change = event.changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed) {
                            released = !change.isConsumed
                            break
                        }
                        // Moved past the slop or taken by the row's scroll: no key.
                        if (change.isConsumed || (change.position - down.position).getDistance() > slop) break
                    }
                    repeat?.cancel()
                    if (released && !fired) sink.key(key, target)
                }
            }
            .padding(horizontal = 10.dp)
            .testTag("key_" + key.id),
        contentAlignment = Alignment.Center,
    ) {
        val tint = when {
            !enabled -> colors.muted.copy(alpha = 0.4f)
            locked -> colors.background
            else -> colors.accent
        }
        when (key) {
            // The chip says the name (its semantics above); the icons and
            // glyphs are not read twice.
            XKey.Password -> Icon(Icons.Filled.Password, contentDescription = null, tint = tint)
            XKey.Cursor -> Icon(Icons.Filled.OpenWith, contentDescription = null, tint = tint)
            XKey.Attach -> Icon(Icons.Filled.AttachFile, contentDescription = null, tint = tint)
            else -> Text(
                key.label, color = tint, fontFamily = FontFamily.Monospace, fontSize = 15.sp, fontWeight = FontWeight.Medium,
                modifier = Modifier.clearAndSetSemantics {},
            )
        }
    }
}
