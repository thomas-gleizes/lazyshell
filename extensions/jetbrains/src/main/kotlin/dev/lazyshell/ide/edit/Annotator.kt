package dev.lazyshell.ide.edit

import com.intellij.lang.annotation.AnnotationHolder
import com.intellij.lang.annotation.Annotator
import com.intellij.lang.annotation.HighlightSeverity
import com.intellij.openapi.editor.DefaultLanguageHighlighterColors
import com.intellij.openapi.editor.colors.TextAttributesKey
import com.intellij.openapi.project.DumbAware
import com.intellij.psi.PsiElement
import org.jetbrains.yaml.psi.YAMLFile

object LazyshellColors {
    val SESSION = TextAttributesKey.createTextAttributesKey("LAZYSHELL_SESSION", DefaultLanguageHighlighterColors.CLASS_NAME)
    val FILTER = TextAttributesKey.createTextAttributesKey("LAZYSHELL_FILTER", DefaultLanguageHighlighterColors.CONSTANT)
}

/**
 * On top of the YAML highlighting: session and filter names get their own colour (declaration and
 * references alike), and the file-level checks of [Analyzer] show as errors while typing.
 */
class LazyshellAnnotator : Annotator, DumbAware {
    override fun annotate(element: PsiElement, holder: AnnotationHolder) {
        if (element !is YAMLFile || !Extractor.isConfigFile(element)) return
        val doc = Extractor.extract(element)

        for (highlight in Analyzer.highlights(doc)) {
            val key = if (highlight.role == Role.SESSION) LazyshellColors.SESSION else LazyshellColors.FILTER
            holder.newSilentAnnotation(HighlightSeverity.INFORMATION).range(highlight.range).textAttributes(key).create()
        }
        for (problem in Analyzer.problems(doc)) {
            val severity = if (problem.severity == Severity.ERROR) HighlightSeverity.ERROR else HighlightSeverity.WEAK_WARNING
            val builder = holder.newAnnotation(severity, problem.message).range(problem.range)
            problem.fixes.forEach { builder.withFix(TextFix(it)) }
            builder.create()
        }
    }
}
