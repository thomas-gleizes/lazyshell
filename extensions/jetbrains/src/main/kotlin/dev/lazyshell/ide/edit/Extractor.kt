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
import org.jetbrains.yaml.psi.YAMLSequenceItem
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
        val text = file.text
        val sessionsKey = root.getKeyValueByKey("sessions")
        val filtersKey = root.getKeyValueByKey("filters")
        return ConfigDoc(
            sessions = items(root, "sessions").mapNotNull { (it as? YAMLMapping)?.let { m -> session(m, text) } },
            filterNames = items(root, "filters").mapNotNull { (it as? YAMLMapping)?.let { m -> node(m, "name") } },
            groups = root.getKeyValueByKey("groups")?.let {
                items(root, "groups").mapNotNull { g -> (g as? YAMLMapping)?.let { m -> node(m, "name") } }
            },
            sessionsInsertion = appendPoint(text, sessionsKey?.value as? YAMLSequence),
            filtersInsertion = appendPoint(text, filtersKey?.value as? YAMLSequence),
            filtersBlockInsertion = if (filtersKey == null && sessionsKey != null) {
                Insertion(lineStart(text, sessionsKey.textRange.startOffset), "  ")
            } else null,
        )
    }

    private fun lineStart(text: String, offset: Int) = text.lastIndexOf('\n', offset - 1) + 1

    /**
     * The lines covered by [range] (newline included) when they hold nothing else but a trailing
     * comment: cutting them leaves no hole. Null for an entry that shares its line with others.
     */
    private fun lineRange(text: String, range: TextRange): TextRange? {
        val start = lineStart(text, range.startOffset)
        if (text.substring(start, range.startOffset).isNotBlank()) return null
        val newline = text.indexOf('\n', range.endOffset)
        val end = if (newline < 0) text.length else newline + 1
        val tail = text.substring(range.endOffset, if (newline < 0) text.length else newline).trim()
        if (tail.isNotEmpty() && !tail.startsWith("#")) return null
        return TextRange(start, end)
    }

    /** What to cut to drop item [index] of a list: the whole key when it is the only one, else the item. */
    private fun itemRemoval(text: String, items: List<YAMLSequenceItem>, index: Int, key: YAMLKeyValue?): TextRange? {
        val item = items[index]
        if (items.size == 1) return key?.let { lineRange(text, it.textRange) }
        val flow = items[0].parent?.text?.trimStart()?.startsWith("[") == true
        if (!flow) return lineRange(text, item.textRange)
        return if (index < items.lastIndex) TextRange(item.textRange.startOffset, items[index + 1].textRange.startOffset)
        else TextRange(items[index - 1].textRange.endOffset, item.textRange.endOffset)
    }

    /** End of the last entry of a block list, with the indentation of its dashes. */
    private fun appendPoint(text: String, sequence: YAMLSequence?): Insertion? {
        val last = sequence?.items?.lastOrNull() ?: return null
        if (sequence.text.trimStart().startsWith("[")) return null
        val dash = last.textRange.startOffset
        val indent = text.substring(lineStart(text, dash), dash)
        if (indent.isNotBlank()) return null
        val newline = text.indexOf('\n', last.textRange.endOffset)
        return Insertion(if (newline < 0) text.length else newline, indent)
    }

    private fun session(mapping: YAMLMapping, text: String): SessionDoc {
        val restart = mapping.getKeyValueByKey("restart")?.value
        val restartBlock = restart as? YAMLMapping
        fun removal(key: YAMLKeyValue?) = key?.let { lineRange(text, it.textRange) }
        return SessionDoc(
            readyRemoval = removal(mapping.getKeyValueByKey("ready")),
            aliasRemoval = removal(mapping.getKeyValueByKey("alias")),
            resetAfterRemoval = removal(restartBlock?.getKeyValueByKey("reset_after")),
            name = node(mapping, "name"),
            alias = node(mapping, "alias"),
            group = node(mapping, "group"),
            type = node(mapping, "type"),
            dependsOn = scalars(mapping, "depends_on", text),
            filters = scalars(mapping, "filters", text),
            readyKey = mapping.getKeyValueByKey("ready")?.key?.textRange,
            restartPolicy = node(value = if (restartBlock != null) restartBlock.getKeyValueByKey("policy")?.value else restart),
            resetAfterKey = restartBlock?.getKeyValueByKey("reset_after")?.key?.textRange,
        )
    }

    private fun items(mapping: YAMLMapping, key: String): List<YAMLValue> =
        (mapping.getKeyValueByKey(key)?.value as? YAMLSequence)?.items?.mapNotNull { it.value }.orEmpty()

    private fun scalars(mapping: YAMLMapping, key: String, text: String): List<Node> {
        val keyValue = mapping.getKeyValueByKey(key)
        val sequence = (keyValue?.value as? YAMLSequence)?.items ?: return emptyList()
        return sequence.mapIndexedNotNull { index, item ->
            node(value = item.value)?.copy(removal = itemRemoval(text, sequence, index, keyValue))
        }
    }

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
