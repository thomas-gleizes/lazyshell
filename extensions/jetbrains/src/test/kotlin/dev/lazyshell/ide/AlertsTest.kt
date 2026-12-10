package dev.lazyshell.ide

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class AlertsTest {
    private fun session(name: String, kind: String, code: Int? = null, wait: String? = null, gaveUp: Int? = null) = Session(
        name, null, "g", kind, kind, 1, false, null, null, null, emptyList(), "", wait, exitCode = code, gaveUp = gaveUp,
    )

    private fun titles(before: List<Session>, after: List<Session>) = Alerts.between(before, after).map { it.title }

    @Test
    fun `a crash is reported once, when it happens`() {
        val running = listOf(session("api", "running"))
        val crashed = listOf(session("api", "exited", code = 1))
        assertEquals(listOf("api exited with code 1"), titles(running, crashed))
        assertTrue(titles(crashed, crashed).isEmpty())
    }

    @Test
    fun `a clean exit, a stop on purpose and a first sight are not alerts`() {
        assertTrue(titles(listOf(session("t", "running")), listOf(session("t", "exited", code = 0))).isEmpty())
        assertTrue(titles(listOf(session("a", "stopping")), listOf(session("a", "exited", code = 143))).isEmpty())
        assertTrue(titles(emptyList(), listOf(session("a", "exited", code = 1))).isEmpty())
    }

    @Test
    fun `a probe that times out, a blocked session and a session that gave up`() {
        assertEquals(listOf("db is not ready"), titles(listOf(session("db", "starting")), listOf(session("db", "not_ready"))))
        val blocked = Alerts.between(listOf(session("api", "waiting")), listOf(session("api", "blocked", wait = "blocked by db"))).single()
        assertEquals("blocked by db", blocked.message)
        assertEquals(false, blocked.fatal)
        assertEquals(
            listOf("w gave up"),
            titles(listOf(session("w", "exited", code = 1)), listOf(session("w", "exited", code = 1, gaveUp = 5))),
        )
    }
}
