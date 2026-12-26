package com.myldremote.domain

val Instance.isRunning: Boolean get() = state == "running"
val Instance.isStopped: Boolean get() = state == "stopped"

enum class InstanceFilter(val has: (Instance) -> Boolean) {
    ALL({ true }),
    RUNNING({ it.isRunning }),
    OPENING({ !it.isRunning && !it.isStopped }),
    STOPPED({ it.isStopped }),
    NOTIFIED({ (it.notifications ?: 0) > 0 }),
}

/** Machines that can be opened come first; otherwise the order of the host stays. */
fun List<Instance>.runningFirst(): List<Instance> = sortedBy {
    when {
        it.isRunning -> 0
        it.isStopped -> 2
        else -> 1
    }
}

/** Whole repeat count from 0 to 9999 (0 is endless), or null when empty or invalid. */
fun parseTimes(raw: String): Int? =
    raw.trim().takeIf { text -> text.isNotEmpty() && text.all { it in '0'..'9' } }
        ?.toIntOrNull()?.takeIf { it <= 9999 }
