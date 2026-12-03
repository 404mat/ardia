package com.ardia.browser

import java.io.File
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PageZoomCssTest {
    private val driver = """
const vm = require("vm");
const fs = require("fs");
const steps = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
class CSSStyleSheet { constructor() { this.cssText = ""; } replaceSync(text) { this.cssText = text; } }
const pageSheet = new CSSStyleSheet();
pageSheet.replaceSync("body{color:red}");
const document = { adoptedStyleSheets: [pageSheet] };
const location = { hostname: steps.hostname };
const context = vm.createContext({ document, location, CSSStyleSheet });
const seen = [];
for (const step of steps.scripts) {
  vm.runInContext(step, context);
  seen.push(document.adoptedStyleSheets.map((sheet) => sheet.cssText));
}
console.log(JSON.stringify(seen));
"""

    private fun run(hostname: String, vararg scripts: String): List<List<String>> {
        val folder = kotlin.io.path.createTempDirectory("page-zoom-css").toFile()
        try {
            val steps = File(folder, "steps.json").apply { writeText(JSONObject().put("hostname", hostname).put("scripts", JSONArray(scripts.toList())).toString()) }
            val drive = File(folder, "drive.js").apply { writeText(driver) }
            val process = ProcessBuilder("node", drive.absolutePath, steps.absolutePath).redirectErrorStream(true).start()
            val output = process.inputStream.bufferedReader().readText()
            assertTrue("node finished", process.waitFor(30, TimeUnit.SECONDS))
            assertEquals(output, 0, process.exitValue())
            val rows = JSONArray(output.trim().lines().last())
            return (0 until rows.length()).map { row -> rows.getJSONArray(row).let { sheets -> (0 until sheets.length()).map(sheets::getString) } }
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun aLevelZoomsTheWholeRootAndKeepsThePagesOwnSheets() {
        val seen = run("example.com", PageZoomCss.script("example.com", 1.25))
        assertEquals(listOf(listOf("body{color:red}", "html{zoom:1.25 !important}")), seen)
    }

    @Test
    fun aChangedLevelRewritesTheSameSheetAndHundredPercentEmptiesIt() {
        val seen = run(
            "example.com",
            PageZoomCss.script("example.com", 1.5),
            PageZoomCss.script("example.com", 0.85),
            PageZoomCss.script("example.com", 1.0),
            PageZoomCss.script("example.com", 1.25),
        )
        assertEquals(
            listOf(
                listOf("body{color:red}", "html{zoom:1.5 !important}"),
                listOf("body{color:red}", "html{zoom:0.85 !important}"),
                listOf("body{color:red}", ""),
                listOf("body{color:red}", "html{zoom:1.25 !important}"),
            ),
            seen,
        )
    }

    @Test
    fun theWwwHostAndATrailingDotMatchTheSiteTheLevelWasSavedFor() {
        assertEquals("html{zoom:1.5 !important}", run("www.mozilla.org", PageZoomCss.script(BrowserUrl.host("https://www.mozilla.org/"), 1.5)).single().last())
        assertEquals("html{zoom:1.5 !important}", run("Example.com.", PageZoomCss.script("example.com", 1.5)).single().last())
    }

    @Test
    fun aDocumentOnAnotherHostIsLeftAlone() {
        assertEquals(listOf(listOf("body{color:red}")), run("other.example", PageZoomCss.script("example.com", 1.5)))
    }

    @Test
    fun hundredPercentOnAFreshPageAddsNoSheet() {
        assertEquals(listOf(listOf("body{color:red}")), run("example.com", PageZoomCss.script("example.com", 1.0)))
    }

    @Test
    fun aLevelThatIsNotANumberOrOutOfRangeNeverReachesThePageAsWritten() {
        assertEquals(listOf(listOf("body{color:red}")), run("example.com", PageZoomCss.script("example.com", Double.NaN)))
        assertEquals("html{zoom:3.0 !important}", run("example.com", PageZoomCss.script("example.com", 1e9)).single().last())
        assertEquals(listOf(listOf("body{color:red}")), run("example.com", PageZoomCss.script("example.com", -4.0)))
        assertEquals("html{zoom:0.5 !important}", run("example.com", PageZoomCss.script("example.com", 0.1)).single().last())
    }

    @Test
    fun aHostileHostStaysAQuotedString() {
        val hostile = "x\"';}alert(1);//</script>"
        assertEquals(listOf(listOf("body{color:red}")), run("example.com", PageZoomCss.script(hostile, 1.5)))
    }
}
