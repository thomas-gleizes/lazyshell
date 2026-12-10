package dev.lazyshell.ide.edit

import com.intellij.openapi.util.TextRange
import com.intellij.psi.ElementManipulators
import com.intellij.psi.PsiElement
import com.intellij.psi.PsiFile
import org.jetbrains.yaml.psi.YAMLFile
import org.jetbrains.yaml.psi.YAMLKeyValue
import org.jetbrains.yaml.psi.YAMLMapping
import org.jetbrains.yaml.psi.YAMLScalar
import org.jetbrains.yaml.psi.YAMLSequence
import org.jetbrains.yaml.psi.YAMLValue

/** Reads the parts of a `lazyshell.yml` that the checks, colours and references need. */
object Extractor {
    private val FILE_NAMES = setOf("lazyshell.yml", "lazyshell.yaml")

    fun isConfigFile(file: PsiFile?): Boolean {
        file ?: return false
        val name = file.originalFile.virtualFile?.name ?: file.originalFile.name
        return name in FILE_NAMES
    }

    fun extract(file: YAMLFile): ConfigDoc {
        val root = file.documents.firstOrNull()?.topLevelValue as? YAMLMapping ?: return ConfigDoc()
        return ConfigDoc(
            sessions = items(root, "sessions").mapNotNull { (it as? YAMLMapping)?.let(::session) },
            filterNames = items(root, "filters").mapNotNull { (it as? YAMLMapping)?.let { m -> node(m, "name") } },
            groups = root.getKeyValueByKey("groups")?.let {
                items(root, "groups").mapNotNull { g -> (g as? YAMLMapping)?.let { m -> node(m, "name") } }
            },
        )
    }

    private fun session(mapping: YAMLMapping): SessionDoc {
        val restart = mapping.getKeyValueByKey("restart")?.value
        val restartBlock = restart as? YAMLMapping
        return SessionDoc(
            name = node(mapping, "name"),
            alias = node(mapping, "alias"),
            group = node(mapping, "group"),
            type = node(mapping, "type"),
            dependsOn = scalars(mapping, "depends_on"),
            filters = scalars(mapping, "filters"),
            readyKey = mapping.getKeyValueByKey("ready")?.key?.textRange,
            restartPolicy = node(value = if (restartBlock != null) restartBlock.getKeyValueByKey("policy")?.value else restart),
            resetAfterKey = restartBlock?.getKeyValueByKey("reset_after")?.key?.textRange,
        )
    }

    private fun items(mapping: YAMLMapping, key: String): List<YAMLValue> =
        (mapping.getKeyValueByKey(key)?.value as? YAMLSequence)?.items?.mapNotNull { it.value }.orEmpty()

    private fun scalars(mapping: YAMLMapping, key: String): List<Node> =
        items(mapping, key).mapNotNull { node(value = it) }

    private fun node(mapping: YAMLMapping, key: String): Node? = node(value = mapping.getKeyValueByKey(key)?.value)

    private fun node(value: YAMLValue?): Node? {
        val scalar = value as? YAMLScalar ?: return null
        val text = scalar.textValue
        if (text.isBlank()) return null
        return Node(text, absoluteValueRange(scalar), scalar)
    }

    /** The text of the value without its quotes, in file coordinates. */
    fun absoluteValueRange(scalar: PsiElement): TextRange {
        val inside = ElementManipulators.getValueTextRange(scalar)
        return inside.shiftRight(scalar.textRange.startOffset)
    }

    /** The key of the mapping entry holding [element] (as its value, or as an item of its list). */
    fun owningKey(element: PsiElement): YAMLKeyValue? {
        var current: PsiElement? = element.parent
        while (current != null && current !is YAMLKeyValue) {
            if (current is YAMLMapping) return null // a value inside another mapping: not a list item
            current = current.parent
        }
        return current as? YAMLKeyValue
    }
}
