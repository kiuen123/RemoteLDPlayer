package com.myldremote.domain

/** Why the host will not open this session, however often it is asked. */
enum class ConnectRefusal {
    SESSION_EXPIRED,
    FORBIDDEN,
    NOT_FOUND,
    PROTOCOL_VERSION,
}

/** Tells failures of the ticket request that are worth another try from final ones. */
class TicketFailures {
    private var wasConnected = false
    private var notFoundSinceMs: Long? = null

    fun onConnected() {
        wasConnected = true
        notFoundSinceMs = null
    }

    /** Returns null when the request should be tried again. */
    fun onFailure(error: Exception, nowMs: Long): ConnectRefusal? {
        val status = (error as? ApiException.HttpError)?.httpStatus
        if (status != 404) notFoundSinceMs = null
        return when {
            error is ApiException.SessionExpired || status == 401 -> ConnectRefusal.SESSION_EXPIRED
            status == 403 -> ConnectRefusal.FORBIDDEN
            status == 404 -> {
                val since = notFoundSinceMs ?: nowMs.also { notFoundSinceMs = it }
                ConnectRefusal.NOT_FOUND.takeUnless { wasConnected && nowMs - since < NOT_FOUND_GRACE_MS }
            }
            else -> null
        }
    }

    companion object {
        /** A host that has just started may not know its instances for up to three minutes. */
        const val NOT_FOUND_GRACE_MS = 240_000L
    }
}
