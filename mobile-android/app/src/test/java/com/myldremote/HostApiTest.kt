package com.myldremote

import com.myldremote.data.HostApi
import com.myldremote.data.InMemoryTokenStore
import com.myldremote.domain.AuthTokens
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class HostApiTest {
    private val store = InMemoryTokenStore(AuthTokens("a", "r"))

    private fun api(host: String) = HostApi(store, { host }, allowCleartext = true)

    @Test
    fun webSocketAddressIgnoresTheCaseOfTheScheme() {
        assertEquals("wss://host/ws/ld9%3A0?ticket=t", api("Https://host").buildWebSocketUrl("ld9:0", "t"))
        assertEquals("ws://host:8555/ws/1?ticket=t", api("HTTP://host:8555/").buildWebSocketUrl("1", "t"))
    }

    @Test
    fun sameHostKeepsTheSession() {
        for (same in listOf("https://host", "HTTPS://Host/", "https://host:443")) {
            api("https://host").forgetSessionUnlessSameHost(same)
            assertNotNull(same, store.load())
        }
    }

    @Test
    fun anotherHostForgetsTheSession() {
        for (other in listOf("https://other", "http://host", "https://host:8443")) {
            store.save(AuthTokens("a", "r"))
            api("https://host").forgetSessionUnlessSameHost(other)
            assertNull(other, store.load())
        }
    }
}
