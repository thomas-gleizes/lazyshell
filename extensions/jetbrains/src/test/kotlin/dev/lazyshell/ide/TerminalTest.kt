package dev.lazyshell.ide

import com.intellij.testFramework.fixtures.BasePlatformTestCase
import java.net.StandardProtocolFamily
import java.net.UnixDomainSocketAddress
import java.nio.ByteBuffer
import java.nio.channels.Channels
import java.nio.channels.ServerSocketChannel
import java.nio.file.Files
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/** A daemon that accepts any number of connections and records what it is asked. */
private class FakeDaemon(val outputOf: (String) -> List<String>) : AutoCloseable {
    val requests = CopyOnWriteArrayList<String>()
    val socket = Files.createTempDirectory("lzsh").resolve("d.sock")
    private val server = ServerSocketChannel.open(StandardProtocolFamily.UNIX).also { it.bind(UnixDomainSocketAddress.of(socket)) }

    init {
        thread(isDaemon = true) {
            while (true) {
                val channel = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    channel.use { ch ->
                        val input = Channels.newInputStream(ch)
                        val out = Channels.newOutputStream(ch)
                        input.readNBytes(8)
                        out.write("LZJS".toByteArray() + ByteBuffer.allocate(4).putInt(1).array())
                        val lines = input.bufferedReader()
                        while (true) {
                            val line = lines.readLine() ?: break
                            requests += line
                            outputOf(line).forEach { out.write((it + "\n").toByteArray()); out.flush() }
                        }
                    }
                }
            }
        }
    }

    override fun close() = server.close()
}

private fun b64(text: String) = Base64.getEncoder().encodeToString(text.toByteArray())

class TerminalTest : BasePlatformTestCase() {
    private fun read(tty: DaemonTty, count: Int): String {
        val buffer = CharArray(count)
        var got = 0
        while (got < count) {
            val n = tty.read(buffer, got, count - got)
            if (n < 0) break
            got += n
        }
        return String(buffer, 0, got)
    }

    fun testWhatTheDaemonPrintsComesOutAsText() {
        // The accent is split between two messages: it must come out whole.
        val bytes = "é".toByteArray()
        val first = Base64.getEncoder().encodeToString("ab".toByteArray() + bytes.copyOfRange(0, 1))
        val second = Base64.getEncoder().encodeToString(bytes.copyOfRange(1, 2) + "c".toByteArray())
        FakeDaemon { line ->
            if ("subscribe" in line) listOf(
                """{"type":"subscribed","run_id":1}""", """{"type":"output","data":"$first"}""",
                """{"type":"ping"}""", """{"type":"output","data":"$second"}""", """{"type":"end"}""",
            ) else emptyList()
        }.use { daemon ->
            val tty = DaemonTty(Endpoint.Local(daemon.socket), "api")
            try {
                assertEquals("abéc", read(tty, 4))
                assertEquals(-1, tty.read(CharArray(8), 0, 8))
                assertEquals(0, tty.waitFor())
                assertFalse(tty.isConnected)
            } finally {
                tty.close()
            }
        }
    }

    fun testKeysAndResizeGoToTheDaemon() {
        FakeDaemon { line -> if ("subscribe" in line) emptyList() else listOf("""{"type":"ok"}""") }.use { daemon ->
            val tty = DaemonTty(Endpoint.Local(daemon.socket), "api")
            try {
                tty.write("ls\r")
                tty.write(byteArrayOf(3)) // Ctrl-C
                tty.resize(com.jediterm.core.util.TermSize(100, 30))
                val deadline = System.currentTimeMillis() + 3000
                while (daemon.requests.size < 3 && System.currentTimeMillis() < deadline) Thread.sleep(10)
                val sent = daemon.requests.toList()
                assertEquals(3, sent.size)
                assertTrue(sent[0], "\"type\":\"input\"" in sent[0] && "\"data\":\"${b64("ls\r")}\"" in sent[0] && "\"session\":\"api\"" in sent[0])
                assertTrue(sent[1], "\"data\":\"Aw==\"" in sent[1])
                assertTrue(sent[2], "\"type\":\"resize\"" in sent[2] && "\"rows\":30" in sent[2] && "\"cols\":100" in sent[2])
            } finally {
                tty.close()
            }
        }
    }

    fun testATerminalWidgetShowsTheSessionAndLetsGo() {
        val output = b64("hello from the session\r\n")
        FakeDaemon { line ->
            if ("subscribe" in line) listOf("""{"type":"subscribed","run_id":1}""", """{"type":"output","data":"$output"}""") else listOf("""{"type":"ok"}""")
        }.use { daemon ->
            val tab = TerminalTab()
            val session = Session("api", null, "g", "running", "running", 1, false, 1, null, null, emptyList(), "x", null)
            tab.show(Endpoint.Local(daemon.socket), session)
            val widget = com.intellij.util.ui.UIUtil.findComponentOfType(tab, com.jediterm.terminal.ui.JediTermWidget::class.java)
            assertNotNull(widget)
            val deadline = System.currentTimeMillis() + 5000
            fun screen() = widget!!.terminalTextBuffer.getScreenLines()
            while ("hello from the session" !in screen() && System.currentTimeMillis() < deadline) Thread.sleep(20)
            assertTrue(screen(), "hello from the session" in screen())
            tab.release()
            assertNull(com.intellij.util.ui.UIUtil.findComponentOfType(tab, com.jediterm.terminal.ui.JediTermWidget::class.java))
        }
    }

    fun testTheAnsiColoursAreTheConsoleOnesAndTheScrollBarIsTheIdes() {
        val palette = IdePalette()
        val blue = palette.getForeground(com.jediterm.terminal.TerminalColor.index(4))
        val expected = com.intellij.openapi.editor.colors.EditorColorsManager.getInstance().globalScheme
            .getAttributes(com.intellij.execution.process.ConsoleHighlighter.BLUE).foregroundColor
        assertEquals(java.awt.Color(expected.red, expected.green, expected.blue), java.awt.Color(blue.red, blue.green, blue.blue))
        for (index in 0..15) assertNotNull(palette.getForeground(com.jediterm.terminal.TerminalColor.index(index)))

        FakeDaemon { emptyList() }.use { daemon ->
            val tab = TerminalTab()
            tab.show(Endpoint.Local(daemon.socket), Session("api", null, "g", "running", "running", 1, false, 1, null, null, emptyList(), "x", null))
            assertNotNull(com.intellij.util.ui.UIUtil.findComponentOfType(tab, com.intellij.ui.components.JBScrollBar::class.java))
            tab.release()
        }
    }
}
