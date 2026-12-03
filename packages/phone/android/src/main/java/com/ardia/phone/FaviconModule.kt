package com.ardia.phone

import android.graphics.Bitmap
import android.util.Base64
import com.ardia.browser.BrowserUrl
import com.ardia.design.FaviconPixels
import com.ardia.design.FaviconTone
import com.ardia.design.HttpFaviconFetcher
import expo.modules.kotlin.functions.Coroutine
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.ByteArrayOutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class FaviconModule : Module() {
    private val fetcher = HttpFaviconFetcher()

    override fun definition() = ModuleDefinition {
        Name("ArdiaPhoneFavicons")

        AsyncFunction("look") Coroutine { url: String, dark: Boolean, site: String? ->
            val seen = seen(url, site) ?: return@Coroutine null
            FaviconPayloads.look(seen.tone, dark, seen.image)
        }
    }

    private class Seen(val tone: FaviconTone, val image: String)

    private suspend fun seen(url: String, site: String?): Seen? {
        if (!BrowserUrl.isWeb(url)) return null
        val key = "${site.orEmpty()} $url"
        synchronized(known) { known[key] }?.let { return it }
        val seen = withContext(Dispatchers.IO) {
            val bytes = fetcher.fetch(url, site) ?: return@withContext null
            val bitmap = FaviconPixels.decode(bytes, PREPARED_SIDE) ?: return@withContext null
            try {
                val png = ByteArrayOutputStream().use { out ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                    out.toByteArray()
                }
                Seen(FaviconTone.measure(bitmap), "data:image/png;base64," + Base64.encodeToString(png, Base64.NO_WRAP))
            } finally {
                bitmap.recycle()
            }
        } ?: return null
        synchronized(known) { known[key] = seen }
        return seen
    }

    private companion object {
        const val PREPARED_SIDE = 96
        const val REMEMBERED = 300

        val known = object : LinkedHashMap<String, Seen>(64, 0.75f, true) {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Seen>?): Boolean = size > REMEMBERED
        }
    }
}
