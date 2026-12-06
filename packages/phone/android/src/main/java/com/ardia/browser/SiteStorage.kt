package com.ardia.browser

import android.annotation.SuppressLint
import android.webkit.WebStorage
import androidx.webkit.WebStorageCompat
import androidx.webkit.WebViewFeature
import kotlin.coroutines.resume
import kotlinx.coroutines.suspendCancellableCoroutine

internal object SiteStorage {
    @SuppressLint("RequiresFeature")
    suspend fun deleteAll() {
        val storage = WebStorage.getInstance()
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DELETE_BROWSING_DATA)) {
            storage.deleteAllData()
            return
        }
        suspendCancellableCoroutine { continuation ->
            WebStorageCompat.deleteBrowsingData(storage) { continuation.resume(Unit) }
        }
    }
}
