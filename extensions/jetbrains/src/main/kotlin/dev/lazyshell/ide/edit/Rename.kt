package dev.lazyshell.ide.edit

import com.intellij.openapi.actionSystem.CommonDataKeys
import com.intellij.openapi.actionSystem.DataContext
import com.intellij.openapi.command.WriteCommandAction
import com.intellij.openapi.editor.Editor
import com.intellij.openapi.project.Project
import com.intellij.openapi.ui.InputValidatorEx
import com.intellij.openapi.ui.Messages
import com.intellij.psi.PsiDocumentManager
import com.intellij.psi.PsiElement
import com.intellij.psi.PsiFile
import com.intellij.refactoring.rename.RenameHandler
import org.jetbrains.yaml.psi.YAMLFile

/** What a rename acts on: a session, or a filter, by its current name. */
data class RenameTarget(val role: Role, val name: String)

/** Renaming a session or a filter, with every place that names it. Pure: works on [ConfigDoc]. */
object Renames {
    private fun nodes(doc: ConfigDoc, role: Role): List<Node> = when (role) {
        Role.SESSION -> doc.sessions.flatMap { listOfNotNull(it.name) + it.dependsOn }
        Role.FILTER -> doc.filterNames + doc.sessions.flatMap { it.filters }
    }

    /** The session or filter named under [offset] (at its declaration or where it is used). */
    fun targetAt(doc: ConfigDoc, offset: Int): RenameTarget? {
        for (role in Role.entries) {
            val known = (if (role == Role.SESSION) doc.sessions.mapNotNull { it.name } else doc.filterNames).map { it.value }.toSet()
            nodes(doc, role).firstOrNull { offset in it.range.startOffset..it.range.endOffset && it.value in known }
                ?.let { return RenameTarget(role, it.value) }
        }
        return null
    }

    /** Why [newName] cannot be used, or null. */
    fun validate(doc: ConfigDoc, target: RenameTarget, newName: String): String? {
        if (newName.isBlank()) return "The name cannot be empty"
        if (newName.any { it.isISOControl() }) return "The name cannot contain control characters"
        if (newName != newName.trim()) return "No space at the ends of the name"
        if (Regex("""^[\[\]{}&*!|>'"%@`#,?:-]|: | #""").containsMatchIn(newName)) return "This name would need quotes in YAML: pick a simpler one"
        if (newName == target.name) return null
        val taken = if (target.role == Role.SESSION) doc.sessions.mapNotNull { it.name?.value } else doc.filterNames.map { it.value }
        if (newName in taken) return "`$newName` already exists"
        if (target.role == Role.SESSION && doc.sessions.any { it.alias?.value == newName }) return "`$newName` is already used as an alias"
        return null
    }

    fun edits(doc: ConfigDoc, target: RenameTarget, newName: String): List<Edit> =
        nodes(doc, target.role).filter { it.value == target.name }.map { Edit(it.range, newName) }
}

object Renamer {
    fun apply(project: Project, file: PsiFile, edits: List<Edit>, title: String) {
        val document = PsiDocumentManager.getInstance(project).getDocument(file) ?: return
        WriteCommandAction.runWriteCommandAction(project, title, null, {
            for (edit in edits.sortedByDescending { it.range.startOffset }) {
                document.replaceString(edit.range.startOffset, edit.range.endOffset, edit.text)
            }
            PsiDocumentManager.getInstance(project).commitDocument(document)
        }, file)
    }
}

/** Shift+F6 on a session or filter name of `lazyshell.yml`: renames it and everything that refers to it. */
class LazyshellRenameHandler : RenameHandler {
    private fun targetAt(dataContext: DataContext): Pair<ConfigDoc, RenameTarget>? {
        val file = CommonDataKeys.PSI_FILE.getData(dataContext) as? YAMLFile ?: return null
        val editor = CommonDataKeys.EDITOR.getData(dataContext) ?: return null
        if (!Extractor.isConfigFile(file)) return null
        val doc = Extractor.extract(file)
        return Renames.targetAt(doc, editor.caretModel.offset)?.let { doc to it }
    }

    override fun isAvailableOnDataContext(dataContext: DataContext) = targetAt(dataContext) != null
    override fun isRenaming(dataContext: DataContext) = isAvailableOnDataContext(dataContext)

    override fun invoke(project: Project, editor: Editor?, file: PsiFile?, dataContext: DataContext) {
        file ?: return
        val (doc, target) = targetAt(dataContext) ?: return
        val kind = if (target.role == Role.SESSION) "session" else "filter"
        val newName = Messages.showInputDialog(
            project, "New name for the $kind `${target.name}` (and every reference to it):", "Rename $kind",
            Messages.getQuestionIcon(), target.name,
            object : InputValidatorEx {
                override fun getErrorText(input: String?) = input?.let { Renames.validate(doc, target, it) }
                override fun checkInput(input: String?) = input != null && Renames.validate(doc, target, input) == null
                override fun canClose(input: String?) = checkInput(input)
            },
        ) ?: return
        if (newName == target.name) return
        Renamer.apply(project, file, Renames.edits(doc, target, newName), "Rename $kind")
    }

    override fun invoke(project: Project, elements: Array<out PsiElement>, dataContext: DataContext) {
        invoke(project, CommonDataKeys.EDITOR.getData(dataContext), CommonDataKeys.PSI_FILE.getData(dataContext), dataContext)
    }
}
