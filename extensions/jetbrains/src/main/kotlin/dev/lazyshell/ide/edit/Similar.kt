package dev.lazyshell.ide.edit

/** "Did you mean …?": the existing name closest to a misspelt one. */
object Similar {
    fun closest(name: String, candidates: Collection<String>): String? {
        val limit = if (name.length <= 3) 1 else 2
        return candidates.filter { it != name }
            .map { it to distance(name.lowercase(), it.lowercase()) }
            .filter { it.second <= limit }
            .minByOrNull { it.second }?.first
    }

    /** Levenshtein distance. */
    fun distance(a: String, b: String): Int {
        var previous = IntArray(b.length + 1) { it }
        for (i in 1..a.length) {
            val current = IntArray(b.length + 1).also { it[0] = i }
            for (j in 1..b.length) {
                current[j] = minOf(previous[j] + 1, current[j - 1] + 1, previous[j - 1] + if (a[i - 1] == b[j - 1]) 0 else 1)
            }
            previous = current
        }
        return previous[b.length]
    }
}
