package com.ardia.sync

interface LoginSink {
    fun session(id: String?): Boolean

    fun mirror(session: String, owners: List<SyncedLoginOwner>?, profiles: List<SyncedProfile>, current: Boolean, open: (SyncedLogin) -> CharArray?, force: Boolean)

    fun revoke(): Boolean

    companion object {
        val none = object : LoginSink {
            override fun session(id: String?) = true

            override fun mirror(session: String, owners: List<SyncedLoginOwner>?, profiles: List<SyncedProfile>, current: Boolean, open: (SyncedLogin) -> CharArray?, force: Boolean) = Unit

            override fun revoke() = true
        }
    }
}
