package com.ardia.android.ui

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class NoticeOverScreensGuardTest {
    @Test
    fun aMessageIsDrawnAboveTheOpenLibraryArchiveOrSettings() {
        val root = File("src/main/kotlin/com/ardia/android/ui/AppRoot.kt").readText()
        val lastScreen = root.lastIndexOf("BrowserOverlay(visible = ")
        val above = root.indexOf("if (screenOpen) {", lastScreen)
        assertTrue(
            "Draw the message after every BrowserOverlay, or the open screen hides it.",
            lastScreen > 0 && above > 0 && root.substring(above).substringBefore("NativeOnboarding").contains("SnackbarHost("),
        )
    }

    @Test
    fun aMessageAboveTheBarLeavesRoomForTheMiniPlayer() {
        val messages = File("src/main/kotlin/com/ardia/android/ui").walk().filter { it.extension == "kt" }
            .flatMap { file -> file.readText().split("SnackbarHost(").drop(1).map { file.name to it.substringBefore("Snackbar(it)") } }
            .filter { (_, placed) -> "Bar.height" in placed }
            .toList()
        assertEquals(setOf("AppRoot.kt", "TabDeckMenus.kt"), messages.map { it.first }.toSet())
        assertEquals(
            "Add miniPlayerRoom to the bottom padding, or the mini player covers the message and its button.",
            emptyList<String>(),
            messages.filterNot { (_, placed) -> "miniPlayerRoom(" in placed }.map { it.first },
        )
    }
}
