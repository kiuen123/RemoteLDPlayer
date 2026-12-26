package com.myldremote

import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import com.myldremote.domain.ApiException
import com.myldremote.domain.AppRelease
import com.myldremote.domain.Instance
import com.myldremote.domain.InstanceFilter
import com.myldremote.domain.User
import com.myldremote.ui.UpdateDialog
import com.myldremote.ui.UpdateDialogState
import com.myldremote.ui.errorText
import com.myldremote.ui.instances.InstancesScreen
import com.myldremote.ui.login.CenteredPanel
import com.myldremote.ui.login.LoginScreen
import com.myldremote.ui.remote.RemoteScreen
import com.myldremote.ui.theme.ButtonLook
import com.myldremote.ui.theme.LdrButton
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrMessage
import com.myldremote.ui.theme.LdrType
import com.myldremote.ui.theme.MyLDRemoteTheme
import com.myldremote.ui.theme.SystemBarIcons
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import java.io.File

private sealed interface AppRoute {
    data object Checking : AppRoute
    data class Unreachable(val reason: String) : AppRoute
    data class Login(val notice: String? = null) : AppRoute
    data class Instances(val user: User) : AppRoute
    data class Remote(val user: User, val instance: Instance) : AppRoute
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // Every screen draws behind the bars; SystemBarIcons sets the colour of their icons.
        val clear = SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = clear, navigationBarStyle = clear)
        super.onCreate(savedInstanceState)
        val app = application as MyLdRemoteApp
        setContent {
            MyLDRemoteTheme {
                MyLdRemoteRoot(app = app)
            }
        }
    }
}

@Composable
private fun MyLdRemoteRoot(app: MyLdRemoteApp) {
    var route by remember { mutableStateOf<AppRoute>(AppRoute.Checking) }
    var checkAttempt by remember { mutableIntStateOf(0) }
    // Kept here so that it is still chosen after a visit to a machine.
    var filter by remember { mutableStateOf(InstanceFilter.ALL) }
    var updateDialog by remember { mutableStateOf<UpdateDialogState?>(null) }
    val sessionExpiredMsg = stringResource(R.string.error_session_expired)
    val resources = LocalResources.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    fun installApk(apk: File) {
        if (!app.updater.canRequestInstall(context)) {
            val current = updateDialog as? UpdateDialogState.Available ?: return
            updateDialog = current.copy(needsInstallPermission = true, downloadedApk = apk)
            return
        }
        val current = updateDialog as? UpdateDialogState.Available
        if (current != null) {
            updateDialog = current.copy(needsInstallPermission = false, error = null)
        }
        try {
            context.startActivity(app.updater.createInstallIntent(context, apk))
        } catch (e: Exception) {
            if (current != null) {
                updateDialog = current.copy(
                    error = resources.getString(R.string.update_download_failed, e.message ?: resources.errorText(e)),
                )
            }
        }
    }

    fun checkUpdate(manual: Boolean) {
        if (manual) updateDialog = UpdateDialogState.Checking
        scope.launch {
            try {
                val release = app.updater.checkForUpdate(BuildConfig.VERSION_NAME)
                if (release != null) {
                    updateDialog = UpdateDialogState.Available(release, BuildConfig.VERSION_NAME)
                } else if (manual) {
                    updateDialog = UpdateDialogState.UpToDate(BuildConfig.VERSION_NAME)
                }
            } catch (e: Exception) {
                currentCoroutineContext().ensureActive()
                if (manual) {
                    updateDialog = UpdateDialogState.CheckFailed(e.message ?: resources.errorText(e))
                }
            }
        }
    }

    fun downloadAndInstall(release: AppRelease) {
        updateDialog = UpdateDialogState.Available(
            release = release,
            currentVersion = BuildConfig.VERSION_NAME,
            downloading = true,
            progress = 0,
        )
        scope.launch {
            try {
                val dir = File(context.cacheDir, "updates")
                val apk = app.updater.downloadAndVerify(release, dir) { percent ->
                    val current = updateDialog as? UpdateDialogState.Available ?: return@downloadAndVerify
                    updateDialog = current.copy(progress = percent)
                }
                updateDialog = UpdateDialogState.Available(
                    release = release,
                    currentVersion = BuildConfig.VERSION_NAME,
                    downloading = false,
                    progress = 100,
                    downloadedApk = apk,
                    needsInstallPermission = !app.updater.canRequestInstall(context),
                )
                installApk(apk)
            } catch (e: Exception) {
                currentCoroutineContext().ensureActive()
                updateDialog = UpdateDialogState.Available(
                    release = release,
                    currentVersion = BuildConfig.VERSION_NAME,
                    downloading = false,
                    error = resources.getString(
                        R.string.update_download_failed,
                        e.message ?: resources.errorText(e),
                    ),
                )
            }
        }
    }

    // Check GitHub Releases silently on start; errors are ignored until the user checks manually.
    LaunchedEffect(Unit) {
        checkUpdate(manual = false)
    }

    LaunchedEffect(checkAttempt) {
        val tokens = app.tokenStore.load()
        if (tokens == null || !app.hostApi.isValidHostUrl(app.prefs.hostUrl)) {
            route = AppRoute.Login()
            return@LaunchedEffect
        }
        route = try {
            val user = app.hostApi.me()
            AppRoute.Instances(user)
        } catch (_: ApiException.SessionExpired) {
            AppRoute.Login(notice = sessionExpiredMsg)
        } catch (e: Exception) {
            currentCoroutineContext().ensureActive()
            if (e is ApiException.HttpError && e.httpStatus == 401) {
                AppRoute.Login(notice = sessionExpiredMsg)
            } else {
                AppRoute.Unreachable(resources.errorText(e))
            }
        }
    }

    when (val current = route) {
        AppRoute.Checking -> {
            SystemBarIcons()
            Box(Modifier.fillMaxSize().background(LdrColors.n2), contentAlignment = Alignment.Center) {
                Text(stringResource(R.string.starting), style = LdrType.Body, color = LdrColors.n3)
            }
        }

        is AppRoute.Unreachable -> UnreachableScreen(
            hostUrl = app.prefs.hostUrl,
            reason = current.reason,
            onRetry = {
                route = AppRoute.Checking
                checkAttempt += 1
            },
            onOpenLogin = { route = AppRoute.Login() },
        )

        is AppRoute.Login -> LoginScreen(
            hostApi = app.hostApi,
            prefs = app.prefs,
            initialNotice = current.notice,
            onLoginSuccess = { user -> route = AppRoute.Instances(user) },
        )

        is AppRoute.Instances -> InstancesScreen(
            hostApi = app.hostApi,
            user = current.user,
            filter = filter,
            onFilter = { filter = it },
            onOpenRemote = { instance -> route = AppRoute.Remote(current.user, instance) },
            onCheckUpdate = { checkUpdate(manual = true) },
            onSessionExpired = { route = AppRoute.Login(notice = sessionExpiredMsg) },
            onLoggedOut = { route = AppRoute.Login() },
        )

        is AppRoute.Remote -> {
            BackHandler { route = AppRoute.Instances(current.user) }
            RemoteScreen(
                hostApi = app.hostApi,
                prefs = app.prefs,
                instance = current.instance,
                canOperate = current.user.canOperate,
                onBack = { route = AppRoute.Instances(current.user) },
                onSessionExpired = { route = AppRoute.Login(notice = sessionExpiredMsg) },
            )
        }
    }

    updateDialog?.let { state ->
        UpdateDialog(
            state = state,
            onDownloadAndInstall = ::downloadAndInstall,
            onInstallReady = ::installApk,
            onOpenInstallSettings = {
                context.startActivity(app.updater.createUnknownSourcesIntent(context))
            },
            onDismiss = { updateDialog = null },
        )
    }
}

/** The host did not answer at start; the saved session is kept. */
@Composable
private fun UnreachableScreen(
    hostUrl: String,
    reason: String,
    onRetry: () -> Unit,
    onOpenLogin: () -> Unit,
) = CenteredPanel {
    Text(stringResource(R.string.unreachable_title), style = LdrType.Title, color = LdrColors.n3)
    LdrMessage(reason)
    Text(stringResource(R.string.unreachable_body, hostUrl), style = LdrType.Body, color = LdrColors.n3)
    LdrButton(stringResource(R.string.action_retry), onRetry, Modifier.fillMaxWidth(), ButtonLook.PRIMARY)
    LdrButton(stringResource(R.string.action_open_login), onOpenLogin, Modifier.fillMaxWidth())
}
