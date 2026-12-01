package com.ardia.logins

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.PublicKey
import java.security.spec.RSAKeyGenParameterSpec
import java.security.spec.X509EncodedKeySpec
import javax.crypto.Cipher

class KeystoreLoginKeys(private val alias: String = ALIAS) : LoginKeys {
    override fun state(): LoginKeyState {
        val store = keyStore()
        if (!store.containsAlias(alias)) return LoginKeyState.MISSING
        val private = store.getKey(alias, null) as? PrivateKey ?: return LoginKeyState.MISSING
        return try {
            LoginVault.wrapper(Cipher.DECRYPT_MODE, private)
            LoginKeyState.VALID
        } catch (invalidated: KeyPermanentlyInvalidatedException) {
            LoginKeyState.INVALIDATED
        } catch (other: Exception) {
            LoginKeyState.VALID
        }
    }

    override fun create(): Boolean = try {
        runCatching { keyStore().deleteEntry(alias) }
        val spec = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_DECRYPT)
            .setAlgorithmParameterSpec(RSAKeyGenParameterSpec(KEY_BITS, RSAKeyGenParameterSpec.F4))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_RSA_OAEP)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
            .apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) setUnlockedDeviceRequired(true)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
            }
            .build()
        KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_RSA, PROVIDER).run {
            initialize(spec)
            generateKeyPair()
        }
        true
    } catch (error: Exception) {
        runCatching { keyStore().deleteEntry(alias) }
        false
    }

    override fun publicKey(): PublicKey? = runCatching {
        val certificate = keyStore().getCertificate(alias) ?: return null
        KeyFactory.getInstance("RSA").generatePublic(X509EncodedKeySpec(certificate.publicKey.encoded))
    }.getOrNull()

    override fun decrypter(): Cipher {
        val private = keyStore().getKey(alias, null) as? PrivateKey ?: throw KeyPermanentlyInvalidatedException("the logins key is gone")
        return LoginVault.wrapper(Cipher.DECRYPT_MODE, private)
    }

    override fun delete() {
        runCatching { keyStore().deleteEntry(alias) }
    }

    fun exists(): Boolean = runCatching { keyStore().containsAlias(alias) }.getOrDefault(false)

    private fun keyStore(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    companion object {
        const val ALIAS = "Ardia Logins Key"
        const val AUTHENTICATORS = android.hardware.biometrics.BiometricManager.Authenticators.BIOMETRIC_STRONG or android.hardware.biometrics.BiometricManager.Authenticators.DEVICE_CREDENTIAL
        private const val PROVIDER = "AndroidKeyStore"
        private const val KEY_BITS = 2048
    }
}
