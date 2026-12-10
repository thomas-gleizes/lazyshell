package dev.lazyshell.ide

import com.intellij.execution.filters.OpenFileHyperlinkInfo
import com.intellij.openapi.fileEditor.FileDocumentManager
import com.intellij.testFramework.fixtures.BasePlatformTestCase
import java.nio.file.Path

class LogLinksTest : BasePlatformTestCase() {
    private fun filter(configDir: Path? = null) = LogLinkFilter(project) { LogContext(configDir, null) }

    /** The descriptor of a link is offset-based once the document is known: read the line back from it. */
    private fun lineOf(info: OpenFileHyperlinkInfo): Int {
        val descriptor = info.descriptor!!
        if (descriptor.line >= 0) return descriptor.line
        return FileDocumentManager.getInstance().getDocument(descriptor.file)!!.getLineNumber(descriptor.offset)
    }

    private fun links(line: String, filter: LogLinkFilter = filter()): List<Triple<String, Int, String>> {
        val prefix = 40 // the line is not the first of the console: offsets are shifted
        val result = filter.applyFilter(line, prefix + line.length) ?: return emptyList()
        return result.resultItems.map {
            val info = it.hyperlinkInfo as OpenFileHyperlinkInfo
            Triple(line.substring(it.highlightStartOffset - prefix, it.highlightEndOffset - prefix), lineOf(info), info.virtualFile!!.name)
        }
    }

    fun testStackTraceFrameIsLinkedByFileName() {
        myFixture.addFileToProject("src/main/kotlin/app/Server.kt", "class Server\n".repeat(20))
        assertEquals(
            listOf(Triple("Server.kt:12", 11, "Server.kt")),
            links("    at app.Server.start(Server.kt:12)"),
        )
    }

    fun testPathWithLineAndColumnFromACompiler() {
        myFixture.addFileToProject("src/lib.rs", "fn main() {}\n".repeat(10))
        assertEquals(listOf(Triple("src/lib.rs:4:9", 3, "lib.rs")), links("error[E0308]: mismatched types --> src/lib.rs:4:9"))
    }

    fun testPythonTraceback() {
        myFixture.addFileToProject("app/main.py", "x = 1\n".repeat(30))
        assertEquals(listOf(Triple("app/main.py\", line 21", 20, "main.py")), links("""  File "app/main.py", line 21, in <module>"""))
    }

    fun testNothingIsLinkedWhenTheFileIsUnknown() {
        assertTrue(links("GET localhost:8080 listening, see ghost.kt:3 and https://example.com:443/x.html").isEmpty())
    }

    fun testRelativePathsStartFromTheConfigFolder() {
        val file = myFixture.addFileToProject("services/api/handler.go", "package api\n".repeat(5))
        val configDir = Path.of(file.virtualFile.parent.parent.path)
        assertEquals(listOf(Triple("api/handler.go:2", 1, "handler.go")), links("api/handler.go:2: undefined: x", filter(configDir)))
    }
}
