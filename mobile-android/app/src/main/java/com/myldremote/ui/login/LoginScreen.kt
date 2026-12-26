package com.myldremote.ui.login

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.myldremote.R
import com.myldremote.data.HostApi
import com.myldremote.data.PreferencesStore
import com.myldremote.domain.ApiException
import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.User
import com.myldremote.ui.errorText
import com.myldremote.ui.theme.ButtonLook
import com.myldremote.ui.theme.LdrButton
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrField
import com.myldremote.ui.theme.LdrMessage
import com.myldremote.ui.theme.LdrType
import com.myldremote.ui.theme.PanelShape
import com.myldremote.ui.theme.SystemBarIcons
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch

private const val TOTP_DIGITS = 6

@Composable
fun LoginScreen(
    hostApi: HostApi,
    prefs: PreferencesStore,
    initialNotice: String?,
    onLoginSuccess: (User) -> Unit,
) {
    var hostUrl by remember { mutableStateOf(prefs.hostUrl) }
    var username by remember { mutableStateOf(prefs.lastUsername) }
    var password by remember { mutableStateOf("") }
    var totp by remember { mutableStateOf("") }
    var needsTotp by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf(initialNotice) }

    val scope = rememberCoroutineScope()
    val resources = LocalResources.current
    val totpFocus = remember { FocusRequester() }

    fun submit() {
        if (busy) return
        val host = hostUrl.trim().trimEnd('/')
        val user = username.trim()
        val problem = when {
            host.isEmpty() || user.isEmpty() || password.isEmpty() -> R.string.error_fields_required
            !hostApi.isValidHostUrl(host) -> R.string.error_host_invalid
            needsTotp && totp.length != TOTP_DIGITS -> R.string.error_totp_digits
            else -> null
        }
        if (problem != null) {
            message = resources.getString(problem)
            return
        }
        hostApi.forgetSessionUnlessSameHost(host)
        prefs.hostUrl = host
        prefs.lastUsername = user
        message = null
        busy = true
        scope.launch {
            try {
                val response = hostApi.login(user, password, totp)
                password = ""
                onLoginSuccess(response.user)
            } catch (e: Exception) {
                currentCoroutineContext().ensureActive()
                val code = (e as? ApiException.HttpError)?.code
                when {
                    code == ErrorCodes.TOTP_REQUIRED -> needsTotp = true
                    code != ErrorCodes.UNAUTHORIZED -> message = resources.errorText(e)
                    needsTotp -> message = resources.getString(R.string.error_wrong_code)
                    else -> message = resources.getString(R.string.error_wrong_password)
                }
            } finally {
                busy = false
            }
        }
    }

    // Once the field is there and can take the focus again.
    LaunchedEffect(needsTotp, busy) {
        if (needsTotp && !busy) totpFocus.requestFocus()
    }

    CenteredPanel {
        Column {
            Text(stringResource(R.string.app_name), style = LdrType.Hero, color = LdrColors.n3)
            Text(stringResource(R.string.login_intro), style = LdrType.Body, color = LdrColors.n3)
        }
        LdrField(
            label = stringResource(R.string.label_host_url),
            hint = stringResource(R.string.hint_host_url),
            value = hostUrl,
            onValueChange = { hostUrl = it },
            enabled = !busy,
            keyboardOptions = plainText(KeyboardType.Uri),
        )
        LdrField(
            label = stringResource(R.string.label_username),
            value = username,
            onValueChange = { username = it },
            enabled = !busy,
            autofill = ContentType.Username,
            keyboardOptions = plainText(KeyboardType.Text),
        )
        LdrField(
            label = stringResource(R.string.label_password),
            value = password,
            onValueChange = { password = it },
            enabled = !busy,
            secret = true,
            autofill = ContentType.Password,
            keyboardOptions = plainText(KeyboardType.Password, if (needsTotp) ImeAction.Next else ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { submit() }),
        )
        if (needsTotp) {
            LdrField(
                label = stringResource(R.string.label_totp),
                hint = stringResource(R.string.hint_totp),
                value = totp,
                onValueChange = { text -> totp = text.filter { it in '0'..'9' }.take(TOTP_DIGITS) },
                enabled = !busy,
                autofill = ContentType.SmsOtpCode,
                keyboardOptions = plainText(KeyboardType.Number, ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { submit() }),
                fieldModifier = Modifier.focusRequester(totpFocus),
            )
        }
        message?.let { LdrMessage(it) }
        LdrButton(
            text = stringResource(if (busy) R.string.action_logging_in else R.string.action_login),
            onClick = ::submit,
            look = ButtonLook.PRIMARY,
            enabled = !busy,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

private fun plainText(type: KeyboardType, action: ImeAction = ImeAction.Next) = KeyboardOptions(
    capitalization = KeyboardCapitalization.None,
    autoCorrectEnabled = false,
    keyboardType = type,
    imeAction = action,
)

/** One panel in the middle of the page, for screens without a list or a picture. */
@Composable
fun CenteredPanel(content: @Composable ColumnScope.() -> Unit) {
    SystemBarIcons()
    Box(
        modifier = Modifier.fillMaxSize().background(LdrColors.n2).safeDrawingPadding(),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
            Column(
                modifier = Modifier
                    .widthIn(max = 380.dp)
                    .fillMaxWidth()
                    .background(LdrColors.n1, PanelShape)
                    .padding(24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
                content = content,
            )
        }
    }
}
