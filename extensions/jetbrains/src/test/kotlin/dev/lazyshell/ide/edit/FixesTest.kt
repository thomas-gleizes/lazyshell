package dev.lazyshell.ide.edit

import com.intellij.testFramework.fixtures.BasePlatformTestCase

/** Alt+Enter on a problem of lazyshell.yml: the text after applying the correction. */
class FixesTest : BasePlatformTestCase() {
    private val sessions = """
        sessions:
          - name: db
            command: x
          - name: cache
            command: x
    """.trimIndent()

    private fun fix(before: String, label: String, after: String) {
        myFixture.configureByText("lazyshell.yml", before.trimIndent() + "\n")
        myFixture.launchAction(myFixture.findSingleIntention(label))
        myFixture.checkResult(after.trimIndent() + "\n")
    }

    private fun api(dependsOn: String) = "$sessions\n  - name: api\n    command: y\n$dependsOn"

    fun testRemoveFromAFlowListWhateverThePosition() {
        val label = "Remove `ghost` from depends_on"
        fix(api("    depends_on: [db, gh<caret>ost, cache]"), label, api("    depends_on: [db, cache]"))
        fix(api("    depends_on: [db, gh<caret>ost]"), label, api("    depends_on: [db]"))
        fix(api("    depends_on: [gh<caret>ost, db]"), label, api("    depends_on: [db]"))
    }

    fun testRemovingTheOnlyEntryDropsTheKey() {
        fix(api("    depends_on: [gh<caret>ost]"), "Remove `ghost` from depends_on", "$sessions\n  - name: api\n    command: y")
        fix(api("    depends_on:\n      - gh<caret>ost"), "Remove `ghost` from depends_on", "$sessions\n  - name: api\n    command: y")
    }

    fun testRemoveFromABlockList() {
        fix(
            api("    depends_on:\n      - db\n      - gh<caret>ost\n      - cache"),
            "Remove `ghost` from depends_on",
            api("    depends_on:\n      - db\n      - cache"),
        )
    }

    fun testCreateTheMissingSession() {
        fix(
            api("    depends_on: [gh<caret>ost]"),
            "Create session `ghost`",
            "${api("    depends_on: [ghost]")}\n  - name: ghost\n    command: ",
        )
    }

    fun testDidYouMean() {
        fix(api("    depends_on: [dbb<caret>]"), "Change to `db`", api("    depends_on: [db]"))
    }

    fun testCycleIsBrokenByRemovingTheEntryThatClosesIt() {
        fix(
            """
            sessions:
              - name: a
                command: x
                depends_on: [b]
              - name: b
                command: y
                depends_on: [a<caret>]
            """,
            "Remove `a` from depends_on",
            """
            sessions:
              - name: a
                command: x
                depends_on: [b]
              - name: b
                command: y
            """,
        )
    }

    fun testDuplicateNameIsRenamed() {
        fix(
            "sessions:\n  - name: api\n    command: x\n  - name: ap<caret>i\n    command: y",
            "Rename to `api-2`",
            "sessions:\n  - name: api\n    command: x\n  - name: api-2\n    command: y",
        )
    }

    fun testAliasEqualToANameIsRemoved() {
        fix(
            "sessions:\n  - name: db\n    alias: d<caret>b\n    command: x",
            "Remove the alias",
            "sessions:\n  - name: db\n    command: x",
        )
    }

    private val task = "sessions:\n  - name: t\n    type: task\n    command: x\n"

    fun testRulesAboutTasks() {
        fix(
            "${task}    re<caret>ady:\n      command: y\n    restart: on-failure",
            "Remove `ready`",
            "${task}    restart: on-failure",
        )
        fix("${task}    restart: alw<caret>ays", "Use `on-failure`", "${task}    restart: on-failure")
        fix(
            "${task}    restart:\n      policy: on-failure\n      reset_<caret>after: 5s",
            "Remove `reset_after`",
            "${task}    restart:\n      policy: on-failure",
        )
    }

    fun testCreateAFilterInAnExistingList() {
        fix(
            "filters:\n  - name: errors\n    include: ERROR\nsessions:\n  - name: api\n    command: y\n    filters: [wa<caret>rn]",
            "Create filter `warn`",
            "filters:\n  - name: errors\n    include: ERROR\n  - name: warn\n    include: \nsessions:\n  - name: api\n    command: y\n    filters: [warn]",
        )
    }

    fun testCreateTheFiltersBlockWhenThereIsNone() {
        fix(
            "sessions:\n  - name: api\n    command: y\n    filters: [wa<caret>rn]",
            "Create filter `warn`",
            "filters:\n  - name: warn\n    include: \nsessions:\n  - name: api\n    command: y\n    filters: [warn]",
        )
    }
}
