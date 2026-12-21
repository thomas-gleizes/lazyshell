package dev.lazyshell.ide

import com.intellij.execution.filters.TextConsoleBuilderFactory
import com.intellij.execution.filters.UrlFilter
import com.intellij.execution.process.AnsiEscapeDecoder
import com.intellij.execution.process.ProcessOutputTypes
import com.intellij.execution.ui.ConsoleView
import com.intellij.execution.ui.ConsoleViewContentType
import com.intellij.icons.AllIcons
import com.intellij.openapi.Disposable
import com.intellij.openapi.actionSystem.ActionManager
import com.intellij.openapi.actionSystem.ActionUpdateThread
import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.actionSystem.DefaultActionGroup
import com.intellij.openapi.actionSystem.Separator
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.ui.Messages
import com.intellij.openapi.ui.Splitter
import com.intellij.openapi.util.Disposer
import com.intellij.openapi.wm.ToolWindow
import com.intellij.openapi.wm.ToolWindowFactory
import com.intellij.ui.ColoredListCellRenderer
import com.intellij.ui.JBColor
import com.intellij.ui.SimpleTextAttributes
import com.intellij.ui.components.JBList
import com.intellij.ui.components.JBLabel
import com.intellij.ui.components.JBScrollPane
import com.intellij.ui.content.ContentFactory
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.UIUtil
import java.awt.BorderLayout
import java.awt.CardLayout
import javax.swing.DefaultListModel
import javax.swing.JButton
import javax.swing.JList
import javax.swing.JPanel
import javax.swing.SwingConstants

class LazyshellToolWindowFactory : ToolWindowFactory, DumbAware {
    override fun createToolWindowContent(project: Project, toolWindow: ToolWindow) {
        val panel = LazyshellPanel(project)
        val content = ContentFactory.getInstance().createContent(panel, "", false)
        content.setDisposer(panel)
        toolWindow.contentManager.addContent(content)
    }
}

private const val CARD_MESSAGE = "message"
private const val CARD_SESSIONS = "sessions"

/** Session list on the left, live output of the selected session on the right. */
class LazyshellPanel(private val project: Project) : JPanel(BorderLayout()), Disposable {
    private val service = project.getService(LazyshellService::class.java)
    private val model = DefaultListModel<Row>()
    private val list = JBList(model)
    private val console: ConsoleView = TextConsoleBuilderFactory.getInstance().createBuilder(project).apply {
        addFilter(UrlFilter())
        addFilter(LogLinkFilter(project) {
            val status = service.status as? Status.Connected
            LogContext(status?.config?.parent, status?.endpoint)
        })
    }.console
    private val message = JBLabel("", SwingConstants.CENTER)
    private val daemonButton = JButton("Start daemon")
    private val cards = CardLayout()
    private val body = JPanel(cards)
    private val follower = Follower(console)
    private val output = OutputPanel(console) { followSelection() }
    private var filtersFor: String? = null
    private val terminal = TerminalTab()
    private val details = DetailsPanel()
    private val env = EnvPanel(onRefresh = { loadEnv(force = true) })
    private val tabs = com.intellij.ui.components.JBTabbedPane().apply {
        addTab("Output", output)
        addTab("Terminal", terminal)
        addTab("Details", details)
        addTab("Environment", env)
        addChangeListener {
            if (selectedComponent === env) loadEnv()
            followTerminal()
        }
    }

    /** Right of the tab strip: how long the selected session has been running. */
    private val uptime = JBLabel().apply {
        foreground = UIUtil.getContextHelpForeground()
        border = JBUI.Borders.empty(6, 0, 0, 10)
        alignmentX = 1f
        alignmentY = 0f
        toolTipText = "Time since the current run started"
    }
    private val tabArea = JPanel().apply {
        layout = javax.swing.OverlayLayout(this)
        tabs.alignmentX = 1f
        tabs.alignmentY = 0f
        add(uptime) // first: drawn over the tab strip, which is empty on that side
        add(tabs)
    }
    private var envLoadedFor: String? = null
    private var sessions: List<Session> = emptyList()

    /** True while the list model is refreshed: selection events then come from us, not the user. */
    private var updating = false

    init {
        Disposer.register(this, console)
        list.selectionModel = SkipHeadersSelectionModel(
            isHeader = { model.getElementAt(it) is Row.Header },
            size = { model.size() },
        )
        list.cellRenderer = SessionRenderer()
        list.addListSelectionListener { if (!it.valueIsAdjusting && !updating) followSelection() }

        val splitter = Splitter(false, 0.3f).apply {
            firstComponent = JBScrollPane(list)
            secondComponent = tabArea
        }
        val empty = JPanel(BorderLayout()).apply {
            border = JBUI.Borders.empty(16)
            add(message, BorderLayout.CENTER)
            add(JPanel().apply { add(daemonButton) }, BorderLayout.SOUTH)
        }
        body.add(empty, CARD_MESSAGE)
        body.add(splitter, CARD_SESSIONS)
        add(body, BorderLayout.CENTER)
        add(toolbar(), BorderLayout.NORTH)

        daemonButton.addActionListener { service.startDaemon(::showError) }
        installPopup()
        service.onReveal(this, ::select)
        service.addListener({ status ->
            ApplicationManager.getApplication().invokeLater({ render(status) }, project.disposed)
        }, this)
    }

    private fun toolbar(): javax.swing.JComponent {
        fun action(text: String, icon: javax.swing.Icon, enabled: () -> Boolean, run: () -> Unit) =
            object : AnAction(text, null, icon), DumbAware {
                override fun getActionUpdateThread() = ActionUpdateThread.EDT
                override fun update(e: AnActionEvent) { e.presentation.isEnabled = enabled() }
                override fun actionPerformed(e: AnActionEvent) = run()
            }
        fun selected() = selectedSession()
        fun command(type: String) {
            val session = selected() ?: return
            service.run(::showError) { it.command(type, session.name) }
        }
        val group = DefaultActionGroup(
            action("Open lazyshell.yml", AllIcons.Actions.EditSource, { service.configFile() != null }) { openConfig() },
            Separator.getInstance(),
            action("Start", AllIcons.Actions.Execute, { selected()?.isActive == false }) { command("start") },
            action("Stop", AllIcons.Actions.Suspend, { selected()?.isActive == true }) { command("stop") },
            action("Restart", AllIcons.Actions.Restart, { selected() != null }) { command("restart") },
            action("Reload lazyshell.yml", AllIcons.Actions.Refresh, { service.endpoint() != null }) {
                service.run(::showError) { it.reload() }
            },
            Separator.getInstance(),
            action("Start group", AllIcons.Actions.RunAll, { selected() != null }) { groupCommand("start", selected()?.group) },
            action("Stop group", AllIcons.Actions.Suspend, { selected() != null }) { groupCommand("stop", selected()?.group) },
            action("Restart group", AllIcons.Actions.Restart, { selected() != null }) { groupCommand("restart", selected()?.group) },
        )
        val toolbar = ActionManager.getInstance().createActionToolbar("Lazyshell", group, true)
        toolbar.targetComponent = this
        return toolbar.component
    }

    /** Opens the project's `lazyshell.yml` in the editor. */
    private fun openConfig() {
        val path = service.configFile() ?: return
        val file = com.intellij.openapi.vfs.LocalFileSystem.getInstance().refreshAndFindFileByNioFile(path)
        if (file == null) return showError("Cannot open $path")
        com.intellij.openapi.fileEditor.FileEditorManager.getInstance(project).openFile(file, true)
    }

    private fun groupCommand(type: String, group: String?) {
        group ?: return
        service.command(type, group = group, onError = ::showError)
    }

    /** Right click: the actions of the session under the cursor, and of its group (also on a group title). */
    private fun installPopup() {
        list.addMouseListener(object : java.awt.event.MouseAdapter() {
            override fun mousePressed(e: java.awt.event.MouseEvent) = maybeShow(e)
            override fun mouseReleased(e: java.awt.event.MouseEvent) = maybeShow(e)

            private fun maybeShow(e: java.awt.event.MouseEvent) {
                if (!e.isPopupTrigger) return
                val index = list.locationToIndex(e.point).takeIf { it >= 0 && list.getCellBounds(it, it)?.contains(e.point) == true } ?: return
                val (session, group) = when (val row = model.getElementAt(index)) {
                    is Row.Header -> null to row.group
                    is Row.Item -> row.session to row.session.group
                }
                if (session != null) list.selectedIndex = index
                val actions = DefaultActionGroup()
                fun add(text: String, icon: javax.swing.Icon, run: () -> Unit) {
                    actions.add(object : AnAction(text, null, icon), DumbAware {
                        override fun actionPerformed(e: AnActionEvent) = run()
                    })
                }
                if (session != null) {
                    if (session.isActive) add("Stop ${session.displayName}", AllIcons.Actions.Suspend) { service.command("stop", session.name, onError = ::showError) }
                    else add("Start ${session.displayName}", AllIcons.Actions.Execute) { service.command("start", session.name, onError = ::showError) }
                    add("Restart ${session.displayName}", AllIcons.Actions.Restart) { service.command("restart", session.name, onError = ::showError) }
                    actions.addSeparator()
                }
                add("Start group $group", AllIcons.Actions.RunAll) { groupCommand("start", group) }
                add("Stop group $group", AllIcons.Actions.Suspend) { groupCommand("stop", group) }
                add("Restart group $group", AllIcons.Actions.Restart) { groupCommand("restart", group) }
                com.intellij.openapi.ui.popup.JBPopupFactory.getInstance()
                    .createActionGroupPopup(null, actions, com.intellij.ide.DataManager.getInstance().getDataContext(list),
                        com.intellij.openapi.ui.popup.JBPopupFactory.ActionSelectionAid.SPEEDSEARCH, true)
                    .show(com.intellij.ui.awt.RelativePoint(e))
            }
        })
    }

    /** Selects [name] in the list (from a notification). */
    private fun select(name: String) {
        val index = (0 until model.size()).firstOrNull { (model.getElementAt(it) as? Row.Item)?.session?.name == name } ?: return
        list.selectedIndex = index
        list.ensureIndexIsVisible(index)
    }

    /** Asks the daemon for the environment of the selected session (when the tab is open, or on demand). */
    private fun loadEnv(force: Boolean = false) {
        val name = selectedSession()?.name
        if (name == null) {
            envLoadedFor = null
            env.clear()
            return
        }
        if (!force && envLoadedFor == name) return
        envLoadedFor = name
        service.run(::showError) { connection ->
            val vars = connection.env(name)
            ApplicationManager.getApplication().invokeLater({ if (selectedSession()?.name == name) env.show(vars) }, project.disposed)
        }
    }

    private fun render(status: Status) {
        when (status) {
            is Status.Connected -> {
                sessions = status.sessions
                updating = true
                try {
                    syncModel(sessions)
                } finally {
                    updating = false
                }
                cards.show(body, CARD_SESSIONS)
                followSelection()
            }
            is Status.NoConfig -> showMessage("No lazyshell.yml found for this project.", false)
            is Status.NoDaemon -> showMessage("The lazyshell daemon is not running for ${status.config}.", true)
            is Status.Problem -> showMessage(status.message, false)
        }
    }

    /**
     * Brings the list up to date without losing the selection. Clearing the model on every
     * refresh (once a second) used to deselect the session, which stopped the output follower
     * and replayed the whole history into the console: the output blinked.
     */
    private fun selectedSession(): Session? = (list.selectedValue as? Row.Item)?.session

    private fun syncModel(next: List<Session>) {
        val rows = Row.build(next)
        val sameLines = model.size() == rows.size &&
            rows.indices.all { model.getElementAt(it).sameLineAs(rows[it]) }
        if (sameLines) {
            rows.forEachIndexed { i, row -> if (model.getElementAt(i) != row) model.set(i, row) }
            return
        }
        val selectedName = selectedSession()?.name
        model.clear()
        rows.forEach(model::addElement)
        val firstItem = rows.indexOfFirst { it is Row.Item }
        val index = rows.indexOfFirst { it is Row.Item && it.session.name == selectedName }.takeIf { it >= 0 } ?: firstItem
        if (index >= 0) list.selectedIndex = index
    }

    private fun showMessage(text: String, canStart: Boolean) {
        follower.stop()
        message.text = "<html><body style='text-align:center'>${StringUtil.escape(text)}</body></html>"
        daemonButton.isVisible = canStart
        cards.show(body, CARD_MESSAGE)
    }

    /** (Re)subscribes when the selection changes or the selected session starts a new run. */
    private fun followSelection() {
        val session = selectedSession()
        details.update(session)
        uptime.text = Format.uptime(session)
        if (tabs.selectedComponent === env) loadEnv()
        val endpoint = service.endpoint()
        if (session == null || endpoint == null) return follower.stop()
        loadFilters(session.name)
        follower.follow(endpoint, session, output.selection())
        followTerminal()
    }

    /** The terminal only connects while its tab is the one shown. */
    private fun followTerminal() {
        val endpoint = service.endpoint()
        if (tabs.selectedComponent !== terminal || endpoint == null) return terminal.release()
        terminal.show(endpoint, selectedSession())
    }

    /** Asks which filters suit the selected session, once per selection. */
    private fun loadFilters(name: String) {
        if (filtersFor == name) return
        filtersFor = name
        // Nothing to bother the user with: the box just stays hidden, and the next selection asks again.
        service.run({ filtersFor = null }) { connection ->
            val filters = try {
                connection.filters(name)
            } catch (_: ApiError) {
                emptyList() // a daemon without `filters`: no box, plain output
            }
            ApplicationManager.getApplication().invokeLater({ if (selectedSession()?.name == name) output.setFilters(filters) }, project.disposed)
        }
    }

    private fun showError(text: String) {
        Messages.showErrorDialog(project, text, "Lazyshell")
    }

    override fun dispose() {
        follower.stop()
        terminal.release()
    }
}

private object StringUtil {
    fun escape(text: String) = text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
}

private class SessionRenderer : ColoredListCellRenderer<Row>() {
    override fun customizeCellRenderer(
        list: JList<out Row>, row: Row, index: Int, selected: Boolean, hasFocus: Boolean,
    ) {
        if (row is Row.Header) {
            append(row.group, SimpleTextAttributes.GRAYED_BOLD_ATTRIBUTES)
            return
        }
        val value = (row as Row.Item).session
        ipad = JBUI.insetsLeft(12)
        icon = when (value.stateKind) {
            "running" -> AllIcons.Debugger.ThreadRunning
            "starting", "waiting", "stopping", "restarting" -> AllIcons.Debugger.ThreadAtBreakpoint
            "exited" -> if (value.stateLabel == "exited (0)") AllIcons.Actions.Checked else AllIcons.General.Error
            "not_ready", "blocked" -> AllIcons.General.Warning
            else -> AllIcons.Debugger.ThreadSuspended
        }
        append(value.displayName, SimpleTextAttributes.REGULAR_ATTRIBUTES)
        append("  ${value.stateLabel}", SimpleTextAttributes.GRAYED_ATTRIBUTES)
        if (value.ports.isNotEmpty()) append("  :" + value.ports.joinToString(","), SimpleTextAttributes.GRAYED_ATTRIBUTES)
        if (value.outdated) append("  (config changed)", SimpleTextAttributes.GRAYED_ITALIC_ATTRIBUTES)
        value.wait?.let { append("  $it", SimpleTextAttributes.GRAYED_ITALIC_ATTRIBUTES) }
        toolTipText = value.command.ifBlank { null }
    }
}

/**
 * Streams one session's output into the console on its own connection. Starting a follow of
 * the same session and run is a no-op, so it is safe to call on every status update.
 */
private class Follower(private val console: ConsoleView) {
    private var thread: Thread? = null
    private var followed: Triple<String, Long?, LineSelection>? = null
    private var connection: Connection? = null

    @Synchronized
    fun follow(endpoint: Endpoint, session: Session, selection: LineSelection) {
        val key = Triple(session.name, session.runId, selection)
        if (key == followed && thread?.isAlive == true) return
        // Same run, stream already ended: nothing more will come until the run changes.
        if (key == followed && thread != null) return
        stop()
        if (session.runId == null) {
            console.clear()
            return
        }
        followed = key
        console.clear()
        thread = Thread({ pump(endpoint, session.name, selection) }, "lazyshell-output-${session.name}").apply {
            isDaemon = true
            start()
        }
    }

    @Synchronized
    fun stop() {
        connection?.close()
        connection = null
        thread = null
        followed = null
    }

    private fun pump(endpoint: Endpoint, name: String, selection: LineSelection) {
        val decoder = Utf8Stream()
        val ansi = AnsiEscapeDecoder()
        fun print(text: String) {
            if (text.isEmpty()) return
            ansi.escapeText(text.replace("\r\n", "\n"), ProcessOutputTypes.STDOUT) { chunk, attributes ->
                console.print(chunk, ConsoleViewContentType.getConsoleViewType(attributes))
            }
        }
        try {
            val conn = Connection.open(endpoint)
            synchronized(this) { connection = conn }
            conn.subscribe(name, selection.filters, selection.grep)
            while (true) {
                val message = conn.readMessage() ?: break
                when (message.str("type")) {
                    "output" -> print(decoder.decode(decodeOutput(message)))
                    "skipped" -> console.print(
                        "\n[… ${message.get("bytes")?.asLong} bytes skipped]\n",
                        ConsoleViewContentType.SYSTEM_OUTPUT,
                    )
                    "end" -> break
                    "error" -> {
                        console.print(message.str("message") + "\n", ConsoleViewContentType.ERROR_OUTPUT)
                        break
                    }
                }
            }
        } catch (_: java.io.IOException) {
            // Stream closed (selection changed, daemon gone): the next status update decides.
        }
    }
}
