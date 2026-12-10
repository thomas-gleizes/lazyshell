package dev.lazyshell.ide.edit

/**
 * The checks `lazyshell` runs when it loads a file (duplicate names, unknown references,
 * dependency cycles, rules about tasks), made while typing. What the JSON Schema already says
 * (types, enums, unknown keys) is not repeated here.
 */
object Analyzer {
    fun problems(doc: ConfigDoc): List<Problem> {
        val problems = mutableListOf<Problem>()
        val names = doc.sessions.mapNotNull { it.name }
        val known = names.map { it.value }.toSet()

        val seen = mutableSetOf<String>()
        for (name in names) {
            if (!seen.add(name.value)) problems += Problem(name.range, "Duplicate session name `${name.value}`")
        }

        val filterNames = mutableSetOf<String>()
        for (filter in doc.filterNames) {
            if (!filterNames.add(filter.value)) problems += Problem(filter.range, "Duplicate filter name `${filter.value}`")
        }

        val aliases = mutableSetOf<String>()
        for (session in doc.sessions) {
            val alias = session.alias ?: continue
            if (alias.value in known) {
                problems += Problem(alias.range, "Alias `${alias.value}` is also a session name")
            } else if (!aliases.add(alias.value)) {
                problems += Problem(alias.range, "Duplicate alias `${alias.value}`")
            }
        }

        val declaredGroups = doc.groups?.map { it.value }?.toSet()
        for (session in doc.sessions) {
            for (dependency in session.dependsOn) {
                if (dependency.value !in known) {
                    problems += Problem(dependency.range, "Unknown session `${dependency.value}` in depends_on")
                }
            }
            for (filter in session.filters) {
                if (filter.value !in filterNames) {
                    problems += Problem(filter.range, "Unknown filter `${filter.value}`: declare it under the root `filters`")
                }
            }
            if (session.isTask) {
                session.readyKey?.let { problems += Problem(it, "A task cannot have a `ready` probe") }
                if (session.restartPolicy?.value == "always") {
                    problems += Problem(session.restartPolicy.range, "A task cannot restart `always`: use `on-failure`")
                }
                session.resetAfterKey?.let { problems += Problem(it, "`reset_after` only applies to services") }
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
                    problems += Problem(dependency.range, "Dependency cycle: $loop")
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
