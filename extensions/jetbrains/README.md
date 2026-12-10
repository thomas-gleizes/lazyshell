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
