package com.myldremote

import com.myldremote.data.AppUpdater
import com.myldremote.domain.ApkIdentity
import com.myldremote.domain.canReplace
import com.myldremote.domain.compareVersions
import com.myldremote.domain.isAllowedDownloadUrl
import com.myldremote.domain.isNewerVersion
import com.myldremote.domain.parseSha256ForAsset
import com.myldremote.domain.plainNotes
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AppUpdateTest {
    @Test
    fun comparesVersionsNumericallyWithOptionalPrefix() {
        assertTrue(isNewerVersion("0.0.2", "0.0.1"))
        assertTrue(isNewerVersion("v0.0.10", "0.0.2"))
        assertTrue(isNewerVersion("1.0", "0.9.9"))
        assertFalse(isNewerVersion("v0.0.2", "0.0.2"))
        assertFalse(isNewerVersion("0.0.1", "0.0.2"))
        assertEquals(0, compareVersions("v0.1.0", "0.1"))
    }

    @Test
    fun parsesSha256ForExactAssetName() {
        val hashA = "9e3e931c694b7cef9a4def741a006f999e1ab7737b0fdba492adbbcbb90ea9b4"
        val hashB = "8990f8a5fa6697b0c57ec02c02bd212d72a5a32e4408db321811fbc1145beb19"
        val text = """
            ${hashA.uppercase()}  MyLDRemote-0.0.2.apk
            $hashB *MyLDRemote-host-0.0.2-windows-x64.zip
            invalid-line
        """.trimIndent()

        assertEquals(hashA, parseSha256ForAsset(text, "MyLDRemote-0.0.2.apk"))
        assertEquals(hashB, parseSha256ForAsset(text, "MyLDRemote-host-0.0.2-windows-x64.zip"))
        assertNull(parseSha256ForAsset(text, "MyLDRemote-0.0.2.apk.bak"))
        assertNull(parseSha256ForAsset(text, "missing.apk"))
    }

    @Test
    fun allowsOnlyHttpsGitHubHosts() {
        assertTrue(isAllowedDownloadUrl("https://api.github.com/repos/kiuen123/RemoteLDPlayer/releases/latest"))
        assertTrue(isAllowedDownloadUrl("https://github.com/kiuen123/RemoteLDPlayer/releases/download/v0.0.2/MyLDRemote-0.0.2.apk"))
        assertTrue(isAllowedDownloadUrl("https://objects.githubusercontent.com/some/path"))
        assertTrue(isAllowedDownloadUrl("https://release-assets.githubusercontent.com/file"))

        assertFalse(isAllowedDownloadUrl("http://github.com/kiuen123/RemoteLDPlayer"))
        assertFalse(isAllowedDownloadUrl("https://github.com.evil.example/file.apk"))
        assertFalse(isAllowedDownloadUrl("https://evil.example/file.apk"))
        assertFalse(isAllowedDownloadUrl("not a url"))
    }

    @Test
    fun parsesNewerReleaseAndSkipsDraftsOrOlderTags() {
        val updater = AppUpdater()
        val body = """
            {
              "tag_name": "v0.0.2",
              "name": "MyLDRemote 0.0.2",
              "body": "Thêm tự động cập nhật.",
              "draft": false,
              "prerelease": false,
              "html_url": "https://github.com/kiuen123/RemoteLDPlayer/releases/tag/v0.0.2",
              "assets": [
                {
                  "name": "MyLDRemote-host-0.0.2-windows-x64.zip",
                  "browser_download_url": "https://github.com/kiuen123/RemoteLDPlayer/releases/download/v0.0.2/MyLDRemote-host-0.0.2-windows-x64.zip"
                },
                {
                  "name": "MyLDRemote-0.0.2.apk",
                  "browser_download_url": "https://github.com/kiuen123/RemoteLDPlayer/releases/download/v0.0.2/MyLDRemote-0.0.2.apk"
                },
                {
                  "name": "SHA256SUMS.txt",
                  "browser_download_url": "https://github.com/kiuen123/RemoteLDPlayer/releases/download/v0.0.2/SHA256SUMS.txt"
                }
              ]
            }
        """.trimIndent()

        val release = updater.parseReleaseForUpdate(body, "0.0.1")
        assertNotNull(release)
        assertEquals("0.0.2", release?.version)
        assertEquals("MyLDRemote-0.0.2.apk", release?.apkName)
        assertEquals("Thêm tự động cập nhật.", release?.notes)
        assertNotNull(release?.sha256Url)

        assertNull(updater.parseReleaseForUpdate(body, "0.0.2"))
        assertNull(updater.parseReleaseForUpdate(body.replace("\"draft\": false", "\"draft\": true"), "0.0.1"))
        assertNull(updater.parseReleaseForUpdate(body.replace("\"prerelease\": false", "\"prerelease\": true"), "0.0.1"))
        assertNull(
            updater.parseReleaseForUpdate(
                body.replace(
                    "https://github.com/kiuen123/RemoteLDPlayer/releases/download/v0.0.2/MyLDRemote-0.0.2.apk",
                    "https://evil.example/MyLDRemote-0.0.2.apk",
                ),
                "0.0.1",
            ),
        )
    }

    @Test
    fun notesLoseTheirMarkdown() {
        assertEquals(
            "Có gì mới\n• Đổi app.apk\n  • Xem trang này",
            plainNotes("## Có gì mới\n- **Đổi** `app.apk`\n  * Xem [trang này](https://github.com)\n"),
        )
    }

    @Test
    fun onlyANewerBuildOfThisAppWithTheSameKeyCanReplaceIt() {
        val installed = ApkIdentity("com.myldremote", 2, setOf("ours"))
        assertTrue(ApkIdentity("com.myldremote", 3, setOf("ours")).canReplace(installed))
        assertTrue(ApkIdentity("com.myldremote", 3, setOf("newer", "ours")).canReplace(installed))
        assertFalse(ApkIdentity("com.other", 3, setOf("ours")).canReplace(installed))
        assertFalse(ApkIdentity("com.myldremote", 2, setOf("ours")).canReplace(installed))
        assertFalse(ApkIdentity("com.myldremote", 3, setOf("theirs")).canReplace(installed))
        assertFalse(ApkIdentity("com.myldremote", 3, emptySet()).canReplace(installed.copy(signers = emptySet())))
    }
}
