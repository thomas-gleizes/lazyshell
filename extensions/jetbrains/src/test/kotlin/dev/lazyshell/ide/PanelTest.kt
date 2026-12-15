package dev.lazyshell.ide

import com.intellij.openapi.util.Disposer
import com.intellij.testFramework.fixtures.BasePlatformTestCase
import com.intellij.ui.components.JBLabel
import com.intellij.ui.components.JBList
import com.intellij.util.ui.UIUtil
import java.nio.file.Path

/** The whole panel, built headless and fed a status: it must lay out and show what the daemon said. */
class PanelTest : BasePlatformTestCase() {
    private fun session(name: String, group: String, kind: String, ports: List<Int> = emptyList()) = Session(
        name, null, group, kind, kind, 7, false, 4242, 12.5, 5 * 1024 * 1024L, ports, "make run", null, uptimeMs = 125_000,
    )

    fun testGroupsSessionsAndDetailsAreShown() {
        val service = project.getService(LazyshellService::class.java)
        val panel = LazyshellPanel(project)
        Disposer.register(testRootDisposable, panel)
        service.setStatusForTests(
            Status.Connected(
                Path.of("/x/lazyshell.yml"), Endpoint.Local(Path.of("/nowhere.sock")),
                listOf(session("db", "infra", "running", listOf(5432)), session("api", "back", "exited"), session("web", "back", "running")),
            ),
        )
        UIUtil.dispatchAllInvocationEvents()

        val list = UIUtil.findComponentOfType(panel, JBList::class.java)!!
        assertEquals(5, list.model.size) // 2 group titles + 3 sessions
        assertEquals(1, list.selectedIndex) // the first session, not a title
        val labels = UIUtil.findComponentsOfType(panel, JBLabel::class.java).map { it.text }
        assertTrue(labels.toString(), "running" in labels)
        assertTrue(labels.toString(), "PID 4242" in labels)
        assertTrue(labels.toString(), "5.0 MiB" in labels)
        assertTrue(labels.toString(), "2m 5s" in labels)
    }

    fun testTheMessageShowsWhenThereIsNoDaemon() {
        val service = project.getService(LazyshellService::class.java)
        val panel = LazyshellPanel(project)
        Disposer.register(testRootDisposable, panel)
        service.setStatusForTests(Status.NoDaemon(Path.of("/x/lazyshell.yml")))
        UIUtil.dispatchAllInvocationEvents()
        val labels = UIUtil.findComponentsOfType(panel, JBLabel::class.java).map { it.text }
        assertTrue(labels.toString(), labels.any { it.contains("daemon is not running") })
    }
}
