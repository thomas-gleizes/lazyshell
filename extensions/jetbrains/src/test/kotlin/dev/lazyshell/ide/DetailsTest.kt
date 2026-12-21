package dev.lazyshell.ide

import java.nio.file.Path
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class DetailsTest {
    @Test
    fun `sizes and durations are readable`() {
        assertEquals("512 B", Format.memory(512))
        assertEquals("12 KiB", Format.memory(12 * 1024L))
        assertEquals("5.3 MiB", Format.memory((5.3 * 1024 * 1024).toLong()))
        assertEquals("1.5 GiB", Format.memory((1.5 * 1024 * 1024 * 1024).toLong()))
        assertEquals("42s", Format.duration(42_000))
        assertEquals("3m 5s", Format.duration(185_000))
        assertEquals("2h 3m", Format.duration(2 * 3_600_000L + 3 * 60_000L))
        assertEquals("1d 1h", Format.duration(25 * 3_600_000L))
    }

    @Test
    fun `uptime shows only while the session runs`() {
        val running = Session("a", null, "g", "running", "running", 1, false, 1, null, null, emptyList(), "x", null, uptimeMs = 125_000)
        assertEquals("up 2m 5s", Format.uptime(running))
        assertEquals("", Format.uptime(running.copy(stateKind = "exited", stateLabel = "exited (0)")))
        assertEquals("", Format.uptime(running.copy(uptimeMs = null)))
        assertEquals("", Format.uptime(null))
    }

    @Test
    fun `secrets are masked until revealed`() {
        for (name in listOf("DB_PASSWORD", "api_token", "AWS_SECRET_ACCESS_KEY", "JWT_PRIVATE_KEY", "Authorization")) {
            assertTrue(Secrets.looksSecret(name), name)
            assertEquals(Secrets.MASK, Secrets.display(name, "hunter2", reveal = false))
            assertEquals("hunter2", Secrets.display(name, "hunter2", reveal = true))
        }
        for (name in listOf("PORT", "NODE_ENV", "SPRING_PROFILES_ACTIVE")) {
            assertFalse(Secrets.looksSecret(name), name)
            assertEquals("8080", Secrets.display(name, "8080", reveal = false))
        }
        assertEquals("", Secrets.display("TOKEN", "", reveal = false)) // an empty value hides nothing
    }

    private fun session(name: String, kind: String, code: Int? = null) = Session(
        name, null, "g", kind, kind, 1, false, null, null, null, emptyList(), "", null, exitCode = code,
    )

    @Test
    fun `the status bar counts running and failed sessions`() {
        val config = Path.of("/x/lazyshell.yml")
        val sessions = listOf(
            session("a", "running"), session("b", "running"), session("c", "exited", 1),
            session("d", "exited", 0), session("e", "not_ready"),
        )
        val status = Status.Connected(config, Endpoint.Local(Path.of("/s")), sessions)
        assertEquals("lazyshell: 2/5 running · 2 failed", StatusSummary.text(status))
        assertEquals("lazyshell: 1/1 running", StatusSummary.text(status.copy(sessions = listOf(session("a", "running")))))
        assertEquals("lazyshell: stopped", StatusSummary.text(Status.NoDaemon(config)))
        assertEquals("", StatusSummary.text(Status.NoConfig))
        assertTrue("c: exited" in StatusSummary.tooltip(status))
    }
}
