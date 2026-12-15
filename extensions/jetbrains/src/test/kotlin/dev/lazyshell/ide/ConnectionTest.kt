package dev.lazyshell.ide

import java.net.StandardProtocolFamily
import java.net.UnixDomainSocketAddress
import java.nio.ByteBuffer
import java.nio.channels.Channels
import java.nio.channels.ServerSocketChannel
import java.nio.file.Files
import kotlin.concurrent.thread
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertTrue

/** Talks to a fake daemon that follows docs/api.md. */
class ConnectionTest {
    private fun fakeDaemon(version: Int, reply: (String) -> List<String>): java.nio.file.Path {
        val dir = Files.createTempDirectory("lzsh")
        val socket = dir.resolve("d.sock")
        val server = ServerSocketChannel.open(StandardProtocolFamily.UNIX)
        server.bind(UnixDomainSocketAddress.of(socket))
        thread(isDaemon = true) {
            server.accept().use { ch ->
                val input = Channels.newInputStream(ch)
                val out = Channels.newOutputStream(ch)
                assertEquals("LZJS", String(input.readNBytes(4)))
                input.readNBytes(4)
                out.write("LZJS".toByteArray() + ByteBuffer.allocate(4).putInt(version).array())
                val lines = input.bufferedReader()
                while (true) {
                    val line = lines.readLine() ?: break
                    reply(line).forEach { out.write((it + "\n").toByteArray()) }
                }
            }
        }
        return socket
    }

    @Test
    fun `lists sessions and surfaces daemon errors`() {
        val socket = fakeDaemon(1) { line ->
            if ("\"list\"" in line) listOf(
                """{"id":1,"type":"sessions","sessions":[{"name":"web","title":null,"group":"g",
                "state":{"kind":"exited","code":2},"run_id":3,"outdated":false,"pid":null,
                "usage":{"cpu_percent":1.5,"memory_bytes":1024,"ports":[8080]},"command":"x","wait":null,
                "future_field":true}]}""".replace("\n", ""),
            ) else listOf("""{"type":"error","message":"nope"}""")
        }
        Connection.open(socket).use { conn ->
            val web = conn.sessions().single()
            assertEquals("exited (2)", web.stateLabel)
            assertEquals(listOf(8080), web.ports)
            assertEquals(3L, web.runId)
            assertTrue(!web.isActive)
            assertEquals("nope", assertFailsWith<ApiError> { conn.command("start", "web") }.message)
        }
    }

    @Test
    fun `refuses a daemon speaking another API version`() {
        val socket = fakeDaemon(2) { emptyList() }
        assertEquals(2, assertFailsWith<IncompatibleDaemon> { Connection.open(socket) }.daemonVersion)
    }

    @Test
    fun `a group command names the group, not a session`() {
        val requests = mutableListOf<String>()
        val socket = fakeDaemon(1) { line -> requests += line; listOf("""{"type":"ok"}""") }
        Connection.open(socket).use { conn ->
            conn.groupCommand("restart", "back")
            conn.command("stop", "api")
        }
        assertTrue("\"group\":\"back\"" in requests[0] && "\"session\"" !in requests[0], requests[0])
        assertTrue("\"session\":\"api\"" in requests[1], requests[1])
    }

    @Test
    fun `reads the environment of a session`() {
        val socket = fakeDaemon(1) {
            listOf("""{"type":"env","vars":[{"name":"PORT","value":"8080"},{"name":"TOKEN","value":"x"}]}""")
        }
        Connection.open(socket).use { conn ->
            assertEquals(listOf("PORT" to "8080", "TOKEN" to "x"), conn.env("api"))
        }
    }

    @Test
    fun `reads uptime and restarts`() {
        val json = com.google.gson.JsonParser.parseString(
            """{"name":"a","group":"g","state":{"kind":"running"},"uptime_ms":90000,"restarts":3,"command":"x"}""",
        ).asJsonObject
        val session = Session.parse(json)
        assertEquals(90_000L, session.uptimeMs)
        assertEquals(3, session.restarts)
    }
}
