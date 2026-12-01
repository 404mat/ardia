package com.ardia.sync

import java.security.PublicKey

data class LoginConnection(val id: String, val serial: Long)

fun interface PasswordKeyWrapper {
    fun wrap(public: PublicKey, binding: ByteArray): ByteArray?
}

interface LoginSink {
    fun session(connection: LoginConnection?): Boolean

    fun mirror(connection: LoginConnection, owners: List<SyncedLoginOwner>?, truncated: Boolean, profiles: List<SyncedProfile>, current: Boolean, wrapper: PasswordKeyWrapper)

    fun revoke(): Boolean

    companion object {
        val none = object : LoginSink {
            override fun session(connection: LoginConnection?) = true

            override fun mirror(connection: LoginConnection, owners: List<SyncedLoginOwner>?, truncated: Boolean, profiles: List<SyncedProfile>, current: Boolean, wrapper: PasswordKeyWrapper) = Unit

            override fun revoke() = true
        }
    }
}
