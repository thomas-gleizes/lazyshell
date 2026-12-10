package dev.lazyshell.ide.edit

import com.intellij.openapi.util.TextRange
import com.intellij.psi.PsiElement

/** A value of the file with where it is (and, when it comes from the editor, its PSI element). */
data class Node(val value: String, val range: TextRange, val psi: PsiElement? = null)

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
) {
    val isTask get() = type?.value == "task"
}

data class ConfigDoc(
    val sessions: List<SessionDoc> = emptyList(),
    val filterNames: List<Node> = emptyList(),
    /** Names under the root `groups:`; null when the key is absent. */
    val groups: List<Node>? = null,
)

enum class Severity { ERROR, WEAK_WARNING }

data class Problem(val range: TextRange, val message: String, val severity: Severity = Severity.ERROR)

enum class Role { SESSION, FILTER }

/** A range to colour: the name of a session or of a filter, at its declaration or where it is used. */
data class Highlight(val range: TextRange, val role: Role)
