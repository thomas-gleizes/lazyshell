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
- **Output filters and search**: above the output, a box lists the `filters:` of `lazyshell.yml` that suit the session
  (as in `lazyshell logs -F`), and a field searches the lines (regex, any case). The daemon does the filtering, so the
  rules are exactly the CLI's. A line is held until its newline: a prompt without one shows up when it ends.
- **Terminal** tab: a real terminal emulator (the IDE's JediTerm) on the selected session, keyboard included: arrows in
  a REPL, Ctrl-C, full-screen programs. It needs a daemon that knows `input` (this repository's, from this version on)
  and only connects while the tab is shown. The terminal of a session is **shared**: opening the tab resizes it to the
  tab, and the TUI sees that size too.
- **Tabs** next to the list: *Output*, *Terminal*, *Details* (state, PID, uptime, CPU, memory, restarts, command, whether the config
  changed since the run, and the listening ports as links that open `http://localhost:<port>`) and *Environment* (each variable with the level that set it, `root`, `group` or `session`; the
  variables injected into the session; values of names that look secret — `TOKEN`, `PASSWORD`, `KEY`… — stay masked until
  you tick *Show secret values*). Environment is only read when you open the tab.
- **Status bar**: `lazyshell: 5/8 running · 1 failed`, click to open the panel.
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
- **Quick fixes** (Alt+Enter) on the problems above: *Change to `db`* (closest name), *Create session `ghost`*, *Create
  filter*, *Remove `ghost` from depends_on* (list or block style, drops the key when it was the only entry), *Rename to
  `api-2`*, *Remove the alias*, and for tasks *Remove `ready`*, *Use `on-failure`*, *Remove `reset_after`*.
- **Rename** (Shift+F6) on a session or filter name, at its declaration or in `depends_on` / `filters`: renames it
  everywhere in the file, refusing a name that exists, equals an alias or would need YAML quotes.
- **Colours** for session and filter names (declaration and references), under the keys `LAZYSHELL_SESSION` and
  `LAZYSHELL_FILTER`.
- **References**: Ctrl+click a name in `depends_on` or `filters` to reach its declaration; completion offers the
  existing names (not the session's own).
- **Shell highlighting** inside `command:` (session and `ready`), when the IDE has the Shell Script plugin. Not
  available in IntelliJ IDEA Community, so it is only tested through another language there.

## Settings

*Settings | Tools | Lazyshell*: path of the `lazyshell` binary (empty: `PATH`, `~/.local/bin`, `~/.cargo/bin`), start the
daemon when a project with a `lazyshell.yml` opens (off by default; runs `lazyshell up` once per IDE session, so the
sessions marked `autostart: true` start), refresh interval (1 to 30 s; only used while the daemon does not push its changes, see below), and
notifications on/off.

## Live updates

The plugin opens a `watch` stream: the daemon pushes the session list within about 100 ms of a change (and every second
for uptime and CPU), instead of the plugin asking every second. Through `wsl.exe` that saves a lot of round trips. A
daemon too old to know `watch` is polled at the refresh interval, as before, and so is a stream that keeps dying.

## How it finds things

- Config: `lazyshell.yml` / `lazyshell.yaml` in the project folder, then its parents up to the
  home folder (same rule as the CLI).
- Socket: `<runtime dir>/lazyshell/<fnv1a(config path)>.sock`. The runtime dir is tried from
  `$XDG_RUNTIME_DIR`, `/run/user/<uid>`, then `/tmp/lazyshell-<uid>`, because an IDE launched
  from a menu often lacks `XDG_RUNTIME_DIR`.
- No daemon: the panel offers **Start daemon** (`lazyshell up`; binary from Settings, else `PATH`,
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
