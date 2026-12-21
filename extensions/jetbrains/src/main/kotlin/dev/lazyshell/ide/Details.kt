package dev.lazyshell.ide

import com.intellij.ide.BrowserUtil
import com.intellij.ui.components.ActionLink
import com.intellij.ui.components.JBLabel
import com.intellij.ui.table.JBTable
import com.intellij.util.ui.JBUI
import java.awt.BorderLayout
import java.awt.FlowLayout
import java.awt.GridBagConstraints
import java.awt.GridBagLayout
import javax.swing.JCheckBox
import javax.swing.JPanel
import javax.swing.table.DefaultTableModel

/** Human-readable values for the details of a session. */
object Format {
    fun memory(bytes: Long): String = when {
        bytes >= 1L shl 30 -> "%.1f GiB".format(bytes / (1L shl 30).toDouble())
        bytes >= 1L shl 20 -> "%.1f MiB".format(bytes / (1L shl 20).toDouble())
        bytes >= 1L shl 10 -> "%.0f KiB".format(bytes / (1L shl 10).toDouble())
        else -> "$bytes B"
    }

    /** "up 2m 5s" for a session that is running, nothing otherwise (the time of a past run means little). */
    fun uptime(session: Session?): String =
        session?.uptimeMs?.takeIf { session.isActive }?.let { "up ${duration(it)}" } ?: ""

    fun duration(ms: Long): String {
        val seconds = ms / 1000
        return when {
            seconds < 60 -> "${seconds}s"
            seconds < 3600 -> "${seconds / 60}m ${seconds % 60}s"
            seconds < 86_400 -> "${seconds / 3600}h ${seconds % 3600 / 60}m"
            else -> "${seconds / 86_400}d ${seconds % 86_400 / 3600}h"
        }
    }
}

/** Variables whose value should not sit on screen by default. */
object Secrets {
    private val WORDS = Regex("(SECRET|TOKEN|PASSWORD|PASSWD|PASS|PWD|KEY|CREDENTIAL|AUTH|PRIVATE|COOKIE)", RegexOption.IGNORE_CASE)
    const val MASK = "••••••••"

    fun looksSecret(name: String) = WORDS.containsMatchIn(name)

    /** What the table shows for a variable. */
    fun display(name: String, value: String, reveal: Boolean) = if (!reveal && looksSecret(name) && value.isNotEmpty()) MASK else value
}

/** "Details" tab: state, process, resources, ports (links to open them), command. */
class DetailsPanel : JPanel(GridBagLayout()) {
    private val fields = linkedMapOf<String, JBLabel>()
    private val portsPanel = JPanel(FlowLayout(FlowLayout.LEFT, 6, 0)).apply { isOpaque = false }
    private var shownPorts: List<Int>? = null

    init {
        border = JBUI.Borders.empty(10)
        var row = 0
        for (name in listOf("State", "Group", "Process", "Uptime", "CPU", "Memory", "Restarts", "Command", "Config")) {
            val label = JBLabel("$name:").apply { foreground = com.intellij.util.ui.UIUtil.getContextHelpForeground() }
            val value = JBLabel()
            fields[name] = value
            add(label, constraints(0, row, 0.0))
            add(value, constraints(1, row, 1.0))
            row++
            if (name == "Memory") {
                add(JBLabel("Ports:").apply { foreground = com.intellij.util.ui.UIUtil.getContextHelpForeground() }, constraints(0, row, 0.0))
                add(portsPanel, constraints(1, row, 1.0))
                row++
            }
        }
        add(JPanel(), GridBagConstraints().apply { gridy = row; weighty = 1.0; fill = GridBagConstraints.VERTICAL })
    }

    private fun constraints(x: Int, y: Int, weight: Double) = GridBagConstraints().apply {
        gridx = x; gridy = y; weightx = weight; anchor = GridBagConstraints.NORTHWEST
        fill = GridBagConstraints.HORIZONTAL
        insets = JBUI.insets(2, if (x == 0) 0 else 10, 2, 0)
    }

    fun update(session: Session?) {
        fun set(name: String, text: String?) { fields.getValue(name).text = text ?: "—" }
        if (session == null) {
            fields.keys.forEach { set(it, null) }
            showPorts(emptyList())
            return
        }
        set("State", session.stateLabel + (session.wait?.let { " — $it" } ?: ""))
        set("Group", session.group)
        set("Process", session.pid?.let { "PID $it" })
        set("Uptime", session.uptimeMs?.takeIf { session.isActive }?.let(Format::duration))
        set("CPU", session.cpuPercent?.let { "%.1f %%".format(it) })
        set("Memory", session.memoryBytes?.let(Format::memory))
        set("Restarts", if (session.restarts > 0) session.restarts.toString() else null)
        set("Command", session.command.ifBlank { null })
        set("Config", if (session.outdated) "changed since this run: restart to apply" else "up to date")
        showPorts(session.ports)
    }

    /** Rebuilt only when the ports change: links must not flicker under the mouse. */
    private fun showPorts(ports: List<Int>) {
        if (ports == shownPorts) return
        shownPorts = ports
        portsPanel.removeAll()
        if (ports.isEmpty()) portsPanel.add(JBLabel("—"))
        ports.forEach { port -> portsPanel.add(ActionLink(":$port") { BrowserUtil.browse("http://localhost:$port") }) }
        portsPanel.revalidate()
        portsPanel.repaint()
    }
}

/** "Environment" tab: the variables injected into the session, secrets masked until asked. */
class EnvPanel(private val onRefresh: () -> Unit) : JPanel(BorderLayout()) {
    private val model = object : DefaultTableModel(arrayOf("Source", "Variable", "Value"), 0) {
        override fun isCellEditable(row: Int, column: Int) = false
    }
    private val reveal = JCheckBox("Show secret values")
    private var vars: List<EnvVar> = emptyList()

    init {
        add(JBTable(model).apply {
            setShowGrid(false)
            emptyText.text = "No variable"
            columnModel.getColumn(0).maxWidth = JBUI.scale(70)
        }.let { com.intellij.ui.components.JBScrollPane(it) }, BorderLayout.CENTER)
        add(JPanel(FlowLayout(FlowLayout.LEFT)).apply {
            add(reveal)
            add(ActionLink("Refresh") { onRefresh() })
        }, BorderLayout.SOUTH)
        reveal.addActionListener { render() }
    }

    fun show(next: List<EnvVar>) {
        vars = next.sortedBy { it.name }
        render()
    }

    fun clear() = show(emptyList())

    private fun render() {
        model.rowCount = 0
        vars.forEach { (name, value, source) -> model.addRow(arrayOf(source ?: "", name, Secrets.display(name, value, reveal.isSelected))) }
    }
}
