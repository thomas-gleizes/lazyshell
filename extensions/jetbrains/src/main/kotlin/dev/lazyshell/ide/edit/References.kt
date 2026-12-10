package dev.lazyshell.ide.edit

import com.intellij.patterns.PlatformPatterns
import com.intellij.psi.ElementManipulators
import com.intellij.psi.PsiElement
import com.intellij.psi.PsiReference
import com.intellij.psi.PsiReferenceBase
import com.intellij.psi.PsiReferenceContributor
import com.intellij.psi.PsiReferenceProvider
import com.intellij.psi.PsiReferenceRegistrar
import com.intellij.util.ProcessingContext
import org.jetbrains.yaml.psi.YAMLFile
import org.jetbrains.yaml.psi.YAMLScalar

/**
 * The names written in `depends_on` and in a session's `filters` refer to a session or a filter of
 * the same file: Ctrl+click goes to the declaration, and completion offers the existing names.
 */
class LazyshellReferenceContributor : PsiReferenceContributor() {
    override fun registerReferenceProviders(registrar: PsiReferenceRegistrar) {
        registrar.registerReferenceProvider(PlatformPatterns.psiElement(YAMLScalar::class.java), object : PsiReferenceProvider() {
            override fun getReferencesByElement(element: PsiElement, context: ProcessingContext): Array<PsiReference> {
                if (!Extractor.isConfigFile(element.containingFile)) return PsiReference.EMPTY_ARRAY
                val target = when (Extractor.owningKey(element)?.keyText) {
                    "depends_on" -> Target.SESSION
                    "filters" -> Target.FILTER
                    else -> return PsiReference.EMPTY_ARRAY
                }
                return arrayOf(NameReference(element as YAMLScalar, target))
            }
        })
    }

    enum class Target { SESSION, FILTER }

    private class NameReference(element: YAMLScalar, private val target: Target) :
        PsiReferenceBase<YAMLScalar>(element, ElementManipulators.getValueTextRange(element), true) {

        /** Declarations of the kind this reference points to, in file order. */
        private fun declarations(): List<Node> {
            val file = element.containingFile as? YAMLFile ?: return emptyList()
            val doc = Extractor.extract(file)
            return if (target == Target.SESSION) doc.sessions.mapNotNull { it.name } else doc.filterNames
        }

        override fun resolve(): PsiElement? = declarations().firstOrNull { it.value == element.textValue }?.psi

        override fun getVariants(): Array<Any> {
            val names = declarations().map { it.value }.distinct()
            // A session cannot depend on itself: do not suggest its own name.
            val own = if (target == Target.SESSION) ownName() else null
            return names.filter { it != own }.toTypedArray()
        }

        private fun ownName(): String? {
            // `element` sits in a sequence under the session mapping: climb to that mapping.
            val session = generateSequence(element as PsiElement) { it.parent }
                .filterIsInstance<org.jetbrains.yaml.psi.YAMLMapping>().firstOrNull()
            return (session?.getKeyValueByKey("name")?.value as? YAMLScalar)?.textValue
        }
    }
}
