package com.ardia.blocking

data class ListBudget(
    val maxRulesPerList: Int = 250_000,
    val maxCharsPerList: Long = 16_000_000,
    val maxRulesTotal: Int = 500_000,
    val maxCharsTotal: Long = 40_000_000,
)

class FilterListTooLargeException(val listId: String) : Exception("filter list $listId is over its budget")

internal object ListRegex {
    const val MAX_SOURCE_LENGTH = 8_192
    const val MAX_PROGRAM_SIZE = 4_096
    const val MAX_INPUT_LENGTH = 8_192
    const val BASE_STEPS = 500_000
    const val STEPS_PER_CHARACTER = 256

    const val STEPS_PER_RULE_CHECK = 64
    const val MAX_UNINDEXED_PER_LIST = 128
    const val MAX_UNINDEXED_TOTAL = 256

    fun isUnindexed(filter: NetworkFilter): Boolean =
        filter.isRegex && filter.includeDomains.isEmpty() && Tokens.regexCandidates(filter.pattern).isEmpty()

    fun stepsFor(length: Int): Int = BASE_STEPS + STEPS_PER_CHARACTER * minOf(length, MAX_INPUT_LENGTH)
    private const val MAX_REPEAT_PRODUCT = 1_000
    const val MAX_TREE_DEPTH = 1_536
    private const val COMPILE_STACK_BYTES = 32L shl 20
    private val budgetSkips = java.util.concurrent.atomic.AtomicLong()
    private val depthSkips = java.util.concurrent.atomic.AtomicLong()
    private val unreported = java.util.concurrent.atomic.AtomicInteger()

    val rulesSkippedForBudget: Long get() = budgetSkips.get()

    val rulesSkippedForDepth: Long get() = depthSkips.get()

    internal fun countBudgetSkip() {
        budgetSkips.incrementAndGet()
    }

    private fun countDepthSkip() {
        depthSkips.incrementAndGet()
        unreported.incrementAndGet()
    }

    fun takeUnreportedDepthSkips(): Int = unreported.getAndSet(0)

    @Volatile
    private var compilerThread: Thread? = null

    private val compiler: java.util.concurrent.ExecutorService by lazy {
        java.util.concurrent.Executors.newSingleThreadExecutor { task ->
            Thread(null, task, "list-regex-compile", COMPILE_STACK_BYTES).also {
                it.isDaemon = true
                compilerThread = it
            }
        }
    }

    fun compile(source: String, matchCase: Boolean): com.google.re2j.Pattern? {
        if (source.isEmpty() || source.length > MAX_SOURCE_LENGTH || usesQuoting(source)) return null
        val shape = shape(source)
        if (shape.repeatProduct > MAX_REPEAT_PRODUCT) return null
        if (shape.depth > MAX_TREE_DEPTH) {
            countDepthSkip()
            return null
        }
        val pattern = if (Thread.currentThread() === compilerThread) compileHere(source, matchCase) else onCompilerThread(source, matchCase)
        return pattern?.takeIf { it.programSize() <= MAX_PROGRAM_SIZE }
    }

    private fun onCompilerThread(source: String, matchCase: Boolean): com.google.re2j.Pattern? =
        try {
            compiler.submit(java.util.concurrent.Callable { compileHere(source, matchCase) }).get()
        } catch (interrupted: InterruptedException) {
            Thread.currentThread().interrupt()
            null
        } catch (failed: java.util.concurrent.ExecutionException) {
            throw failed.cause ?: failed
        }

    private fun compileHere(source: String, matchCase: Boolean): com.google.re2j.Pattern? =
        try {
            com.google.re2j.Pattern.compile(withoutCaptures(source), if (matchCase) 0 else com.google.re2j.Pattern.CASE_INSENSITIVE)
        } catch (error: com.google.re2j.PatternSyntaxException) {
            null
        } catch (error: RuntimeException) {
            null
        } catch (overflow: StackOverflowError) {
            countDepthSkip()
            null
        }

    internal class Shape(val repeatProduct: Long, val depth: Int)

    internal fun shape(source: String): Shape {
        val outerWorst = ArrayList<Long>()
        val outerDeepest = ArrayList<Int>()
        var worst = 1L
        var deepest = 0
        var index = 0
        var repeatCost = 0

        fun repeatAfter(): Long {
            repeatCost = 0
            if (index >= source.length) return 1L
            return when (source[index]) {
                '*', '+', '?' -> {
                    index++
                    if (index < source.length && (source[index] == '?' || source[index] == '+')) index++
                    repeatCost = 1
                    1L
                }
                '{' -> {
                    val close = source.indexOf('}', index)
                    if (close < 0) return 1L
                    val bounds = source.substring(index + 1, close).split(',').map { it.trim().toLongOrNull() }
                    val value = bounds.filterNotNull().maxOrNull() ?: 1L
                    index = close + 1
                    if (index < source.length && (source[index] == '?' || source[index] == '+')) index++
                    val low = bounds.firstOrNull() ?: 0L
                    val high = bounds.getOrNull(1)
                    repeatCost = when {
                        bounds.size == 1 -> 1
                        high == null -> 2
                        else -> (2 * (high - low).coerceIn(0L, MAX_TREE_DEPTH.toLong()) + 1).toInt()
                    }
                    maxOf(1L, value)
                }
                else -> 1L
            }
        }

        fun place(element: Long, elementDepth: Int) {
            val times = repeatAfter()
            val cap = Long.MAX_VALUE / 4
            worst = maxOf(worst, if (element > cap / times) cap else minOf(element * times, cap))
            deepest = maxOf(deepest, minOf(elementDepth + repeatCost, MAX_TREE_DEPTH * 4))
        }

        fun closeGroup() {
            val inner = worst
            val innerDepth = deepest + 1
            worst = outerWorst.removeAt(outerWorst.size - 1)
            deepest = outerDeepest.removeAt(outerDeepest.size - 1)
            place(inner, innerDepth)
        }

        while (index < source.length) {
            when (source[index]) {
                '(' -> {
                    outerWorst += worst
                    outerDeepest += deepest
                    worst = 1L
                    deepest = 0
                    index++
                }
                ')' -> {
                    index++
                    if (outerWorst.isNotEmpty()) closeGroup()
                }
                '\\' -> {
                    index += 2
                    place(1L, 1)
                }
                '[' -> {
                    val end = classEnd(source, index)
                    index = if (end < 0) source.length else end + 1
                    place(1L, 1)
                }
                else -> {
                    index++
                    place(1L, 1)
                }
            }
        }
        while (outerWorst.isNotEmpty()) closeGroup()
        return Shape(worst, deepest + 2)
    }

    internal fun usesQuoting(source: String): Boolean {
        var index = 0
        while (index < source.length - 1) {
            if (source[index] == '\\') {
                if (source[index + 1] == 'Q' || source[index + 1] == 'E') return true
                index += 2
            } else {
                index++
            }
        }
        return false
    }

    internal fun classEnd(source: String, open: Int, to: Int = source.length): Int {
        var index = open + 1
        if (index < to && source[index] == '^') index++
        if (index < to && source[index] == ']') index++
        while (index < to) {
            when {
                source[index] == '\\' -> index += 2
                source.startsWith("[:", index) -> {
                    val close = source.indexOf(":]", index + 2)
                    index = if (close in 0 until to) close + 2 else index + 1
                }
                source[index] == ']' -> return index
                else -> index++
            }
        }
        return -1
    }

    internal fun dependsOnInputEnd(source: String): Boolean {
        var index = 0
        while (index < source.length) {
            when (source[index]) {
                '\\' -> {
                    if (index + 1 < source.length && source[index + 1] in "zbB") return true
                    index++
                }
                '[' -> {
                    val end = classEnd(source, index)
                    if (end < 0) return true
                    index = end
                }
                '$' -> return true
            }
            index++
        }
        return false
    }

    internal fun withoutCaptures(source: String): String {
        val out = StringBuilder(source.length + 16)
        var index = 0
        while (index < source.length) {
            val char = source[index]
            when {
                char == '\\' && index + 1 < source.length -> {
                    out.append(char).append(source[index + 1])
                    index += 2
                    continue
                }
                char == '[' -> {
                    val end = classEnd(source, index).let { if (it < 0) source.length - 1 else it }
                    out.append(source, index, end + 1)
                    index = end + 1
                    continue
                }
                char == '(' && !source.startsWith("(?", index) -> {
                    out.append("(?:")
                    index++
                    continue
                }
                char == '(' && (source.startsWith("(?P<", index) || (source.startsWith("(?<", index) && index + 3 < source.length && source[index + 3].isLetter())) -> {
                    val close = source.indexOf('>', index)
                    if (close > 0) {
                        out.append("(?:")
                        index = close + 1
                        continue
                    }
                }
            }
            out.append(char)
            index++
        }
        return out.toString()
    }
}
