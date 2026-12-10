package dev.lazyshell.ide

import java.nio.file.Files
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class LocatorTest {
    @Test
    fun `socket id matches the daemon's FNV-1a`() {
        // Same vector as src/paths.rs.
        assertEquals("9de142e9644fd09d", Locator.projectId(java.nio.file.Path.of("/home/thomas/workspace/flex/lazyshell.yml")))
    }

    @Test
    fun `config is found in a parent up to home`() {
        val home = Files.createTempDirectory("home")
        val project = Files.createDirectories(home.resolve("work/app/src"))
        val config = Files.writeString(home.resolve("work/lazyshell.yaml"), "sessions: []")
        assertEquals(config.toRealPath(), Locator.findConfig(project, home))
    }

    @Test
    fun `yml wins over yaml`() {
        val home = Files.createTempDirectory("home")
        Files.writeString(home.resolve("lazyshell.yaml"), "")
        val yml = Files.writeString(home.resolve("lazyshell.yml"), "")
        assertEquals(yml.toRealPath(), Locator.findConfig(home, home))
    }

    @Test
    fun `outside home only the folder itself is searched`() {
        val home = Files.createTempDirectory("home")
        val outside = Files.createTempDirectory("outside")
        val inner = Files.createDirectories(outside.resolve("inner"))
        Files.writeString(outside.resolve("lazyshell.yml"), "")
        assertNull(Locator.findConfig(inner, home))
    }
}
