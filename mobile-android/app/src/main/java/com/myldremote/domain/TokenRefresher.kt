package com.myldremote.domain

import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

interface TokenRepository {
    fun load(): AuthTokens?
    fun save(tokens: AuthTokens)
    fun clear()
}

/**
 * Serializes refresh token rotation so concurrent 401 responses never send
 * the same refresh token twice.
 */
class TokenRefresher(
    private val tokenStore: TokenRepository,
    private val refreshCall: suspend (refreshToken: String) -> TokenResponse,
) {
    private val mutex = Mutex()

    /**
     * Returns a valid access token after refreshing if the caller's failed token
     * is still the active one. If another coroutine already rotated it, returns
     * the new token without calling the server again.
     */
    suspend fun refreshIfNeeded(failedAccessToken: String): Result<AuthTokens> = mutex.withLock {
        val current = tokenStore.load()
            ?: return@withLock Result.failure(ApiException.SessionExpired())

        // Already rotated by another in-flight request while we waited on the mutex.
        if (current.accessToken != failedAccessToken) {
            return@withLock Result.success(current)
        }

        return@withLock try {
            // The server retires the old token at once, so a cancelled caller must still save the new one.
            val rotated = withContext(NonCancellable) {
                val response = refreshCall(current.refreshToken)
                AuthTokens(
                    accessToken = response.accessToken,
                    refreshToken = response.refreshToken,
                ).also { tokenStore.save(it) }
            }
            Result.success(rotated)
        } catch (e: ApiException.HttpError) {
            if (e.httpStatus == 401 || e.httpStatus == 403 || e.code == ErrorCodes.UNAUTHORIZED) {
                tokenStore.clear()
                Result.failure(ApiException.SessionExpired())
            } else {
                Result.failure(e)
            }
        } catch (e: Throwable) {
            Result.failure(e)
        }
    }
}
