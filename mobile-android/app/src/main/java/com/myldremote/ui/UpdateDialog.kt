package com.myldremote.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import com.myldremote.R
import com.myldremote.domain.AppRelease
import com.myldremote.domain.plainNotes
import com.myldremote.ui.theme.ButtonLook
import com.myldremote.ui.theme.LdrButton
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrMessage
import com.myldremote.ui.theme.LdrType
import com.myldremote.ui.theme.PanelShape
import java.io.File

sealed interface UpdateDialogState {
    data object Checking : UpdateDialogState
    data object UpToDate : UpdateDialogState
    data class CheckFailed(val error: Exception) : UpdateDialogState
    data class Available(
        val release: AppRelease,
        val downloading: Boolean = false,
        val downloadedApk: File? = null,
        val needsInstallPermission: Boolean = false,
        val error: Exception? = null,
    ) : UpdateDialogState
}

@Composable
fun UpdateDialog(flow: UpdateFlow, currentVersion: String, onOpenInstallSettings: () -> Unit) {
    val state = flow.state ?: return
    val resources = LocalResources.current
    // A tap beside the dialog must not stop a download; its button does.
    Dialog(onDismissRequest = { if ((state as? UpdateDialogState.Available)?.downloading != true) flow.dismiss() }) {
        Column(
            modifier = Modifier
                .background(LdrColors.n1, PanelShape)
                .padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            when (state) {
                UpdateDialogState.Checking -> {
                    Title(stringResource(R.string.update_title))
                    Body(stringResource(R.string.update_checking))
                    LdrButton(stringResource(R.string.action_cancel), flow::dismiss)
                }

                UpdateDialogState.UpToDate -> {
                    Title(stringResource(R.string.update_title))
                    Body(stringResource(R.string.update_latest, currentVersion))
                    LdrButton(stringResource(R.string.action_close), flow::dismiss, look = ButtonLook.PRIMARY)
                }

                is UpdateDialogState.CheckFailed -> {
                    Title(stringResource(R.string.update_title))
                    LdrMessage(stringResource(R.string.update_check_failed, resources.updateErrorText(state.error)))
                    LdrButton(stringResource(R.string.action_close), flow::dismiss)
                }

                is UpdateDialogState.Available -> {
                    Title(stringResource(R.string.update_available_title, state.release.version))
                    // Only this part scrolls, so the buttons stay on a screen that lies on its side.
                    Column(
                        modifier = Modifier
                            .weight(1f, fill = false)
                            .heightIn(max = 280.dp)
                            .verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        state.error?.let {
                            LdrMessage(stringResource(R.string.update_download_failed, resources.updateErrorText(it)))
                        }
                        if (state.needsInstallPermission) Body(stringResource(R.string.update_permission_note))
                        Body(stringResource(R.string.update_available_body, currentVersion))
                        val notes = remember(state.release) { plainNotes(state.release.notes) }
                        if (notes.isNotEmpty()) Text(notes, style = LdrType.Micro, color = LdrColors.n3)
                        Text(stringResource(R.string.update_source_note), style = LdrType.Micro, color = LdrColors.n3)
                    }
                    if (state.downloading) {
                        val text = if (flow.progress >= 0) {
                            stringResource(R.string.update_downloading_percent, flow.progress)
                        } else {
                            stringResource(R.string.update_downloading)
                        }
                        Text(text, style = LdrType.BodyBold, color = LdrColors.a3)
                    }
                    Buttons(state, flow, onOpenInstallSettings)
                }
            }
        }
    }
}

@Composable
private fun Buttons(state: UpdateDialogState.Available, flow: UpdateFlow, onOpenInstallSettings: () -> Unit) {
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (state.downloading) {
            LdrButton(stringResource(R.string.action_cancel), flow::dismiss)
            return@FlowRow
        }
        LdrButton(stringResource(R.string.update_later), flow::dismiss)
        val apk = state.downloadedApk
        if (apk == null) {
            LdrButton(
                stringResource(R.string.update_download_install),
                { flow.download(state.release) },
                look = ButtonLook.PRIMARY,
            )
            return@FlowRow
        }
        if (state.needsInstallPermission) {
            LdrButton(stringResource(R.string.update_open_settings), onOpenInstallSettings, look = ButtonLook.PRIMARY)
        }
        LdrButton(
            stringResource(R.string.update_install_now),
            { flow.install(state.release, apk) },
            look = if (state.needsInstallPermission) ButtonLook.NORMAL else ButtonLook.PRIMARY,
        )
    }
}

@Composable
private fun Title(text: String) = Text(text, style = LdrType.Title, color = LdrColors.n3)

@Composable
private fun Body(text: String) = Text(text, style = LdrType.Body, color = LdrColors.n3)
