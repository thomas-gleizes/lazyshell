package dev.lazyshell.ide

import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.codeInsight.daemon.DaemonCodeAnalyzer
import com.intellij.execution.configurations.PathEnvironmentVariableUtil
import com.intellij.notification.NotificationAction
import com.intellij.notification.NotificationGroupManager
import com.intellij.notification.NotificationType
import com.intellij.openapi.Disposable
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.components.Service
import com.intellij.openapi.diagnostic.logger
import com.intellij.openapi.project.Project
import com.intellij.openapi.wm.ToolWindowManager
import java.nio.file.Path
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** What the tool window can say about the project. */
sealed interface Status {
    /** No `lazyshell.yml` in the project or its parents. */
    data object NoConfig : Status

    /** A config exists but no daemon runs for it. */
    data class NoDaemon(val config: Path) : Status

    data class Problem(val config: Path, val message: String) : Status

    data class Connected(val config: Path, val endpoint: Endpoint, val sessions: List<Session>) : Status
}

private const val WSL_RETRY_MS = 5_000L
private const val WATCH_RETRY_MS = 5_000L
private const val ALERT_COOLDOWN_MS = 30_000L

/**
 * Keeps one control connection to the project's daemon and polls the session list once a
 * second. The daemon owns the processes: closing the IDE stops nothing.
 */
@Service(Service.Level.PROJECT)
class LazyshellService(private val project: Project) : Disposable {
    fun interface Listener {
        fun statusChanged(status: Status)
    }

    private val log = logger<LazyshellService>()
    private val listeners = CopyOnWriteArrayList<Listener>()
    private val executor = Executors.newSingleThreadScheduledExecutor { r ->
        Thread(r, "lazyshell-poller").apply { isDaemon = true }
    }
    private var connection: Connection? = null
    private var connectedEndpoint: Endpoint? = null
    private var lastFailure = 0L
    private val lastAlert = HashMap<String, Long>()
    private var autoStarted = false
    private var watcher: Watcher? = null

    @Volatile
    private var watcherEnded = 0L

    /** Endpoint of a daemon that answered `watch` with an error (too old): polled instead. */
    private var watchUnsupported: Endpoint? = null
    private val revealListeners = CopyOnWriteArrayList<(String) -> Unit>()

    /** Tests drive the status by hand: no polling while true. */
    @Volatile
    internal var paused = false

    @Volatile
    var status: Status = Status.NoConfig
        private set

    internal fun setStatusForTests(next: Status) {
        paused = true
        executor.submit {}.get(5, TimeUnit.SECONDS) // a poll already under way is over
        status = next
        listeners.forEach { it.statusChanged(next) }
    }

    init {
        executor.execute { runCatching { refresh() }; scheduleNext() }
    }

    /**
     * The interval is read at every turn: a change in Settings applies without a restart. While
     * the daemon pushes its changes ([Watcher]) the poll only checks that nothing is stale.
     */
    private fun scheduleNext() {
        if (executor.isShutdown) return
        executor.schedule({ runCatching { refresh() }; scheduleNext() }, LazyshellSettings.get().pollMillis, TimeUnit.MILLISECONDS)
    }

    fun addListener(listener: Listener, parent: Disposable) {
        listeners += listener
        com.intellij.openapi.util.Disposer.register(parent) { listeners -= listener }
        listener.statusChanged(status)
    }

    /** Runs a daemon request off the UI thread, then refreshes. Errors are shown by [onError]. */
    fun run(onError: (String) -> Unit, action: (Connection) -> Unit) {
        executor.execute {
            try {
                action(requireConnection())
            } catch (e: Exception) {
                dropConnection()
                ApplicationManager.getApplication().invokeLater { onError(e.message ?: e.toString()) }
            }
            refresh(force = true)
        }
    }

    /** The session named [name], as of the last poll. */
    fun session(name: String): Session? = (status as? Status.Connected)?.sessions?.firstOrNull { it.name == name }

    /** Runs [type] (`start`, `stop`, `restart`) on a session, or on a whole group. */
    fun command(type: String, session: String? = null, group: String? = null, onError: (String) -> Unit) {
        run(onError) { connection ->
            if (group != null) connection.groupCommand(type, group) else connection.command(type, session!!)
        }
    }

    /** Opens the tool window on [name]. */
    fun reveal(name: String) {
        ApplicationManager.getApplication().invokeLater({
            ToolWindowManager.getInstance(project).getToolWindow("Lazyshell")?.activate {
                revealListeners.forEach { it(name) }
            }
        }, project.disposed)
    }

    fun onReveal(parent: Disposable, listener: (String) -> Unit) {
        revealListeners += listener
        com.intellij.openapi.util.Disposer.register(parent) { revealListeners -= listener }
    }

    fun endpoint(): Endpoint? = (status as? Status.Connected)?.endpoint

    /** Starts the daemon of the project's config in the background, like `lazyshell up`. */
    fun startDaemon(onError: (String) -> Unit) {
        val config = configFile() ?: return
        ApplicationManager.getApplication().executeOnPooledThread {
            try {
                val command = when (val wsl = Wsl.parse(config.toString())) {
                    null -> {
                        val binary = Binary.find(
                            LazyshellSettings.get().state.binaryPath,
                            System.getProperty("user.home"),
                        ) { PathEnvironmentVariableUtil.findInPath("lazyshell")?.absolutePath }.getOrThrow()
                        GeneralCommandLine(binary, "up", config.toString()).withWorkDirectory(config.parent.toFile())
                    }
                    else -> GeneralCommandLine(Wsl.command(wsl.distro, wsl.linuxPath.substringBeforeLast('/', "/"), "lazyshell up"))
                }
                val result = command.createProcess()
                if (!result.waitFor(30, TimeUnit.SECONDS)) {
                    result.destroy()
                    error("`lazyshell up` did not finish within 30 s")
                }
                if (result.exitValue() != 0) {
                    error(result.errorStream.bufferedReader().readText().ifBlank { "`lazyshell up` failed" })
                }
            } catch (e: Exception) {
                ApplicationManager.getApplication().invokeLater { onError(e.message ?: e.toString()) }
            }
            executor.execute { refresh(force = true) }
        }
    }

    /** The project's `lazyshell.yml`, if it has one. */
    fun configFile(): Path? {
        val base = project.basePath ?: return null
        return Locator.findConfig(Path.of(base))
    }

    private fun requireConnection(): Connection {
        val config = configFile() ?: error("no lazyshell.yml for this project")
        val endpoint = Endpoint.of(config) ?: error("no daemon for $config")
        connection?.takeIf { connectedEndpoint == endpoint }?.let { return it }
        dropConnection()
        return Connection.open(endpoint).also {
            connection = it
            connectedEndpoint = endpoint
        }
    }

    private fun dropConnection() {
        connection?.close()
        connection = null
        connectedEndpoint = null
    }

    private fun refresh(force: Boolean = false) {
        if (paused) return
        if (!force && status is Status.Connected && watcher?.isLive() == true) return
        val config = configFile()
        // Each attempt through WSL starts a process: do not hammer a daemon that is down.
        val previous = status
        if (config != null && previous !is Status.Connected && Wsl.parse(config.toString()) != null &&
            System.currentTimeMillis() - lastFailure < WSL_RETRY_MS
        ) return
        val next = try {
            when {
                config == null -> Status.NoConfig
                Endpoint.of(config) == null -> Status.NoDaemon(config)
                else -> {
                    val sessions = requireConnection().sessions()
                    Status.Connected(config, connectedEndpoint!!, sessions)
                }
            }
        } catch (e: Exception) {
            dropConnection()
            when {
                config == null -> Status.NoConfig
                e is ConnectionEnded && e.exitCode == 127 ->
                    Status.Problem(config, "`lazyshell` not found inside WSL (looked in PATH, ~/.local/bin, ~/.cargo/bin)")
                // WSL bridge exited early (no daemon), or a leftover socket of a dead daemon.
                e is ConnectionEnded || e is java.net.ConnectException ||
                    e is java.nio.channels.ClosedChannelException ||
                    e.cause is java.net.ConnectException -> Status.NoDaemon(config)
                else -> {
                    log.info("lazyshell poll failed", e)
                    Status.Problem(config, e.message ?: e.toString())
                }
            }
        }
        if (next !is Status.Connected) lastFailure = System.currentTimeMillis()
        if (next is Status.NoDaemon && !autoStarted && LazyshellSettings.get().state.autoStartDaemon) {
            autoStarted = true // once per project session: a daemon the user stops stays stopped
            startDaemon { message -> notifyError("Could not start the lazyshell daemon", message) }
        }
        publish(next)
        if (next is Status.Connected) watchSessions(next.config, next.endpoint)
    }

    /** Makes [next] the status and tells whoever listens. Only called on the executor. */
    private fun publish(next: Status) {
        if (next == status) return
        val previous = status
        status = next
        listeners.forEach { it.statusChanged(next) }
        afterChange(previous, next)
    }

    private fun watchSessions(config: Path, endpoint: Endpoint) {
        if (endpoint == watchUnsupported) return
        // A watcher that keeps dying at once must not be restarted in a tight loop.
        if (System.currentTimeMillis() - watcherEnded < WATCH_RETRY_MS) return
        if (watcher?.let { it.endpoint == endpoint && it.isLive() } == true) return
        watcher?.close()
        watcher = Watcher(config, endpoint).also { it.start() }
    }

    /**
     * A connection on which the daemon pushes the session list as soon as something changes,
     * instead of us asking every second (which, through `wsl.exe`, is a lot of round trips).
     * It feeds the same [publish] as the poll; when it ends, the poll takes over again.
     */
    private inner class Watcher(val config: Path, val endpoint: Endpoint) : Thread("lazyshell-watcher") {
        @Volatile
        private var connection: Connection? = null

        @Volatile
        private var closed = false

        init {
            isDaemon = true
        }

        fun isLive() = isAlive && !closed

        fun close() {
            closed = true
            connection?.close()
        }

        override fun run() {
            try {
                val conn = Connection.open(endpoint)
                connection = conn
                if (closed) return conn.close()
                val end = conn.watch { sessions ->
                    executor.execute { if (!paused && !closed) publish(Status.Connected(config, endpoint, sessions)) }
                }
                // A daemon without `watch`: keep polling it.
                if (end == WatchEnd.UNSUPPORTED) watchUnsupported = endpoint
            } catch (_: java.io.IOException) {
                // The daemon went away: the poll will find out what happened.
            } catch (e: Exception) {
                log.info("lazyshell watcher failed", e)
            } finally {
                connection?.close()
                watcherEnded = System.currentTimeMillis()
                if (!executor.isShutdown) executor.execute { if (watcher === this) watcher = null; refresh(force = true) }
            }
        }
    }

    /** Alerts on sessions that went wrong, and a fresh look at the gutter icons of the open files. */
    private fun afterChange(previous: Status, next: Status) {
        if (previous !is Status.Connected || next !is Status.Connected) return
        if (previous.sessions.map { it.name to it.stateKind } != next.sessions.map { it.name to it.stateKind }) {
            ApplicationManager.getApplication().invokeLater({ DaemonCodeAnalyzer.getInstance(project).restart() }, project.disposed)
        }
        val now = System.currentTimeMillis()
        if (!LazyshellSettings.get().state.notifications) return
        for (alert in Alerts.between(previous.sessions, next.sessions)) {
            // A session stuck in a restart loop would notify at every turn.
            if (now - (lastAlert[alert.session.name] ?: 0L) < ALERT_COOLDOWN_MS) continue
            lastAlert[alert.session.name] = now
            notify(alert)
        }
    }

    private fun notifyError(title: String, message: String) {
        NotificationGroupManager.getInstance().getNotificationGroup("Lazyshell")
            .createNotification(title, message, NotificationType.ERROR).notify(project)
    }

    private fun notify(alert: Alert) {
        val type = if (alert.fatal) NotificationType.ERROR else NotificationType.WARNING
        NotificationGroupManager.getInstance().getNotificationGroup("Lazyshell")
            .createNotification(alert.title, alert.message, type)
            .addAction(NotificationAction.createSimpleExpiring("Show output") { reveal(alert.session.name) })
            .notify(project)
    }

    override fun dispose() {
        watcher?.close()
        executor.shutdownNow()
        dropConnection()
    }
}
