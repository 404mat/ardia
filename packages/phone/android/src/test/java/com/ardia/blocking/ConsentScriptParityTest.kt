package com.ardia.blocking

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test

class ConsentScriptParityTest {
    private val iphoneScripts = File("../ios/ArdiaKit/Sources/ArdiaBrowser/Blocking/BlockingScripts.swift")
    private val iphonePermissionCheck = setOf(
        "let allowed = false;",
        "try { allowed = await window.webkit.messageHandlers.ardiaBlocking.postMessage({ type: \"consent\" }); } catch (e) { return; }",
        "if (!allowed) return;",
    )

    @Test
    fun consentScriptIsTheIphonesApartFromItsPermissionCheck() {
        val source = iphoneScripts.readText()
        val start = source.indexOf('\n', source.indexOf("static let consent = #\"\"\"")) + 1
        val end = source.indexOf("\"\"\"#", start)
        val iphone = source.substring(start, end).trimEnd().split('\n').map { it.removePrefix("  ") }
        val withoutCheck = iphone.filterNot { it.trim() in iphonePermissionCheck }
        assertEquals(iphone.size - iphonePermissionCheck.size, withoutCheck.size)
        assertEquals(BlockingScripts.consent.trimEnd().split('\n'), withoutCheck)
    }
}
