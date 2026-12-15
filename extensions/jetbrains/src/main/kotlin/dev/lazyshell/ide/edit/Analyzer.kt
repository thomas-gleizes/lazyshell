package dev.lazyshell.ide.edit

import com.intellij.openapi.util.TextRange

/**
 * The checks `lazyshell` runs when it loads a file (duplicate names, unknown references,
 * dependency cycles, rules about tasks), made while typing. What the JSON Schema already says
 * (types, enums, unknown keys) is not repeated here.
 */
object Analyzer {
    private fun cut(label: String, range: TextRange?) = range?.let { Fix(label, listOf(Edit(it, ""))) }
    private fun replace(label: String, range: TextRange, text: String) = Fix(label, listOf(Edit(range, text)))

    private fun newSession(doc: ConfigDoc, name: String) = doc.sessionsInsertion?.let {
        Fix("Create session `$name`", listOf(Edit(TextRange(it.offset, it.offset), "\n${it.indent}- name: $name\n${it.indent}  command: ")))
    }

    private fun newFilter(doc: ConfigDoc, name: String): Fix? {
        doc.filtersInsertion?.let {
            return Fix("Create filter `$name`", listOf(Edit(TextRange(it.offset, it.offset), "\n${it.indent}- name: $name\n${it.indent}  include: ")))
        }
        return doc.filtersBlockInsertion?.let {
            Fix("Create filter `$name`", listOf(Edit(TextRange(it.offset, it.offset), "filters:\n${it.indent}- name: $name\n${it.indent}  include: \n")))
        }
    }

    fun problems(doc: ConfigDoc): List<Problem> {
        val problems = mutableListOf<Problem>()
        val names = doc.sessions.mapNotNull { it.name }
        val known = names.map { it.value }.toSet()

        val seen = mutableSetOf<String>()
        for (name in names) {
            if (!seen.add(name.value)) {
                val free = generateSequence(2) { it + 1 }.map { "${name.value}-$it" }.first { it !in known }
                problems += Problem(name.range, "Duplicate session name `${name.value}`", fixes = listOf(replace("Rename to `$free`", name.range, free)))
            }
        }

        val filterNames = mutableSetOf<String>()
        val declaredFilters = doc.filterNames.map { it.value }.toSet()
        for (filter in doc.filterNames) {
            if (!filterNames.add(filter.value)) {
                val free = generateSequence(2) { it + 1 }.map { "${filter.value}-$it" }.first { it !in declaredFilters }
                problems += Problem(filter.range, "Duplicate filter name `${filter.value}`", fixes = listOf(replace("Rename to `$free`", filter.range, free)))
            }
        }

        val aliases = mutableSetOf<String>()
        for (session in doc.sessions) {
            val alias = session.alias ?: continue
            val removal = listOfNotNull(cut("Remove the alias", session.aliasRemoval))
            if (alias.value in known) {
                problems += Problem(alias.range, "Alias `${alias.value}` is also a session name", fixes = removal)
            } else if (!aliases.add(alias.value)) {
                problems += Problem(alias.range, "Duplicate alias `${alias.value}`", fixes = removal)
            }
        }

        val declaredGroups = doc.groups?.map { it.value }?.toSet()
        for (session in doc.sessions) {
            for (dependency in session.dependsOn) {
                if (dependency.value !in known) {
                    val fixes = listOfNotNull(
                        Similar.closest(dependency.value, known - listOfNotNull(session.name?.value))?.let { replace("Change to `$it`", dependency.range, it) },
                        newSession(doc, dependency.value),
                        cut("Remove `${dependency.value}` from depends_on", dependency.removal),
                    )
                    problems += Problem(dependency.range, "Unknown session `${dependency.value}` in depends_on", fixes = fixes)
                }
            }
            for (filter in session.filters) {
                if (filter.value !in filterNames) {
                    val fixes = listOfNotNull(
                        Similar.closest(filter.value, filterNames)?.let { replace("Change to `$it`", filter.range, it) },
                        newFilter(doc, filter.value),
                        cut("Remove `${filter.value}` from filters", filter.removal),
                    )
                    problems += Problem(filter.range, "Unknown filter `${filter.value}`: declare it under the root `filters`", fixes = fixes)
                }
            }
            if (session.isTask) {
                session.readyKey?.let {
                    problems += Problem(it, "A task cannot have a `ready` probe", fixes = listOfNotNull(cut("Remove `ready`", session.readyRemoval)))
                }
                if (session.restartPolicy?.value == "always") {
                    val fix = replace("Use `on-failure`", session.restartPolicy.range, "on-failure")
                    problems += Problem(session.restartPolicy.range, "A task cannot restart `always`: use `on-failure`", fixes = listOf(fix))
                }
                session.resetAfterKey?.let {
                    problems += Problem(it, "`reset_after` only applies to services", fixes = listOfNotNull(cut("Remove `reset_after`", session.resetAfterRemoval)))
                }
            }
            val group = session.group
            if (declaredGroups != null && group != null && group.value !in declaredGroups) {
                problems += Problem(group.range, "Group `${group.value}` is not listed under `groups`", Severity.WEAK_WARNING)
            }
        }

        problems += cycles(doc)
        return problems
    }

    /** One problem per dependency that closes a loop, on that `depends_on` entry. */
    private fun cycles(doc: ConfigDoc): List<Problem> {
        val dependencies = doc.sessions.filter { it.name != null }.associateBy({ it.name!!.value }, { it.dependsOn })
        val problems = mutableListOf<Problem>()
        val done = mutableSetOf<String>()

        fun visit(name: String, path: MutableList<String>) {
            if (name in done) return
            path += name
            for (dependency in dependencies[name].orEmpty()) {
                val start = path.indexOf(dependency.value)
                if (start >= 0) {
                    val loop = (path.subList(start, path.size) + dependency.value).joinToString(" → ")
                    val fixes = listOfNotNull(cut("Remove `${dependency.value}` from depends_on", dependency.removal))
                    problems += Problem(dependency.range, "Dependency cycle: $loop", fixes = fixes)
                } else if (dependency.value in dependencies) {
                    visit(dependency.value, path)
                }
            }
            path.removeLast()
            done += name
        }
        for (name in dependencies.keys) visit(name, mutableListOf())
        return problems
    }

    /** What to colour: names where they are declared, and the references that resolve. */
    fun highlights(doc: ConfigDoc): List<Highlight> {
        val sessions = doc.sessions.mapNotNull { it.name?.value }.toSet()
        val filters = doc.filterNames.map { it.value }.toSet()
        return buildList {
            doc.sessions.forEach { session ->
                session.name?.let { add(Highlight(it.range, Role.SESSION)) }
                session.dependsOn.filter { it.value in sessions }.forEach { add(Highlight(it.range, Role.SESSION)) }
                session.filters.filter { it.value in filters }.forEach { add(Highlight(it.range, Role.FILTER)) }
            }
            doc.filterNames.forEach { add(Highlight(it.range, Role.FILTER)) }
        }
    }
}
