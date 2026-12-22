# lazyshell

`lazyshell` runs the long-lived processes of a project (dev server, watcher, database, tests…) as
named sessions, described in a `lazyshell.yml` file, and lets you watch them in a two-pane TUI:
the session list on the left, the live output of the selected one on the right.

![Demo: lazyshell starts the sessions in dependency order, a failed task blocks the one that depends on it, a group is restarted, and sessions keep running after the TUI is closed.](docs/assets/hero.gif)

A background daemon owns the sessions. Closing the TUI does not stop them: reopen it later, or
drive them from scripts and AI agents with plain CLI subcommands.

> **v2 is a full rewrite in Rust.** The goal changed from a `tmux`-like terminal multiplexer
> (Go, versions `v1.x`) to a project process manager. The Go code and its history live on the
> `legacy/go` branch and the `v1.*` tags.

## Install

Prebuilt binaries (Linux and macOS, amd64/arm64) are published on each GitHub release. The install
script downloads the latest one, verifies its SHA-256 checksum (and the release signature when
[cosign](https://docs.sigstore.dev/cosign/system_config/installation/) is installed), checks that
the binary starts, and installs it in `~/.local/bin`
(override with `LAZYSHELL_INSTALL_DIR`, pin a version with `LAZYSHELL_VERSION=vX.Y.Z`):

```sh
curl -fsSL https://raw.githubusercontent.com/thomas-gleizes/lazyshell/main/install.sh | sh
```

Or build from source (Rust, edition 2024; Unix only — Linux and macOS, because the daemon talks
over a Unix socket):

```sh
git clone https://github.com/thomas-gleizes/lazyshell.git
cd lazyshell
cargo install --path .
lazyshell --help
```

In a clone, `make` lists the common tasks of the repository (build, tests, lint, JetBrains plugin,
docs, demo GIFs).

## Quick start

Create a `lazyshell.yml` at the root of your project:

```yaml
sessions:
  - name: api
    group: backend
    cwd: ./api
    command: cargo run
    autostart: true
  - name: web
    group: frontend
    cwd: ./web
    command: npm run dev
    env:
      PORT: "5173"
```

Then run, from anywhere inside the project:

```sh
lazyshell
```

`lazyshell` looks for `lazyshell.yml` (or `lazyshell.yaml`) in the current directory, then in its
parents up to your home directory. You can also pass a file or a directory: `lazyshell path/to/dir`.
It starts the project daemon in the background if it is not already running.

Outside any project (no `lazyshell.yml` found), `lazyshell` opens the TUI on a daemon that is
already running (the projects panel lets you switch between them) and never starts one. With no
daemon running it just prints a message and exits.

## Configuration

### Project file (`lazyshell.yml`)

| Key | Where | Description |
|---|---|---|
| `shell` | root | Shell used to run commands. Default: `$SHELL`, else `/bin/sh`. |
| `env_file` | root, group, session | A path or a list of paths to `.env` files. Later files override earlier ones; a missing file is ignored. |
| `groups` | root | List of `- name: …` entries declaring session groups, each with an optional `env_file` and `env`. |
| `sessions` | root | Required, at least one session. Names must be unique. |
| `name` | session | Session name. |
| `command` | session | Command to run. |
| `title` | session | Name shown by the TUI instead of `name` (which stays the identifier). |
| `short_title` | session | Short form of `title` (max 12 characters), used in the session list when the title does not fit; otherwise the label is cut with `…`. |
| `alias` | session | Short handle for `name`, accepted by the CLI (`start`, `stop`, `restart`, `logs`, `env`). Unique, no whitespace, never equal to a `name`. |
| `group` | session | Group the session belongs to, to start/stop/restart several at once. |
| `cwd` | session | Working directory, relative to the folder of the config file. |
| `env` | root, group, session | Inline variables. |
| `autostart` | session | Start the session when the daemon starts. Default: `false`. |
| `type` | session | `service` (default, long-running) or `task` (runs to completion). |
| `depends_on` | session | List of session names to start, and wait for, before this one. |
| `ready` | service | Readiness probe: `command`, plus an optional `timeout` (`30`, `30s`, `2m`; default `60s`). |
| `restart` | session | Restart the process when it exits: `never` (default), `on-failure`, `always`, or a block of settings; see [Automatic restart](#automatic-restart). |

Environment precedence, lowest to highest: root `env_file` < root `env` < group `env_file` <
group `env` < session `env_file` < session `env`. Group variables apply to the sessions that name
that group in `group`. The Env tab shows which of the three levels set each variable.

`.env` syntax: `KEY=value`, optional `export` prefix, `#` comments, double-quoted values (escapes
`\n \t \" \\`) or single-quoted values (literal). No interpolation.

### Editor support

[`schema/lazyshell.schema.json`](schema/lazyshell.schema.json) is a JSON Schema of `lazyshell.yml`: completion of keys and
values, documentation on hover and a warning on unknown keys. VS Code (with the YAML extension) and other editors that
read `# yaml-language-server` comments can use it:

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/thomas-gleizes/lazyshell/main/schema/lazyshell.schema.json
sessions: …
```

The [JetBrains plugin](extensions/jetbrains) applies it automatically, and adds checks that a schema cannot express
(duplicate names, unknown `depends_on` or filter names, dependency cycles, rules about tasks), colours for session and
filter names, Ctrl+click and completion on those names, and shell highlighting inside `command:` when the Shell Script
plugin is installed. A test keeps the schema in step with the structs of `src/config.rs`.

### Dependencies

```yaml
sessions:
  - name: install
    type: task
    command: pnpm install
  - name: db
    command: docker compose up postgres
    ready:
      command: docker compose exec -T postgres pg_isready -h localhost
      timeout: 60s
  - name: api
    command: pnpm start:dev
    depends_on: [install, db]
```

Starting a session also starts its dependencies. What it waits for depends on each of them:

| Dependency | The session starts once the dependency… |
|---|---|
| `service` without `ready` | has been launched |
| `service` with `ready` | passes its probe |
| `task` | has exited with code `0` |

- The probe command is retried every second, with the shell, directory and environment of its session.
  An attempt still running after 10 s is killed, then retried.
- A task that succeeded is not run again for its dependents while the daemon runs and its launch
  definition is unchanged; its own dependencies are still started and waited for. Starting or
  restarting the task itself always runs it.
- A task you stop does not count as succeeded, even if it exits with code `0`.
- Starting a session while one of its dependencies is stopping starts that dependency again once
  it has exited.
- If a task fails, a probe times out or a dependency stops before being satisfied, the session is
  **blocked** and shows why. It starts once the dependency succeeds; starting it again retries.
- Starting a running service whose probe timed out retries the probe without restarting it.
- Stopping a waiting or blocked session cancels its start.
- Stopping or restarting a dependency does not affect the sessions that depend on it.
- An unknown name or a dependency cycle is a config error.

### Automatic restart

```yaml
sessions:
  - name: api
    command: pnpm dev
    restart: on-failure        # short form, default settings
  - name: worker
    command: pnpm worker
    restart:                   # detailed form
      policy: always
      max_restarts: 5
      delay: 2s
      max_delay: 30s
      backoff: exponential
      reset_after: 20s
```

| Key | Default | Description |
|---|---|---|
| `policy` | required in the block | `never`, `on-failure` (exit code other than `0`, including a signal) or `always` (any exit). |
| `max_restarts` | unlimited | Automatic restarts in a row before giving up, at least `1`: `3` means at most 4 runs. |
| `delay` | `1s` | Wait before the first restart. |
| `max_delay` | `60s`, or `delay` if longer | Upper bound of the wait; at least `delay`, not allowed with `backoff: fixed`. |
| `backoff` | `exponential` | `exponential` doubles the wait at each restart; `fixed` always waits `delay`. |
| `reset_after` | `10s` | Services only: a run that stayed up that long (counted from the `ready` probe if there is one) starts a new series. |

Durations are written `30`, `30s` or `2m`. An unknown key in the block is an error.

- A `type: task` accepts `on-failure` only. Its count is never reset by the duration of a run.
- Only the end of the process counts: a probe that times out, or a process that cannot be created,
  does not restart anything.
- Stopping a session (`stop`, `kill`, `down`) cancels its restart. `start` or `restart` runs it at
  once with a fresh count, also when it is started as a dependency of another session.
- While a restart is pending the state reads `restarting in 4s (#3/5)`. In the TUI list, `↻3` means
  three automatic restarts in a row led to the current run.
- After `max_restarts`, the session stays failed (`gave up after 5 restarts`) until you start it.
- Sessions depending on it are **blocked** while it waits and after it gave up.
- An automatic restart never starts dependencies: if one is not satisfied, the session waits or is
  blocked until it is.
- The last 200 lines of the previous runs stay in the output (colours kept, cursor movements
  removed), followed by a `[lazyshell]` line. A manual start empties the output.
  `logs -f` ends with the run it follows.
- A reload applies `restart` at once. A pending wait keeps its deadline, unless the policy becomes
  `never`, which cancels it; new settings apply from the next exit. Adding `restart` does not
  restart a session that already failed, and a reload leaves a session that gave up alone.

### Output filters

Named line filters, declared once in `lazyshell.yml` and picked when reading the output:

```yaml
filters:
  - name: errors
    include: 'ERROR|WARN|panic'
  - name: quiet
    exclude: 'GET /health'
sessions:
  - name: api
    command: npm run dev
    filters: [errors, quiet]   # optional: the filters offered for this session
```

| Key | Description |
|---|---|
| `name` | Required, unique. |
| `include` | Regular expression: only the lines that match are kept. |
| `exclude` | Regular expression: the lines that match are dropped (wins over `include`). |
| `filters` (session) | Names offered for this session in the TUI and by `logs --list-filters <name>`. Empty: all of them. |

- A filter needs `include`, `exclude` or both. Patterns are [Rust regular expressions](https://docs.rs/regex/latest/regex/#syntax), case-insensitive; a plain word is a valid pattern. An invalid pattern, a duplicate name or an unknown name in a session's `filters` is an error (a reload is refused).
- Matching ignores ANSI colours, but a kept line is shown as it was written (colours kept).
- Several filters combine with AND: a line must pass all of them.
- Filters only change what you read: the process and the history kept by the daemon are untouched.
- A line is judged once complete, so an unfinished last line (a prompt) shows up after its line break. Full-screen programs make little sense with a filter.

```sh
lazyshell logs api -F errors             # only the lines of the `errors` filter
lazyshell logs api -F errors -F quiet    # all filters must pass
lazyshell logs api -F errors -n 20 -f    # last 20 matching lines, then follow
lazyshell logs --list-filters            # name and patterns of each filter
```

In the TUI, `F` opens the list of filters (those of the selected session). The active filter shows in the
title of the output, stays on while you switch session, and is re-read on `L`.

### User settings

`$XDG_CONFIG_HOME/lazyshell/config.yaml` (default `~/.config/lazyshell/config.yaml`):

```yaml
language: en   # en (default) or fr
output:                    # memory limits of session output, defaults shown
  history_mb: 4            # 1 to 15
  reader_queue_mb: 8       # 1 to 256
  scrollback_lines: 5000   # 0 to 100000
```

| Key | Default | Description | Applied |
|---|---|---|---|
| `output.history_mb` | `4` | Memory kept by the daemon for the output history of a session, in MiB. Once full, the most recent half is kept. This history is what `logs` and the TUI show when they connect. | `reload`, then next start of the session |
| `output.reader_queue_mb` | `8` | Output waiting for a reader that falls behind (`logs -f`, TUI), in MiB per reader. | `reload`, then next connection of a reader |
| `output.scrollback_lines` | `5000` | Lines you can scroll back to in the TUI. Memory grows with lines × columns (about 30 MiB at 5000 × 200). | next start of the TUI |

A reader that is too slow never slows the process down: once its queue is full, new output is dropped
for that reader only. `logs -f` then prints `… of output skipped` on stderr and goes on; the TUI
reloads the history once it is back on the live output.

The daemon reads these settings when it starts and on `lazyshell reload` (`L` in the TUI). The file
is shared by all projects, but a reload only reaches one daemon. If the file is invalid, the reload
is refused and the daemon keeps its limits. The TUI shows no more lines than the daemon history
holds when it connects, whatever `scrollback_lines` says.

`language` applies to everything lazyshell writes: TUI, command output, `--help`, error messages,
daemon log and install script. Messages from the system and from the libraries (the cause at the end
of some errors) stay in English. A running daemon keeps its language until `down` then `up`, so the
messages it sends stay in that language.

An unknown key or value is an error, so typos are not silently ignored.

## TUI keys

Press `?` in the TUI for the same list.

Search the output, go fullscreen, show the key reference:

![Demo: searching the output for ERROR, jumping between matches, switching to fullscreen and opening the key reference.](docs/assets/logs.gif)

Inspect the environment and resource usage of a session, switch between projects:

![Demo: browsing the Env and Usage tabs of a session, then switching to another project and back.](docs/assets/panels.gif)

| Key | Action |
|---|---|
| `j` / `k`, `↑` / `↓` | Next / previous session |
| `s` / `x` / `r` | Start / stop / restart the session (stop = SIGTERM, then SIGKILL after 10 s) |
| `S` / `X` / `R` | Start / stop / restart the whole group |
| `PgUp` / `PgDn`, mouse wheel | Scroll the output |
| `g` / `G` | Top of history / back to live |
| `Tab`, click | Switch between the Output, Env and Usage tabs (the Terminal tab, set apart on the right, is entered with `i`) |
| `w` | Soft-wrap on/off |
| `←` / `→` | Scroll horizontally (wrap off) |
| `f` | Fullscreen output (`Esc` to leave) |
| `i` / `Enter` | Open the Terminal tab: every key goes to the running session (arrows, `Ctrl+C`, full-screen programs); `Ctrl+]` or `Ctrl+P Ctrl+Q` goes back to Output (`]` needs AltGr on AZERTY keyboards). The session's terminal is shared with the panel size |
| `/`, `n` / `N` | Search the output, older / newer match (`Esc` clears) |
| `F` | Choose an output filter from `lazyshell.yml` (`filters:`) |
| mouse drag | Select text in the output panel and copy it to the clipboard |
| `L` | Reload the config (running sessions are left unchanged) |
| `q` | Quit the TUI, sessions keep running |
| `Q` | Stop all sessions and the daemon |

A `~` next to a session means its config changed: restart it to apply the change.
`◔` marks a session waiting for its dependencies, `✖ blocked` one held back by a failed dependency.
`↻` marks a pending [automatic restart](#automatic-restart), `↻N` after the state the restarts that led to the current run.

## Command line

All subcommands take an optional `[path]` (file or directory) to pick the project; the default is
the current directory.

| Command | Description |
|---|---|
| `lazyshell [path]` | Open the TUI (starts the daemon if a `lazyshell.yml` is found; from outside a project, attaches to a running daemon). |
| `lazyshell status` | Sessions of the project: group, state, PID, CPU, memory, listening ports. |
| `lazyshell ps [path] [options]` | Tree of the running sessions under **every** daemon (or only the project at `path`): PID, CPU, memory, listening ports and command ([options](#ps-options)). |
| `lazyshell start\|stop\|restart <name> [-g]` | Act on a session, or a group with `-g`. |
| `lazyshell kill [-a]` | Stop every running session of the project (`-a`: of all projects). |
| `lazyshell logs <name> [-f] [-n N] [--raw] [-F FILTER]...` | Print the output as plain text; `-f` follows, `-n` limits to the last N lines, `--raw` keeps ANSI sequences, `-F` keeps only the lines passing a [filter](#output-filters) (repeatable, applied before `-n`). `lazyshell logs --list-filters [name]` lists the filters. |
| `lazyshell attach <name>` | Open a session's terminal in your terminal, keyboard included (arrows, `Ctrl+C`, full-screen programs), like the TUI's Terminal tab. `Ctrl+]` or `Ctrl+P Ctrl+Q` detaches and the session keeps running (`]` needs AltGr on AZERTY keyboards). Needs a real terminal (no pipe), a running session, and shares the session's terminal size. |
| `lazyshell env <name>` | Print the environment injected into a session (`KEY=value`). |
| `lazyshell reload` | Re-read the config and apply it to the running daemon. |
| `lazyshell up` | Start the daemon in the background, without the TUI (runs until `down`). |
| `lazyshell down` | Stop all sessions, then the daemon. |
| `lazyshell shutdown` | Stop **every** daemon of every project, with their sessions (`kill -a` stops the sessions but leaves the daemons running). |
| `lazyshell update [--version TAG] [-f] [--check]` | Update to the latest release (runs the install script of that release). Fails if the target version is not newer than the installed one, if the release has no archive for this system, or if a daemon is running. `-f`, `--force` overrides the version checks and stops **every** daemon, then restarts them with their running sessions; it is refused from inside a lazyshell session. `--check` only tells whether a newer version exists. |
| `lazyshell daemon [--auto-exit]` | Run the daemon in the foreground (the TUI normally spawns it). |

`logs` and `env` give scripts and AI agents a way to read a session without a terminal.

### `ps` options

Unlike the other commands, `ps` without a `path` shows every project. Memory and ports are
session totals.

| Option | Effect |
|---|---|
| `-a`, `--all` | Also list every sub-process, each with its own memory and ports. |
| `-l`, `--long` | Add the group and uptime of each session. |
| `--port <PORT>` | Only the sessions listening on this TCP port; exit code 1 if there is none. |
| `--sort cpu\|mem` | Greediest sessions first, within each daemon. |
| `--no-trunc` | Do not cut commands to the terminal width (they are never cut when piped). |
| `--json` | JSON with every field, whatever `-l` says; `-a` adds the `children` of each process. |

`--json` prints a list of daemons (`pid`, `folder`, `sessions`). A session has `name`, `group`,
`uptime_secs`, `cpu_percent`, `memory_bytes` and `ports` (session totals), and its root
`process` (`pid`, `memory_bytes`, `ports`, `command`). The first four may be `null`, and always
are for a daemon of another protocol version.

## How it works

- One daemon per project, identified by the absolute path of its config file.
- The daemon listens on a Unix socket under `$XDG_RUNTIME_DIR/lazyshell/` (or
  `/tmp/lazyshell-<uid>/`), in a directory with mode `0700`, so other users cannot reach it.
- Each session runs in its own pseudo-terminal; the output panel is a terminal emulator, so
  colours and full-screen programs render correctly.
- With `--auto-exit` (what the TUI uses), the daemon exits on its own once no session is active,
  waiting for its dependencies or for an automatic restart, and no client is connected.

## License

[MIT](LICENSE)
