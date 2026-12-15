package dev.lazyshell.ide

import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.components.PersistentStateComponent
import com.intellij.openapi.components.Service
import com.intellij.openapi.components.State
import com.intellij.openapi.components.Storage
import com.intellij.openapi.options.BoundConfigurable
import com.intellij.openapi.ui.DialogPanel
import com.intellij.ui.dsl.builder.bindIntValue
import com.intellij.ui.dsl.builder.bindSelected
import com.intellij.ui.dsl.builder.bindText
import com.intellij.ui.dsl.builder.columns
import com.intellij.ui.dsl.builder.panel

/** IDE-wide settings of the plugin (Settings | Tools | Lazyshell). */
@Service(Service.Level.APP)
@State(name = "LazyshellSettings", storages = [Storage("lazyshell.xml")])
class LazyshellSettings : PersistentStateComponent<LazyshellSettings.Data> {
    class Data {
        /** Path of the `lazyshell` binary; empty: looked up in PATH, ~/.local/bin and ~/.cargo/bin. */
        var binaryPath: String = ""

        /** Run `lazyshell up` when a project with a `lazyshell.yml` is open and no daemon runs. */
        var autoStartDaemon: Boolean = false

        var pollSeconds: Int = 1
        var notifications: Boolean = true
    }

    private var data = Data()

    override fun getState(): Data = data

    override fun loadState(state: Data) {
        data = state
    }

    val pollMillis: Long get() = data.pollSeconds.coerceIn(MIN_POLL, MAX_POLL) * 1000L

    companion object {
        const val MIN_POLL = 1
        const val MAX_POLL = 30

        fun get(): LazyshellSettings = ApplicationManager.getApplication().getService(LazyshellSettings::class.java)
    }
}

class LazyshellConfigurable : BoundConfigurable("Lazyshell") {
    override fun createPanel(): DialogPanel {
        val data = LazyshellSettings.get().state
        return panel {
            row("lazyshell binary:") {
                textField().columns(40).bindText(data::binaryPath)
                    .comment("Empty: looked up in PATH, ~/.local/bin and ~/.cargo/bin. For a project in WSL opened from Windows, lazyshell is the one installed in the distribution.")
            }
            row {
                checkBox("Start the daemon when a project with a lazyshell.yml opens")
                    .bindSelected(data::autoStartDaemon)
                    .comment("Runs <code>lazyshell up</code>: the sessions marked <code>autostart: true</code> start with it.")
            }
            row("Refresh every:") {
                spinner(LazyshellSettings.MIN_POLL..LazyshellSettings.MAX_POLL).bindIntValue(data::pollSeconds)
                text("seconds")
            }
            row {
                checkBox("Notify when a session fails, gives up, is blocked or not ready").bindSelected(data::notifications)
            }
        }
    }
}

/** Where the `lazyshell` binary is, for the projects on this machine. */
object Binary {
    /** [configured] if set (it must exist), else the first of [inPath], `~/.local/bin`, `~/.cargo/bin`. */
    fun find(configured: String, home: String?, inPath: () -> String?): Result<String> {
        if (configured.isNotBlank()) {
            val file = java.io.File(configured.trim())
            return if (file.isFile && file.canExecute()) Result.success(file.path)
            else Result.failure(IllegalStateException("The lazyshell binary set in Settings does not exist or is not executable: $configured"))
        }
        inPath()?.let { return Result.success(it) }
        val candidates = home?.let { listOf("$it/.local/bin/lazyshell", "$it/.cargo/bin/lazyshell") }.orEmpty()
        candidates.firstOrNull { java.io.File(it).let { f -> f.isFile && f.canExecute() } }?.let { return Result.success(it) }
        return Result.failure(IllegalStateException("`lazyshell` not found in PATH, ~/.local/bin or ~/.cargo/bin (see Settings | Tools | Lazyshell)"))
    }
}
