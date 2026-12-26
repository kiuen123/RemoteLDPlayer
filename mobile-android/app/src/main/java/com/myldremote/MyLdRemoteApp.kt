package com.myldremote

import android.app.Application
import com.myldremote.data.AppUpdater
import com.myldremote.data.HostApi
import com.myldremote.data.KeystoreTokenStore
import com.myldremote.data.PreferencesStore

class MyLdRemoteApp : Application() {
    lateinit var prefs: PreferencesStore
        private set
    lateinit var tokenStore: KeystoreTokenStore
        private set
    lateinit var hostApi: HostApi
        private set
    lateinit var updater: AppUpdater
        private set

    override fun onCreate() {
        super.onCreate()
        prefs = PreferencesStore(this)
        tokenStore = KeystoreTokenStore(this)
        hostApi = HostApi(
            tokenStore = tokenStore,
            baseUrlProvider = { prefs.hostUrl },
            allowCleartext = BuildConfig.DEBUG,
        )
        updater = AppUpdater(userAgent = "MyLDRemote-Android/${BuildConfig.VERSION_NAME}")
    }
}
