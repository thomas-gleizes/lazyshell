package dev.lazyshell.ide

import java.nio.file.Path

/**
 * Support for an IDE running on Windows whose project lives in WSL (`\\wsl.localhost\Ubuntu\…`):
 * the daemon's socket is not reachable from Windows, so `wsl.exe` runs `lazyshell api` (a stdio
 * bridge to the socket) inside the distribution.
 */
object Wsl {
    data class Location(val distro: String, val linuxPath: String)

    private val UNC = Regex("""^[\\/]{2}(?:wsl\.localhost|wsl\$)[\\/]+([^\\/]+)(?:[\\/]+(.*))?$""", RegexOption.IGNORE_CASE)

    /** `\\wsl.localhost\Ubuntu\home\me\app` → distro `Ubuntu`, `/home/me/app`; null for other paths. */
    fun parse(path: String): Location? {
        val match = UNC.matchEntire(path) ?: return null
        val rest = match.groupValues[2].replace('\\', '/').trim('/')
        return Location(match.groupValues[1], "/$rest")
    }

    /** The Windows view of a path inside a distribution: `/home/me/a.kt` → `\\wsl.localhost\Ubuntu\home\me\a.kt`. */
    fun toWindowsPath(distro: String, linuxPath: String): String =
        "\\\\wsl.localhost\\$distro" + linuxPath.replace('/', '\\')

    /** `/home/me` for any path under it, `/root` likewise; null elsewhere. */
    fun homeOf(linuxPath: String): String? =
        Regex("""^(/home/[^/]+|/root)(/|$)""").find(linuxPath)?.groupValues?.get(1)

    /** The Windows-side path of the WSL home folder containing [path], if it is a WSL path. */
    fun home(path: Path): Path? {
        val location = parse(path.toString()) ?: return null
        val home = homeOf(location.linuxPath) ?: return null
        val up = location.linuxPath.trim('/').split('/').size - home.trim('/').split('/').size
        var current: Path? = path
        repeat(up) { current = current?.parent }
        return current
    }

    /**
     * `wsl.exe` command running [script] (shell syntax, no double quotes: Java's Windows quoting
     * mangles them) in the distribution, from [dir]. `lazyshell` may live in `~/.local/bin` or
     * `~/.cargo/bin`, which a non-interactive shell does not have in its `PATH`.
     */
    fun command(distro: String, dir: String, script: String): List<String> = listOf(
        "wsl.exe", "-d", distro, "--cd", dir, "--exec", "sh", "-c",
        "PATH=\$HOME/.local/bin:\$HOME/.cargo/bin:\$PATH; exec $script",
    )
}
