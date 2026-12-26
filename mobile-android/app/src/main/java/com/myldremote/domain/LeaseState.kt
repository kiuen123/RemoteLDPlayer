package com.myldremote.domain

/**
 * Lease state is driven strictly by server messages: ServerHello and Status
 * (LEASE_GRANTED / LEASE_LOST). Client requests never mutate this directly.
 */
enum class LeaseMode {
    VIEW_ONLY,
    CONTROLLING,
}

data class LeaseState(
    val mode: LeaseMode = LeaseMode.VIEW_ONLY,
) {
    val canControl: Boolean get() = mode == LeaseMode.CONTROLLING

    fun onServerHello(leaseFlag: Int, result: Int): LeaseState =
        if (result == ErrorCodes.OK && leaseFlag == 1) {
            LeaseState(LeaseMode.CONTROLLING)
        } else {
            LeaseState(LeaseMode.VIEW_ONLY)
        }

    fun onStatus(code: Int): LeaseState = when (code) {
        ErrorCodes.LEASE_GRANTED -> LeaseState(LeaseMode.CONTROLLING)
        ErrorCodes.LEASE_LOST -> LeaseState(LeaseMode.VIEW_ONLY)
        else -> this
    }

    fun onDisconnected(): LeaseState = LeaseState()
}

/** Status codes after which the server ignores the fingers that are down now. */
fun endsTouchGesture(code: Int): Boolean = when (code) {
    ErrorCodes.FORBIDDEN,
    ErrorCodes.LEASE_HELD_BY_OTHER,
    ErrorCodes.LEASE_REQUIRED,
    ErrorCodes.LEASE_LOST,
    ErrorCodes.INSTANCE_NOT_RUNNING,
    -> true
    else -> false
}
