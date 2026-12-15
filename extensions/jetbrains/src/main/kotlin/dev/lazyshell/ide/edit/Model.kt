package dev.lazyshell.ide.edit

import com.intellij.openapi.util.TextRange
import com.intellij.psi.PsiElement

/**
 * A value of the file with where it is (and, when it comes from the editor, its PSI element).
 * [removal] is the text to cut to take this entry out of its list without leaving a hole, when known.
 */
data class Node(val value: String, val range: TextRange, val psi: PsiElement? = null, val removal: TextRange? = null)

/** What the checks need to know about one session. Anything absent from the file is null/empty. */
data class SessionDoc(
    val name: Node? = null,
    val alias: Node? = null,
    val group: Node? = null,
    val type: Node? = null,
    val dependsOn: List<Node> = emptyList(),
    val filters: List<Node> = emptyList(),
    /** Range of the `ready` key, when the session has a probe. */
    val readyKey: TextRange? = null,
    val restartPolicy: Node? = null,
    /** Range of the `reset_after` key inside the `restart` block. */
    val resetAfterKey: TextRange? = null,
    /** What to cut to remove the `ready`, `alias` or `reset_after` entry (whole lines, when possible). */
    val readyRemoval: TextRange? = null,
    val aliasRemoval: TextRange? = null,
    val resetAfterRemoval: TextRange? = null,
) {
    val isTask get() = type?.value == "task"
}

data class ConfigDoc(
    val sessions: List<SessionDoc> = emptyList(),
    val filterNames: List<Node> = emptyList(),
    /** Names under the root `groups:`; null when the key is absent. */
    val groups: List<Node>? = null,
    /** Where a new session can be appended to the `sessions` list; null when it cannot be done safely. */
    val sessionsInsertion: Insertion? = null,
    /** Same for the root `filters` list, when it exists. */
    val filtersInsertion: Insertion? = null,
    /** Where a `filters:` block can be created when the file has none. */
    val filtersBlockInsertion: Insertion? = null,
)

/** A point of the text where a block of lines can be added, and the indentation its lines use. */
data class Insertion(val offset: Int, val indent: String)

data class Edit(val range: TextRange, val text: String)

/** A correction offered on a problem: a label, and the edits (in file coordinates) that make it. */
data class Fix(val label: String, val edits: List<Edit>)

enum class Severity { ERROR, WEAK_WARNING }

data class Problem(
    val range: TextRange,
    val message: String,
    val severity: Severity = Severity.ERROR,
    val fixes: List<Fix> = emptyList(),
)

enum class Role { SESSION, FILTER }

/** A range to colour: the name of a session or of a filter, at its declaration or where it is used. */
data class Highlight(val range: TextRange, val role: Role)
