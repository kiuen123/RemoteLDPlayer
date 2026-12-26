package com.myldremote.ui.remote

import android.content.res.Resources
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.myldremote.R
import com.myldremote.data.HostApi
import com.myldremote.domain.ApiException
import com.myldremote.domain.Instance
import com.myldremote.domain.Macro
import com.myldremote.ui.errorText
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

private const val LAP_REFRESH_MS = 5_000L

/** The macros of one instance. Lives as long as its screen, so turning the phone loses nothing. */
@Stable
class MacroState(
    private val hostApi: HostApi,
    private val instanceId: String,
    private val resources: Resources,
    private val scope: CoroutineScope,
) {
    /** Null until the host has answered. */
    var list by mutableStateOf<List<Macro>?>(null)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var timesInput by mutableStateOf("1")

    /** The instance while a macro plays; tells which time it is. */
    var playing by mutableStateOf<Instance?>(null)
        private set
    var sessionExpired by mutableStateOf(false)
        private set

    fun load() = request({ resources.getString(R.string.macro_load_failed, resources.errorText(it)) }) {
        list = hostApi.listMacros(instanceId)
    }

    fun run(name: String, times: Int) = request(resources::errorText) {
        hostApi.runMacro(instanceId, name, times)
    }

    /** Only the list of instances tells which time a macro is playing. */
    suspend fun followLaps() {
        playing = null
        while (currentCoroutineContext().isActive) {
            try {
                playing = hostApi.listInstances().find { it.id == instanceId }
            } catch (_: Exception) {
                currentCoroutineContext().ensureActive()
                // Keep the last count; the connection itself reports what is wrong.
            }
            delay(LAP_REFRESH_MS)
        }
    }

    private fun request(describe: (Exception) -> String, block: suspend () -> Unit) {
        error = null
        scope.launch {
            try {
                block()
            } catch (_: ApiException.SessionExpired) {
                sessionExpired = true
            } catch (e: Exception) {
                currentCoroutineContext().ensureActive()
                error = describe(e)
            }
        }
    }
}
