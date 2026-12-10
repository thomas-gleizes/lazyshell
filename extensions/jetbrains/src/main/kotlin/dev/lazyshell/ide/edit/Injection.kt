package dev.lazyshell.ide.edit

import com.intellij.lang.Language
import com.intellij.lang.injection.MultiHostInjector
import com.intellij.lang.injection.MultiHostRegistrar
import com.intellij.psi.ElementManipulators
import com.intellij.psi.PsiElement
import org.jetbrains.yaml.psi.YAMLScalar

/**
 * Shell highlighting inside `command:` (of a session and of its `ready` probe), when the IDE has
 * the Shell Script plugin. Without it, nothing happens.
 */
class LazyshellInjector : MultiHostInjector {
    override fun elementsToInjectIn(): List<Class<out PsiElement>> = listOf(YAMLScalar::class.java)

    override fun getLanguagesToInject(registrar: MultiHostRegistrar, context: PsiElement) {
        if (context !is YAMLScalar) return
        if (!Extractor.isConfigFile(context.containingFile)) return
        if (Extractor.owningKey(context)?.keyText != "command") return
        val language = Language.findLanguageByID(languageId) ?: return
        val range = ElementManipulators.getValueTextRange(context)
        if (range.isEmpty) return
        registrar.startInjecting(language).addPlace(null, null, context, range).doneInjecting()
    }

    companion object {
        /** Overridden by tests, which run on an IDE without the Shell Script plugin. */
        @JvmStatic
        var languageId = "Shell Script"
    }
}
