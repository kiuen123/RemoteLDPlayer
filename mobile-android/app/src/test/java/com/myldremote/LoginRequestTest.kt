package com.myldremote

import com.myldremote.data.HostApi
import com.myldremote.domain.AuthTokens
import com.myldremote.domain.TokenRepository
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Test

class LoginRequestTest {
    @Test
    fun loginNamesTheClient() {
        var sent = ""
        val reply = """{"user":{"id":1,"username":"an","role":"viewer","instances":[]},"access_token":"a","refresh_token":"r"}"""
        val client = OkHttpClient.Builder().addInterceptor { chain ->
            sent = Buffer().also { chain.request().body!!.writeTo(it) }.readUtf8()
            Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .body(reply.toResponseBody("application/json".toMediaType())).build()
        }.build()
        val store = object : TokenRepository {
            var saved: AuthTokens? = null
            override fun load() = saved
            override fun save(tokens: AuthTokens) { saved = tokens }
            override fun clear() { saved = null }
        }
        runBlocking { HostApi(store, { "http://host" }, true, client).login("an", "password12", null) }
        // The server refuses a login without `client`; kotlinx.serialization drops default values unless told otherwise.
        assertEquals("android", Json.parseToJsonElement(sent).jsonObject["client"]?.jsonPrimitive?.content)
        assertEquals("a", store.saved?.accessToken)
    }
}
