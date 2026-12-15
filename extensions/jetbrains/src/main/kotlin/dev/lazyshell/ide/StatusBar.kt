package dev.lazyshell.ide

import com.intellij.openapi.project.Project
import com.intellij.openapi.wm.StatusBar
import com.intellij.openapi.wm.StatusBarWidget
import com.intellij.openapi.wm.StatusBarWidgetFactory
import com.intellij.openapi.wm.ToolWindowManager
import com.intellij.util.Consumer
import java.awt.Component
import java.awt.event.MouseEvent
import java.nio.file.Path

/** What the status bar says about the project's sessions. */
object StatusSummary {
    private fun failed(session: Session) =
        (session.stateKind == "exited" && session.exitCode != 0) || session.stateKind in setOf("not_ready", "blocked")

    fun text(status: Status): String = when (status) {
        is Status.NoConfig -> ""
        is Status.NoDaemon -> "lazyshell: stopped"
        is Status.Problem -> "lazyshell: error"
        is Status.Connected -> {
            val running = status.sessions.count { it.stateKind == "running" }
            val failed = status.sessions.count(::failed)
            "lazyshell: $running/${status.sessions.size} running" + if (failed > 0) " · $failed failed" else ""
        }
    }

    fun tooltip(status: Status): String = when (status) {
        is Status.NoConfig -> "No lazyshell.yml for this project"
        is Status.NoDaemon -> "The lazyshell daemon is not running. Click to open the panel."
        is Status.Problem -> status.message
        is Status.Connected -> status.sessions.joinToString("\n") { "${it.displayName}: ${it.stateLabel}" }
            .ifEmpty { "No session" }
    }
}

class LazyshellStatusBarFactory : StatusBarWidgetFactory {
    override fun getId() = WIDGET_ID
    override fun getDisplayName() = "Lazyshell"
    override fun isAvailable(project: Project): Boolean =
        project.basePath?.let { Locator.findConfig(Path.of(it)) } != null

    override fun createWidget(project: Project): StatusBarWidget = Widget(project)
    override fun canBeEnabledOn(statusBar: StatusBar) = true

    companion object {
        const val WIDGET_ID = "dev.lazyshell.status"
    }

    private class Widget(private val project: Project) : StatusBarWidget, StatusBarWidget.TextPresentation {
        private var statusBar: StatusBar? = null
        private val service get() = project.getService(LazyshellService::class.java)

        override fun ID() = WIDGET_ID
        override fun getPresentation(): StatusBarWidget.WidgetPresentation = this

        override fun install(statusBar: StatusBar) {
            this.statusBar = statusBar
            service.addListener({ statusBar.updateWidget(WIDGET_ID) }, this)
        }

        override fun getText(): String = StatusSummary.text(service.status)
        override fun getTooltipText(): String = StatusSummary.tooltip(service.status)
        override fun getAlignment() = Component.CENTER_ALIGNMENT
        override fun getClickConsumer(): Consumer<MouseEvent> = Consumer {
            ToolWindowManager.getInstance(project).getToolWindow("Lazyshell")?.activate(null)
        }

        override fun dispose() {
            statusBar = null
        }
    }
}
