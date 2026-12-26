package com.myldremote.domain

/** The picture preset shown as selected, and the last one the server confirmed. */
data class QualityState(
    val shown: Int,
    val confirmed: Int = shown,
) {
    fun onChosen(preset: Int): QualityState = copy(shown = preset)

    fun onConfirmed(preset: Int): QualityState = QualityState(preset.coerceIn(0, StreamPreset.LAST))

    fun onStatus(code: Int, arg: Long): QualityState = when (code) {
        // The low byte is the encoder, which Android chooses by itself.
        ErrorCodes.QUALITY_CHANGED -> onConfirmed(((arg shr 8) and 0xFF).toInt())
        // The possible answers to a Quality message that was not accepted.
        ErrorCodes.FORBIDDEN,
        ErrorCodes.LEASE_HELD_BY_OTHER,
        ErrorCodes.RATE_LIMITED,
        -> copy(shown = confirmed)
        else -> this
    }
}
