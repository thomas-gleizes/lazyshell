package dev.lazyshell.ide

import com.intellij.execution.filters.TextConsoleBuilderFactory
import com.intellij.openapi.util.Disposer
import com.intellij.testFramework.fixtures.BasePlatformTestCase
import com.intellij.util.ui.UIUtil
import javax.swing.JComboBox

class OutputTest : BasePlatformTestCase() {
    private var changes = 0

    private fun panel(): OutputPanel {
        val console = TextConsoleBuilderFactory.getInstance().createBuilder(project).console
        Disposer.register(testRootDisposable, console)
        return OutputPanel(console) { changes++ }
    }

    private val filters = listOf(LogFilter("errors", "include: ERROR"), LogFilter("quiet", "exclude: INFO"))

    fun testNothingIsSelectedByDefault() {
        val panel = panel()
        assertTrue(panel.selection().isAll)
        panel.setFilters(filters)
        assertTrue(panel.selection().isAll)
        assertEquals(0, changes)
    }

    fun testChoosingAFilterChangesTheSelection() {
        val panel = panel()
        panel.setFilters(filters)
        val box = UIUtil.findComponentOfType(panel, JComboBox::class.java)!!
        assertEquals(3, box.itemCount) // all lines + 2 filters
        box.selectedIndex = 1
        assertEquals(LineSelection(listOf("errors"), ""), panel.selection())
        assertEquals(1, changes)
    }

    fun testAFilterTheNewSessionLacksIsDropped() {
        val panel = panel()
        panel.setFilters(filters)
        UIUtil.findComponentOfType(panel, JComboBox::class.java)!!.selectedIndex = 2
        changes = 0
        panel.setFilters(filters) // same list: the choice stays, nothing to redo
        assertEquals(listOf("quiet"), panel.selection().filters)
        assertEquals(0, changes)
        panel.setFilters(listOf(LogFilter("errors", ""))) // another session
        assertTrue(panel.selection().isAll)
        assertEquals(1, changes)
    }

    fun testTheBoxHidesWhenThereIsNothingToChoose() {
        val panel = panel()
        panel.setFilters(emptyList())
        assertFalse(UIUtil.findComponentOfType(panel, JComboBox::class.java)!!.isVisible)
        panel.setFilters(filters)
        assertTrue(UIUtil.findComponentOfType(panel, JComboBox::class.java)!!.isVisible)
    }
}
