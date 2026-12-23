package dev.shellpp.android

import androidx.compose.ui.res.stringResource

import android.util.Base64
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** How the wizard was opened (UI spec 4, 11.1). */
enum class WizardMode { SignIn, Register, Restore }

/** The sync error's reason (`details.reason`), else its code. */
fun reasonOf(error: CoreException): String =
    (error.details as? JSONObject)?.optString("reason")?.takeIf { it.isNotEmpty() } ?: error.code

/** The server's texts for the codes the wizard meets (UI 12.2, in short). */
fun syncErrorText(app: android.content.Context, error: CoreException): String {
    return when (val reason = reasonOf(error)) {
        "network" -> app.getString(R.string.network_error)
        "timeout" -> app.getString(R.string.network_timeout)
        "invalid_origin" -> app.getString(R.string.invalid_origin)
        "certificate_refused" -> app.getString(R.string.cert_refused)
        "certificate_changed" -> app.getString(R.string.cert_changed)
        "invalid_credentials" -> app.getString(R.string.invalid_credentials)
        "account_exists" -> app.getString(R.string.account_exists)
        "registration_closed" -> app.getString(R.string.closed_registration)
        "invalid_registration_code" -> app.getString(R.string.invalid_invite)
        "totp_invalid", "invalid_totp" -> app.getString(R.string.invalid_otp)
        "rate_limited", "too_many_attempts" -> app.getString(R.string.attempts)
        "kdf_too_expensive", "unsafe_kdf" -> app.getString(R.string.too_expensive)
        "previous_account" -> app.getString(R.string.another_account)
        "weaker_kdf" -> app.getString(R.string.weaker_proposal)
        else -> error.message ?: reason
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun WizardFrame(title: String, onBack: () -> Unit, content: @Composable () -> Unit) {
    BackHandler(onBack = onBack)
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title) },
                navigationIcon = {
                    IconButton(onClick = onBack, modifier = Modifier.testTag("wizard_back")) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = stringResource(R.string.back))
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = Tokens.bgBase),
            )
        },
        containerColor = Tokens.bgBase,
    ) { padding ->
        Column(
            Modifier.padding(padding).fillMaxSize().verticalScroll(rememberScrollState()).imePadding().padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) { content() }
    }
}

@Composable
private fun Busy(busy: Boolean, label: String, tag: String, enabled: Boolean = true, onClick: () -> Unit) {
    Button(
        onClick = onClick,
        enabled = enabled && !busy,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag(tag),
    ) {
        if (busy) CircularProgressIndicator(Modifier.size(20.dp), color = Tokens.accent, strokeWidth = 2.dp) else Text(label)
    }
}

/** The certificate the server shows, as the trust dialog lists it. */
@Composable
private fun CertDetails(cert: JSONObject) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(stringResource(R.string.cert_issued_to, cert.optString("subject")), style = MaterialTheme.typography.bodyMedium)
        Text(stringResource(R.string.cert_issued_by, cert.optString("issuer")), style = MaterialTheme.typography.bodyMedium)
        Text(stringResource(R.string.cert_valid, cert.optString("not_before").take(10), cert.optString("not_after").take(10)), style = MaterialTheme.typography.bodyMedium)
        Text("SHA-256", color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
        Text(cert.optString("fingerprint"), style = MaterialTheme.typography.bodySmall, modifier = Modifier.testTag("cert_fingerprint"))
    }
}

/**
 * The connect wizard (UI spec 11.1, the desktop's 13.5), one step per
 * screen: the server and its certificate, the account (sign in or
 * register), the TOTP code, the recovery key after registering. [onDone]
 * runs when the device is bound.
 */
@Composable
fun SyncWizard(app: App, activity: MainActivity, mode: WizardMode, onClose: () -> Unit, onDone: () -> Unit) {
    var step by remember { mutableStateOf("server") }
    var origin by remember { mutableStateOf("https://") }
    var checkedOrigin by remember { mutableStateOf("") }
    var inviteOnly by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<JSONObject?>(null) }
    var register by remember { mutableStateOf(mode == WizardMode.Register) }
    var email by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var invite by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var recoveryKey by remember { mutableStateOf<String?>(null) }
    var totpSecret by remember { mutableStateOf<String?>(null) }
    var totpQr by remember { mutableStateOf<JSONObject?>(null) }
    var weaker by remember { mutableStateOf<JSONObject?>(null) }
    var changed by remember { mutableStateOf(false) }
    // What the weaker-settings and changed-settings notices accepted: kept
    // together for the next attempt (review of run 14).
    var acceptedSettings by remember { mutableStateOf<JSONObject?>(null) }
    var afterKdfChange by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var caCandidate by remember { mutableStateOf<JSONObject?>(null) }
    val scope = rememberCoroutineScope()

    fun run(block: suspend () -> Unit) {
        busy = true
        error = null
        scope.launch {
            try {
                block()
            } catch (failed: CoreException) {
                error = syncErrorText(app, failed)
            } catch (failed: Exception) {
                error = failed.message ?: app.getString(R.string.unknown_error)
            } finally {
                busy = false
            }
        }
    }

    fun afterCheck(check: JSONObject) {
        checkedOrigin = check.optString("origin")
        if (check.optString("kind") == "ready") {
            inviteOnly = check.optBoolean("invite_only")
            problem = null
            step = "account"
        } else {
            problem = check.optJSONObject("problem")
            step = "trust"
        }
    }

    fun trust(choice: JSONObject) = run {
        val check = withContext(Dispatchers.IO) {
            Core.obj("sync_server_trust_verified", JSONObject().put("origin", checkedOrigin).put("choice", choice))
        }
        if (step != "trust") return@run
        if (check.optString("kind") != "ready") {
            error = if (choice.optString("kind") == "ca") app.getString(R.string.wrong_ca) else app.getString(R.string.trust_refused)
            problem = check.optJSONObject("problem") ?: problem
        } else {
            afterCheck(check)
        }
    }

    val pickCa = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        run {
            val bytes = withContext(Dispatchers.IO) {
                activity.contentResolver.openInputStream(uri)?.use { stream ->
                    val buffer = ByteArray(64 * 1024 + 1)
                    var read = 0
                    while (read < buffer.size) {
                        val n = stream.read(buffer, read, buffer.size - read)
                        if (n < 0) break
                        read += n
                    }
                    buffer.copyOf(read)
                }
            } ?: return@run
            if (bytes.size > 64 * 1024) {
                error = app.getString(R.string.not_certificate)
                return@run
            }
            caCandidate = withContext(Dispatchers.IO) {
                Core.obj("ca_file_info", JSONObject().put("file", Base64.encodeToString(bytes, Base64.NO_WRAP)))
            }
        }
    }

    /**
     * A step that may read the device key (a sign-in again after a rotation,
     * its TOTP step): the fingerprint first when fingerprint unlock is on
     * (D218).
     */
    suspend fun <T> withKey(title: String, step: () -> T): T =
        if (!register && app.unlockPrefs.getBoolean(Fingerprint.PREF_ON, false) && app.lock.value.unlocked) {
            Fingerprint.withDeviceKey(activity, app, title, step).second
        } else {
            withContext(Dispatchers.IO) { step() }
        }

    fun signIn(acceptedKdf: JSONObject? = acceptedSettings, afterChange: Boolean = afterKdfChange) = run {
        acceptedSettings = acceptedKdf
        afterKdfChange = afterChange
        val input = JSONObject().put("origin", checkedOrigin).put("email", email.trim())
        if (register && invite.isNotBlank()) input.put("registration_code", invite.trim())
        if (acceptedKdf != null) input.put("accepted_kdf", acceptedKdf)
        if (afterChange) input.put("after_kdf_change", true)
        val command = if (register) "sync_register" else "sync_sign_in"
        val result = try {
            withKey(app.getString(R.string.sign_in_confirm)) {
                // The password crosses in bytes, never as a String (architecture 2).
                Core.callWithSecret(command, input, "password", password.toCharArray()) as JSONObject
            }
        } catch (failed: CoreException) {
            when (reasonOf(failed)) {
                // D189: the server's settings are weaker than this device's.
                "weaker_kdf" -> if (acceptedKdf == null) {
                    weaker = withContext(Dispatchers.IO) { Core.call("sync_weaker_kdf") as? JSONObject }
                    if (weaker != null) return@run
                }
                // D200: the password or the email changed on another device.
                "kdf_changed" -> if (!afterChange) {
                    changed = true
                    return@run
                }
            }
            throw failed
        }
        when (result.optString("kind")) {
            "totp_required" -> step = "totp"
            else -> {
                if (register) {
                    // Until "I saved it", this account's screen offers the key
                    // again: a lock before it wipes the core's grant.
                    withContext(Dispatchers.IO) {
                        runCatching { accountOf(Core.obj("sync_status")) }.getOrNull()?.let { account ->
                            app.accountPrefs.edit().putString(PREF_RECOVERY_UNSAVED, account).apply()
                        }
                    }
                    recoveryKey = withContext(Dispatchers.IO) {
                        try {
                            Core.obj("recovery_key_granted").optString("recovery_key")
                        } catch (failed: CoreException) {
                            null
                        }
                    }
                    // The offer to turn on TOTP, which can be skipped (UI spec 11.1, step 3).
                    step = "totp_offer"
                } else {
                    step = "done"
                }
                withContext(Dispatchers.IO) { app.refreshLock() }
            }
        }
    }

    // The TOTP secret and the recovery key stay out of Recents and screenshots.
    SecureWhile(activity, step == "recovery" || (step == "totp_offer" && totpSecret != null))

    LaunchedEffect(step) {
        if (step == "done") {
            password = ""
            onDone()
        }
    }

    val title = when (mode) {
        WizardMode.Restore -> stringResource(R.string.restore_sync)
        else -> if (register) stringResource(R.string.register) else stringResource(R.string.sign_in)
    }
    WizardFrame(title, onBack = {
        if (busy) return@WizardFrame
        when (step) {
            "trust", "account" -> step = "server"
            "totp" -> {
                scope.launch { withContext(Dispatchers.IO) { runCatching { Core.call("sync_sign_in_cancel") } } }
                step = "account"
            }
            "recovery", "totp_offer" -> {}
            else -> onClose()
        }
    }) {
        error?.let { Text(it, color = Tokens.danger, modifier = Modifier.testTag("wizard_error")) }
        when (step) {
            "server" -> {
                Text(stringResource(R.string.own_server), color = Tokens.textSecondary)
                OutlinedTextField(
                    value = origin, onValueChange = { origin = it; error = null },
                    label = { Text(stringResource(R.string.server_address)) }, singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                    modifier = Modifier.fillMaxWidth().testTag("sync_origin"),
                )
                Busy(busy, stringResource(R.string.continue_action), "sync_continue", enabled = origin.trim().length > "https://".length) {
                    run {
                        val check = withContext(Dispatchers.IO) {
                            Core.obj("sync_server_check", JSONObject().put("origin", origin.trim()))
                        }
                        afterCheck(check)
                    }
                }
            }
            "trust" -> {
                val current = problem
                val kind = current?.optString("kind")
                val cert = current?.optJSONObject("cert")
                Text(
                    when (kind) {
                        "unknown_issuer" -> stringResource(R.string.cert_untrusted)
                        "expired" -> stringResource(R.string.cert_expired)
                        "wrong_name" -> stringResource(R.string.cert_wrong)
                        "pin_changed" -> app.getString(R.string.cert_changed)
                        else -> "The server's certificate was refused: ${current?.optString("reason")}"
                    },
                )
                Text(checkedOrigin, color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                if (kind == "pin_changed") {
                    Text(stringResource(R.string.trust_previous), color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                    Text(current.optString("pinned"), style = MaterialTheme.typography.bodySmall)
                    Text(stringResource(R.string.shown_now), color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                }
                cert?.let { CertDetails(it) }
                if (kind == "unknown_issuer" || kind == "pin_changed") {
                    Busy(busy, stringResource(R.string.trust_current), "trust_pin") {
                        trust(JSONObject().put("kind", "pin").put("sha256", cert?.optString("sha256")))
                    }
                }
                if (kind == "unknown_issuer") {
                    OutlinedButton(
                        onClick = { pickCa.launch(arrayOf("*/*")) },
                        enabled = !busy,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("trust_ca"),
                    ) { Text(stringResource(R.string.trust_add_ca)) }
                }
                if (kind == "pin_changed" && current.optBoolean("system_trusts")) {
                    OutlinedButton(
                        onClick = { trust(JSONObject().put("kind", "system")) },
                        enabled = !busy,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("trust_system"),
                    ) { Text(stringResource(R.string.trust_system)) }
                }
                TextButton(onClick = { step = "server" }, enabled = !busy) { Text(stringResource(R.string.cancel)) }
            }
            "account" -> {
                if (mode == WizardMode.SignIn) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = register, onCheckedChange = { register = it }, enabled = !busy, modifier = Modifier.testTag("sync_register_toggle"))
                        Text(stringResource(R.string.register_new))
                    }
                }
                Text(checkedOrigin, color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                OutlinedTextField(
                    value = email, onValueChange = { email = it; error = null }, label = { Text(stringResource(R.string.email)) }, singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email),
                    modifier = Modifier.fillMaxWidth().testTag("sync_email"),
                )
                PasswordField(password, { password = it; error = null }, if (register) stringResource(R.string.master_password) else stringResource(R.string.password), "sync_password")
                if (mode == WizardMode.Restore) {
                    Text(stringResource(R.string.password_becomes_master), color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                }
                if (register && inviteOnly) {
                    OutlinedTextField(
                        value = invite, onValueChange = { invite = it }, label = { Text(stringResource(R.string.invite_code)) }, singleLine = true,
                        modifier = Modifier.fillMaxWidth().testTag("sync_invite"),
                    )
                }
                Busy(busy, if (register) stringResource(R.string.register) else stringResource(R.string.sign_in), "sync_sign_in", enabled = email.contains('@') && password.length >= 8) {
                    signIn()
                }
            }
            "totp" -> {
                Text(stringResource(R.string.auth_code))
                OutlinedTextField(
                    value = code, onValueChange = { code = it.filter(Char::isDigit).take(8); error = null },
                    label = { Text(stringResource(R.string.sync_code)) }, singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                    modifier = Modifier.fillMaxWidth().testTag("sync_totp"),
                )
                Busy(busy, stringResource(R.string.continue_action), "sync_totp_continue", enabled = code.length >= 6) {
                    run {
                        val result = withKey(app.getString(R.string.sign_in_confirm)) { Core.obj("sync_sign_in_totp", JSONObject().put("code", code)) }
                        code = ""
                        if (result.optString("kind") == "done") {
                            withContext(Dispatchers.IO) { app.refreshLock() }
                            step = "done"
                        }
                    }
                }
            }
            "totp_offer" -> {
                fun next() {
                    totpSecret = null
                    totpQr = null
                    code = ""
                    step = if (recoveryKey != null) "recovery" else "done"
                }
                Text(stringResource(R.string.two_factor), style = MaterialTheme.typography.titleMedium)
                val secret = totpSecret
                if (secret == null) {
                    Text(
                        stringResource(R.string.totp_explanation),
                        color = Tokens.textSecondary,
                    )
                    Busy(busy, stringResource(R.string.turn_it_on), "totp_set_up") {
                        run {
                            val setup = withContext(Dispatchers.IO) {
                                Core.withPassword("sync_totp_setup", "password", password.toCharArray()) as JSONObject
                            }
                            totpSecret = setup.optString("secret")
                            totpQr = setup.optJSONObject("qr")
                        }
                    }
                    TextButton(onClick = ::next, modifier = Modifier.testTag("totp_skip")) { Text(stringResource(R.string.skip)) }
                } else {
                    Text(
                        "Scan the QR code with your authenticator app or type the key under it, then type the code the app shows.",
                        color = Tokens.textSecondary,
                    )
                    totpQr?.let { QrCode(it) }
                    Text(secret.chunked(4).joinToString(" "), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.testTag("totp_secret"))
                    OutlinedTextField(
                        value = code, onValueChange = { code = it.filter(Char::isDigit).take(8); error = null },
                        label = { Text(stringResource(R.string.sync_code)) }, singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                        modifier = Modifier.fillMaxWidth().testTag("totp_enable_code"),
                    )
                    Busy(busy, stringResource(R.string.turn_on), "totp_enable", enabled = code.length >= 6) {
                        run {
                            withContext(Dispatchers.IO) { Core.call("sync_totp_enable", JSONObject().put("code", code)) }
                            next()
                        }
                    }
                    TextButton(onClick = ::next) { Text(stringResource(R.string.skip)) }
                }
            }
            "recovery" -> {
                Text(stringResource(R.string.your_recovery), style = MaterialTheme.typography.titleMedium)
                Text(
                    stringResource(R.string.recovery_explanation),
                    color = Tokens.textSecondary,
                )
                Text(recoveryKey ?: "", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.testTag("recovery_key"))
                OutlinedButton(onClick = {
                    scope.launch {
                        val copied = withContext(Dispatchers.IO) {
                            runCatching { Core.call("secret_copy", JSONObject().put("kind", "recovery_key")) }.isSuccess
                        }
                        error = if (copied) null else app.getString(R.string.recovery_copy_failed)
                    }
                }) { Text(stringResource(R.string.copy)) }
                Busy(busy, stringResource(R.string.saved), "recovery_saved") {
                    app.accountPrefs.edit().remove(PREF_RECOVERY_UNSAVED).apply()
                    recoveryKey = null
                    step = "done"
                }
            }
        }
    }

    caCandidate?.let { candidate ->
        val cert = candidate.optJSONObject("cert") ?: JSONObject()
        AlertDialog(
            onDismissRequest = { caCandidate = null },
            title = { Text(stringResource(R.string.trust_add_confirm)) },
            text = { CertDetails(cert) },
            confirmButton = {
                TextButton(onClick = {
                    caCandidate = null
                    trust(JSONObject().put("kind", "ca").put("der", candidate.optString("der")))
                }) { Text(stringResource(R.string.trust_add)) }
            },
            dismissButton = { TextButton(onClick = { caCandidate = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    if (changed) {
        AlertDialog(
            onDismissRequest = { changed = false },
            title = { Text(stringResource(R.string.account_changed)) },
            text = {
                Text(
                    "The password or the email of this account was changed on another device. " +
                        stringResource(R.string.sign_in_current),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    changed = false
                    signIn(afterChange = true)
                }) { Text(stringResource(R.string.sign_in)) }
            },
            dismissButton = { TextButton(onClick = { changed = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    weaker?.let { found ->
        AlertDialog(
            onDismissRequest = { weaker = null },
            title = { Text(stringResource(R.string.weaker_kdf)) },
            text = {
                Text(
                    "The server offers weaker key derivation settings for this account than this phone holds. " +
                        stringResource(R.string.sign_in_check),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    weaker = null
                    signIn(found.optJSONObject("server"))
                }) { Text(stringResource(R.string.sign_in_anyway), color = Tokens.danger) }
            },
            dismissButton = { TextButton(onClick = { weaker = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

/**
 * A changed pinned certificate of a bound phone (UI spec 11.2, the
 * desktop's 12.2): the pinned and the new fingerprints; "Trust the new
 * certificate", "Use the system's trust" when the system trusts it, or
 * Cancel (sync stays stopped).
 */
@Composable
fun PinChangedDialog(origin: String, onDone: (String?) -> Unit) {
    val app = androidx.compose.ui.platform.LocalContext.current
    var problem by remember { mutableStateOf<JSONObject?>(null) }
    var busy by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(origin) {
        val check = withContext(Dispatchers.IO) {
            try {
                Core.obj("sync_server_check", JSONObject().put("origin", origin))
            } catch (failed: Exception) {
                null
            }
        }
        busy = false
        when {
            check == null -> onDone(app.getString(R.string.network_no_answer))
            check.optString("kind") == "ready" -> onDone(null)
            else -> problem = check.optJSONObject("problem")
        }
    }
    fun choose(choice: JSONObject) {
        busy = true
        scope.launch {
            val check = withContext(Dispatchers.IO) {
                try {
                    Core.obj("sync_server_trust_verified", JSONObject().put("origin", origin).put("choice", choice))
                } catch (failed: CoreException) {
                    error = syncErrorText(app, failed)
                    null
                } catch (failed: Exception) {
                    error = failed.message
                    null
                }
            }
            busy = false
            if (check?.optString("kind") == "ready") onDone(null) else if (check != null) {
                problem = check.optJSONObject("problem")
                error = app.getString(R.string.trust_refused)
            }
        }
    }
    val current = problem ?: return
    val cert = current.optJSONObject("cert")
    AlertDialog(
        onDismissRequest = {},
        title = { Text(if (current.optString("kind") == "pin_changed") stringResource(R.string.server_certificate_changed) else stringResource(R.string.server_certificate)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(origin, color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                if (current.optString("kind") == "pin_changed") {
                    Text(stringResource(R.string.sync_certificate_warning))
                    Text(stringResource(R.string.trust_previous), color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                    Text(current.optString("pinned"), style = MaterialTheme.typography.bodySmall)
                    Text(stringResource(R.string.shown_now), color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                }
                cert?.let { CertDetails(it) }
                error?.let { Text(it, color = Tokens.danger) }
            }
        },
        confirmButton = {
            Column(horizontalAlignment = Alignment.End) {
                if (current.optString("kind") in setOf("pin_changed", "unknown_issuer") && cert != null) {
                    TextButton(enabled = !busy, onClick = {
                        choose(JSONObject().put("kind", "pin").put("sha256", cert.optString("sha256")))
                    }) { Text(stringResource(R.string.trust_new)) }
                }
                if (current.optBoolean("system_trusts")) {
                    TextButton(enabled = !busy, onClick = { choose(JSONObject().put("kind", "system")) }) { Text(stringResource(R.string.trust_system)) }
                }
                TextButton(enabled = !busy, onClick = { onDone(app.getString(R.string.sync_paused)) }) { Text(stringResource(R.string.cancel)) }
            }
        },
    )
}

/** Account and sync once connected (UI spec 11.2). */
@Composable
fun AccountScreen(app: App, activity: MainActivity, onClose: () -> Unit) {
    var refresh by remember { mutableStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var signingOut by remember { mutableStateOf(false) }
    var wizard by remember { mutableStateOf(false) }
    var pinCheck by remember { mutableStateOf<String?>(null) }
    var showingRecovery by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val changes by app.changes.collectAsState()
    val status by produceState<JSONObject?>(null, refresh, changes) {
        value = withContext(Dispatchers.IO) { runCatching { Core.obj("sync_status") }.getOrNull() }
    }
    val devices by produceState(listOf<JSONObject>(), refresh) {
        value = withContext(Dispatchers.IO) {
            runCatching {
                val list = Core.array("sync_devices")
                (0 until list.length()).map { list.getJSONObject(it) }
            }.getOrDefault(emptyList())
        }
    }
    if (wizard) {
        SyncWizard(app, activity, WizardMode.SignIn, onClose = { wizard = false }, onDone = { wizard = false; refresh += 1 })
        return
    }
    val current = status
    WizardFrame(stringResource(R.string.account_sync), onBack = onClose) {
        if (current == null) {
            CircularProgressIndicator()
            return@WizardFrame
        }
        if (!current.optBoolean("bound")) {
            Text(stringResource(R.string.sync_intro), color = Tokens.textSecondary)
            Busy(false, stringResource(R.string.sign_in_register), "account_connect") { wizard = true }
            return@WizardFrame
        }
        @Composable
        fun row(label: String, value: String, tag: String) {
            Column(Modifier.fillMaxWidth().padding(vertical = 4.dp).testTag(tag)) {
                Text(label, color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
                Text(value)
            }
        }
        row(stringResource(R.string.server), current.text("server_url") ?: "", "account_server")
        row(stringResource(R.string.account), current.text("email") ?: "", "account_email")
        row(
            stringResource(R.string.last_sync),
            (current.text("last_sync_at")?.take(19)?.replace('T', ' ') ?: stringResource(R.string.not_yet)) +
                (current.text("last_error")?.let { " · $it" } ?: ""),
            "account_last_sync",
        )
        if (current.text("last_error")?.contains("certificate") == true) {
            Busy(false, stringResource(R.string.check_certificate), "account_check_certificate") {
                pinCheck = current.text("server_url")
            }
        }
        if (!current.optBoolean("signed_in")) {
            Text(stringResource(R.string.sign_in_needed), color = Tokens.danger)
            Busy(false, stringResource(R.string.sign_in_again), "account_sign_in_again") { wizard = true }
        }
        val stopped = listOfNotNull(
            "the server rolled back".takeIf { current.optBoolean("newer_epoch") },
            "the recovery key does not match".takeIf { current.optBoolean("recovery_mismatch") },
        )
        if (stopped.isNotEmpty()) {
            Text(stringResource(R.string.sync_stopped_hint, stopped.joinToString()), color = Tokens.danger)
        }
        if (current.optInt("conflicts") > 0) {
            Text("${current.optInt("conflicts")} records changed on two devices at once: both versions are kept; resolve them on the desktop.", color = Tokens.textSecondary)
        }
        if (current.optInt("duplicates") > 0) {
            Text("${current.optInt("duplicates")} possible duplicates: look at them on the desktop.", color = Tokens.textSecondary)
        }
        message?.let { Text(it, color = Tokens.textSecondary, modifier = Modifier.testTag("account_message")) }
        Busy(busy, stringResource(R.string.sync_now), "account_sync_now") {
            busy = true
            scope.launch {
                message = withContext(Dispatchers.IO) {
                    try {
                        val report = Core.obj("sync_now")
                        "Synced: ${report.optInt("pulled")} in, ${report.optInt("pushed")} out."
                    } catch (failed: CoreException) {
                        // A changed pinned certificate: its dialog (UI 12.2).
                        if (reasonOf(failed) == "certificate_changed") pinCheck = current.text("server_url")
                        syncErrorText(app, failed)
                    } catch (failed: Exception) {
                        failed.message
                    }
                }
                busy = false
                refresh += 1
            }
        }
        Text(stringResource(R.string.devices), style = MaterialTheme.typography.titleMedium)
        for (device in devices) {
            Column(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
                Text(
                    (if (device.optBoolean("current")) stringResource(R.string.this_phone) else "Device " + device.optString("device_id").take(8)) +
                        (if (device.optBoolean("revoked")) " (revoked)" else ""),
                )
                Text(stringResource(R.string.device_activity, device.optString("last_seen_at").take(16).replace('T', ' ')), color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall)
            }
            HorizontalDivider(color = Tokens.border.copy(alpha = 0.4f))
        }
        if (app.accountPrefs.getString(PREF_RECOVERY_UNSAVED, null) == accountOf(current)) {
            Text(
                stringResource(R.string.recovery_needed),
                color = Tokens.danger,
            )
            Busy(false, stringResource(R.string.show_recovery), "account_recovery_show") { showingRecovery = true }
        }
        Text(
            stringResource(R.string.change_settings_desktop),
            color = Tokens.textSecondary, style = MaterialTheme.typography.bodySmall,
        )
        TextButton(onClick = { signingOut = true }, modifier = Modifier.testTag("account_sign_out")) {
            Text(stringResource(R.string.sign_out), color = Tokens.danger)
        }
    }
    if (showingRecovery) {
        RecoveryKeyDialog(app) {
            showingRecovery = false
            refresh += 1
        }
    }
    pinCheck?.let { origin ->
        PinChangedDialog(origin) { result ->
            pinCheck = null
            message = result ?: app.getString(R.string.sync_resumed)
            refresh += 1
        }
    }
    if (signingOut) {
        var deleteLocal by remember { mutableStateOf(false) }
        AlertDialog(
            onDismissRequest = { signingOut = false },
            title = { Text(stringResource(R.string.sign_out_confirm)) },
            text = {
                Column {
                    Text(stringResource(R.string.sign_out_subtitle))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = deleteLocal, onCheckedChange = { deleteLocal = it })
                        Text(stringResource(R.string.delete_local))
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    signingOut = false
                    scope.launch {
                        withContext(Dispatchers.IO) {
                            try {
                                Core.call("sync_sign_out", JSONObject().put("delete_local", deleteLocal))
                                app.accountPrefs.edit().remove(PREF_RECOVERY_UNSAVED).apply()
                            } catch (failed: CoreException) {
                                message = syncErrorText(app, failed)
                            }
                            app.refreshLock()
                        }
                        refresh += 1
                    }
                }) { Text(stringResource(R.string.sign_out), color = Tokens.danger) }
            },
            dismissButton = { TextButton(onClick = { signingOut = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

/** The quiet zone around a QR code, in modules: what scanners need. */
private const val QR_QUIET = 4

/**
 * The TOTP QR code (UI spec 11.1) from the core's modules: dark on white
 * whatever the theme, with its quiet zone, as on the desktop. Whole pixels
 * a module, so no seams show between them.
 */
@Composable
private fun QrCode(qr: JSONObject) {
    val width = qr.optInt("width")
    val dark = qr.optString("dark")
    if (width <= 0 || dark.length != width * width) return
    val side = width + 2 * QR_QUIET
    Canvas(Modifier.size(240.dp).testTag("totp_qr")) {
        val module = kotlin.math.floor(size.minDimension / side)
        if (module < 1f) return@Canvas
        val start = (size.minDimension - module * side) / 2
        drawRect(Color.White, Offset(start, start), Size(module * side, module * side))
        for (row in 0 until width) {
            for (column in 0 until width) {
                if (dark[row * width + column] != '1') continue
                drawRect(
                    Color.Black,
                    Offset(start + (column + QR_QUIET) * module, start + (row + QR_QUIET) * module),
                    Size(module, module),
                )
            }
        }
    }
}

/**
 * The account (its server and email) registered on this phone whose
 * recovery key is not confirmed as saved yet; cleared by "I saved it",
 * Sign out and a new vault (reviews of run 14).
 */
const val PREF_RECOVERY_UNSAVED = "recovery_unsaved"

/** An account as [PREF_RECOVERY_UNSAVED] keeps it. */
private fun accountOf(status: JSONObject): String = "${status.text("server_url")}\n${status.text("email")}"

/** The window shows no secret in Recents or screenshots while [secret] is on screen. */
@Composable
fun SecureWhile(activity: MainActivity, secret: Boolean) {
    DisposableEffect(secret) {
        if (secret) activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        onDispose { if (secret) activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
    }
}

/**
 * The recovery key again, for an account registered on this phone whose key
 * was not confirmed as saved (a lock during the wizard wipes the core's
 * grant) [decision]: the master password, then the key with Copy and
 * "I saved it". Showing it again any other time is the desktop's (UI spec
 * 11.2).
 */
@Composable
private fun RecoveryKeyDialog(app: App, onClose: () -> Unit) {
    var password by remember { mutableStateOf("") }
    var key by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val shown = key
    AlertDialog(
        onDismissRequest = onClose,
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        title = { Text(stringResource(R.string.your_recovery)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (shown == null) {
                    Text(stringResource(R.string.show_password), color = Tokens.textSecondary)
                    PasswordField(password, { password = it; error = null }, stringResource(R.string.master_password), "recovery_show_password")
                } else {
                    Text(
                        stringResource(R.string.recovery_secure),
                        color = Tokens.textSecondary,
                    )
                    Text(shown, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.testTag("recovery_key"))
                    TextButton(onClick = {
                        scope.launch {
                            val copied = withContext(Dispatchers.IO) {
                                runCatching { Core.call("secret_copy", JSONObject().put("kind", "recovery_key")) }.isSuccess
                            }
                            error = if (copied) null else app.getString(R.string.recovery_copy_failed)
                        }
                    }) { Text(stringResource(R.string.copy)) }
                }
                error?.let { Text(it, color = Tokens.danger) }
            }
        },
        confirmButton = {
            if (shown == null) {
                TextButton(enabled = password.isNotEmpty() && !busy, onClick = {
                    busy = true
                    scope.launch {
                        val typed = password.toCharArray()
                        val again = typed.copyOf()
                        password = ""
                        try {
                            val result = withContext(Dispatchers.IO) {
                                // The unlock's attempt limit first (D29): the
                                // show itself does not count attempts.
                                Core.withPassword("password_check", "password", typed)
                                Core.withPassword("recovery_key_show", "password", again) as JSONObject
                            }
                            key = result.optString("recovery_key")
                        } catch (failed: CoreException) {
                            error = if (failed.code == "invalid_password") app.getString(R.string.wrong_master) else (failed.message ?: failed.code)
                        } catch (failed: Exception) {
                            error = failed.message
                        } finally {
                            typed.fill('\u0000')
                            again.fill('\u0000')
                        }
                        busy = false
                    }
                }, modifier = Modifier.testTag("recovery_show")) { Text(stringResource(R.string.show)) }
            } else {
                TextButton(onClick = {
                    app.accountPrefs.edit().remove(PREF_RECOVERY_UNSAVED).apply()
                    key = null
                    onClose()
                }, modifier = Modifier.testTag("recovery_saved")) { Text(stringResource(R.string.saved)) }
            }
        },
        dismissButton = {
            TextButton(onClick = {
                key = null
                onClose()
            }) { Text(stringResource(R.string.cancel)) }
        },
    )
}

