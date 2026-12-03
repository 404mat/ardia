package com.ardia.phone

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.net.Uri
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import com.ardia.browser.BrowserUrl
import com.ardia.browser.Page
import com.ardia.design.FaviconPixels
import com.ardia.design.FaviconTone
import com.ardia.design.HttpFaviconFetcher
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal object PageShortcuts {
    private const val ADAPTIVE_SIDE = 216
    private const val GLYPH_SIDE = 96
    private const val LIGHT_GLYPH_BACKDROP = 0xFF202124.toInt()
    private val fetcher = HttpFaviconFetcher()

    fun label(title: String, address: String): String = title.trim().ifEmpty { BrowserUrl.rawHost(address) ?: address }

    suspend fun pin(context: Context, page: Page, address: String, title: String): Boolean {
        if (page.isPrivate || !PagePrinting.printable(address) || !ShortcutManagerCompat.isRequestPinShortcutSupported(context)) return false
        val state = page.state.value
        val glyph = withContext(Dispatchers.IO) { state.faviconUrl?.let(::fetched) } ?: state.favicon
        val shortcut = ShortcutInfoCompat.Builder(context, "page-${UUID.randomUUID()}")
            .setShortLabel(label(title, address))
            .setLongLabel(label(title, address))
            .setIcon(glyph?.let(::adaptive) ?: IconCompat.createWithResource(context, context.applicationInfo.icon))
            .setIntent(Intent(Intent.ACTION_VIEW, Uri.parse(address)).setPackage(context.packageName))
            .build()
        return runCatching { ShortcutManagerCompat.requestPinShortcut(context, shortcut, null) }.getOrDefault(false)
    }

    private fun fetched(iconUrl: String): Bitmap? {
        if (!BrowserUrl.isWeb(iconUrl)) return null
        val bytes = fetcher.fetch(iconUrl) ?: return null
        return FaviconPixels.decode(bytes, GLYPH_SIDE)
    }

    private fun adaptive(glyph: Bitmap): IconCompat {
        val tile = Bitmap.createBitmap(ADAPTIVE_SIDE, ADAPTIVE_SIDE, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(tile)
        canvas.drawColor(if (FaviconTone.measure(glyph) == FaviconTone.LightOnClear) LIGHT_GLYPH_BACKDROP else Color.WHITE)
        val inset = (ADAPTIVE_SIDE - GLYPH_SIDE) / 2
        canvas.drawBitmap(glyph, null, Rect(inset, inset, inset + GLYPH_SIDE, inset + GLYPH_SIDE), Paint(Paint.FILTER_BITMAP_FLAG))
        return IconCompat.createWithAdaptiveBitmap(tile)
    }
}
