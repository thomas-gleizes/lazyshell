package dev.lazyshell.ide

import com.intellij.testFramework.fixtures.BasePlatformTestCase
import java.io.File
import java.nio.file.Files

class SettingsTest : BasePlatformTestCase() {
    private fun executable(dir: File, name: String) = File(dir, name).apply { writeText("#!/bin/sh\n"); setExecutable(true) }

    fun testConfiguredBinaryWinsAndMustExist() {
        val dir = Files.createTempDirectory("bin").toFile()
        val mine = executable(dir, "mine")
        assertEquals(mine.path, Binary.find(mine.path, null) { "/usr/bin/lazyshell" }.getOrThrow())
        val missing = Binary.find("/nowhere/lazyshell", null) { "/usr/bin/lazyshell" }
        assertTrue(missing.exceptionOrNull()!!.message!!.contains("/nowhere/lazyshell"))
    }

    fun testOtherwisePathThenUsualFolders() {
        val home = Files.createTempDirectory("home").toFile()
        assertEquals("/usr/bin/lazyshell", Binary.find("", home.path) { "/usr/bin/lazyshell" }.getOrThrow())
        assertTrue(Binary.find("", home.path) { null }.isFailure)
        File(home, ".cargo/bin").mkdirs()
        val cargo = executable(File(home, ".cargo/bin"), "lazyshell")
        assertEquals(cargo.path, Binary.find("", home.path) { null }.getOrThrow())
        File(home, ".local/bin").mkdirs()
        val local = executable(File(home, ".local/bin"), "lazyshell")
        assertEquals(local.path, Binary.find("", home.path) { null }.getOrThrow()) // ~/.local/bin before ~/.cargo/bin
    }

    fun testDefaultsAndTheRefreshIntervalIsBounded() {
        val settings = LazyshellSettings()
        assertEquals(1000L, settings.pollMillis)
        assertTrue(settings.state.notifications)
        assertFalse(settings.state.autoStartDaemon)
        settings.state.pollSeconds = 0
        assertEquals(1000L, settings.pollMillis)
        settings.state.pollSeconds = 600
        assertEquals(30_000L, settings.pollMillis)
    }

    fun testSettingsSurviveARestart() {
        val saved = LazyshellSettings().apply {
            state.binaryPath = "/opt/lazyshell"
            state.autoStartDaemon = true
            state.pollSeconds = 5
        }.state
        val reloaded = LazyshellSettings().also { it.loadState(saved) }
        assertEquals("/opt/lazyshell", reloaded.state.binaryPath)
        assertTrue(reloaded.state.autoStartDaemon)
        assertEquals(5_000L, reloaded.pollMillis)
    }

    fun testTheSettingsPageBuilds() {
        val configurable = LazyshellConfigurable()
        try {
            assertNotNull(configurable.createComponent())
        } finally {
            configurable.disposeUIResources()
        }
    }
}
