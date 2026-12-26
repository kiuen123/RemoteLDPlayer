package com.myldremote

import com.myldremote.data.InMemoryTokenStore
import com.myldremote.domain.ApiException
import com.myldremote.domain.AuthTokens
import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.TokenRefresher
import com.myldremote.domain.TokenResponse
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

class TokenRefresherTest {

    @Test
    fun concurrent401RefreshRotatesOnlyOnce() = runTest {
        val store = InMemoryTokenStore(AuthTokens(accessToken = "old-access", refreshToken = "old-refresh"))
        val callCount = AtomicInteger(0)
        val seenRefreshTokens = mutableListOf<String>()

        val refresher = TokenRefresher(store) { refreshToken ->
            callCount.incrementAndGet()
            seenRefreshTokens.add(refreshToken)
            delay(50)
            TokenResponse(
                accessToken = "new-access",
                refreshToken = "new-refresh",
                expiresIn = 900,
            )
        }

        val results = listOf(
            async { refresher.refreshIfNeeded("old-access") },
            async { refresher.refreshIfNeeded("old-access") },
            async { refresher.refreshIfNeeded("old-access") },
        ).awaitAll()

        assertEquals("Refresh endpoint must be called exactly once", 1, callCount.get())
        assertEquals(listOf("old-refresh"), seenRefreshTokens)
        assertTrue(results.all { it.isSuccess && it.getOrNull()?.accessToken == "new-access" })
        assertEquals("new-refresh", store.load()?.refreshToken)
    }

    @Test
    fun cancelledCallerStillSavesRotatedTokens() = runTest {
        val store = InMemoryTokenStore(AuthTokens(accessToken = "old-access", refreshToken = "old-refresh"))
        val callCount = AtomicInteger(0)
        val called = CompletableDeferred<Unit>()
        val answer = CompletableDeferred<Unit>()
        val refresher = TokenRefresher(store) {
            callCount.incrementAndGet()
            called.complete(Unit)
            answer.await()
            TokenResponse(accessToken = "new-access", refreshToken = "new-refresh", expiresIn = 900)
        }

        val caller = launch { refresher.refreshIfNeeded("old-access") }
        called.await()
        caller.cancel()
        answer.complete(Unit)
        caller.join()

        assertEquals("new-refresh", store.load()?.refreshToken)
        assertEquals("new-access", refresher.refreshIfNeeded("old-access").getOrNull()?.accessToken)
        assertEquals(1, callCount.get())
    }

    @Test
    fun unauthorizedRefreshClearsTokens() = runTest {
        val store = InMemoryTokenStore(AuthTokens(accessToken = "old-access", refreshToken = "revoked-refresh"))
        val refresher = TokenRefresher(store) {
            throw ApiException.HttpError(401, ErrorCodes.UNAUTHORIZED, "revoked")
        }

        val result = refresher.refreshIfNeeded("old-access")
        assertTrue(result.isFailure)
        assertTrue(result.exceptionOrNull() is ApiException.SessionExpired)
        assertNull(store.load())
    }
}
