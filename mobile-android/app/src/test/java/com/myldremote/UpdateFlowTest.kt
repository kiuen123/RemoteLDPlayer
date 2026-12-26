package com.myldremote

import com.myldremote.domain.AppRelease
import com.myldremote.ui.UpdateActions
import com.myldremote.ui.UpdateDialogState
import com.myldremote.ui.UpdateFlow
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.io.IOException

@OptIn(ExperimentalCoroutinesApi::class)
class UpdateFlowTest {
    private val release = AppRelease("0.0.9", "v0.0.9", "", "a.apk", "", "", "")
    private val apk = File("a.apk")

    private class Fake : UpdateActions {
        override var postponedVersion = ""
        val checks = mutableListOf<CompletableDeferred<AppRelease?>>()
        val downloads = mutableListOf<CompletableDeferred<File>>()
        var allowed = true
        var opened = 0

        override suspend fun check() = CompletableDeferred<AppRelease?>().also { checks += it }.await()
        override suspend fun download(release: AppRelease, onProgress: (Int) -> Unit): File {
            onProgress(40)
            return CompletableDeferred<File>().also { downloads += it }.await()
        }
        override fun canInstall() = allowed
        override fun openInstaller(apk: File) {
            opened++
        }
    }

    private fun TestScope.flow(fake: Fake) = UpdateFlow(backgroundScope, fake)

    @Test
    fun aCheckByHandReplacesTheSilentOne() = runTest {
        val fake = Fake()
        val flow = flow(fake)
        flow.check(manual = false)
        runCurrent()
        assertNull(flow.state)
        flow.check(manual = true)
        runCurrent()
        fake.checks[0].complete(release)
        runCurrent()
        assertEquals("the old answer no longer counts", UpdateDialogState.Checking, flow.state)
        fake.checks[1].complete(null)
        runCurrent()
        assertEquals(UpdateDialogState.UpToDate, flow.state)
    }

    @Test
    fun aVersionPutOffComesBackOnlyByHand() = runTest {
        val fake = Fake()
        val flow = flow(fake)
        flow.check(manual = false)
        runCurrent()
        fake.checks[0].complete(release)
        runCurrent()
        assertEquals(UpdateDialogState.Available(release), flow.state)
        flow.dismiss()
        assertNull(flow.state)

        flow.check(manual = false)
        runCurrent()
        fake.checks[1].complete(release)
        runCurrent()
        assertNull(flow.state)

        flow.check(manual = true)
        runCurrent()
        fake.checks[2].complete(release)
        runCurrent()
        assertEquals(UpdateDialogState.Available(release), flow.state)
    }

    @Test
    fun stoppingADownloadGoesBackToTheOffer() = runTest {
        val fake = Fake()
        val flow = flow(fake)
        flow.download(release)
        runCurrent()
        assertEquals(40, flow.progress)
        flow.dismiss()
        fake.downloads[0].complete(apk)
        runCurrent()
        assertEquals(UpdateDialogState.Available(release), flow.state)
        assertEquals("a stopped download is not a version put off", "", fake.postponedVersion)
        assertEquals(0, fake.opened)
    }

    @Test
    fun theInstallerOpensOnceTheUserAllowsIt() = runTest {
        val fake = Fake().apply { allowed = false }
        val flow = flow(fake)
        flow.download(release)
        runCurrent()
        fake.downloads[0].complete(apk)
        runCurrent()
        assertTrue((flow.state as UpdateDialogState.Available).needsInstallPermission)
        assertEquals(0, fake.opened)
        fake.allowed = true
        flow.install(release, apk)
        assertEquals(1, fake.opened)
    }

    @Test
    fun onlyACheckByHandReportsAFailure() = runTest {
        val fake = Fake()
        val flow = flow(fake)
        val error = IOException("offline")
        flow.check(manual = false)
        runCurrent()
        fake.checks[0].completeExceptionally(error)
        runCurrent()
        assertNull(flow.state)
        flow.check(manual = true)
        runCurrent()
        fake.checks[1].completeExceptionally(error)
        runCurrent()
        assertTrue(flow.state is UpdateDialogState.CheckFailed)
    }
}
