package com.myldremote.ui.remote

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.myldremote.R
import com.myldremote.data.SocketConnectionState
import com.myldremote.domain.ConnectRefusal
import com.myldremote.domain.RemoteActions
import com.myldremote.media.RemoteSurfaceView
import com.myldremote.ui.theme.ButtonLook
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrIconButton
import com.myldremote.ui.theme.LdrType

@Composable
fun RemotePicture(
    session: RemoteSession,
    connection: SocketConnectionState,
    name: String,
    canOperate: Boolean,
    modifier: Modifier,
) {
    val connected = connection is SocketConnectionState.Connected
    val label = stringResource(R.string.screen_of, name)
    Box(modifier.background(LdrColors.screen)) {
        RemoteSurfaceView(
            videoWidth = session.videoWidth,
            videoHeight = session.videoHeight,
            // The server gives the lease with the first touch.
            canTouch = canOperate && connected,
            mapper = session.touchMapper,
            onSurfaceAvailable = { session.decoder.attachSurface(it) },
            onSurfaceDestroyed = { session.decoder.detachSurface(it) },
            onTouchMessages = { session.sendTouches(it) },
            modifier = Modifier.fillMaxSize().semantics { contentDescription = label },
        )
        if (!connected || !session.hasPicture) {
            Column(
                modifier = Modifier.fillMaxSize().background(LdrColors.screen).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                val refusal = (connection as? SocketConnectionState.Refused)?.reason
                val text = when (connection) {
                    is SocketConnectionState.Refused -> when (connection.reason) {
                        ConnectRefusal.SESSION_EXPIRED -> R.string.code_unauthorized
                        ConnectRefusal.FORBIDDEN -> R.string.code_forbidden
                        ConnectRefusal.NOT_FOUND -> R.string.code_not_found
                        ConnectRefusal.PROTOCOL_VERSION -> R.string.code_protocol_version
                    }
                    is SocketConnectionState.Reconnecting -> R.string.conn_retrying
                    SocketConnectionState.Connected -> R.string.conn_waiting
                    SocketConnectionState.Connecting, SocketConnectionState.Disconnected -> R.string.conn_connecting
                }
                Text(stringResource(text), style = LdrType.Body, color = LdrColors.screenInk, textAlign = TextAlign.Center)
                // Another try with the same version of the app would end the same way.
                if (refusal != null && refusal != ConnectRefusal.PROTOCOL_VERSION) {
                    LdrIconButton(
                        icon = R.drawable.ic_refresh_cw,
                        label = stringResource(R.string.action_reconnect),
                        onClick = session::reconnect,
                        look = ButtonLook.PRIMARY,
                    )
                }
            }
        }
    }
}

private val ACTIONS = listOf(
    Triple(RemoteActions.BACK, R.string.key_back, R.drawable.ic_undo_2),
    Triple(RemoteActions.HOME, R.string.key_home, R.drawable.ic_house),
    Triple(RemoteActions.RECENT, R.string.key_recent, R.drawable.ic_layers),
    Triple(RemoteActions.VOLUME_UP, R.string.key_volume_up, R.drawable.ic_volume_2),
    Triple(RemoteActions.VOLUME_DOWN, R.string.key_volume_down, R.drawable.ic_volume_1),
    Triple(RemoteActions.SHAKE, R.string.key_shake, R.drawable.ic_vibrate),
)

/** The keys of the virtual machine, below the picture or, in landscape, beside it. */
@Composable
fun RemoteKeys(
    session: RemoteSession,
    canOperate: Boolean,
    connected: Boolean,
    vertical: Boolean,
    onFullscreen: () -> Unit,
    modifier: Modifier,
) {
    val buttons: @Composable () -> Unit = {
        if (canOperate) {
            for ((action, text, icon) in ACTIONS) {
                val label = stringResource(text)
                LdrIconButton(icon, label, { session.action(action, label) }, look = ButtonLook.KEY, enabled = connected)
            }
        }
        LdrIconButton(R.drawable.ic_maximize, stringResource(R.string.fullscreen_on), onFullscreen, look = ButtonLook.KEY)
    }
    if (vertical) {
        Column(
            modifier = modifier
                .windowInsetsPadding(WindowInsets.navigationBars.only(WindowInsetsSides.Bottom))
                .verticalScroll(rememberScrollState())
                .padding(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) { buttons() }
    } else {
        // Seven keys do not fit into one row on the smallest phones.
        FlowRow(
            modifier = modifier.padding(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = if (canOperate) Arrangement.SpaceBetween else Arrangement.spacedBy(12.dp),
        ) {
            buttons()
            // Alone in the row, the button has room for its name.
            if (!canOperate) Text(stringResource(R.string.fullscreen_on), style = LdrType.Body, color = LdrColors.n3)
        }
    }
}
