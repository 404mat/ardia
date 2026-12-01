package com.ardia.blocking

internal object Preparser {
    private val tokens = setOf("ext_ublock", "env_chromium", "env_mobile", "cap_user_stylesheet")
    private const val LONGEST_EXPRESSION = 256
    private const val DEEPEST_NESTING = 16

    fun holds(expression: String): Boolean {
        if (expression.length > LONGEST_EXPRESSION) return false
        val reader = Reader(expression.filterNot { it.isWhitespace() })
        val value = reader.either() ?: return false
        return value && reader.index == reader.text.length
    }

    class Blocks {
        private val conditions = ArrayList<Pair<Boolean, Boolean>>()

        val applies: Boolean get() = conditions.lastOrNull()?.let { it.first && it.second } ?: true

        fun directive(line: String): Boolean {
            when {
                line.startsWith("!#if ") -> conditions += applies to (applies && holds(line.substring(5)))
                line.startsWith("!#else") -> conditions.removeLastOrNull()?.let { conditions += it.first to !it.second }
                line.startsWith("!#endif") -> conditions.removeLastOrNull()
                else -> return false
            }
            return true
        }
    }

    private class Reader(val text: String) {
        var index = 0
        private var depth = 0

        private fun take(symbol: String): Boolean {
            if (!text.startsWith(symbol, index)) return false
            index += symbol.length
            return true
        }

        fun either(): Boolean? {
            var value = both() ?: return null
            while (take("||")) value = (both() ?: return null) || value
            return value
        }

        private fun both(): Boolean? {
            var value = single() ?: return null
            while (take("&&")) value = (single() ?: return null) && value
            return value
        }

        private fun single(): Boolean? {
            depth++
            try {
                if (depth > DEEPEST_NESTING) return null
                if (take("!")) return single()?.not()
                if (take("(")) {
                    val value = either() ?: return null
                    return if (take(")")) value else null
                }
                val start = index
                while (index < text.length && (text[index].isLetterOrDigit() || text[index] == '_')) index++
                if (index == start) return null
                return text.substring(start, index) in tokens
            } finally {
                depth--
            }
        }
    }
}
