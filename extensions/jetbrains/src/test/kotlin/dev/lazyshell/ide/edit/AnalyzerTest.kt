package dev.lazyshell.ide.edit

import com.intellij.openapi.util.TextRange
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class AnalyzerTest {
    private var offset = 0

    /** A node at a distinct place, so problems can be told apart by their range. */
    private fun node(value: String) = Node(value, TextRange(offset, offset + value.length).also { offset += 100 })

    private fun session(
        name: String,
        deps: List<String> = emptyList(),
        type: String? = null,
        alias: String? = null,
        filters: List<String> = emptyList(),
        group: String? = null,
    ) = SessionDoc(
        name = node(name), alias = alias?.let(::node), group = group?.let(::node), type = type?.let(::node),
        dependsOn = deps.map(::node), filters = filters.map(::node),
    )

    private fun messages(doc: ConfigDoc) = Analyzer.problems(doc).map { it.message }

    @Test
    fun `a valid file has no problem`() {
        val doc = ConfigDoc(
            sessions = listOf(session("db"), session("api", deps = listOf("db"), alias = "a", filters = listOf("errors"))),
            filterNames = listOf(node("errors")),
        )
        assertTrue(Analyzer.problems(doc).isEmpty())
    }

    @Test
    fun `duplicates and unknown references are reported where they are written`() {
        val doc = ConfigDoc(
            sessions = listOf(session("api"), session("api", deps = listOf("ghost"), filters = listOf("nope"))),
            filterNames = listOf(node("f"), node("f")),
        )
        assertEquals(
            listOf(
                "Duplicate session name `api`",
                "Duplicate filter name `f`",
                "Unknown session `ghost` in depends_on",
                "Unknown filter `nope`: declare it under the root `filters`",
            ),
            messages(doc),
        )
    }

    @Test
    fun `an alias must not be a session name nor repeated`() {
        val doc = ConfigDoc(
            sessions = listOf(session("a", alias = "b"), session("b", alias = "x"), session("c", alias = "x")),
        )
        assertEquals(listOf("Alias `b` is also a session name", "Duplicate alias `x`"), messages(doc))
    }

    @Test
    fun `a dependency cycle is reported on the entry that closes it, with the loop`() {
        val doc = ConfigDoc(sessions = listOf(session("a", deps = listOf("b")), session("b", deps = listOf("c")), session("c", deps = listOf("a"))))
        assertEquals(listOf("Dependency cycle: a → b → c → a"), messages(doc))
        val self = ConfigDoc(sessions = listOf(session("a", deps = listOf("a"))))
        assertEquals(listOf("Dependency cycle: a → a"), messages(self))
    }

    @Test
    fun `rules about tasks`() {
        val task = session("t", type = "task").copy(
            readyKey = TextRange(1, 2), restartPolicy = node("always"), resetAfterKey = TextRange(3, 4),
        )
        assertEquals(
            listOf(
                "A task cannot have a `ready` probe",
                "A task cannot restart `always`: use `on-failure`",
                "`reset_after` only applies to services",
            ),
            messages(ConfigDoc(sessions = listOf(task))),
        )
        assertTrue(messages(ConfigDoc(sessions = listOf(task.copy(type = node("service"))))).isEmpty())
    }

    @Test
    fun `an undeclared group is only a hint, and only when groups are declared`() {
        val sessions = listOf(session("a", group = "back"))
        assertTrue(Analyzer.problems(ConfigDoc(sessions = sessions)).isEmpty())
        val problems = Analyzer.problems(ConfigDoc(sessions = sessions, groups = listOf(node("front"))))
        assertEquals(Severity.WEAK_WARNING, problems.single().severity)
    }

    @Test
    fun `only names that resolve are coloured`() {
        val doc = ConfigDoc(
            sessions = listOf(session("db"), session("api", deps = listOf("db", "ghost"), filters = listOf("errors"))),
            filterNames = listOf(node("errors")),
        )
        val roles = Analyzer.highlights(doc).groupingBy { it.role }.eachCount()
        // db (declaration), api (declaration), db (reference); errors twice.
        assertEquals(mapOf(Role.SESSION to 3, Role.FILTER to 2), roles)
    }
}
