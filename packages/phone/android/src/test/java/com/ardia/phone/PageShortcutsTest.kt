package com.ardia.phone

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageShortcutsTest {
    private val page = "https://shop.example/item?id=7"

    @Test
    fun aHostilePageTitleReachesTheLauncherAsOneBoundedLine() {
        val hostile = listOf("\r", "\n", "\r\n", "\u000C", "\u000B", "\u0085", " ", " ", "\u0000", "﻿", "\uD800", "\uDC00", "‮", "​", "")
        for (breaker in hostile) assertEquals(breaker, "Shop Item", PageShortcuts.label("Shop${breaker}${breaker}Item$breaker", page))
        val overlong = PageShortcuts.label("😀".repeat(500), page)
        assertEquals(PageShortcuts.LABEL_LIMIT, overlong.codePointCount(0, overlong.length))
        assertTrue(overlong.endsWith("…"))
        assertEquals("shop.example", PageShortcuts.label(" \n\u0000﻿ ", page))
    }

    @Test
    fun aShortcutOpensOnlyAWebAddressOnTheShownPagesHost() {
        assertEquals(page, PageShortcuts.destination(page, "https://shop.example/item?id=7&utm_source=x"))
        assertNull(PageShortcuts.destination("https:///", page))
        assertNull(PageShortcuts.destination("https://other.example/", page))
        assertNull(PageShortcuts.destination("javascript:alert(1)", page))
        assertNull(PageShortcuts.destination("ardia://open?url=https://shop.example/", page))
        assertNull(PageShortcuts.destination(page, null))
    }
}
