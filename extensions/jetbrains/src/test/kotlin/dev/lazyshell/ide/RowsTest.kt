package dev.lazyshell.ide

import kotlin.test.Test
import kotlin.test.assertEquals

class RowsTest {
    private fun session(name: String, group: String) = Session(
        name, null, group, "running", "running", 1, false, null, null, null, emptyList(), "", null,
    )

    private val rows = Row.build(
        listOf(session("db", "infra"), session("api", "back"), session("worker", "back")),
    )

    @Test
    fun `each group gets a title before its sessions, in order of appearance`() {
        assertEquals(
            listOf("infra", "db", "back", "api", "worker"),
            rows.map { if (it is Row.Header) it.group else (it as Row.Item).session.name },
        )
    }

    @Test
    fun `lines match across refreshes by name even when the state changes`() {
        val later = Row.build(listOf(session("db", "infra").copy(stateKind = "exited")))
        assertEquals(true, rows[1].sameLineAs(later[1]))
        assertEquals(false, rows[1].sameLineAs(rows[3]))
    }

    private fun model() = SkipHeadersSelectionModel({ rows[it] is Row.Header }, { rows.size })

    @Test
    fun `clicking a title selects nothing, arrows skip over titles`() {
        val selection = model()
        selection.setSelectionInterval(0, 0) // title
        assertEquals(1, selection.leadSelectionIndex) // nothing selected: moves to the first session
        selection.setSelectionInterval(2, 2) // title "back", coming from 1: going down
        assertEquals(3, selection.leadSelectionIndex)
        selection.setSelectionInterval(2, 2) // title again, coming from 3: going up
        assertEquals(1, selection.leadSelectionIndex)
        selection.setSelectionInterval(0, 0) // above the first session: stays
        assertEquals(1, selection.leadSelectionIndex)
    }
}
