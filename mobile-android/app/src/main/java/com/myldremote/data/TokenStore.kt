package com.myldremote.data

import com.myldremote.domain.AuthTokens
import com.myldremote.domain.TokenRepository

/**
 * In-memory token store for JVM unit tests and fallback when needed.
 */
class InMemoryTokenStore(initial: AuthTokens? = null) : TokenRepository {
    @Volatile
    private var current: AuthTokens? = initial

    override fun load(): AuthTokens? = current

    override fun save(tokens: AuthTokens) {
        current = tokens
    }

    override fun clear() {
        current = null
    }
}
