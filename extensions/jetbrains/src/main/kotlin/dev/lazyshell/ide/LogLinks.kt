package dev.lazyshell.ide

import com.intellij.execution.filters.Filter
import com.intellij.execution.filters.OpenFileHyperlinkInfo
import com.intellij.openapi.application.ReadAction
import com.intellij.openapi.project.DumbService
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.LocalFileSystem
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.psi.search.FilenameIndex
import com.intellij.psi.search.GlobalSearchScope
import java.nio.file.Path

/** Where the sessions run, for turning the paths printed in their output into files of the IDE. */
data class LogContext(val configDir: Path?, val endpoint: Endpoint?)

/**
 * Makes `path/File.kt:12:5` (compilers, test runners, stack traces) and Python's
 * `File "x.py", line 12` clickable in the output, when the path leads to a file of the project.
 * Nothing is linked unless the file is found, so `localhost:8080` stays plain text.
 */
class LogLinkFilter(private val project: Project, private val context: () -> LogContext) : Filter {
    override fun applyFilter(line: String, entireLength: Int): Filter.Result? {
        val offset = entireLength - line.length
        val items = mutableListOf<Filter.ResultItem>()
        for (match in COLON.findAll(line)) {
            val path = match.groups[1]!!
            link(path.value, match.groupValues[2], match.groupValues[3])?.let { info ->
                items += Filter.ResultItem(offset + path.range.first, offset + match.range.last + 1, info)
            }
        }
        for (match in PYTHON.findAll(line)) {
            val path = match.groups[1]!!
            link(path.value, match.groupValues[2], "")?.let { info ->
                items += Filter.ResultItem(offset + path.range.first, offset + match.range.last + 1, info)
            }
        }
        return items.takeIf { it.isNotEmpty() }?.let { Filter.Result(it) }
    }

    private fun link(path: String, line: String, column: String): OpenFileHyperlinkInfo? {
        val file = resolve(path) ?: return null
        val row = (line.toIntOrNull() ?: return null) - 1
        val col = (column.toIntOrNull() ?: 1) - 1
        return OpenFileHyperlinkInfo(project, file, row.coerceAtLeast(0), col.coerceAtLeast(0))
    }

    /** An absolute path as the session sees it, else a path relative to the config or the project, else a lookup by name. */
    fun resolve(path: String): VirtualFile? {
        val context = context()
        val fs = LocalFileSystem.getInstance()
        if (path.startsWith("/")) {
            val distro = (context.endpoint as? Endpoint.InWsl)?.distro
            val real = if (distro != null) Wsl.toWindowsPath(distro, path) else path
            return runCatching { fs.refreshAndFindFileByNioFile(Path.of(real)) }.getOrNull()
        }
        val clean = path.removePrefix("./")
        for (base in listOfNotNull(context.configDir, project.basePath?.let { Path.of(it) })) {
            runCatching { fs.refreshAndFindFileByNioFile(base.resolve(clean)) }.getOrNull()?.let { return it }
        }
        if (DumbService.isDumb(project)) return null
        val name = clean.substringAfterLast('/')
        return ReadAction.compute<VirtualFile?, RuntimeException> {
            FilenameIndex.getVirtualFilesByName(name, GlobalSearchScope.projectScope(project))
                .firstOrNull { clean == name || it.path.endsWith("/$clean") }
        }
    }

    private companion object {
        // path.ext:line[:column], the path made of usual file name characters, no URL scheme in front.
        val COLON = Regex("""(?<![\w:/.\-@])((?:\.{0,2}/)?[\w@.\-]+(?:/[\w@.\-]+)*\.[A-Za-z][A-Za-z0-9]{0,7}):(\d+)(?::(\d+))?""")
        val PYTHON = Regex("""File "([^"]+)", line (\d+)""")
    }
}
