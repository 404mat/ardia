package com.ardia.logins

import android.content.Context

class LoginSubmission(val token: String, val id: String, val username: String, val password: CharArray)

data class LoginSubmitGone(val token: String, val id: String)

enum class SaveKind { SAVE, UPDATE }

enum class SaveAnswer { SAVE, NOT_NOW, NEVER }

data class StoredSeal(val username: String, val sealed: String)

object LoginSubmits {
    const val SUBMIT = "loginSubmit:"
    const val GONE = "loginSubmitGone:"
    const val LONGEST_PASSWORD = 4_096
    const val MOST_SUBMIT = 96 + (LONGEST_PASSWORD + LoginRows.LONGEST_USERNAME_BYTES) * 6
    private const val MOST_GONE = 100
    private val HEAD = Regex("^loginSubmit:\\{\"t\":\"([0-9a-f]{32})\",\"s\":\"([0-9a-f]{32})\",\"u\":\"")
    private const val PASSWORD_KEY = "\",\"p\":\""
    private val GONE_REPORT = Regex("^loginSubmitGone:\\{\"t\":\"([0-9a-f]{32})\",\"s\":\"([0-9a-f]{32})\"\\}$")

    fun isSubmit(data: String?): Boolean = data != null && (data.startsWith(SUBMIT) || data.startsWith(GONE))

    fun gone(data: String?): LoginSubmitGone? {
        if (data == null || data.length > MOST_GONE) return null
        val match = GONE_REPORT.matchEntire(data) ?: return null
        return LoginSubmitGone(match.groupValues[1], match.groupValues[2])
    }

    fun parse(data: String?): LoginSubmission? {
        if (data == null || data.length > MOST_SUBMIT) return null
        val head = HEAD.find(data) ?: return null
        val username = CharArray(LoginRows.LONGEST_USERNAME_BYTES)
        val password = CharArray(LONGEST_PASSWORD)
        try {
            val afterUsername = read(data, head.range.last + 1, username) ?: return null
            val usernameText = String(username, 0, afterUsername.second)
            if (!data.startsWith(PASSWORD_KEY, afterUsername.first - 1)) return null
            val afterPassword = read(data, afterUsername.first - 1 + PASSWORD_KEY.length, password) ?: return null
            val length = afterPassword.second
            if (afterPassword.first != data.length - 1 || data[data.length - 1] != '}') return null
            if (length <= 0 || !wellFormed(password, length) || !wellFormed(username, afterUsername.second)) return null
            if (LoginRows.escapedBytes(usernameText) > LoginRows.LONGEST_USERNAME_BYTES) return null
            return LoginSubmission(head.groupValues[1], head.groupValues[2], usernameText, password.copyOf(length))
        } finally {
            password.fill('\u0000')
        }
    }

    private fun read(data: String, from: Int, into: CharArray): Pair<Int, Int>? {
        var at = from
        var length = 0
        while (at < data.length) {
            val char = data[at]
            if (char == '"') return (at + 1) to length
            if (char.code < 0x20) return null
            val decoded = if (char != '\\') {
                at += 1
                char
            } else {
                if (at + 1 >= data.length) return null
                val escape = data[at + 1]
                at += 2
                when (escape) {
                    '"' -> '"'
                    '\\' -> '\\'
                    '/' -> '/'
                    'b' -> '\b'
                    'f' -> '\u000C'
                    'n' -> '\n'
                    'r' -> '\r'
                    't' -> '\t'
                    'u' -> {
                        if (at + 4 > data.length) return null
                        val code = hex(data, at) ?: return null
                        at += 4
                        code.toChar()
                    }
                    else -> return null
                }
            }
            if (length >= into.size) return null
            into[length++] = decoded
        }
        return null
    }

    private fun hex(data: String, at: Int): Int? {
        var value = 0
        for (index in at until at + 4) {
            val digit = Character.digit(data[index], 16)
            if (digit < 0) return null
            value = value * 16 + digit
        }
        return value
    }

    private fun wellFormed(chars: CharArray, length: Int): Boolean {
        var index = 0
        while (index < length) {
            val char = chars[index]
            if (Character.isHighSurrogate(char)) {
                if (index + 1 >= length || !Character.isLowSurrogate(chars[index + 1])) return false
                index += 2
                continue
            }
            if (Character.isLowSurrogate(char)) return false
            index += 1
        }
        return true
    }
}

object LoginSaving {
    const val MOST_NEVER = 500

    fun decide(username: String, sealed: String, stored: List<StoredSeal>?): SaveKind? {
        val same = stored?.filter { it.username == username } ?: return SaveKind.SAVE
        if (same.isEmpty()) return SaveKind.SAVE
        return if (same.any { it.sealed == sealed }) null else SaveKind.UPDATE
    }

    fun neverAfter(list: List<String>, origin: String): List<String> = (list.filter { it != origin } + origin).takeLast(MOST_NEVER)

    fun neverRead(text: String?): List<String> =
        text.orEmpty().split('\n').filter { it.isNotEmpty() && LoginOrigin.parse(it) != null }.distinct().takeLast(MOST_NEVER)
}

class LoginSaveSettings(private val read: (String) -> String?, private val write: (String, String?) -> Boolean, private val readOffers: () -> Boolean, private val writeOffers: (Boolean) -> Boolean) {
    private val offers = LoginSwitch(readOffers, writeOffers)
    private val unsavedNever = LinkedHashSet<String>()

    fun offers(): Boolean = offers.on()

    fun setOffers(on: Boolean): Boolean = offers.set(on)

    @Synchronized
    fun never(): List<String> = (LoginSaving.neverRead(runCatching { read(NEVER) }.getOrNull()) + unsavedNever).distinct().takeLast(LoginSaving.MOST_NEVER)

    fun isNever(origin: String): Boolean = origin in never()

    @Synchronized
    fun addNever(origin: String): Boolean {
        val next = LoginSaving.neverAfter(LoginSaving.neverRead(runCatching { read(NEVER) }.getOrNull()), origin)
        val saved = runCatching { write(NEVER, next.joinToString("\n")) }.getOrDefault(false)
        if (saved) unsavedNever.remove(origin) else unsavedNever.add(origin)
        return saved
    }

    @Synchronized
    fun clearNever(): Boolean {
        val saved = runCatching { write(NEVER, null) }.getOrDefault(false)
        if (saved) unsavedNever.clear()
        return saved
    }

    companion object {
        private const val PREFERENCES = "ardia-logins"
        private const val NEVER = "never-saved"
        private const val OFFERS = "offers-to-save"

        @Volatile
        private var shared: LoginSaveSettings? = null

        fun shared(context: Context): LoginSaveSettings = shared ?: synchronized(this) {
            shared ?: run {
                val preferences = (context.applicationContext ?: context).getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)
                LoginSaveSettings(
                    read = { key -> preferences.getString(key, null) },
                    write = { key, value -> (if (value == null) preferences.edit().remove(key) else preferences.edit().putString(key, value)).commit() },
                    readOffers = { preferences.getBoolean(OFFERS, true) },
                    writeOffers = { on -> preferences.edit().putBoolean(OFFERS, on).commit() },
                ).also { shared = it }
            }
        }
    }
}
