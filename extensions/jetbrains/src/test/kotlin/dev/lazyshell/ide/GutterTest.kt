package dev.lazyshell.ide

import com.intellij.testFramework.fixtures.BasePlatformTestCase
import java.nio.file.Path

class GutterTest : BasePlatformTestCase() {
    private fun session(name: String, kind: String, label: String = kind, code: Int? = null) = Session(
        name, null, "g", kind, label, 1, false, null, null, null, emptyList(), "", null, exitCode = code,
    )

    private val yaml = """
        sessions:
          - name: db
            command: x
          - name: api
            command: y
          - name: idle
            command: z
          - name: unknown
            command: w
    """.trimIndent()

    private fun tooltips(): List<String> {
        myFixture.configureByText("lazyshell.yml", yaml)
        return myFixture.findAllGutters().mapNotNull { it.tooltipText }
    }

    fun testEachSessionOfTheDaemonGetsAButtonShowingItsState() {
        val service = project.getService(LazyshellService::class.java)
        service.setStatusForTests(
            Status.Connected(
                Path.of("/x/lazyshell.yml"), Endpoint.Local(Path.of("/x/s")),
                listOf(session("db", "running"), session("api", "exited", "exited (2)", code = 2), session("idle", "not_started", "not started")),
            ),
        )
        assertEquals(listOf("db: running", "api: exited (2)", "idle: not started"), tooltips())
    }

    fun testNoButtonWithoutADaemon() {
        project.getService(LazyshellService::class.java).setStatusForTests(Status.NoDaemon(Path.of("/x/lazyshell.yml")))
        assertTrue(tooltips().isEmpty())
    }

    fun testOtherYamlFilesHaveNoButton() {
        val service = project.getService(LazyshellService::class.java)
        service.setStatusForTests(Status.Connected(Path.of("/x/lazyshell.yml"), Endpoint.Local(Path.of("/x/s")), listOf(session("db", "running"))))
        myFixture.configureByText("compose.yml", yaml)
        assertTrue(myFixture.findAllGutters().mapNotNull { it.tooltipText }.isEmpty())
    }
}
