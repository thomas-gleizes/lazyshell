# JSON API

Stable, language-neutral interface to the project daemon, meant for IDE plugins and scripts.
It shares the daemon socket with the (internal, versioned-per-release) binary protocol and is
told apart by its first bytes.

## Connecting

Socket: `$XDG_RUNTIME_DIR/lazyshell/<id>.sock` (or `/tmp/lazyshell-<uid>/<id>.sock`), where
`<id>` is the 16-digit lowercase hex FNV-1a (64 bit) of the **canonical absolute path** of the
`lazyshell.yml`. The directory is `0700`, the socket `0600`.

Handshake, once, in both directions: the 4 bytes `LZJS` then the API version as a big-endian
`u32`. The daemon answers with its own. The client decides whether it can talk to that version.

After that: one JSON object per line (UTF-8, `\n`), at most 64 KiB per request line.

## Compatibility

`VERSION` (currently `1`) only changes for incompatible changes. Adding a field, a message
type or an enum `kind` is **not** one: clients must ignore unknown fields and treat an unknown
`kind` as "other". The daemon ignores unknown request fields.

## Requests

Every request may carry an `id` (any JSON value), echoed in the reply.

| Request | Reply |
|---|---|
| `{"type":"list"}` | `sessions` |
| `{"type":"start"\|"stop"\|"restart","session":"web"}` or `"group":"back"` (exactly one) | `ok` |
| `{"type":"resize","session":"web","rows":40,"cols":120}` | `ok` (resizes the shared PTY, TUI included) |
| `{"type":"env","session":"web"}` | `env` (secrets included) |
| `{"type":"reload"}` | `reloaded` |
| `{"type":"subscribe","session":"web"}` | turns the connection into an output stream (below); optional `"filters":["errors"]` (names from the root `filters` of `lazyshell.yml`) and `"grep":"text"` (case-insensitive regex) keep only the lines that pass all of them |
| `{"type":"filters","session":"web"}` | `filters`: the filters the session declares, or all of them |
| `{"type":"input","session":"web","data":"<base64>"}` | `ok`: bytes written to the session's terminal input, as typed keys (the session must be running) |
| `{"type":"watch"}` | turns the connection into a session stream (below) |

A failure is `{"type":"error","message":"…"}`; an invalid line gets an error and the
connection stays open. There is deliberately no `shutdown`.

## Replies

- `sessions`: `{"sessions":[{name,title,short_title,group,state,uptime_ms,run_id,outdated,pid,usage,command,wait,restarts,gave_up}]}`
  - `state.kind`: `not_started`, `running`, `starting`, `not_ready`, `stopping`, `exited` (`code`),
    `waiting`, `blocked`, `restarting` (`delay_ms`, `attempt`, `max`).
  - `usage`: `{cpu_percent, memory_bytes, ports}` or `null` when not running.
  - `wait.kind`: `on` (`sessions`), `blocked` (`dependency`, `cause`), `launch_failed` (`message`).
    `cause.kind`: `not_started`, `exited` (`code`), `not_ready`, `blocked`, `changed`,
    `restarting` (`attempt`, `max`), `gave_up` (`restarts`).
- `reloaded`: `added`, `removed`, `changed`, `restart` (name lists) and `limits` (bool).
- `env`: `{"vars":[{"name":"…","value":"…","source":"root"}]}`; `source` (`root`, `group` or `session`) is the
  level of `lazyshell.yml` that set the value.
- `filters`: `{"filters":[{"name":"errors","description":"include: ERROR"}]}`.

## Output stream

After `subscribe` the daemon sends, until the run ends, and nothing more is accepted on that
connection (use another one for commands):

1. `{"type":"subscribed","run_id":N}`
2. `{"type":"output","data":"<base64>"}`: first the history, then live output. Raw terminal bytes
   (ANSI escapes included); a multi-byte character may be split across two messages.
3. `{"type":"skipped","bytes":N}`: the reader was too slow, N bytes are missing at this point.
4. `{"type":"ping"}` every second of silence (detects a dead peer).
5. `{"type":"end"}`: the run is over. When the session restarts, `run_id` in `list` changes:
   subscribe again.

With `filters`/`grep`, lines are judged on their text without ANSI escapes and sent as they arrived
(colours kept); a line is held until its newline, so a prompt without one only shows up when it
ends. An unknown filter name or an invalid pattern is answered with `error` and nothing is streamed.

## Session stream

After `watch` the daemon sends a `sessions` message (same shape as the reply to `list`) at once,
then another whenever something changes (state, pid, ports, `outdated`, restarts…) within about
100 ms, and at least once a second so that `uptime_ms` and `usage` stay fresh. Nothing more is
accepted on that connection; use another one for commands. A client that cannot use it can keep
polling `list`.

## Input

`input` writes raw bytes to the session's PTY, exactly as if typed in a terminal (`\r` for Enter,
`\u0003` for Ctrl-C…). Whoever can open the socket (same user, mode `0600`) could already run
arbitrary commands through `start`, so this opens nothing new, but a client should only send what
a person typed. A request line is at most 64 KiB: split large pastes.
