package com.myldremote.data

import com.myldremote.domain.ApiError
import com.myldremote.domain.ApiException
import com.myldremote.domain.AuthTokens
import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.Instance
import com.myldremote.domain.LoginRequest
import com.myldremote.domain.LoginResponse
import com.myldremote.domain.Macro
import com.myldremote.domain.MacroRun
import com.myldremote.domain.Metrics
import com.myldremote.domain.RefreshRequest
import com.myldremote.domain.TicketRequest
import com.myldremote.domain.TicketResponse
import com.myldremote.domain.TokenRefresher
import com.myldremote.domain.TokenRepository
import com.myldremote.domain.TokenResponse
import com.myldremote.domain.User
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.IOException
import java.net.URLEncoder
import java.util.concurrent.TimeUnit

class HostApi(
    val tokenStore: TokenRepository,
    private val baseUrlProvider: () -> String,
    private val allowCleartext: Boolean,
    val okHttpClient: OkHttpClient = defaultClient(),
) {
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    private val jsonMediaType = "application/json; charset=utf-8".toMediaType()
    private val emptyBody: RequestBody = ByteArray(0).toRequestBody(null)

    private val refresher = TokenRefresher(
        tokenStore = tokenStore,
        refreshCall = { refreshToken -> executeRefresh(refreshToken) },
    )

    fun isValidHostUrl(raw: String): Boolean {
        val trimmed = raw.trim().trimEnd('/')
        if (trimmed.startsWith("https://", ignoreCase = true)) {
            return trimmed.length > "https://".length
        }
        if (allowCleartext && trimmed.startsWith("http://", ignoreCase = true)) {
            return trimmed.length > "http://".length
        }
        return false
    }

    fun buildWebSocketUrl(instanceId: String, ticket: String): String {
        val base = normalizedBaseUrl()
        val wsBase = when {
            base.startsWith("https://", ignoreCase = true) -> "wss://" + base.substring("https://".length)
            allowCleartext && base.startsWith("http://", ignoreCase = true) -> "ws://" + base.substring("http://".length)
            else -> throw ApiException.NetworkError("Insecure host URL blocked")
        }
        val encId = URLEncoder.encode(instanceId, Charsets.UTF_8.name())
        val encTicket = URLEncoder.encode(ticket, Charsets.UTF_8.name())
        return "$wsBase/ws/$encId?ticket=$encTicket"
    }

    /** Call before another address is stored: the tokens of one host must never go to the next. */
    fun forgetSessionUnlessSameHost(newHostUrl: String) {
        val old = baseUrlProvider().trim().toHttpUrlOrNull()
        if (old == null || old != newHostUrl.trim().toHttpUrlOrNull()) tokenStore.clear()
    }

    suspend fun login(username: String, password: String, totp: String?): LoginResponse {
        val payload = LoginRequest(
            username = username.trim(),
            password = password,
            totp = totp?.trim()?.takeIf { it.isNotEmpty() },
            client = "android",
        )
        val body = json.encodeToString(LoginRequest.serializer(), payload).toRequestBody(jsonMediaType)
        val req = Request.Builder()
            .url("${normalizedBaseUrl()}/api/v1/auth/login")
            .post(body)
            .build()
        val raw = executeRaw(req)
        val res = json.decodeFromString(LoginResponse.serializer(), raw)
        val access = res.accessToken
        val refresh = res.refreshToken
        if (access.isNullOrBlank() || refresh.isNullOrBlank()) {
            throw ApiException.HttpError(500, ErrorCodes.INTERNAL, "Server did not return Android tokens")
        }
        tokenStore.save(AuthTokens(accessToken = access, refreshToken = refresh))
        return res
    }

    suspend fun logout() {
        try {
            authedRequest("POST", "/api/v1/auth/logout", emptyBody)
        } catch (_: Exception) {
            // Always clear local tokens even if server is unreachable.
        } finally {
            tokenStore.clear()
        }
    }

    suspend fun me(): User {
        val raw = authedRequest("GET", "/api/v1/auth/me", null)
        return json.decodeFromString(User.serializer(), raw)
    }

    suspend fun listInstances(): List<Instance> {
        val raw = authedRequest("GET", "/api/v1/instances", null)
        return json.decodeFromString(kotlinx.serialization.builtins.ListSerializer(Instance.serializer()), raw)
    }

    suspend fun metrics(): Metrics {
        val raw = authedRequest("GET", "/api/v1/system/metrics", null)
        return json.decodeFromString(Metrics.serializer(), raw)
    }

    suspend fun fetchThumbnail(instanceId: String): ByteArray? = withContext(Dispatchers.IO) {
        val encId = encodePath(instanceId)
        try {
            authedBytesRequest("/api/v1/instances/$encId/thumbnail")
        } catch (e: ApiException.HttpError) {
            if (e.httpStatus == 404 || e.code == ErrorCodes.INSTANCE_NOT_RUNNING) null else throw e
        }
    }

    suspend fun launchInstance(instanceId: String) {
        authedRequest("POST", "/api/v1/instances/${encodePath(instanceId)}/launch", emptyBody)
    }

    suspend fun quitInstance(instanceId: String) {
        authedRequest("POST", "/api/v1/instances/${encodePath(instanceId)}/quit", emptyBody)
    }

    suspend fun rebootInstance(instanceId: String) {
        authedRequest("POST", "/api/v1/instances/${encodePath(instanceId)}/reboot", emptyBody)
    }

    suspend fun listMacros(instanceId: String): List<Macro> {
        val raw = authedRequest("GET", "/api/v1/instances/${encodePath(instanceId)}/macros", null)
        return json.decodeFromString(kotlinx.serialization.builtins.ListSerializer(Macro.serializer()), raw)
    }

    suspend fun runMacro(instanceId: String, name: String, times: Int) {
        val payload = json.encodeToString(MacroRun.serializer(), MacroRun(name, times))
        authedRequest(
            "POST",
            "/api/v1/instances/${encodePath(instanceId)}/macros/run",
            payload.toRequestBody(jsonMediaType),
        )
    }

    suspend fun stopMacro(instanceId: String) {
        authedRequest("POST", "/api/v1/instances/${encodePath(instanceId)}/macros/stop", emptyBody)
    }

    suspend fun requestWsTicket(instanceId: String): TicketResponse {
        val payload = json.encodeToString(TicketRequest.serializer(), TicketRequest(instanceId))
        val raw = authedRequest("POST", "/api/v1/ws-ticket", payload.toRequestBody(jsonMediaType))
        return json.decodeFromString(TicketResponse.serializer(), raw)
    }

    private suspend fun executeRefresh(refreshToken: String): TokenResponse {
        val payload = json.encodeToString(RefreshRequest.serializer(), RefreshRequest(refreshToken))
        val req = Request.Builder()
            .url("${normalizedBaseUrl()}/api/v1/auth/refresh")
            .post(payload.toRequestBody(jsonMediaType))
            .build()
        val raw = executeRaw(req)
        return json.decodeFromString(TokenResponse.serializer(), raw)
    }

    private suspend fun authedRequest(method: String, path: String, body: RequestBody?): String {
        val bytes = authedCall(method, path, body)
        return String(bytes, Charsets.UTF_8)
    }

    private suspend fun authedBytesRequest(path: String): ByteArray = authedCall("GET", path, null)

    private suspend fun authedCall(method: String, path: String, body: RequestBody?): ByteArray {
        val firstTokens = tokenStore.load() ?: throw ApiException.SessionExpired()
        return try {
            executeAuthedBytes(method, path, body, firstTokens.accessToken)
        } catch (e: ApiException.HttpError) {
            if (e.httpStatus != 401) throw e
            val refreshed = refresher.refreshIfNeeded(firstTokens.accessToken).getOrElse { throw it }
            executeAuthedBytes(method, path, body, refreshed.accessToken)
        }
    }

    private suspend fun executeAuthedBytes(
        method: String,
        path: String,
        body: RequestBody?,
        accessToken: String,
    ): ByteArray {
        val req = Request.Builder()
            .url("${normalizedBaseUrl()}$path")
            .header("Authorization", "Bearer $accessToken")
            .method(method, body)
            .build()
        return executeBytes(req)
    }

    private suspend fun executeRaw(req: Request): String =
        String(executeBytes(req), Charsets.UTF_8)

    private suspend fun executeBytes(req: Request): ByteArray = withContext(Dispatchers.IO) {
        try {
            okHttpClient.newCall(req).execute().use { resp ->
                val bytes = resp.body?.bytes() ?: ByteArray(0)
                if (resp.isSuccessful) {
                    return@use bytes
                }
                val parsed = parseError(resp.code, bytes)
                throw ApiException.HttpError(resp.code, parsed.code, parsed.error)
            }
        } catch (e: ApiException) {
            throw e
        } catch (e: IOException) {
            throw ApiException.NetworkError(e.message ?: "Network error", e)
        }
    }

    private fun parseError(httpStatus: Int, bytes: ByteArray): ApiError {
        if (bytes.isEmpty()) return ApiError(ErrorCodes.INTERNAL, "HTTP $httpStatus")
        return try {
            json.decodeFromString(ApiError.serializer(), String(bytes, Charsets.UTF_8))
        } catch (_: Exception) {
            ApiError(
                code = if (httpStatus == 401) ErrorCodes.UNAUTHORIZED else ErrorCodes.INTERNAL,
                error = "HTTP $httpStatus",
            )
        }
    }

    private fun normalizedBaseUrl(): String {
        val raw = baseUrlProvider().trim().trimEnd('/')
        if (!isValidHostUrl(raw)) {
            throw ApiException.NetworkError("Invalid or insecure host URL")
        }
        return raw
    }

    private fun encodePath(segment: String): String =
        URLEncoder.encode(segment, Charsets.UTF_8.name()).replace("+", "%20")

    companion object {
        fun defaultClient(): OkHttpClient = OkHttpClient.Builder()
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(15, TimeUnit.SECONDS)
            .writeTimeout(15, TimeUnit.SECONDS)
            .pingInterval(0, TimeUnit.SECONDS)
            .build()
    }
}
