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
            listOf("""{"type":"env","vars":[{"name":"PORT","value":"8080"},{"name":"TOKEN","value":"x","source":"group"}]}""")
        }
        Connection.open(socket).use { conn ->
            assertEquals(listOf(EnvVar("PORT", "8080"), EnvVar("TOKEN", "x", "group")), conn.env("api"))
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

    @Test
    fun `subscribe carries the filters and the search`() {
        val requests = mutableListOf<String>()
        val socket = fakeDaemon(1) { line -> requests += line; emptyList() }
        Connection.open(socket).use { conn ->
            conn.subscribe("api")
            conn.subscribe("api", listOf("errors"), "boom")
            // The daemon reads line by line: wait until both arrived.
            val deadline = System.currentTimeMillis() + 2000
            while (requests.size < 2 && System.currentTimeMillis() < deadline) Thread.sleep(10)
        }
        assertTrue("filters" !in requests[0] && "grep" !in requests[0], requests[0])
        assertTrue("\"filters\":[\"errors\"]" in requests[1] && "\"grep\":\"boom\"" in requests[1], requests[1])
    }

    @Test
    fun `lists the filters of a session`() {
        val socket = fakeDaemon(1) {
            listOf("""{"type":"filters","filters":[{"name":"errors","description":"include: ERROR"},{"name":"q"}]}""")
        }
        Connection.open(socket).use { conn ->
            assertEquals(listOf(LogFilter("errors", "include: ERROR"), LogFilter("q", "")), conn.filters("api"))
        }
    }

    @Test
    fun `input is sent as base64 and resize as numbers`() {
        val requests = mutableListOf<String>()
        val socket = fakeDaemon(1) { line -> requests += line; listOf("""{"type":"ok"}""") }
        Connection.open(socket).use { conn ->
            conn.input("api", "a\r\u0003".toByteArray())
            conn.resize("api", 24, 80)
        }
        assertTrue("\"data\":\"YQ0D\"" in requests[0], requests[0])
        assertTrue("\"rows\":24" in requests[1] && "\"cols\":80" in requests[1], requests[1])
    }

    @Test
    fun `watch hands over each pushed list until the daemon hangs up`() {
        val one = """{"type":"sessions","sessions":[{"name":"a","group":"g","state":{"kind":"running"},"command":"x"}]}"""
        val two = """{"type":"sessions","sessions":[{"name":"a","group":"g","state":{"kind":"exited","code":1},"command":"x"}]}"""
        val socket = fakeDaemon(1) { listOf(one, two) }
        val seen = mutableListOf<String>()
        Connection.open(socket).use { conn ->
            val closer = thread { Thread.sleep(300); conn.close() }
            runCatching { conn.watch { seen += it.single().stateLabel } }
            closer.join()
        }
        assertEquals(listOf("running", "exited (1)"), seen)
    }

    @Test
    fun `watch tells an old daemon apart`() {
        val socket = fakeDaemon(1) { listOf("""{"type":"error","message":"invalid request: unknown variant `watch`"}""") }
        Connection.open(socket).use { conn ->
            assertEquals(WatchEnd.UNSUPPORTED, conn.watch { })
        }
    }
}
