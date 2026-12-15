package dev.lazyshell.ide.edit

import com.intellij.codeInsight.intention.IntentionAction
import com.intellij.openapi.editor.Editor
import com.intellij.openapi.project.Project
import com.intellij.psi.PsiDocumentManager
import com.intellij.psi.PsiFile

/** Applies the edits of a [Fix] to the document, last one first so that earlier offsets stay valid. */
class TextFix(private val fix: Fix) : IntentionAction {
    override fun getText() = fix.label
    override fun getFamilyName() = "Lazyshell"
    override fun isAvailable(project: Project, editor: Editor?, file: PsiFile?) = true
    override fun startInWriteAction() = true

    override fun invoke(project: Project, editor: Editor?, file: PsiFile?) {
        file ?: return
        val document = editor?.document ?: PsiDocumentManager.getInstance(project).getDocument(file) ?: return
        for (edit in fix.edits.sortedByDescending { it.range.startOffset }) {
            document.replaceString(edit.range.startOffset, edit.range.endOffset, edit.text)
        }
        PsiDocumentManager.getInstance(project).commitDocument(document)
    }
}
