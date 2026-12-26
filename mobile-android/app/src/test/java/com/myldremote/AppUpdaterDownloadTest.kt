package com.myldremote

import com.myldremote.data.AppUpdater
import com.myldremote.domain.AppRelease
import com.myldremote.domain.UpdateException
import com.myldremote.domain.UpdateProblem
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch

class AppUpdaterDownloadTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val base = "https://github.com/x/y/releases/download/v9"
    private val apk = ByteArray(100_000) { it.toByte() }
    private val hash = MessageDigest.getInstance("SHA-256").digest(apk).joinToString("") { "%02x".format(it) }
    private val release = AppRelease("9", "v9", "", "a.apk", "$base/a.apk", "$base/SHA256SUMS.txt", "")
    private var apkRequests = 0

    /** Answers in place of GitHub. */
    private fun updater(sums: String = "$hash  a.apk", code: Int = 200, onApk: (Interceptor.Chain) -> Unit = {}) =
        AppUpdater(
            client = OkHttpClient.Builder().addInterceptor { chain ->
                val isApk = chain.request().url.encodedPath.endsWith(".apk")
                if (isApk) {
                    apkRequests++
                    onApk(chain)
                }
                Response.Builder()
                    .request(chain.request())
                    .protocol(Protocol.HTTP_1_1)
                    .code(code)
                    .message("")
                    .body(if (isApk) apk.toResponseBody() else sums.toResponseBody())
                    .build()
            }.build(),
        )

    private fun problemOf(updater: AppUpdater, wanted: AppRelease = release) = assertThrows(UpdateException::class.java) {
        runBlocking { updater.downloadAndVerify(wanted, folder.root) }
    }.problem

    @Test
    fun keepsTheApkAndUsesItAgain() = runBlocking {
        folder.newFile("old.apk")
        val percents = mutableListOf<Int>()
        val file = updater().downloadAndVerify(release, folder.root) { percents += it }
        assertArrayEquals(apk, file.readBytes())
        assertEquals(100, percents.last())
        assertEquals(listOf("a.apk"), folder.root.list()?.toList())

        updater().downloadAndVerify(release, folder.root)
        assertEquals("the second run finds the file", 1, apkRequests)

        file.writeText("broken")
        assertArrayEquals(apk, updater().downloadAndVerify(release, folder.root).readBytes())
        assertEquals(2, apkRequests)
    }

    @Test
    fun aWrongFileIsRefusedAndDeleted() {
        assertEquals(UpdateProblem.WRONG_CHECKSUM, problemOf(updater(sums = "${"0".repeat(64)}  a.apk")))
        assertEquals(0, folder.root.list()?.size)
    }

    @Test
    fun nothingIsDownloadedWithoutAChecksumOrFromElsewhere() {
        assertEquals(UpdateProblem.NO_CHECKSUM, problemOf(updater(sums = "$hash  b.apk")))
        assertEquals(UpdateProblem.NO_CHECKSUM, problemOf(updater(), release.copy(sha256Url = null)))
        assertEquals(UpdateProblem.BAD_ADDRESS, problemOf(updater(), release.copy(apkUrl = "https://evil.example/a.apk")))
        assertEquals(UpdateProblem.BUSY, problemOf(updater(code = 403)))
        assertEquals(UpdateProblem.GITHUB_ERROR, problemOf(updater(code = 500)))
        assertEquals(0, apkRequests)
    }

    @Test
    fun cancellingEndsADownloadThatHangs() = runBlocking {
        val hanging = CountDownLatch(1)
        val updater = updater { chain ->
            hanging.countDown()
            while (!chain.call().isCanceled()) Thread.sleep(5)
            throw IOException("Canceled")
        }
        val job = launch(Dispatchers.IO) { updater.downloadAndVerify(release, folder.root) }
        launch(Dispatchers.IO) { hanging.await() }.join()
        withTimeout(5_000) { job.cancelAndJoin() }
        assertTrue(folder.root.list().isNullOrEmpty())
    }
}
