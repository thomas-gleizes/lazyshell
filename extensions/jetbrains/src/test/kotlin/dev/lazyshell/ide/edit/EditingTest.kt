package dev.lazyshell.ide.edit

import com.intellij.codeInsight.daemon.impl.HighlightInfo
import com.intellij.lang.annotation.HighlightSeverity
import com.intellij.lang.injection.InjectedLanguageManager
import com.intellij.testFramework.fixtures.BasePlatformTestCase
import org.jetbrains.yaml.psi.YAMLScalar
import org.jetbrains.yaml.schema.YamlJsonSchemaHighlightingInspection

/** Runs in a headless IDE: the plugin's schema, annotator, references and injector as a user sees them. */
class EditingTest : BasePlatformTestCase() {
    private val file = "lazyshell.yml"

    override fun tearDown() {
        try {
            LazyshellInjector.languageId = "Shell Script"
        } finally {
            super.tearDown()
        }
    }

    private fun highlights(text: String): List<HighlightInfo> {
        myFixture.configureByText(file, text.trimIndent())
        return myFixture.doHighlighting()
    }

    fun testReferenceToUnknownSessionIsAnError() {
        val errors = highlights(
            """
            sessions:
              - name: db
                command: x
              - name: api
                command: y
                depends_on: [db, ghost]
            """,
        ).filter { it.severity == HighlightSeverity.ERROR }
        assertEquals(listOf("Unknown session `ghost` in depends_on"), errors.map { it.description })
    }

    fun testCycleIsAnError() {
        val errors = highlights(
            """
            sessions:
              - name: a
                command: x
                depends_on: [b]
              - name: b
                command: y
                depends_on: [a]
            """,
        ).filter { it.severity == HighlightSeverity.ERROR }
        assertTrue(errors.toString(), errors.any { it.description.startsWith("Dependency cycle") })
    }

    fun testOtherFileNamesAreLeftAlone() {
        myFixture.configureByText("docker-compose.yml", "sessions:\n  - name: a\n    depends_on: [ghost]\n")
        assertTrue(myFixture.doHighlighting().none { it.description?.contains("Unknown session") == true })
    }

    fun testSessionNamesGetTheirOwnColour() {
        val coloured = highlights(
            """
            sessions:
              - name: db
                command: x
              - name: api
                command: y
                depends_on: [db]
            """,
        ).filter { it.forcedTextAttributesKey == LazyshellColors.SESSION }
        assertEquals(3, coloured.size) // db, api, and the reference to db
    }

    fun testDependsOnCompletionOffersOtherSessions() {
        myFixture.configureByText(
            file,
            """
            sessions:
              - name: db
                command: x
              - name: api
                command: y
                depends_on: [<caret>]
            """.trimIndent(),
        )
        myFixture.completeBasic()
        assertEquals(listOf("db"), myFixture.lookupElementStrings)
    }

    fun testDependsOnReferenceGoesToTheDeclaration() {
        myFixture.configureByText(
            file,
            """
            sessions:
              - name: db
                command: x
              - name: api
                command: y
                depends_on: [d<caret>b]
            """.trimIndent(),
        )
        val target = myFixture.getReferenceAtCaretPosition()!!.resolve()
        assertEquals("db", (target as YAMLScalar).textValue)
        assertEquals(1, myFixture.editor.document.getLineNumber(target.textOffset)) // `- name: db`
    }

    fun testFilterNamesAreCompleted() {
        myFixture.configureByText(
            file,
            """
            filters:
              - name: errors
                include: ERROR
            sessions:
              - name: api
                command: y
                filters: [<caret>]
            """.trimIndent(),
        )
        myFixture.completeBasic()
        assertEquals(listOf("errors"), myFixture.lookupElementStrings)
    }

    fun testSchemaCompletesSessionKeys() {
        myFixture.configureByText(
            file,
            """
            sessions:
              - name: api
                command: y
                dep<caret>
            """.trimIndent(),
        )
        myFixture.completeBasic()
        // One candidate left: completion inserted it.
        assertTrue(myFixture.editor.document.text, myFixture.editor.document.text.contains("depends_on"))
    }

    fun testSchemaCompletesEnumValues() {
        myFixture.configureByText(
            file,
            """
            sessions:
              - name: api
                command: y
                type: <caret>
            """.trimIndent(),
        )
        myFixture.completeBasic()
        assertEquals(setOf("service", "task"), myFixture.lookupElementStrings!!.toSet())
    }

    fun testSchemaFlagsAnUnknownKey() {
        myFixture.enableInspections(YamlJsonSchemaHighlightingInspection::class.java)
        val warnings = highlights(
            """
            sessions:
              - name: api
                command: y
                depend_on: [db]
            """,
        ).mapNotNull { it.description }
        assertTrue(warnings.toString(), warnings.any { it.contains("depend_on") })
    }

    fun testCommandsAreInjectedWithAShellLanguageWhenAvailable() {
        // The test IDE has no Shell Script plugin: stand in with another language to check the mechanism.
        LazyshellInjector.languageId = "JSON"
        myFixture.configureByText(
            file,
            """
            sessions:
              - name: api
                command: '{"a": 1}'
                ready:
                  command: '[1]'
            """.trimIndent(),
        )
        val scalars = com.intellij.psi.util.PsiTreeUtil.findChildrenOfType(myFixture.file, YAMLScalar::class.java)
        val injections = InjectedLanguageManager.getInstance(project)
        val injected = scalars.filter { injections.getInjectedPsiFiles(it)?.isNotEmpty() == true }.map { it.textValue }
        assertEquals(listOf("""{"a": 1}""", "[1]"), injected)
    }

    fun testNothingIsInjectedWithoutTheLanguage() {
        LazyshellInjector.languageId = "No Such Language"
        myFixture.configureByText(file, "sessions:\n  - name: api\n    command: ls\n")
        val scalars = com.intellij.psi.util.PsiTreeUtil.findChildrenOfType(myFixture.file, YAMLScalar::class.java)
        assertTrue(scalars.none { InjectedLanguageManager.getInstance(project).getInjectedPsiFiles(it)?.isNotEmpty() == true })
    }
}
