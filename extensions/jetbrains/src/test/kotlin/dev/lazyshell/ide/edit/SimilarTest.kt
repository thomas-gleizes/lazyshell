package dev.lazyshell.ide.edit

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class SimilarTest {
    @Test
    fun `finds the closest name within a small distance`() {
        assertEquals("postgres", Similar.closest("postgre", listOf("postgres", "redis")))
        assertEquals("db", Similar.closest("dbb", listOf("db", "cache")))
        assertEquals("api", Similar.closest("API", listOf("api")))
    }

    @Test
    fun `suggests nothing when nothing is close`() {
        assertNull(Similar.closest("ghost", listOf("db", "cache")))
        assertNull(Similar.closest("ab", listOf("xyz"))) // short names: one edit at most
        assertNull(Similar.closest("db", listOf("db"))) // the name itself is not a suggestion
    }

    @Test
    fun `levenshtein distance`() {
        assertEquals(3, Similar.distance("kitten", "sitting"))
        assertEquals(0, Similar.distance("a", "a"))
        assertEquals(2, Similar.distance("", "ab"))
    }
}
