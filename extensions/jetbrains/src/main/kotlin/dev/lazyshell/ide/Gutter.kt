package dev.lazyshell.ide

import com.intellij.execution.lineMarker.RunLineMarkerContributor
import com.intellij.icons.AllIcons
import com.intellij.openapi.actionSystem.ActionUpdateThread
import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.ui.Messages
import com.intellij.psi.PsiElement
import dev.lazyshell.ide.edit.Extractor
import org.jetbrains.yaml.YAMLTokenTypes
import org.jetbrains.yaml.psi.YAMLKeyValue
import org.jetbrains.yaml.psi.YAMLMapping
import org.jetbrains.yaml.psi.YAMLScalar
import org.jetbrains.yaml.psi.YAMLSequenceItem

/**
 * A button in the margin of `lazyshell.yml`, on the `name:` line of each session: its icon tells
 * the state, and its menu starts, stops or restarts the session (the daemon must be running).
 */
class LazyshellRunMarker : RunLineMarkerContributor(), DumbAware {
    override fun getInfo(element: PsiElement): Info? {
        // The key token of `name:` in an entry of the root `sessions` list.
        if (element.node?.elementType != YAMLTokenTypes.SCALAR_KEY) return null
        val keyValue = element.parent as? YAMLKeyValue ?: return null
        if (keyValue.keyText != "name") return null
        val mapping = keyValue.parent as? YAMLMapping ?: return null
        if (mapping.parent !is YAMLSequenceItem) return null
        if ((mapping.parent?.parent?.parent as? YAMLKeyValue)?.keyText != "sessions") return null
        if (!Extractor.isConfigFile(element.containingFile)) return null

        val name = (keyValue.value as? YAMLScalar)?.textValue ?: return null
        val project = element.project
        val service = project.getService(LazyshellService::class.java)
        val session = service.session(name) ?: return null

        val icon = when {
            session.stateKind == "running" -> AllIcons.Debugger.ThreadRunning
            session.stateKind == "exited" && session.exitCode != 0 -> AllIcons.General.Error
            session.stateKind in setOf("not_ready", "blocked") -> AllIcons.General.Warning
            session.isActive -> AllIcons.Debugger.ThreadAtBreakpoint
            else -> AllIcons.Actions.Execute
        }
        val actions = buildList<AnAction> {
            add(if (session.isActive) command("Stop", AllIcons.Actions.Suspend, "stop", name, service) else command("Start", AllIcons.Actions.Execute, "start", name, service))
            add(command("Restart", AllIcons.Actions.Restart, "restart", name, service))
        }.toTypedArray()
        return Info(icon, actions) { "${session.displayName}: ${session.stateLabel}" }
    }

    private fun command(text: String, icon: javax.swing.Icon, type: String, session: String, service: LazyshellService) =
        object : AnAction(text, null, icon), DumbAware {
            override fun getActionUpdateThread() = ActionUpdateThread.BGT
            override fun actionPerformed(e: AnActionEvent) {
                service.command(type, session, onError = { Messages.showErrorDialog(e.project, it, "Lazyshell") })
            }
        }
}
