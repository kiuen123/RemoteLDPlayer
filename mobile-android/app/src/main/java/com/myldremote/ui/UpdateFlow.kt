package com.myldremote.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.myldremote.domain.AppRelease
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import java.io.File

/** Outside work of [UpdateFlow], so that tests can stand in for GitHub and Android. */
interface UpdateActions {
    var postponedVersion: String

    suspend fun check(): AppRelease?

    /** Returns an APK that is safe to install. */
    suspend fun download(release: AppRelease, onProgress: (Int) -> Unit): File

    fun canInstall(): Boolean

    fun openInstaller(apk: File)
}

/** The steps of an update. One job at a time: a new step stops the one before it. */
class UpdateFlow(private val scope: CoroutineScope, private val actions: UpdateActions) {
    var state by mutableStateOf<UpdateDialogState?>(null)
        private set

    /** Percent of the download, or -1 when the size is unknown. Set from the download thread. */
    var progress by mutableIntStateOf(-1)
        private set

    private var job: Job? = null

    /** At start, [manual] is false: failures stay silent, and so does a version that the user put off. */
    fun check(manual: Boolean) {
        if (manual) state = UpdateDialogState.Checking
        run(onError = { if (manual) state = UpdateDialogState.CheckFailed(it) }) {
            val release = actions.check()
            when {
                release == null -> if (manual) state = UpdateDialogState.UpToDate
                manual || release.version != actions.postponedVersion ->
                    state = UpdateDialogState.Available(release)
            }
        }
    }

    fun download(release: AppRelease) {
        progress = -1
        state = UpdateDialogState.Available(release, downloading = true)
        run(onError = { state = UpdateDialogState.Available(release, error = it) }) {
            install(release, actions.download(release) { progress = it })
        }
    }

    fun install(release: AppRelease, apk: File) {
        val ready = UpdateDialogState.Available(release, downloadedApk = apk)
        state = ready
        if (!actions.canInstall()) {
            state = ready.copy(needsInstallPermission = true)
            return
        }
        try {
            actions.openInstaller(apk)
        } catch (e: Exception) {
            state = ready.copy(error = e)
        }
    }

    /** Stops a download and goes back to the offer; otherwise closes the dialog. */
    fun dismiss() {
        job?.cancel()
        val current = state as? UpdateDialogState.Available
        state = when {
            current == null -> null
            current.downloading -> UpdateDialogState.Available(current.release)
            else -> {
                actions.postponedVersion = current.release.version
                null
            }
        }
    }

    private fun run(onError: (Exception) -> Unit, step: suspend () -> Unit) {
        job?.cancel()
        job = scope.launch {
            try {
                step()
            } catch (e: Exception) {
                currentCoroutineContext().ensureActive()
                onError(e)
            }
        }
    }
}
