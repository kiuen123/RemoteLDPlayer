package com.myldremote.domain

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class ApiError(
    val code: Int,
    val error: String,
)

@Serializable
data class LoginRequest(
    val username: String,
    val password: String,
    val totp: String? = null,
    val client: String = "android",
)

@Serializable
data class User(
    val id: Int,
    val username: String,
    val role: String,
    val instances: List<String>,
) {
    val canOperate: Boolean get() = role != "viewer"
}

@Serializable
data class LoginResponse(
    val user: User,
    @SerialName("access_token") val accessToken: String? = null,
    @SerialName("refresh_token") val refreshToken: String? = null,
    @SerialName("expires_in") val expiresIn: Int? = null,
)

@Serializable
data class RefreshRequest(
    @SerialName("refresh_token") val refreshToken: String,
)

@Serializable
data class TokenResponse(
    @SerialName("access_token") val accessToken: String,
    @SerialName("refresh_token") val refreshToken: String,
    @SerialName("expires_in") val expiresIn: Int,
)

@Serializable
data class Instance(
    val id: String,
    val profile: String,
    val index: Int,
    val name: String,
    val state: String,
    val width: Int,
    val height: Int,
    val viewers: Int,
    val streaming: Boolean,
    @SerialName("lease_user") val leaseUser: String? = null,
    @SerialName("macro_name") val macroName: String? = null,
    @SerialName("macro_lap") val macroLap: Int? = null,
    /** Total repeats; 0 is endless. */
    @SerialName("macro_times") val macroTimes: Int? = null,
    /** Null when the host cannot tell. */
    val notifications: Int? = null,
)

@Serializable
data class Metrics(
    @SerialName("cpu_percent") val cpuPercent: Double,
    @SerialName("ram_used_mb") val ramUsedMb: Long,
    @SerialName("ram_total_mb") val ramTotalMb: Long,
    @SerialName("vram_used_mb") val vramUsedMb: Long? = null,
    @SerialName("vram_total_mb") val vramTotalMb: Long? = null,
)

@Serializable
data class Macro(
    val name: String,
    @SerialName("duration_ms") val durationMs: Int,
)

@Serializable
data class MacroRun(
    val name: String,
    /** 0 is until it is stopped. */
    val times: Int,
)

@Serializable
data class TicketRequest(
    @SerialName("instance_id") val instanceId: String,
)

@Serializable
data class TicketResponse(
    val ticket: String,
    @SerialName("expires_in") val expiresIn: Int,
)

data class AuthTokens(
    val accessToken: String,
    val refreshToken: String,
)

/** Presets of the wire protocol: 0 saver, 1 HD, 2 HD smooth, 3 Full HD, 4 Full HD smooth. */
object StreamPreset {
    const val DEFAULT = 1
    const val FULL_HD = 3
    const val LAST = 4
}

object RemoteActions {
    const val BACK = 1
    const val HOME = 2
    const val RECENT = 3
    const val VOLUME_UP = 4
    const val VOLUME_DOWN = 5
    const val SHAKE = 6
}

sealed class ApiException(message: String, val code: Int = ErrorCodes.INTERNAL) : Exception(message) {
    class HttpError(val httpStatus: Int, code: Int, message: String) : ApiException(message, code)
    class NetworkError(message: String, cause: Throwable? = null) : ApiException(message) {
        init {
            if (cause != null) initCause(cause)
        }
    }
    class SessionExpired : ApiException("Session expired", ErrorCodes.UNAUTHORIZED)
}
