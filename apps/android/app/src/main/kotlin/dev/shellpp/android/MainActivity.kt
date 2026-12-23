package dev.shellpp.android

import androidx.compose.ui.res.stringResource

import android.os.Bundle
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * The app's screens (UI spec 3-6, 11, 12) on Compose: first run, unlock,
 * and the four places of the bottom bar. The terminal is
 * [TerminalActivity], a View of its own.
 */
class MainActivity : ComponentActivity() {
    private val app get() = application as App

    @OptIn(ExperimentalComposeUiApi::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            ShellTheme {
                // Test tags as resource ids: the emulator test finds the
                // screens' controls with UiAutomator.
                Box(
                    Modifier
                        .fillMaxSize()
                        .background(Tokens.bgBase)
                        .semantics { testTagsAsResourceId = true },
                ) {
                    AppRoot(app, this@MainActivity)
                }
            }
        }
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) app.noteActivity()
        return super.dispatchTouchEvent(event)
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        app.noteActivity()
        return super.dispatchKeyEvent(event)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        app.platform.focused = hasFocus
    }
}

@Composable
fun AppRoot(app: App, activity: MainActivity) {
    val lock by app.lock.collectAsState()
    Box(Modifier.fillMaxSize().safeDrawingPadding()) {
        when {
            lock.state == "starting" -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                CircularProgressIndicator()
            }
            lock.state == "failed" -> Text(
                stringResource(R.string.startup_error, app.startError.orEmpty()),
                Modifier.padding(16.dp),
                color = Tokens.danger,
            )
            lock.firstRun -> FirstRunScreen(app, activity)
            !lock.unlocked -> UnlockScreen(app, activity, lock)
            else -> MainScreen(app, activity)
        }
    }
}

/** Advice only (UI spec 4): longer and more varied is stronger. */
fun passwordStrength(password: String): Int {
    if (password.isEmpty()) return 0
    val classes = listOf(
        password.any { it.isLowerCase() },
        password.any { it.isUpperCase() },
        password.any { it.isDigit() },
        password.any { !it.isLetterOrDigit() },
    ).count { it }
    val score = password.length / 4 + classes
    return when {
        password.length < 8 -> 1
        score < 5 -> 2
        score < 7 -> 3
        else -> 4
    }
}

@Composable
fun PasswordField(
    value: String,
    onChange: (String) -> Unit,
    label: String,
    tag: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    imeAction: ImeAction = ImeAction.Next,
    onDone: () -> Unit = {},
    error: String? = null,
) {
    var shown by remember { mutableStateOf(false) }
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        label = { Text(label) },
        singleLine = true,
        enabled = enabled,
        isError = error != null,
        supportingText = error?.let { { Text(it) } },
        visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = imeAction),
        keyboardActions = KeyboardActions(onDone = { onDone() }, onGo = { onDone() }),
        trailingIcon = {
            TextButton(onClick = { shown = !shown }) { Text(if (shown) stringResource(R.string.hide) else stringResource(R.string.show)) }
        },
        modifier = modifier.fillMaxWidth().testTag(tag),
    )
}

/** UI spec 4: the first run, a new vault ("Restore from sync" comes with sync, M3). */
@Composable
fun FirstRunScreen(app: App, activity: MainActivity) {
    var creating by remember { mutableStateOf(false) }
    var restoring by remember { mutableStateOf(false) }
    if (restoring) {
        SyncWizard(app, activity, WizardMode.Restore, onClose = { restoring = false }, onDone = {
            restoring = false
            app.afterRestore()
        })
        return
    }
    var password by remember { mutableStateOf("") }
    var repeat by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).imePadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Spacer(Modifier.height(32.dp))
        Text("Shell++", style = MaterialTheme.typography.headlineSmall)
        Text(
            stringResource(R.string.first_info),
            color = Tokens.textSecondary,
        )
        if (!creating) {
            Button(
                onClick = { creating = true },
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("create_vault_start"),
            ) { Text(stringResource(R.string.new_vault)) }
            OutlinedButton(
                onClick = { restoring = true },
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("restore_from_sync"),
            ) { Text(stringResource(R.string.restore_sync)) }
            return@Column
        }
        PasswordField(password, { password = it; error = null }, stringResource(R.string.master_password), "first_password", enabled = !busy)
        val strength = passwordStrength(password)
        LinearProgressIndicator(
            progress = { strength / 4f },
            modifier = Modifier.fillMaxWidth(),
            color = if (strength <= 1) Tokens.danger else Tokens.accent,
        )
        Text(
            listOf("", stringResource(R.string.password_short), stringResource(R.string.password_weak), stringResource(R.string.password_fair), stringResource(R.string.password_strong))[strength],
            style = MaterialTheme.typography.bodySmall,
            color = Tokens.textSecondary,
        )
        PasswordField(
            repeat, { repeat = it; error = null }, stringResource(R.string.repeat_password), "first_repeat",
            enabled = !busy, imeAction = ImeAction.Done,
            error = if (repeat.isNotEmpty() && repeat != password) stringResource(R.string.password_different) else null,
        )
        Text(
            stringResource(R.string.forgot_warning),
            color = Tokens.textSecondary,
            style = MaterialTheme.typography.bodyMedium,
        )
        error?.let { Text(it, color = Tokens.danger) }
        Button(
            enabled = !busy && password.length >= 8 && password == repeat,
            onClick = {
                busy = true
                val chars = password.toCharArray()
                scope.launch {
                    val failure = withContext(Dispatchers.IO) {
                        try {
                            // The phone's defaults follow in App (the end of the first run).
                            app.setLock(LockStatus.from(Core.withPassword("first_run_setup", "password", chars) as JSONObject))
                            null
                        } catch (failed: CoreException) {
                            failed.message
                        }
                    }
                    password = ""
                    repeat = ""
                    busy = false
                    error = failure
                }
            },
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("create_vault"),
        ) {
            if (busy) CircularProgressIndicator(Modifier.size(20.dp), color = Tokens.accent, strokeWidth = 2.dp) else Text(stringResource(R.string.create_vault))
        }
    }
}

/** [Fingerprint.blocker] not known yet. */
private const val BLOCKER_PENDING = "pending"

/** UI spec 5: the master password, or the fingerprint first when it is on (D218). */
@Composable
fun UnlockScreen(app: App, activity: MainActivity, lock: LockStatus) {
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var forgot by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    // Off the main thread: the Keystore and the sensor take a while (review
    // of run 14). Until it is known, neither the prompt nor its notes show.
    val blocker by produceState<String?>(BLOCKER_PENDING, lock) {
        value = withContext(Dispatchers.IO) { Fingerprint.blocker(app, lock) }
    }

    fun useFingerprint() {
        scope.launch {
            busy = true
            val (result, unlocked) = Fingerprint.withDeviceKey(activity, app, app.getString(R.string.unlock_title)) {
                try {
                    Core.call("try_device_unlock") as Boolean
                } catch (failed: CoreException) {
                    false
                }
            }
            busy = false
            when {
                unlocked -> withContext(Dispatchers.IO) { app.refreshLock() }
                result is PromptResult.LockedOut -> message = app.getString(R.string.fingerprint_attempts)
                result is PromptResult.Failed -> message = result.message
                else -> {}
            }
        }
    }

    LaunchedEffect(blocker == BLOCKER_PENDING) {
        if (blocker == BLOCKER_PENDING) return@LaunchedEffect
        if (blocker == null) useFingerprint() else focus.requestFocus()
    }

    fun unlock() {
        if (password.isEmpty() || busy) return
        busy = true
        val chars = password.toCharArray()
        scope.launch {
            val failure = withContext(Dispatchers.IO) {
                try {
                    app.setLock(LockStatus.from(Core.withPassword("unlock", "password", chars) as JSONObject))
                    Fingerprint.afterPasswordUnlock(app)
                    app.refreshLock()
                    null
                } catch (failed: CoreException) {
                    when (failed.code) {
                        "invalid_password" -> app.getString(R.string.wrong_unlock)
                        "too_many_attempts" -> {
                            val seconds = (failed.details as? JSONObject)?.optLong("retry_after_secs") ?: 0
                            app.getString(R.string.attempts_seconds, seconds)
                        }
                        else -> failed.message
                    }
                }
            }
            password = ""
            busy = false
            message = failure
        }
    }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).imePadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Spacer(Modifier.height(32.dp))
        Text("Shell++", style = MaterialTheme.typography.headlineSmall)
        if (blocker == "weekly") {
            Text(stringResource(R.string.weekly_prompt), color = Tokens.textSecondary)
        }
        PasswordField(
            password, { password = it; message = null }, stringResource(R.string.master_password), "unlock_password",
            modifier = Modifier.focusRequester(focus), enabled = !busy, imeAction = ImeAction.Go,
            onDone = ::unlock, error = message,
        )
        Button(
            onClick = ::unlock,
            enabled = !busy && password.isNotEmpty(),
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("unlock"),
        ) { Text(stringResource(R.string.unlock)) }
        if (blocker == null) {
            OutlinedButton(
                onClick = ::useFingerprint,
                enabled = !busy,
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("unlock_fingerprint"),
            ) { Text(stringResource(R.string.use_fingerprint)) }
        }
        TextButton(onClick = { forgot = true }, modifier = Modifier.testTag("forgot")) { Text(stringResource(R.string.forgot)) }
    }
    if (forgot) {
        ForgotDialog(app, activity, onDismiss = { forgot = false })
    }
}

/**
 * "Forgot password?" (UI spec 5): Restore from sync with the recovery key
 * (a phone bound to an account), Start with a new vault, Cancel.
 */
@Composable
fun ForgotDialog(app: App, activity: MainActivity, onDismiss: () -> Unit) {
    var confirm by remember { mutableStateOf(false) }
    var recovering by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    if (recovering) {
        RecoveryDialog(app, activity, onDismiss = { recovering = false; onDismiss() })
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (confirm) stringResource(R.string.start_new_confirm) else stringResource(R.string.forgot)) },
        text = {
            Text(
                if (confirm) {
                    stringResource(R.string.new_vault_details)
                } else {
                    stringResource(R.string.forgot_details)
                },
            )
        },
        confirmButton = {
            TextButton(
                onClick = {
                    if (!confirm) {
                        confirm = true
                    } else {
                        scope.launch {
                            withContext(Dispatchers.IO) {
                                try {
                                    Core.call("start_new_vault")
                                    app.accountPrefs.edit().remove(PREF_RECOVERY_UNSAVED).apply()
                                    // Fingerprint unlock belonged to the set-aside vault.
                                    val keys = app.platform.deviceKeys
                                    keys.storedAccount()?.let(keys::delete)
                                    app.unlockPrefs.edit().putBoolean(Fingerprint.PREF_ON, false).apply()
                                } catch (failed: Exception) {
                                    // The lock state says what happened.
                                }
                                app.refreshLock()
                            }
                            onDismiss()
                        }
                    }
                },
            ) { Text(if (confirm) stringResource(R.string.start_new_vault) else stringResource(R.string.start_new_more), color = Tokens.danger) }
        },
        dismissButton = {
            Row {
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) }
                if (!confirm) TextButton(onClick = { recovering = true }, modifier = Modifier.testTag("forgot_recovery")) { Text(stringResource(R.string.restore_sync)) }
            }
        },
    )
}

/**
 * Restore from sync with the recovery key on a locked phone bound to an
 * account (UI spec 5; the desktop's 13.2): the account's email, the
 * recovery key, a new master password, the TOTP code when the account has
 * one. It rotates the vault key, so the fingerprint is asked first when
 * fingerprint unlock is on (D218).
 */
@Composable
fun RecoveryDialog(app: App, activity: MainActivity, onDismiss: () -> Unit) {
    var email by remember { mutableStateOf("") }
    var key by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var repeat by remember { mutableStateOf("") }
    var totp by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(stringResource(R.string.restore_key)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(email, { email = it }, label = { Text(stringResource(R.string.email_account)) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                PasswordField(key, { key = it; error = null }, stringResource(R.string.recovery_key), "recovery_key_field")
                PasswordField(password, { password = it; error = null }, stringResource(R.string.new_password), "recovery_new")
                PasswordField(
                    repeat, { repeat = it }, stringResource(R.string.repeat_password), "recovery_repeat",
                    error = if (repeat.isNotEmpty() && repeat != password) stringResource(R.string.password_different) else null,
                )
                OutlinedTextField(totp, { totp = it.filter(Char::isDigit).take(8) }, label = { Text(stringResource(R.string.totp_code)) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                error?.let { Text(it, color = Tokens.danger) }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy && email.contains('@') && key.isNotBlank() && password.length >= 8 && password == repeat,
                onClick = {
                    busy = true
                    val keyChars = key.toCharArray()
                    val passwordChars = password.toCharArray()
                    scope.launch {
                        val input = JSONObject().put("email", email.trim())
                        if (totp.isNotEmpty()) input.put("totp_code", totp)
                        val failure = try {
                            val step = {
                                Core.callWithSecrets(
                                    "recovery_unlock_server", input,
                                    listOf("recovery_key" to keyChars, "new_password" to passwordChars),
                                )
                            }
                            if (app.unlockPrefs.getBoolean(Fingerprint.PREF_ON, false)) {
                                Fingerprint.withDeviceKey(activity, app, app.getString(R.string.recover_confirm), step)
                            } else {
                                withContext(Dispatchers.IO) { step() }
                            }
                            withContext(Dispatchers.IO) {
                                Fingerprint.afterPasswordUnlock(app)
                                app.refreshLock()
                            }
                            null
                        } catch (failed: CoreException) {
                            if (failed.code == "invalid_recovery_key") app.getString(R.string.wrong_recovery) else syncErrorText(app, failed)
                        } catch (failed: Exception) {
                            failed.message ?: app.getString(R.string.not_restored)
                        }
                        key = ""
                        password = ""
                        repeat = ""
                        busy = false
                        if (failure == null) onDismiss() else error = failure
                    }
                },
            ) { Text(stringResource(R.string.restore)) }
        },
        dismissButton = { TextButton(enabled = !busy, onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
