package dev.lazyshell.ide

import com.intellij.execution.process.ConsoleHighlighter
import com.intellij.openapi.editor.colors.EditorColorsManager
import com.intellij.openapi.editor.colors.EditorFontType
import com.intellij.ui.components.JBLabel
import com.intellij.ui.components.JBScrollBar
import com.intellij.util.ui.JBUI
import com.jediterm.core.util.TermSize
import com.jediterm.terminal.TerminalColor
import com.jediterm.terminal.emulator.ColorPalette
import com.jediterm.terminal.emulator.ColorPaletteImpl
import com.jediterm.terminal.ui.settings.SettingsProvider
import com.jediterm.terminal.TtyConnector
import com.jediterm.terminal.ui.JediTermWidget
import com.jediterm.terminal.ui.settings.DefaultSettingsProvider
import java.awt.BorderLayout
import java.awt.Font
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import javax.swing.JPanel
import javax.swing.JScrollBar
import javax.swing.SwingConstants

/**
 * What a terminal widget talks to: the output of a session (the daemon's `subscribe`, whose
 * first message is the history, so the screen of a full-screen program is rebuilt) and, for the
 * keys, `input` requests on a second connection, since a stream accepts nothing more.
 */
class DaemonTty(private val endpoint: Endpoint, private val session: String) : TtyConnector {
    private var stream: Connection? = null
    private var control: Connection? = null
    private val decoder = Utf8Stream()
    private var pending = ""
    private var pendingPos = 0
    private val ended = CountDownLatch(1)
    private val sender = Executors.newSingleThreadExecutor { r -> Thread(r, "lazyshell-keys-$session").apply { isDaemon = true } }

    @Volatile
    private var closed = false

    override fun read(buf: CharArray, offset: Int, length: Int): Int {
        while (!closed) {
            if (pendingPos < pending.length) {
                val count = minOf(length, pending.length - pendingPos)
                pending.toCharArray(buf, offset, pendingPos, pendingPos + count)
                pendingPos += count
                return count
            }
            val conn = try {
                synchronized(this) { stream ?: Connection.open(endpoint).also { it.subscribe(session); stream = it } }
            } catch (_: IOException) {
                return finish()
            }
            val message = try {
                conn.readMessage()
            } catch (_: IOException) {
                null
            } ?: return finish()
            when (message.str("type")) {
                "output" -> {
                    pending = decoder.decode(decodeOutput(message))
                    pendingPos = 0
                }
                "end", "error" -> return finish()
            }
        }
        return finish()
    }

    private fun finish(): Int {
        ended.countDown()
        return -1
    }

    override fun write(bytes: ByteArray) {
        if (closed) return
        sender.execute { request { it.input(session, bytes) } }
    }

    override fun write(string: String) = write(string.toByteArray(Charsets.UTF_8))

    /** The widget changed size: the session's terminal follows (it is shared with the other views). */
    override fun resize(termSize: TermSize) {
        if (closed) return
        sender.execute { request { it.resize(session, termSize.rows, termSize.columns) } }
    }

    /** Runs [action] on the control connection; a failure drops it, the next key reconnects. */
    private fun request(action: (Connection) -> Unit) {
        try {
            val conn = control ?: Connection.open(endpoint).also { control = it }
            action(conn)
        } catch (_: ApiError) {
            // The session is not running (any more): nothing to type into.
        } catch (_: IOException) {
            control?.close()
            control = null
        }
    }

    override fun isConnected() = !closed && ended.count > 0
    override fun ready() = pendingPos < pending.length
    override fun getName() = "lazyshell:$session"

    override fun waitFor(): Int {
        ended.await()
        return 0
    }

    override fun close() {
        closed = true
        sender.shutdownNow()
        synchronized(this) { stream?.close() }
        control?.close()
        ended.countDown()
    }
}

/**
 * The 16 ANSI colours of the IDE's console (Settings | Editor | Color Scheme | Console Colors),
 * so that `[INFO]` is as readable here as in the Output tab; JediTerm itself computes the other 240 (cube and greys); a colour the scheme lacks falls back to xterm's.
 */
internal class IdePalette : ColorPalette() {
    private val keys = listOf(
        ConsoleHighlighter.BLACK, ConsoleHighlighter.RED, ConsoleHighlighter.GREEN, ConsoleHighlighter.YELLOW,
        ConsoleHighlighter.BLUE, ConsoleHighlighter.MAGENTA, ConsoleHighlighter.CYAN, ConsoleHighlighter.GRAY,
        ConsoleHighlighter.DARKGRAY, ConsoleHighlighter.RED_BRIGHT, ConsoleHighlighter.GREEN_BRIGHT,
        ConsoleHighlighter.YELLOW_BRIGHT, ConsoleHighlighter.BLUE_BRIGHT, ConsoleHighlighter.MAGENTA_BRIGHT,
        ConsoleHighlighter.CYAN_BRIGHT, ConsoleHighlighter.WHITE,
    )

    private fun color(index: Int): com.jediterm.core.Color =
        keys.getOrNull(index)
            ?.let { EditorColorsManager.getInstance().globalScheme.getAttributes(it)?.foregroundColor }
            ?.let { com.jediterm.core.Color(it.red, it.green, it.blue) }
            ?: ColorPaletteImpl.XTERM_PALETTE.getForeground(TerminalColor.index(index))

    override fun getForegroundByColorIndex(colorIndex: Int) = color(colorIndex)
    override fun getBackgroundByColorIndex(colorIndex: Int) = color(colorIndex)
}

/** A JediTerm widget whose scroll bar is the IDE's, not a bare Swing one. */
private class IdeTermWidget(settings: SettingsProvider) : JediTermWidget(80, 24, settings) {
    override fun createScrollBar(): JScrollBar = JBScrollBar()
}

/** The IDE's editor font and colours, instead of JediTerm's black on white. */
private class IdeTerminalSettings : DefaultSettingsProvider() {
    override fun getTerminalColorPalette(): ColorPalette = palette

    private val scheme get() = EditorColorsManager.getInstance().globalScheme

    private fun color(pick: () -> java.awt.Color) = TerminalColor {
        pick().let { com.jediterm.core.Color(it.red, it.green, it.blue) }
    }

    private val palette = IdePalette()

    override fun getTerminalFont(): Font = scheme.getFont(EditorFontType.PLAIN)
    override fun getTerminalFontSize(): Float = scheme.editorFontSize2D
    override fun getDefaultForeground() = color { scheme.defaultForeground }
    override fun getDefaultBackground() = color { scheme.defaultBackground }
    override fun audibleBell() = false
}

/**
 * The "Terminal" tab: a real terminal emulator on the selected session, keyboard included
 * (the arrows of a REPL, Ctrl-C, a full-screen program…). It only connects while the tab is
 * shown, and starts over when the session or its run changes.
 */
class TerminalTab : JPanel(BorderLayout()) {
    private val message = JBLabel("", SwingConstants.CENTER)
    private var shown: Pair<String, Long?>? = null
    private var widget: JediTermWidget? = null

    init {
        border = JBUI.Borders.empty()
    }

    fun show(endpoint: Endpoint, session: Session?) {
        val key = session?.let { it.name to it.runId }
        if (key == shown) return
        release()
        shown = key
        if (session == null || session.runId == null) return say("This session has not run yet.")
        val terminal = IdeTermWidget(IdeTerminalSettings())
        terminal.setTtyConnector(DaemonTty(endpoint, session.name))
        terminal.start()
        widget = terminal
        add(terminal, BorderLayout.CENTER)
        revalidate()
        repaint()
    }

    private fun say(text: String) {
        message.text = text
        add(message, BorderLayout.CENTER)
        revalidate()
        repaint()
    }

    /** Closes the connections: nothing stays open behind a tab nobody looks at. */
    fun release() {
        widget?.let { it.close(); remove(it) }
        widget = null
        remove(message)
        shown = null
    }
}
