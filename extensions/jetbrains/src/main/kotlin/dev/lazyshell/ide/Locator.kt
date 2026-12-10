package dev.lazyshell.ide

import java.nio.file.Files
import java.nio.file.Path

/** Finds the `lazyshell.yml` of a project and the socket of its daemon, like the CLI does. */
object Locator {
    private val CONFIG_NAMES = listOf("lazyshell.yml", "lazyshell.yaml")

    /** FNV-1a (64 bit), the hash the daemon uses to name its socket. */
    fun fnv1a(bytes: ByteArray): Long {
        var hash = -0x340d631b7bdddcdbL // 0xcbf29ce484222325
        for (b in bytes) {
            hash = (hash xor (b.toLong() and 0xff)) * 0x100000001b3L
        }
        return hash
    }

    fun projectId(config: Path): String =
        java.lang.Long.toHexString(fnv1a(config.toString().toByteArray())).padStart(16, '0')

    /**
     * The config of the project containing [start]: in [start] or a parent, up to the home
     * folder included. Outside the home folder only [start] itself is examined (never `/`).
     */
    fun findConfig(start: Path, home: Path? = Wsl.home(start) ?: homeDir()): Path? {
        val dir = runCatching { start.toRealPath() }.getOrNull() ?: return null
        val realHome = home?.let { runCatching { it.toRealPath() }.getOrNull() }
        val inHome = realHome != null && dir.startsWith(realHome)
        var current: Path? = dir
        while (current != null) {
            for (name in CONFIG_NAMES) {
                val candidate = current.resolve(name)
                if (Files.isRegularFile(candidate)) return candidate
            }
            if (!inHome || current == realHome) break
            current = current.parent
        }
        return null
    }

    /** The socket of the daemon of [config] if one exists; the daemon may not be running. */
    fun findSocket(config: Path, env: Map<String, String> = System.getenv()): Path? {
        val name = "${projectId(config)}.sock"
        return socketDirs(env).map { it.resolve(name) }.firstOrNull { Files.exists(it) }
    }

    /**
     * Where the daemon may have put its socket. A GUI-launched IDE often lacks
     * `XDG_RUNTIME_DIR`, so the usual values are tried as well.
     */
    fun socketDirs(env: Map<String, String>): List<Path> {
        val uid = userId()
        return listOfNotNull(
            env["XDG_RUNTIME_DIR"]?.takeIf { it.isNotBlank() }?.let { Path.of(it, "lazyshell") },
            uid?.let { Path.of("/run/user/$it/lazyshell") },
            uid?.let { Path.of("/tmp/lazyshell-$it") },
        ).distinct()
    }

    private fun homeDir(): Path? = System.getProperty("user.home")?.let { Path.of(it) }

    private fun userId(): Int? = runCatching {
        Files.getAttribute(Path.of(System.getProperty("user.home")), "unix:uid") as Int
    }.getOrNull()
}
