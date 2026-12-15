package dev.lazyshell.ide

import com.intellij.execution.ui.ConsoleView
import com.intellij.ui.SearchTextField
import com.intellij.openapi.ui.ComboBox
import com.intellij.util.ui.JBUI
import java.awt.BorderLayout
import java.awt.FlowLayout
import javax.swing.DefaultComboBoxModel
import javax.swing.JPanel
import javax.swing.Timer
import javax.swing.event.DocumentEvent

/** Which lines of the output the daemon should send: filters of the config, and a search text. */
data class LineSelection(val filters: List<String> = emptyList(), val grep: String = "") {
    val isAll get() = filters.isEmpty() && grep.isEmpty()
}

/** One entry of the filter box: a filter of the config, or null for "all lines". */
data class FilterChoice(val filter: LogFilter?) {
    override fun toString() = filter?.name ?: "All lines"
}

/**
 * The "Output" tab: the live console, with above it a box of the filters the session offers
 * (`filters:` of `lazyshell.yml`) and a search field. The daemon does the filtering, with the
 * same rules as `lazyshell logs -F`, so the console only ever receives lines that pass.
 */
class OutputPanel(console: ConsoleView, private val onChange: () -> Unit) : JPanel(BorderLayout()) {
    private val choices = DefaultComboBoxModel<FilterChoice>().apply { addElement(FilterChoice(null)) }
    private val filterBox = ComboBox(choices)
    private val search = SearchTextField(false).apply { textEditor.emptyText.text = "Search (regex, any case)" }
    private val debounce = Timer(SEARCH_DELAY_MS) { onChange() }.apply { isRepeats = false }

    /** True while the box is refilled by us: its events are not the user's. */
    private var refilling = false

    init {
        filterBox.toolTipText = "Only the lines kept by this filter of lazyshell.yml"
        filterBox.addActionListener { if (!refilling) onChange() }
        search.addDocumentListener(object : com.intellij.ui.DocumentAdapter() {
            override fun textChanged(e: DocumentEvent) = debounce.restart()
        })
        val bar = JPanel(BorderLayout(JBUI.scale(6), 0)).apply {
            border = JBUI.Borders.empty(2, 4)
            add(JPanel(FlowLayout(FlowLayout.LEFT, 0, 0)).apply { add(filterBox) }, BorderLayout.WEST)
            add(search, BorderLayout.CENTER)
        }
        add(bar, BorderLayout.NORTH)
        add(console.component, BorderLayout.CENTER)
    }

    fun selection(): LineSelection =
        LineSelection(listOfNotNull((filterBox.selectedItem as? FilterChoice)?.filter?.name), search.text.trim())

    /** The filters offered for the selected session; a choice that no longer exists is dropped. */
    fun setFilters(filters: List<LogFilter>) {
        val before = selection()
        refilling = true
        try {
            choices.removeAllElements()
            choices.addElement(FilterChoice(null))
            filters.forEach { choices.addElement(FilterChoice(it)) }
            val kept = before.filters.firstOrNull()?.let { name -> (0 until choices.size).firstOrNull { choices.getElementAt(it).filter?.name == name } }
            filterBox.selectedIndex = kept ?: 0
            filterBox.isVisible = filters.isNotEmpty()
        } finally {
            refilling = false
        }
        if (selection() != before) onChange()
    }

    private companion object {
        const val SEARCH_DELAY_MS = 350
    }
}
