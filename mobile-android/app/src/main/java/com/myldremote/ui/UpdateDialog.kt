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
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import com.myldremote.R
import com.myldremote.domain.AppRelease
import com.myldremote.ui.theme.ButtonLook
import com.myldremote.ui.theme.LdrButton
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrMessage
import com.myldremote.ui.theme.LdrType
import com.myldremote.ui.theme.PanelShape
import java.io.File

sealed interface UpdateDialogState {
    data object Checking : UpdateDialogState
    data class UpToDate(val currentVersion: String) : UpdateDialogState
    data class CheckFailed(val message: String) : UpdateDialogState
    data class Available(
        val release: AppRelease,
        val currentVersion: String,
        val downloading: Boolean = false,
        val progress: Int = -1,
        val downloadedApk: File? = null,
        val needsInstallPermission: Boolean = false,
        val error: String? = null,
    ) : UpdateDialogState
}

@Composable
fun UpdateDialog(
    state: UpdateDialogState,
    onDownloadAndInstall: (AppRelease) -> Unit,
    onInstallReady: (File) -> Unit,
    onOpenInstallSettings: () -> Unit,
    onDismiss: () -> Unit,
) {
    Dialog(onDismissRequest = {
        if (state !is UpdateDialogState.Available || !state.downloading) onDismiss()
    }) {
        Column(
            modifier = Modifier
                .background(LdrColors.n1, PanelShape)
                .padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            when (state) {
                UpdateDialogState.Checking -> {
                    Text(stringResource(R.string.update_title), style = LdrType.Title, color = LdrColors.n3)
                    Text(stringResource(R.string.update_checking), style = LdrType.Body, color = LdrColors.n3)
                    Text(stringResource(R.string.update_source_note), style = LdrType.Micro, color = LdrColors.n3)
                }

                is UpdateDialogState.UpToDate -> {
                    Text(stringResource(R.string.update_title), style = LdrType.Title, color = LdrColors.n3)
                    Text(
                        stringResource(R.string.update_latest, state.currentVersion),
                        style = LdrType.Body,
                        color = LdrColors.n3,
                    )
                    Text(stringResource(R.string.update_source_note), style = LdrType.Micro, color = LdrColors.n3)
                    LdrButton(stringResource(R.string.action_close), onDismiss, look = ButtonLook.PRIMARY)
                }

                is UpdateDialogState.CheckFailed -> {
                    Text(stringResource(R.string.update_title), style = LdrType.Title, color = LdrColors.n3)
                    LdrMessage(stringResource(R.string.update_check_failed, state.message))
                    Text(stringResource(R.string.update_source_note), style = LdrType.Micro, color = LdrColors.n3)
                    LdrButton(stringResource(R.string.action_close), onDismiss)
                }

                is UpdateDialogState.Available -> {
                    Text(
                        stringResource(R.string.update_available_title, state.release.version),
                        style = LdrType.Title,
                        color = LdrColors.n3,
                    )
                    Text(
                        stringResource(R.string.update_available_body, state.currentVersion),
                        style = LdrType.Body,
                        color = LdrColors.n3,
                    )
                    if (state.release.notes.isNotBlank()) {
                        Column(
                            modifier = Modifier
                                .heightIn(max = 220.dp)
                                .verticalScroll(rememberScrollState()),
                        ) {
                            Text(state.release.notes, style = LdrType.Micro, color = LdrColors.n3)
                        }
                    }
                    if (state.downloading) {
                        val text = if (state.progress >= 0) {
                            stringResource(R.string.update_downloading_percent, state.progress)
                        } else {
                            stringResource(R.string.update_downloading)
                        }
                        Text(text, style = LdrType.BodyBold, color = LdrColors.a3)
                    }
                    if (state.needsInstallPermission) {
                        Text(
                            stringResource(R.string.update_permission_note),
                            style = LdrType.Body,
                            color = LdrColors.n3,
                        )
                    }
                    state.error?.let { LdrMessage(it) }
                    Text(stringResource(R.string.update_source_note), style = LdrType.Micro, color = LdrColors.n3)
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        LdrButton(
                            stringResource(R.string.update_later),
                            onDismiss,
                            enabled = !state.downloading,
                        )
                        when {
                            state.needsInstallPermission && state.downloadedApk != null -> {
                                LdrButton(
                                    stringResource(R.string.update_open_settings),
                                    onOpenInstallSettings,
                                    look = ButtonLook.PRIMARY,
                                )
                                LdrButton(
                                    stringResource(R.string.update_install_now),
                                    { onInstallReady(state.downloadedApk) },
                                )
                            }

                            state.downloadedApk != null && !state.downloading -> {
                                LdrButton(
                                    stringResource(R.string.update_install_now),
                                    { onInstallReady(state.downloadedApk) },
                                    look = ButtonLook.PRIMARY,
                                )
                            }

                            else -> {
                                LdrButton(
                                    stringResource(R.string.update_download_install),
                                    { onDownloadAndInstall(state.release) },
                                    look = ButtonLook.PRIMARY,
                                    enabled = !state.downloading,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
