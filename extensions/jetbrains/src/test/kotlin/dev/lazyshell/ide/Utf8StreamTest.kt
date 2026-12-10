package dev.lazyshell.ide

import kotlin.test.Test
import kotlin.test.assertEquals

class Utf8StreamTest {
    @Test
    fun `a character split between two slices is decoded once complete`() {
        val bytes = "é✓".toByteArray()
        val stream = Utf8Stream()
        var text = ""
        for (b in bytes) text += stream.decode(byteArrayOf(b))
        assertEquals("é✓", text)
    }

    @Test
    fun `invalid bytes are replaced, not fatal`() {
        assertEquals("a�b", Utf8Stream().decode(byteArrayOf('a'.code.toByte(), 0xff.toByte(), 'b'.code.toByte())))
    }
}
