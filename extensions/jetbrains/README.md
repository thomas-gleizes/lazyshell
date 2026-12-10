# Lazyshell for JetBrains IDEs

Tool window (bottom) listing the sessions of the project's `lazyshell.yml` with their state,
ports and config status, the live output of the selected session, and start / stop / restart /
reload buttons. It talks to the daemon through the [JSON API](../../docs/api.md): the sessions
keep running when the IDE is closed, and the TUI can be used at the same time.

Works in any JetBrains IDE (2024.3+). Linux and macOS only (Unix sockets), like lazyshell.

## Build and run

```sh
cd extensions/jetbrains
./gradlew runIde        # sandbox IDE with the plugin
./gradlew test          # unit tests (no IDE needed)
./gradlew buildPlugin   # build/distributions/*.zip, install with "Install Plugin from Disk"
```

## In the panel

- Sessions are listed under their group. Toolbar: start / stop / restart the selected session, reload the file,
  then **start / stop / restart its whole group**. Right click a session or a group title for the same actions.
- **Clickable output**: `path/File.kt:12:5`, stack-trace frames, compiler errors and Python tracebacks open the file
  at that line when it belongs to the project (found by absolute path, relative to the config folder or the project,
  or by file name); URLs open in the browser. Nothing is linked unless the file exists. Paths inside WSL are
  translated for an IDE running on Windows.
- **Notifications** when a session exits with a non-zero code, gives up restarting, is blocked, or its `ready` probe
  times out, with a *Show output* button that selects it. Reported once per change of state, at most every 30 s per
  session; a stop you asked for and a task that ends with code 0 are not alerts.

## Editing `lazyshell.yml`

Opening a file named `lazyshell.yml` or `lazyshell.yaml` turns on:

- **Completion and documentation** from the JSON Schema in [`schema/`](../../schema) (bundled in the plugin): keys,
  `type`, `restart` policies, durations; a warning on unknown keys or wrong types.
- **Checks `lazyshell` runs on load**, shown while typing: duplicate session or filter names, unknown names in
  `depends_on` or `filters`, dependency cycles (with the loop), alias equal to a name or repeated, `ready` /
  `restart: always` / `reset_after` on a task. A group missing from `groups:` is only a hint.
- **A button in the margin** of each `- name:` line: its icon shows the state (running, failed, waiting…), its menu
  starts, stops or restarts the session. Shown while the daemon is running.
- **Colours** for session and filter names (declaration and references), under the keys `LAZYSHELL_SESSION` and
  `LAZYSHELL_FILTER`.
- **References**: Ctrl+click a name in `depends_on` or `filters` to reach its declaration; completion offers the
  existing names (not the session's own).
- **Shell highlighting** inside `command:` (session and `ready`), when the IDE has the Shell Script plugin. Not
  available in IntelliJ IDEA Community, so it is only tested through another language there.

Not done: renaming a session does not update the names that refer to it.

## How it finds things

- Config: `lazyshell.yml` / `lazyshell.yaml` in the project folder, then its parents up to the
  home folder (same rule as the CLI).
- Socket: `<runtime dir>/lazyshell/<fnv1a(config path)>.sock`. The runtime dir is tried from
  `$XDG_RUNTIME_DIR`, `/run/user/<uid>`, then `/tmp/lazyshell-<uid>`, because an IDE launched
  from a menu often lacks `XDG_RUNTIME_DIR`.
- No daemon: the panel offers **Start daemon** (`lazyshell up`, binary looked up in `PATH`,
  `~/.local/bin`, `~/.cargo/bin`).

## Windows IDE, project in WSL

Open the project from `\\wsl.localhost\<distro>\…`. The daemon's socket is not reachable from
Windows, so the plugin runs `wsl.exe -d <distro> --cd <config folder> --exec sh -c 'lazyshell api'`
and speaks the JSON API over its stdin/stdout (`lazyshell api` is a byte-for-byte bridge to the
socket). *Start daemon* goes through `wsl.exe` too. `lazyshell` must be installed inside the
distribution. When the daemon is down, the plugin only retries every 5 s (each try starts a
process). Build the zip in WSL (`./gradlew buildPlugin`) and install it from
`\\wsl.localhost\<distro>\…\build\distributions\*.zip`.

## Limits (v1)

- Output is shown in a console view: colours and line output work, programs that address the
  cursor (full-screen UIs, progress bars redrawn with `\r`) do not. A JediTerm-based view could
  replace it later.
- The panel never resizes the session's PTY, to avoid fighting the TUI over its size.
