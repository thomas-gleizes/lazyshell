package dev.lazyshell.ide

import javax.swing.DefaultListSelectionModel

/** A line of the session list: a group title, or a session under it. */
sealed interface Row {
    data class Header(val group: String) : Row
    data class Item(val session: Session) : Row

    companion object {
        /**
         * Group titles interleaved with their sessions. The daemon already sends the sessions
         * grouped; groups are kept in the order they first appear.
         */
        fun build(sessions: List<Session>): List<Row> =
            sessions.groupBy { it.group }.flatMap { (group, members) ->
                listOf<Row>(Header(group)) + members.map(::Item)
            }
    }
}

/** Same line, ignoring what changes every second (state, CPU, ...). */
fun Row.sameLineAs(other: Row): Boolean = when (this) {
    is Row.Header -> other is Row.Header && other.group == group
    is Row.Item -> other is Row.Item && other.session.name == session.name
}

/**
 * Selection that never rests on a group title: a click on a title is ignored, and arrow keys
 * move over it to the next session in the direction of travel.
 */
class SkipHeadersSelectionModel(private val isHeader: (Int) -> Boolean, private val size: () -> Int) :
    DefaultListSelectionModel() {
    init {
        selectionMode = SINGLE_SELECTION
    }

    override fun setSelectionInterval(index0: Int, index1: Int) {
        if (!isHeader(index0)) return super.setSelectionInterval(index0, index1)
        val step = if (leadSelectionIndex < index0) 1 else -1
        var next = index0 + step
        while (next in 0 until size() && isHeader(next)) next += step
        if (next in 0 until size()) super.setSelectionInterval(next, next)
    }
}
