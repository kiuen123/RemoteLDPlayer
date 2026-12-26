package com.myldremote.domain

object ErrorCodes {
    const val OK = 0
    const val BAD_REQUEST = 1
    const val UNAUTHORIZED = 2
    const val FORBIDDEN = 3
    const val NOT_FOUND = 4
    const val RATE_LIMITED = 5
    const val INTERNAL = 6
    const val TOTP_REQUIRED = 7
    const val PROTOCOL_VERSION = 10
    const val LEASE_HELD_BY_OTHER = 13
    const val LEASE_REQUIRED = 14
    const val LEASE_GRANTED = 15
    const val LEASE_LOST = 16
    const val INSTANCE_NOT_RUNNING = 20
    const val WINDOW_MINIMIZED = 21
    const val SOURCE_CHANGED = 22
    const val CAPTURE_FAILED = 23
    const val ACTION_UNSUPPORTED = 24
    const val LDCONSOLE_FAILED = 25
    const val QUALITY_CHANGED = 26
    const val MACRO_RUNNING = 27
    const val MACRO_ENDED = 28
}
