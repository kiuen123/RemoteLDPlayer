package com.myldremote.data

import android.content.Context
import com.myldremote.domain.StreamPreset

class PreferencesStore(context: Context) {
    private val prefs = context.getSharedPreferences("ldr_prefs", Context.MODE_PRIVATE)

    var hostUrl: String
        get() = prefs.getString(KEY_HOST_URL, "") ?: ""
        set(value) {
            prefs.edit().putString(KEY_HOST_URL, value.trim().trimEnd('/')).apply()
        }

    var lastUsername: String
        get() = prefs.getString(KEY_USERNAME, "") ?: ""
        set(value) {
            prefs.edit().putString(KEY_USERNAME, value.trim()).apply()
        }

    var preferredPreset: Int
        get() = prefs.getInt(KEY_PRESET, StreamPreset.DEFAULT).coerceIn(0, StreamPreset.LAST)
        set(value) {
            prefs.edit().putInt(KEY_PRESET, value).apply()
        }

    /** The version that the user put off; it is not offered again at start. */
    var postponedUpdate: String
        get() = prefs.getString(KEY_POSTPONED_UPDATE, "") ?: ""
        set(value) {
            prefs.edit().putString(KEY_POSTPONED_UPDATE, value).apply()
        }

    private companion object {
        const val KEY_HOST_URL = "host_url"
        const val KEY_USERNAME = "username"
        const val KEY_PRESET = "preset"
        const val KEY_POSTPONED_UPDATE = "postponed_update"
    }
}
