package com.ardia.logins

import java.io.File
import java.nio.file.Files
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginVaultTest {
    private val directory: File = Files.createTempDirectory("vault").toFile()
    private val keys = SoftwareLoginKeys().also { it.create() }
    private val vault = LoginVault(directory, keys)

    private fun sealed(origin: String, username: String, password: String, generation: Long = 1, owner: String = "p1") =
        vault.seal(generation, LoginVault.recordId(owner, origin, username), owner, origin, username, "Personal", LoginVault.digest(password), password.toCharArray())!!

    @Test
    fun aSealedEntryOpensOnlyWithTheKeyAndItsOwnGenerationAndNeverHoldsPlaintext() {
        val entry = sealed("https://shop.example", "ada", "correct horse")
        assertTrue(vault.writeStore(vault.encoded(1, listOf(entry))!!))
        assertFalse(File(directory, LoginVault.STORE).readText().contains("correct horse"))
        assertEquals("correct horse", vault.open(entry, 1, keys.decrypter())?.let { String(it) })
        assertNull(vault.open(entry, 2, keys.decrypter()))
        assertEquals(1, vault.readEntries(1)?.size)
        assertNull(vault.readEntries(2))
    }

    @Test
    fun swappedOrTruncatedEntriesNeverOpenAWrongPassword() {
        val shop = sealed("https://shop.example", "ada", "correct horse")
        val bank = sealed("https://bank.example:8443", "luke", "hunter2")
        val swapped = shop.copy(wrapped = bank.wrapped, box = bank.box)
        assertNull(vault.open(swapped, 1, keys.decrypter()))
        assertNull(vault.open(shop.copy(box = shop.box.take(10)), 1, keys.decrypter()))
        assertNull(vault.entry(shop.copy(id = LoginVault.recordId("p2", shop.origin, shop.username)), 1))
        File(directory, LoginVault.STORE).writeText("{\"version\":3")
        assertNull(vault.readEntries(1))
    }

    @Test
    fun aStoreWrittenUnderAnotherKeyIsNotRead() {
        assertTrue(vault.writeStore(vault.encoded(1, listOf(sealed("https://shop.example", "ada", "x")))!!))
        keys.delete()
        keys.create()
        assertNull(vault.readEntries(1))
    }

    @Test
    fun theWriterRefusesWhatTheReaderWouldRefuse() {
        assertNull(vault.seal(1, LoginVault.recordId("p1", "https://shop.example", "ada"), "p1", "https://shop.example", "ada", null, "v", CharArray(0)))
        assertNull(vault.seal(1, LoginVault.recordId("p1", "https://shop.example", "ada"), "p1", "https://shop.example", "ada", null, "v", CharArray(LoginVault.MOST_PASSWORD + 1) { 'a' }))
        assertNull(vault.seal(1, "wrong-id-wrong-id-wron", "p1", "https://shop.example", "ada", null, "v", "x".toCharArray()))
        assertNull(vault.seal(1, LoginVault.recordId("p1", "http://shop.example", "ada"), "p1", "http://shop.example", "ada", null, "v", "x".toCharArray()))
        assertNull(vault.encoded(1, List(30_000) { sealed("https://s$it.example", "u", "p") }))
    }

    @Test
    fun wipeRemovesTheStoreAndTheKeyAndSaysWhenItCouldNot() {
        assertTrue(vault.writeStore(vault.encoded(1, listOf(sealed("https://shop.example", "ada", "x")))!!))
        keys.stuck = true
        assertFalse(vault.wipe())
        assertFalse(File(directory, LoginVault.STORE).exists())
        keys.stuck = false
        assertTrue(vault.wipe())
        assertFalse(vault.holdsAnything())
    }

    @Test
    fun theStateFileHoldsTheGenerationAndTheConnectionOnly() {
        assertEquals(VaultState(), vault.readState())
        assertTrue(vault.writeState(VaultState(7, "s1")))
        assertEquals(VaultState(7, "s1"), vault.readState())
        assertEquals(setOf("generation", "connection"), JSONObject(File(directory, LoginVault.STATE).readText()).keys().asSequence().toSet())
        File(directory, LoginVault.STATE).writeText("{")
        assertNull(vault.readState())
    }
}
