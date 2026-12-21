package dev.lazyshell.ide

import com.google.gson.JsonArray
import com.google.gson.JsonElement
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.io.BufferedReader
import java.io.Closeable
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.io.InputStreamReader
import java.net.StandardProtocolFamily
import java.net.UnixDomainSocketAddress
import java.nio.ByteBuffer
import java.nio.channels.Channels
import java.nio.channels.SocketChannel
import java.nio.file.Path
import java.util.Base64

/** The daemon speaks an API version this plugin does not know. */
class IncompatibleDaemon(val daemonVersion: Int) :
    IOException("lazyshell daemon speaks API v$daemonVersion, this plugin supports v${Connection.API_VERSION}")

/** The daemon answered `{"type":"error"}`. */
class ApiError(message: String) : IOException(message)

/** Where a daemon can be reached from this IDE. */
sealed interface Endpoint {
    /** Unix socket on this machine. */
    data class Local(val socket: Path) : Endpoint

    /** Daemon inside WSL, reached through `wsl.exe ... lazyshell api` (IDE running on Windows). */
    data class InWsl(val distro: String, val configDir: String) : Endpoint

    companion object {
        /** The endpoint for [config]; null when no daemon socket exists on this machine. */
        fun of(config: Path): Endpoint? {
            Wsl.parse(config.toString())?.let { loc ->
                return InWsl(loc.distro, loc.linuxPath.substringBeforeLast('/', "/").ifEmpty { "/" })
            }
            return Locator.findSocket(config)?.let(::Local)
        }
    }
}

/**
 * One connection to the daemon's JSON API (docs/api.md): either request/reply, or, after
 * [subscribe], a stream of output messages. Requests are serialised; use one connection per
 * output stream.
 */
class Connection private constructor(
    input: InputStream,
    private val out: OutputStream,
    private val closer: Closeable,
    private val stderr: () -> String = { "" },
) : Closeable {
    private val reader: BufferedReader
    private var nextId = 1

    init {
        try {
            out.write(MAGIC + ByteBuffer.allocate(4).putInt(API_VERSION).array())
            out.flush()
            val reply = input.readNBytes(8)
            if (reply.size < 8) throw ConnectionEnded(stderr())
            if (!reply.copyOfRange(0, 4).contentEquals(MAGIC)) throw IOException("not a lazyshell daemon")
            val version = ByteBuffer.wrap(reply, 4, 4).int
            if (version != API_VERSION) throw IncompatibleDaemon(version)
        } catch (e: Throwable) {
            close()
            throw e
        }
        reader = BufferedReader(InputStreamReader(input, Charsets.UTF_8))
    }

    private fun send(request: JsonObject) {
        out.write((request.toString() + "\n").toByteArray(Charsets.UTF_8))
        out.flush()
    }

    /** The next message, or null when the daemon closed the connection. */
    fun readMessage(): JsonObject? {
        val line = reader.readLine() ?: return null
        return JsonParser.parseString(line).asJsonObject
    }

    @Synchronized
    fun call(type: String, vararg fields: Pair<String, Any>): JsonObject {
        val id = nextId++
        send(request(type, fields).apply { addProperty("id", id) })
        val reply = readMessage() ?: throw IOException("connection closed by the daemon")
        if (reply.str("type") == "error") throw ApiError(reply.str("message") ?: "unknown error")
        return reply
    }

    fun sessions(): List<Session> =
        call("list").getAsJsonArray("sessions").map { Session.parse(it.asJsonObject) }

    fun command(type: String, session: String) {
        call(type, "session" to session)
    }

    /** `start`, `stop` or `restart` on every session of [group]. */
    fun groupCommand(type: String, group: String) {
        call(type, "group" to group)
    }

    /** Variables injected into the session, secrets included: show them with care. */
    fun env(session: String): List<EnvVar> =
        call("env", "session" to session).getAsJsonArray("vars").map {
            val v = it.asJsonObject
            EnvVar(v.str("name") ?: "", v.str("value") ?: "", v.str("source"))
        }

    fun reload() {
        call("reload")
    }

    /**
     * Turns this connection into an output stream; read it with [readMessage]. With [filters]
     * (names from the config) and/or [grep] (case-insensitive regex) the daemon only sends the
     * lines that pass all of them.
     */
    fun subscribe(session: String, filters: List<String> = emptyList(), grep: String = "") {
        val message = request("subscribe", arrayOf("session" to session))
        if (filters.isNotEmpty()) message.add("filters", JsonArray().apply { filters.forEach(::add) })
        if (grep.isNotEmpty()) message.addProperty("grep", grep)
        send(message)
    }

    /** The line filters of the config that suit [session]. */
    fun filters(session: String): List<LogFilter> =
        call("filters", "session" to session).getAsJsonArray("filters").map {
            it.asJsonObject.let { f -> LogFilter(f.str("name") ?: "", f.str("description") ?: "") }
        }

    /** Types [bytes] into the session, as if on its terminal. */
    fun input(session: String, bytes: ByteArray) {
        call("input", "session" to session, "data" to Base64.getEncoder().encodeToString(bytes))
    }

    fun resize(session: String, rows: Int, cols: Int) {
        call("resize", "session" to session, "rows" to rows, "cols" to cols)
    }

    /**
     * Turns this connection into a stream of session lists, which the daemon pushes when
     * something changes, and hands each to [onSessions] until the connection ends. A daemon
     * that does not know `watch` answers with an error: [WatchEnd.UNSUPPORTED].
     */
    fun watch(onSessions: (List<Session>) -> Unit): WatchEnd {
        send(request("watch", emptyArray<Pair<String, Any>>()))
        while (true) {
            val message = readMessage() ?: return WatchEnd.ENDED
            when (message.str("type")) {
                "sessions" -> onSessions(parseSessions(message))
                "error" -> return WatchEnd.UNSUPPORTED
            }
        }
    }

    override fun close() {
        runCatching { out.close() }
        runCatching { closer.close() }
    }

    companion object {
        const val API_VERSION = 1
        private val MAGIC = "LZJS".toByteArray(Charsets.US_ASCII)

        fun open(endpoint: Endpoint): Connection = when (endpoint) {
            is Endpoint.Local -> open(endpoint.socket)
            is Endpoint.InWsl -> openWsl(endpoint)
        }

        fun open(socket: Path): Connection {
            val channel = SocketChannel.open(StandardProtocolFamily.UNIX)
            try {
                channel.connect(UnixDomainSocketAddress.of(socket))
                return Connection(Channels.newInputStream(channel), Channels.newOutputStream(channel), channel)
            } catch (e: Throwable) {
                runCatching { channel.close() }
                throw e
            }
        }

        /** Through the stdio bridge `lazyshell api`, run by `wsl.exe` in the config's folder. */
        private fun openWsl(endpoint: Endpoint.InWsl): Connection {
            val process = ProcessBuilder(Wsl.command(endpoint.distro, endpoint.configDir, "lazyshell api")).start()
            val stderr = { runCatching { String(process.errorStream.readNBytes(4096)).trim() }.getOrDefault("") }
            try {
                return Connection(process.inputStream, process.outputStream, { process.destroy() }, stderr)
            } catch (e: ConnectionEnded) {
                // The bridge ended before saying hello: the exit code tells why.
                process.waitFor(2, java.util.concurrent.TimeUnit.SECONDS)
                val code = if (process.isAlive) null else process.exitValue()
                throw ConnectionEnded(e.detail, code)
            }
        }

        private fun request(type: String, fields: Array<out Pair<String, Any>>) = JsonObject().apply {
            addProperty("type", type)
            for ((name, value) in fields) {
                when (value) {
                    is Number -> addProperty(name, value)
                    else -> addProperty(name, value.toString())
                }
            }
        }
    }
}

enum class WatchEnd { ENDED, UNSUPPORTED }

/** A line filter declared in `lazyshell.yml`. */
data class LogFilter(val name: String, val description: String)

/** The sessions of a `sessions` message (reply to `list`, or pushed after `watch`). */
fun parseSessions(message: JsonObject): List<Session> =
    message.getAsJsonArray("sessions").map { Session.parse(it.asJsonObject) }

/** The daemon (or the WSL bridge) hung up before the handshake; 127 = `lazyshell` not found. */
class ConnectionEnded(val detail: String, val exitCode: Int? = null) : IOException(detail.ifBlank { "connection closed" })

fun JsonObject.str(name: String): String? = get(name)?.takeUnless { it.isJsonNull }?.asString
private fun JsonObject.long(name: String): Long? = get(name)?.takeUnless { it.isJsonNull }?.asLong
private fun JsonObject.obj(name: String): JsonObject? = get(name)?.takeUnless { it.isJsonNull }?.asJsonObject

fun decodeOutput(message: JsonObject): ByteArray = Base64.getDecoder().decode(message.str("data") ?: "")

/** A variable of a session; [source] is `root`, `group` or `session`, null with an older daemon. */
data class EnvVar(val name: String, val value: String, val source: String? = null)

/** What the list shows for a session; unknown states fall back to their `kind`. */
data class Session(
    val name: String,
    val title: String?,
    val group: String,
    val stateKind: String,
    val stateLabel: String,
    val runId: Long?,
    val outdated: Boolean,
    val pid: Long?,
    val cpuPercent: Double?,
    val memoryBytes: Long?,
    val ports: List<Int>,
    val command: String,
    val wait: String?,
    /** Exit code when the state is `exited`. */
    val exitCode: Int? = null,
    /** Automatic restarts done before giving up (`restart.max_restarts` reached). */
    val gaveUp: Int? = null,
    val uptimeMs: Long? = null,
    /** Automatic restarts that led to the current run. */
    val restarts: Int = 0,
) {
    val displayName get() = title ?: name

    /** A process is attached: output can be followed, and the session can be stopped. */
    val isActive get() = stateKind in setOf("running", "starting", "not_ready", "stopping")

    companion object {
        fun parse(json: JsonObject): Session {
            val state = json.obj("state") ?: JsonObject()
            val kind = state.str("kind") ?: "unknown"
            val usage = json.obj("usage")
            return Session(
                name = json.str("name") ?: "?",
                title = json.str("title"),
                group = json.str("group") ?: "",
                stateKind = kind,
                stateLabel = stateLabel(kind, state),
                runId = json.long("run_id"),
                outdated = json.get("outdated")?.asBoolean ?: false,
                pid = json.long("pid"),
                cpuPercent = usage?.get("cpu_percent")?.asDouble,
                memoryBytes = usage?.long("memory_bytes"),
                ports = (usage?.get("ports") as? JsonArray)?.map(JsonElement::getAsInt) ?: emptyList(),
                command = json.str("command") ?: "",
                wait = json.obj("wait")?.let(::waitLabel),
                exitCode = if (kind == "exited") state.get("code")?.takeUnless { it.isJsonNull }?.asInt else null,
                gaveUp = json.get("gave_up")?.takeUnless { it.isJsonNull }?.asInt,
                uptimeMs = json.long("uptime_ms"),
                restarts = json.get("restarts")?.takeUnless { it.isJsonNull }?.asInt ?: 0,
            )
        }

        private fun stateLabel(kind: String, state: JsonObject): String = when (kind) {
            "not_started" -> "not started"
            "not_ready" -> "not ready"
            "exited" -> "exited (${state.get("code")?.asInt ?: "?"})"
            "restarting" -> "restarting (#${state.get("attempt")?.asInt ?: "?"})"
            else -> kind
        }

        private fun waitLabel(wait: JsonObject): String = when (wait.str("kind")) {
            "on" -> "waiting for " + (wait.getAsJsonArray("sessions")?.joinToString { it.asString } ?: "")
            "blocked" -> "blocked by ${wait.str("dependency")}"
            "launch_failed" -> "launch failed: ${wait.str("message")}"
            else -> wait.str("kind") ?: ""
        }
    }
}
