package com.myldremote.ui

import android.content.res.Resources
import com.myldremote.R
import com.myldremote.domain.ApiException
import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.UpdateException
import com.myldremote.domain.UpdateProblem
import java.io.IOException
import java.text.NumberFormat
import java.util.Locale

/** Same texts as web-client/src/app/core/messages.ts. Null for a code that has none. */
fun codeTextId(code: Int): Int? = when (code) {
    ErrorCodes.BAD_REQUEST -> R.string.code_bad_request
    ErrorCodes.UNAUTHORIZED -> R.string.code_unauthorized
    ErrorCodes.FORBIDDEN -> R.string.code_forbidden
    ErrorCodes.NOT_FOUND -> R.string.code_not_found
    ErrorCodes.RATE_LIMITED -> R.string.code_rate_limited
    ErrorCodes.INTERNAL -> R.string.code_internal
    ErrorCodes.PROTOCOL_VERSION -> R.string.code_protocol_version
    ErrorCodes.LEASE_HELD_BY_OTHER -> R.string.code_lease_held_by_other
    ErrorCodes.LEASE_REQUIRED -> R.string.code_lease_required
    ErrorCodes.LEASE_LOST -> R.string.code_lease_lost
    ErrorCodes.INSTANCE_NOT_RUNNING -> R.string.code_instance_not_running
    ErrorCodes.WINDOW_MINIMIZED -> R.string.code_window_minimized
    ErrorCodes.SOURCE_CHANGED -> R.string.code_source_changed
    ErrorCodes.CAPTURE_FAILED -> R.string.code_capture_failed
    ErrorCodes.ACTION_UNSUPPORTED -> R.string.code_action_unsupported
    ErrorCodes.LDCONSOLE_FAILED -> R.string.code_ldconsole_failed
    ErrorCodes.MACRO_RUNNING -> R.string.code_macro_running
    else -> null
}

fun Resources.codeText(code: Int): String =
    codeTextId(code)?.let(::getString) ?: getString(R.string.code_other, code)

/** No answer, or one from a proxy in front of a host that is off. */
fun hostIsOff(error: Throwable): Boolean = when (error) {
    is ApiException.NetworkError -> true
    is ApiException.HttpError -> error.code == ErrorCodes.INTERNAL && error.httpStatus in 502..504
    else -> false
}

fun Resources.errorText(error: Throwable): String = when {
    hostIsOff(error) -> getString(R.string.error_host_off)
    error is ApiException -> codeText(error.code)
    else -> getString(R.string.error_unknown)
}

/** What went wrong with an update of the app; GitHub is asked here, not the host. */
fun Resources.updateErrorText(error: Exception): String = getString(
    when ((error as? UpdateException)?.problem) {
        UpdateProblem.BAD_ADDRESS -> R.string.update_error_address
        UpdateProblem.BUSY -> R.string.update_error_busy
        UpdateProblem.GITHUB_ERROR -> R.string.update_error_github
        UpdateProblem.NO_CHECKSUM -> R.string.update_error_no_checksum
        UpdateProblem.WRONG_CHECKSUM -> R.string.update_error_wrong_checksum
        UpdateProblem.NOT_OURS -> R.string.update_error_not_ours
        null -> if (error is IOException) R.string.update_error_network else R.string.error_unknown
    },
)

/** Vietnamese style, with at most one decimal: 23,8 and 1.850. */
fun formatNumber(value: Double): String =
    NumberFormat.getInstance(Locale.forLanguageTag("vi-VN")).apply { maximumFractionDigits = 1 }.format(value)
