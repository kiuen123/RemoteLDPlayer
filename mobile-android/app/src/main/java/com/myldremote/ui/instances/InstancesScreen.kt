package com.myldremote.ui.instances

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.myldremote.R
import com.myldremote.data.HostApi
import com.myldremote.domain.ApiException
import com.myldremote.domain.Instance
import com.myldremote.domain.InstanceFilter
import com.myldremote.domain.Metrics
import com.myldremote.domain.User
import com.myldremote.domain.isRunning
import com.myldremote.domain.runningFirst
import com.myldremote.ui.errorText
import com.myldremote.ui.hostIsOff
import com.myldremote.ui.theme.ButtonLook
import com.myldremote.ui.theme.ControlShape
import com.myldremote.ui.theme.ControlSize
import com.myldremote.ui.theme.LdrButton
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrMessage
import com.myldremote.ui.theme.LdrType
import com.myldremote.ui.theme.PanelShape
import com.myldremote.ui.theme.SystemBarIcons
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val REFRESH_MS = 5_000L

private data class PendingConfirm(val instance: Instance, val action: InstanceAction)

@Composable
fun InstancesScreen(
    hostApi: HostApi,
    user: User,
    filter: InstanceFilter,
    onFilter: (InstanceFilter) -> Unit,
    onOpenRemote: (Instance) -> Unit,
    onCheckUpdate: () -> Unit,
    onSessionExpired: () -> Unit,
    onLoggedOut: () -> Unit,
) {
    /** Null until the host has answered once. */
    var instances by remember { mutableStateOf<List<Instance>?>(null) }
    var thumbnails by remember { mutableStateOf<Map<String, Bitmap>>(emptyMap()) }
    var metrics by remember { mutableStateOf<Metrics?>(null) }
    var hostOff by remember { mutableStateOf(false) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var commandError by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf<Set<String>>(emptySet()) }
    var pendingConfirm by remember { mutableStateOf<PendingConfirm?>(null) }

    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val resources = LocalResources.current

    /** Null when it failed, which only leaves the old picture or number out. Throws when the host is off. */
    suspend fun <T> optional(request: suspend () -> T): T? = try {
        request()
    } catch (e: Exception) {
        currentCoroutineContext().ensureActive()
        if (hostIsOff(e)) throw e
        null
    }

    suspend fun refreshThumbnails(running: List<Instance>) {
        val ids = running.map { it.id }.toSet()
        thumbnails = thumbnails.filterKeys { it in ids }
        for (id in ids) {
            val bytes = optional { hostApi.fetchThumbnail(id) } ?: continue
            val picture = withContext(Dispatchers.Default) {
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
            } ?: continue
            thumbnails = thumbnails + (id to picture)
        }
    }

    suspend fun refreshOnce() {
        try {
            val list = hostApi.listInstances().runningFirst()
            instances = list
            hostOff = false
            loadError = null
            try {
                metrics = optional { hostApi.metrics() }
                refreshThumbnails(list.filter { it.isRunning })
            } catch (e: Exception) {
                currentCoroutineContext().ensureActive()
                // Every further request would wait for its own timeout. The next refresh tells whether the host is off.
                if (!hostIsOff(e)) throw e
            }
        } catch (_: ApiException.SessionExpired) {
            onSessionExpired()
        } catch (e: Exception) {
            // Leaving the screen cancels the request, which is not an error to show.
            currentCoroutineContext().ensureActive()
            hostOff = hostIsOff(e)
            metrics = null
            loadError = if (hostOff) {
                resources.getString(R.string.list_host_off)
            } else {
                resources.getString(R.string.list_not_updated, resources.errorText(e))
            }
        }
    }

    fun run(instance: Instance, action: InstanceAction) {
        commandError = null
        busy = busy + instance.id
        scope.launch {
            try {
                when (action) {
                    InstanceAction.LAUNCH -> hostApi.launchInstance(instance.id)
                    InstanceAction.REBOOT -> hostApi.rebootInstance(instance.id)
                    InstanceAction.QUIT -> hostApi.quitInstance(instance.id)
                    InstanceAction.STOP_MACRO -> hostApi.stopMacro(instance.id)
                    InstanceAction.VIEW -> Unit
                }
            } catch (_: ApiException.SessionExpired) {
                onSessionExpired()
            } catch (e: Exception) {
                currentCoroutineContext().ensureActive()
                commandError = resources.getString(R.string.error_with_subject, instance.name, resources.errorText(e))
            }
            busy = busy - instance.id
            refreshOnce()
        }
    }

    // Refresh strictly while the screen is STARTED (visible).
    LaunchedEffect(lifecycleOwner) {
        lifecycleOwner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (isActive) {
                refreshOnce()
                delay(REFRESH_MS)
            }
        }
    }

    SystemBarIcons(bottomIsDark = true)
    Column(Modifier.fillMaxSize().background(LdrColors.n2)) {
        Column(
            modifier = Modifier
                .weight(1f)
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)),
        ) {
            FilterBar(instances.orEmpty(), filter, onFilter)
            for (message in listOfNotNull(commandError, loadError)) {
                LdrMessage(message, Modifier.padding(start = 12.dp, end = 12.dp, bottom = 8.dp))
            }
            val all = instances
            val shown = all.orEmpty().filter(filter.has)
            val note = when {
                all == null -> R.string.list_loading.takeIf { loadError == null }
                all.isEmpty() -> R.string.list_empty
                shown.isEmpty() -> R.string.list_no_match
                else -> null
            }
            if (note != null) {
                Text(stringResource(note), Modifier.padding(12.dp), style = LdrType.Body, color = LdrColors.n3)
            }
            LazyVerticalGrid(
                columns = GridCells.Adaptive(340.dp),
                modifier = Modifier.weight(1f),
                contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(shown, key = { it.id }) { item ->
                    InstanceCard(
                        instance = item,
                        thumbnail = thumbnails[item.id],
                        canOperate = user.canOperate,
                        hostOff = hostOff,
                        busy = item.id in busy,
                        onAction = { action ->
                            when (action) {
                                InstanceAction.VIEW -> onOpenRemote(item)
                                InstanceAction.REBOOT, InstanceAction.QUIT ->
                                    pendingConfirm = PendingConfirm(item, action)
                                else -> run(item, action)
                            }
                        },
                    )
                }
            }
        }
        BottomBar(
            user = user,
            metrics = metrics,
            onCheckUpdate = onCheckUpdate,
            onRefresh = { scope.launch { refreshOnce() } },
            onLogout = {
                scope.launch {
                    hostApi.logout()
                    onLoggedOut()
                }
            },
        )
    }

    pendingConfirm?.let { (instance, action) ->
        ConfirmDialog(
            instance = instance,
            action = action,
            onYes = {
                pendingConfirm = null
                run(instance, action)
            },
            onNo = { pendingConfirm = null },
        )
    }
}

@Composable
private fun FilterBar(instances: List<Instance>, chosen: InstanceFilter, onChoose: (InstanceFilter) -> Unit) {
    Row(
        modifier = Modifier
            .padding(12.dp)
            .fillMaxWidth()
            .height(IntrinsicSize.Min)
            .clip(ControlShape)
            .background(LdrColors.n1)
            .selectableGroup(),
    ) {
        for (filter in InstanceFilter.entries) {
            val on = filter == chosen
            val label = stringResource(
                when (filter) {
                    InstanceFilter.ALL -> R.string.filter_all
                    InstanceFilter.RUNNING -> R.string.state_running
                    InstanceFilter.OPENING -> R.string.filter_opening
                    InstanceFilter.STOPPED -> R.string.state_stopped
                    InstanceFilter.NOTIFIED -> R.string.filter_notified
                },
            )
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .heightIn(min = ControlSize)
                    .background(if (on) LdrColors.a3 else LdrColors.n1)
                    .selectable(
                        selected = on,
                        interactionSource = null,
                        indication = null,
                        role = Role.Tab,
                        onClick = { onChoose(filter) },
                    )
                    .padding(4.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = buildAnnotatedString {
                        append("$label ")
                        withStyle(SpanStyle(fontWeight = FontWeight.Bold)) {
                            append(instances.count(filter.has).toString())
                        }
                    },
                    style = LdrType.Micro,
                    color = if (on) LdrColors.n1 else LdrColors.n3,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

@Composable
private fun ConfirmDialog(instance: Instance, action: InstanceAction, onYes: () -> Unit, onNo: () -> Unit) {
    val quit = action == InstanceAction.QUIT
    Dialog(onDismissRequest = onNo) {
        Column(
            modifier = Modifier.background(LdrColors.n1, PanelShape).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(if (quit) R.string.confirm_quit_title else R.string.confirm_reboot_title, instance.name),
                style = LdrType.BodyBold,
                color = LdrColors.n3,
            )
            Text(stringResource(R.string.confirm_body), style = LdrType.Body, color = LdrColors.n3)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                LdrButton(stringResource(R.string.confirm_no), onNo)
                LdrButton(
                    text = stringResource(if (quit) R.string.confirm_quit_action else R.string.confirm_reboot_action),
                    onClick = onYes,
                    look = ButtonLook.PRIMARY,
                )
            }
        }
    }
}
