package dev.lazyshell.ide

import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertNull

class WslTest {
    @Test
    fun `parses both UNC prefixes`() {
        assertEquals(Wsl.Location("Ubuntu", "/home/me/app"), Wsl.parse("""\\wsl.localhost\Ubuntu\home\me\app"""))
        assertEquals(Wsl.Location("Debian", "/home/me"), Wsl.parse("""\\wsl${'$'}\Debian\home\me"""))
        assertEquals(Wsl.Location("Ubuntu", "/"), Wsl.parse("""\\wsl.localhost\Ubuntu"""))
    }

    @Test
    fun `ordinary paths are not WSL`() {
        assertNull(Wsl.parse("/home/me/app"))
        assertNull(Wsl.parse("""C:\Users\me\app"""))
        assertNull(Wsl.parse("""\\server\share\app"""))
    }

    @Test
    fun `home is the first two segments under home or root`() {
        assertEquals("/home/me", Wsl.homeOf("/home/me/work/app"))
        assertEquals("/home/me", Wsl.homeOf("/home/me"))
        assertEquals("/root", Wsl.homeOf("/root/x"))
        assertNull(Wsl.homeOf("/srv/app"))
        assertNull(Wsl.homeOf("/home"))
    }

    @Test
    fun `command runs in the config folder with lazyshell on the PATH and no double quote`() {
        val command = Wsl.command("Ubuntu", "/home/me/app", "lazyshell api")
        assertEquals(listOf("wsl.exe", "-d", "Ubuntu", "--cd", "/home/me/app", "--exec", "sh", "-c"), command.take(8))
        assertContains(command.last(), ".local/bin")
        assertEquals(false, command.any { '"' in it })
    }

    @Test
    fun `a Linux path seen from Windows`() {
        assertEquals("""\\wsl.localhost\Ubuntu\home\me\a.kt""", Wsl.toWindowsPath("Ubuntu", "/home/me/a.kt"))
        // And back: what the UNC parser reads is what was built.
        assertEquals(Wsl.Location("Ubuntu", "/home/me/a.kt"), Wsl.parse(Wsl.toWindowsPath("Ubuntu", "/home/me/a.kt")))
    }
}
