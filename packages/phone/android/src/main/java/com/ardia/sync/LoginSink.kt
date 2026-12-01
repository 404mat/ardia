package com.ardia.sync

data class LoginConnection(val id: String, val serial: Long)

interface LoginSink {
    fun session(connection: LoginConnection?): Boolean

    fun mirror(connection: LoginConnection, owners: List<SyncedLoginOwner>?, profiles: List<SyncedProfile>, current: Boolean, open: (SyncedLogin) -> CharArray?, force: Boolean)

    fun revoke(): Boolean

    companion object {
        val none = object : LoginSink {
            override fun session(connection: LoginConnection?) = true

            override fun mirror(connection: LoginConnection, owners: List<SyncedLoginOwner>?, profiles: List<SyncedProfile>, current: Boolean, open: (SyncedLogin) -> CharArray?, force: Boolean) = Unit

            override fun revoke() = true
        }
    }
}
