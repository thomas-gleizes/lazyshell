package dev.lazyshell.ide.edit

import com.intellij.openapi.editor.ex.EditorEx
import com.intellij.testFramework.fixtures.BasePlatformTestCase
import org.jetbrains.yaml.psi.YAMLFile

class RenameTest : BasePlatformTestCase() {
    private val yaml = """
        filters:
          - name: errors
            include: ERROR
        sessions:
          - name: db
            alias: d
            command: x
          - name: api
            command: y
            depends_on: [db]
            filters: [errors]
          - name: worker
            command: z
            depends_on:
              - db
              - api
    """.trimIndent() + "\n"

    private fun doc(caretText: String): Pair<ConfigDoc, Int> {
        myFixture.configureByText("lazyshell.yml", caretText)
        return Extractor.extract(myFixture.file as YAMLFile) to myFixture.caretOffset
    }

    private fun rename(withCaret: String, newName: String, expected: String) {
        val (doc, offset) = doc(withCaret)
        val target = Renames.targetAt(doc, offset)!!
        assertNull(Renames.validate(doc, target, newName))
        Renamer.apply(project, myFixture.file, Renames.edits(doc, target, newName), "Rename")
        myFixture.checkResult(expected)
    }

    fun testASessionIsRenamedWhereverItIsNamed() {
        val expected = yaml.replace("- name: db", "- name: database").replace("[db]", "[database]").replace("- db\n", "- database\n")
        rename(yaml.replace("- name: db", "- name: d<caret>b"), "database", expected)
    }

    fun testFromAReferenceAsWell() {
        val expected = yaml.replace("- name: api", "- name: gateway").replace("- api", "- gateway")
        rename(yaml.replace("- api", "- a<caret>pi"), "gateway", expected)
    }

    fun testAFilterAndItsUses() {
        val expected = yaml.replace("name: errors", "name: only-errors").replace("[errors]", "[only-errors]")
        rename(yaml.replace("name: errors", "name: er<caret>rors"), "only-errors", expected)
    }

    fun testNothingToRenameElsewhere() {
        val (doc, offset) = doc(yaml.replace("command: x", "comm<caret>and: x"))
        assertNull(Renames.targetAt(doc, offset))
        val (docUnknown, offsetUnknown) = doc(yaml.replace("[db]", "[gho<caret>st]"))
        assertNull(Renames.targetAt(docUnknown, offsetUnknown)) // an unknown name is a problem, not something to rename
    }

    fun testNamesThatWouldBreakTheFile() {
        val (doc, offset) = doc(yaml.replace("- name: db", "- name: d<caret>b"))
        val target = Renames.targetAt(doc, offset)!!
        assertEquals("`api` already exists", Renames.validate(doc, target, "api"))
        assertEquals("`d` is already used as an alias", Renames.validate(doc, target, "d"))
        assertEquals("The name cannot be empty", Renames.validate(doc, target, " "))
        assertNotNull(Renames.validate(doc, target, "a: b"))
        assertNotNull(Renames.validate(doc, target, "- x"))
        assertNotNull(Renames.validate(doc, target, "x #y"))
        assertNull(Renames.validate(doc, target, "my db 2"))
    }

    fun testTheRenameHandlerOnlyActsOnNamesOfLazyshellFiles() {
        val handler = LazyshellRenameHandler()
        myFixture.configureByText("lazyshell.yml", yaml.replace("- name: db", "- name: d<caret>b"))
        assertTrue(handler.isAvailableOnDataContext((myFixture.editor as EditorEx).dataContext))
        myFixture.configureByText("lazyshell.yml", yaml.replace("command: x", "comm<caret>and: x"))
        assertFalse(handler.isAvailableOnDataContext((myFixture.editor as EditorEx).dataContext))
        myFixture.configureByText("compose.yml", yaml.replace("- name: db", "- name: d<caret>b"))
        assertFalse(handler.isAvailableOnDataContext((myFixture.editor as EditorEx).dataContext))
    }
}
