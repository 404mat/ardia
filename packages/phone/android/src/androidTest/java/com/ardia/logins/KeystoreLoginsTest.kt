package com.ardia.logins

import android.app.KeyguardManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.ardia.sync.LoginConnection
import com.ardia.sync.SyncedLogin
import com.ardia.sync.SyncedLoginKey
import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile
import com.ardia.sync.core.SyncKeys
import java.io.File
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class KeystoreLoginsTest {
    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext
    private val keys = KeystoreLoginKeys("Ardia Logins Test Key")
    private val directory get() = File(context.noBackupFilesDir, "LoginsTest")
    private val sync = SyncKeys(ByteArray(32) { it.toByte() })
    private val shop = SyncedLogin("https://shop.example", "ada", sync.sealPassword("correct horse", "https://shop.example", "ada"))
    private val open = { login: SyncedLogin -> runCatching { sync.openPasswordChars(login.sealed, login.origin, login.username) }.getOrNull() }

    @After
    fun cleanUp() {
        keys.delete()
        directory.deleteRecursively()
    }

    private val secure: Boolean get() = context.getSystemService(KeyguardManager::class.java).isDeviceSecure

    private fun mirror(): LoginMirror {
        val mirror = LoginMirror(LoginVault(directory, keys), object : LoginConditions {
            override fun switchedOn() = true

            override fun lockReady() = secure
        })
        assertTrue(mirror.session(LoginConnection("s1", 1)))
        mirror.mirror(
            LoginConnection("s1", 1),
            listOf(SyncedLoginOwner("p1", true, listOf(SyncedLoginKey(shop.origin, shop.username)), listOf(shop))),
            listOf(SyncedProfile(syncId = "p1", name = "Personal", isDefault = true, loginsOwner = "p1")),
            true,
            open,
            true,
        )
        return mirror
    }

    @Test
    fun withoutAScreenLockNoKeyIsMadeAndNothingIsStored() {
        assumeTrue(!secure)
        val mirror = mirror()
        assertEquals(0, mirror.offerable)
        assertEquals(LoginKeyState.MISSING, keys.state())
        assertFalse(File(directory, LoginVault.STORE).exists())
    }

    @Test
    fun withAScreenLockTheMirrorIsWrittenUnattendedNeedsTheUserToOpenAndARevokeLeavesNothing() {
        assumeTrue(secure)
        val mirror = mirror()
        assertEquals(1, mirror.offerable)
        assertEquals(LoginKeyState.VALID, keys.state())
        val entry = mirror.offers(PageOrigin("shop.example", null)).single()
        assertNull(runCatching { mirror.dispatch(entry, keys.decrypter()) { String(it) } }.getOrNull())
        assertTrue(mirror.revoke())
        assertEquals(LoginKeyState.MISSING, keys.state())
        assertFalse(keys.exists())
        assertFalse(File(directory, LoginVault.STORE).exists())
        assertEquals(0, mirror.offerable)
    }
}
