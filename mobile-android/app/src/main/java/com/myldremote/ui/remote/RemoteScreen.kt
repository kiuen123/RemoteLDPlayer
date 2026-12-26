package com.myldremote.ui.remote

import android.content.pm.ActivityInfo
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.myldremote.R
import com.myldremote.data.HostApi
import com.myldremote.data.PreferencesStore
import com.myldremote.data.SocketConnectionState
import com.myldremote.domain.ConnectRefusal
import com.myldremote.domain.Instance
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrIconButton
import com.myldremote.ui.theme.LdrMessage
import com.myldremote.ui.theme.PanelShape
import com.myldremote.ui.theme.SystemBarIcons
import com.myldremote.ui.theme.isWideWindow
import kotlinx.coroutines.delay

private val KEYS_WIDTH = 64.dp
private val PANEL_WIDTH = 300.dp
private const val MESSAGE_MS = 5_000L

@Composable
fun RemoteScreen(
    hostApi: HostApi,
    prefs: PreferencesStore,
    instance: Instance,
    canOperate: Boolean,
    onBack: () -> Unit,
    onSessionExpired: () -> Unit,
) {
    val resources = LocalResources.current
    val scope = rememberCoroutineScope()
    val session = remember(instance.id) { RemoteSession(hostApi, prefs, instance, resources, scope) }
    val connection by session.client.connectionState.collectAsState()
    var fullscreen by remember { mutableStateOf(false) }

    ConnectWhileVisible(session)
    LaunchedEffect(session, connection) {
        if (connection !is SocketConnectionState.Connected) session.onDisconnected()
        if (connection == SocketConnectionState.Refused(ConnectRefusal.SESSION_EXPIRED)) onSessionExpired()
    }
    if (session.macros.sessionExpired) LaunchedEffect(Unit) { onSessionExpired() }
    if (canOperate) LaunchedEffect(session) { session.macros.load() }
    val lifecycleOwner = LocalLifecycleOwner.current
    LaunchedEffect(session, lifecycleOwner) {
        lifecycleOwner.repeatOnLifecycle(Lifecycle.State.STARTED) { session.measureFps() }
    }
    if (session.macroRunning) {
        LaunchedEffect(session, lifecycleOwner) {
            lifecycleOwner.repeatOnLifecycle(Lifecycle.State.STARTED) { session.macros.followLaps() }
        }
    }
    LaunchedEffect(session) { session.handleEvents() }

    SystemBarIcons()
    if (fullscreen) {
        FullscreenWindow(landscapePicture = session.videoWidth >= session.videoHeight)
        BackHandler { fullscreen = false }
    }

    val sideBySide = isWideWindow()
    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(if (fullscreen) LdrColors.screen else LdrColors.n2)
            .then(
                if (fullscreen) {
                    Modifier
                } else {
                    Modifier
                        .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                        .imePadding()
                },
            ),
    ) {
        val pictureHeight = minOf(maxWidth * session.videoHeight / session.videoWidth, maxHeight * 0.6f)
        // One place for the picture in every layout: a new surface would start black.
        RemotePicture(
            session = session,
            connection = connection,
            name = instance.name,
            canOperate = canOperate,
            modifier = when {
                fullscreen -> Modifier.fillMaxSize()
                sideBySide -> Modifier.fillMaxHeight().width(maxWidth - KEYS_WIDTH - PANEL_WIDTH)
                else -> Modifier.fillMaxWidth().height(pictureHeight)
            },
        )
        val connected = connection is SocketConnectionState.Connected
        val keys: @Composable (Boolean, Modifier) -> Unit = { vertical, modifier ->
            RemoteKeys(session, canOperate, connected, vertical, onFullscreen = { fullscreen = true }, modifier)
        }
        val panel: @Composable (Modifier) -> Unit = { modifier ->
            RemotePanel(session, instance, canOperate, connected, onBack, modifier)
        }
        when {
            fullscreen -> {
                FullscreenMessage(session, Modifier.align(Alignment.TopCenter))
                LdrIconButton(
                    icon = R.drawable.ic_minimize,
                    label = stringResource(R.string.fullscreen_off),
                    onClick = { fullscreen = false },
                    modifier = Modifier.align(Alignment.TopEnd).padding(8.dp),
                )
            }
            sideBySide -> Row(Modifier.align(Alignment.TopEnd).fillMaxHeight()) {
                keys(true, Modifier.width(KEYS_WIDTH).fillMaxHeight())
                panel(Modifier.width(PANEL_WIDTH).fillMaxHeight())
            }
            else -> Column(Modifier.fillMaxSize().padding(top = pictureHeight)) {
                keys(false, Modifier.fillMaxWidth())
                panel(Modifier.fillMaxWidth().weight(1f))
            }
        }
    }
}

/** Goes away after a while, because it covers the picture, unless it says why the picture stands still. */
@Composable
private fun FullscreenMessage(session: RemoteSession, modifier: Modifier) {
    val text = session.message ?: return
    var shown by remember(session.messageKey) { mutableStateOf(true) }
    if (!session.messageLasts) {
        LaunchedEffect(session.messageKey) {
            delay(MESSAGE_MS)
            shown = false
        }
    }
    if (!shown) return
    LdrMessage(
        text = text,
        modifier = modifier
            // Leaves the corner to the way back.
            .padding(horizontal = 72.dp, vertical = 8.dp)
            .background(LdrColors.n1, PanelShape)
            .padding(horizontal = 16.dp, vertical = 10.dp),
    )
}

/** Closes the connection in the background and opens it again when the screen is visible. */
@Composable
private fun ConnectWhileVisible(session: RemoteSession) {
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner, session) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> session.client.start()
                Lifecycle.Event.ON_STOP -> {
                    session.client.stop()
                    session.onDisconnected()
                }
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        if (lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) {
            session.client.start()
        }
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            session.release()
        }
    }
}

/** While shown, the system bars are hidden and the phone is turned the way the picture is. */
@Composable
private fun FullscreenWindow(landscapePicture: Boolean) {
    val activity = LocalActivity.current ?: return
    DisposableEffect(activity) {
        val bars = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { bars.show(WindowInsetsCompat.Type.systemBars()) }
    }
    DisposableEffect(activity, landscapePicture) {
        activity.requestedOrientation = if (landscapePicture) {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        } else {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        }
        onDispose { activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED }
    }
}
