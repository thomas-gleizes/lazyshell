//! API JSON pour les clients externes (plugin d'IDE, scripts) : un message JSON par ligne,
//! sur la même socket que le protocole binaire. Contrairement à celui-ci (postcard,
//! recompilé avec le daemon), elle est pensée pour durer : types dédiés (`*Dto`) découplés
//! des structures internes, champs ajoutables sans casser les clients, version propre.
//!
//! Déroulé : le client envoie `LZJS` + sa version (u32 big-endian), le daemon répond de
//! même avec la sienne ; ensuite, une requête JSON par ligne, une réponse JSON par ligne.
//! `subscribe` transforme la connexion en flux de sortie, comme le protocole binaire.
//! Le détail du format est dans `docs/api.md`.

use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::thread;

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::EnvSource;
use crate::daemon::{Cause, SessionInfo, State, Target, Wait};
use crate::i18n;

/// Début de toute connexion JSON (le protocole binaire commence par `LZSH`).
pub const MAGIC: &[u8; 4] = b"LZJS";
/// Incrémentée seulement pour un changement incompatible (champ retiré ou de sens changé) ;
/// ajouter un champ, un type de message ou une variante ne la change pas.
pub const VERSION: u32 = 1;
/// Taille maximale d'une ligne de requête.
pub const MAX_LINE: u64 = 64 * 1024;

/// `lazyshell api` : relie l'entrée et la sortie standard à la socket du daemon, octet pour
/// octet (poignée de main comprise). Sert aux clients qui ne peuvent pas ouvrir la socket
/// eux-mêmes, typiquement un IDE Windows dont le daemon tourne dans WSL (`wsl.exe lazyshell api`).
/// Le pont ne démarre pas le daemon et se termine quand l'un des deux côtés ferme.
pub fn relay(socket: &Path) -> Result<()> {
    let socket_stream = UnixStream::connect(socket).map_err(|err| match err.kind() {
        ErrorKind::NotFound | ErrorKind::ConnectionRefused => {
            anyhow!(i18n::no_daemon_for_project(socket))
        }
        _ => anyhow!(i18n::connection_failed(socket, &err)),
    })?;
    let mut to_daemon = socket_stream.try_clone()?;
    let mut from_daemon = socket_stream.try_clone()?;

    thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buffer = [0u8; 8192];
        // Entrée fermée ou socket partie : dans les deux cas, plus rien à relayer.
        while let Ok(read @ 1..) = stdin.read(&mut buffer) {
            if to_daemon.write_all(&buffer[..read]).is_err() {
                break;
            }
        }
        let _ = to_daemon.shutdown(Shutdown::Both);
    });

    let mut stdout = std::io::stdout().lock();
    let mut buffer = [0u8; 8192];
    while let Ok(read @ 1..) = from_daemon.read(&mut buffer) {
        // Un client qui ferme sa sortie est parti : fin normale.
        if stdout
            .write_all(&buffer[..read])
            .and_then(|()| stdout.flush())
            .is_err()
        {
            break;
        }
    }
    let _ = socket_stream.shutdown(Shutdown::Both);
    Ok(())
}

pub fn write_hello(writer: &mut impl Write) -> Result<()> {
    writer.write_all(MAGIC)?;
    writer.write_all(&VERSION.to_be_bytes())?;
    writer.flush()?;
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct Envelope {
    /// Recopié tel quel dans la réponse, pour que le client associe réponses et requêtes.
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(flatten)]
    pub request: Request,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    List,
    /// Une session (`session`) ou un groupe (`group`), pas les deux.
    Start {
        session: Option<String>,
        group: Option<String>,
    },
    Stop {
        session: Option<String>,
        group: Option<String>,
    },
    Restart {
        session: Option<String>,
        group: Option<String>,
    },
    Resize {
        session: String,
        rows: u16,
        cols: u16,
    },
    Env {
        session: String,
    },
    Reload,
    /// `filters` : noms de filtres du `lazyshell.yml` ; `grep` : motif ad hoc (insensible à la
    /// casse). Seules les lignes qui passent tous les filtres sont envoyées.
    Subscribe {
        session: String,
        #[serde(default)]
        filters: Vec<String>,
        #[serde(default)]
        grep: Option<String>,
    },
    /// Filtres proposés pour une session (ceux qu'elle déclare, sinon tous).
    Filters {
        session: String,
    },
    /// Octets à envoyer sur l'entrée de la session (`data` en base64), comme des touches.
    Input {
        session: String,
        data: String,
    },
    /// Transforme la connexion en flux : la liste des sessions, puis à chaque changement.
    Watch,
}

/// Cible d'une commande : exactement l'un de `session` et `group`.
pub fn target(session: Option<String>, group: Option<String>) -> Result<Target, String> {
    match (session, group) {
        (Some(name), None) => Ok(Target::Session(name)),
        (None, Some(name)) => Ok(Target::Group(name)),
        _ => Err("exactly one of `session` and `group` is required".to_string()),
    }
}

pub fn parse(line: &str) -> Result<Envelope, String> {
    serde_json::from_str(line).map_err(|err| format!("invalid request: {err}"))
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Sessions {
        sessions: Vec<SessionDto>,
    },
    Ok,
    Error {
        message: String,
    },
    Reloaded {
        added: Vec<String>,
        removed: Vec<String>,
        changed: Vec<String>,
        restart: Vec<String>,
        limits: bool,
    },
    Env {
        vars: Vec<EnvVar>,
    },
    Subscribed {
        run_id: u64,
    },
    Filters {
        filters: Vec<FilterDto>,
    },
    /// Octets bruts du terminal (séquences ANSI comprises), en base64.
    Output {
        data: String,
    },
    /// Le lecteur était en retard : `bytes` octets manquent à cet endroit.
    Skipped {
        bytes: u64,
    },
    /// Exécution terminée : plus aucune sortie ne viendra.
    End,
    /// Signe de vie sur un flux silencieux.
    Ping,
}

#[derive(Serialize)]
struct Reply<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a Value>,
    #[serde(flatten)]
    response: &'a Response,
}

pub fn write_response(
    writer: &mut impl Write,
    id: Option<&Value>,
    response: &Response,
) -> Result<()> {
    serde_json::to_writer(&mut *writer, &Reply { id, response })?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct FilterDto {
    pub name: String,
    /// Les motifs, lisibles : `include: … · exclude: …`.
    pub description: String,
}

#[derive(Debug, Serialize)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
    /// `root`, `group` ou `session` : le niveau de la config qui l'a définie.
    pub source: EnvSource,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionDto {
    pub name: String,
    pub title: Option<String>,
    pub short_title: Option<String>,
    pub group: String,
    pub state: StateDto,
    pub uptime_ms: u64,
    pub run_id: Option<u64>,
    pub outdated: bool,
    pub pid: Option<u32>,
    pub usage: Option<UsageDto>,
    pub command: String,
    pub wait: Option<WaitDto>,
    pub restarts: u32,
    pub gave_up: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageDto {
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub ports: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StateDto {
    NotStarted,
    Running,
    Starting,
    NotReady,
    Stopping,
    Exited {
        code: i32,
    },
    Waiting,
    Blocked,
    Restarting {
        delay_ms: u64,
        attempt: u32,
        max: Option<u32>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WaitDto {
    On { sessions: Vec<String> },
    Blocked { dependency: String, cause: CauseDto },
    LaunchFailed { message: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CauseDto {
    NotStarted,
    Exited { code: i32 },
    NotReady,
    Blocked,
    Changed,
    Restarting { attempt: u32, max: Option<u32> },
    GaveUp { restarts: u32 },
}

impl From<&SessionInfo> for SessionDto {
    fn from(info: &SessionInfo) -> Self {
        SessionDto {
            name: info.name.clone(),
            title: info.title.clone(),
            short_title: info.short_title.clone(),
            group: info.group.clone(),
            state: info.state.into(),
            uptime_ms: info.uptime.as_millis() as u64,
            run_id: info.run_id,
            outdated: info.outdated,
            pid: info.pid,
            usage: info.usage.as_ref().map(|usage| UsageDto {
                cpu_percent: usage.cpu_percent,
                memory_bytes: usage.memory_bytes,
                ports: usage.ports.clone(),
            }),
            command: info.command.clone(),
            wait: info.wait.as_ref().map(WaitDto::from),
            restarts: info.restarts,
            gave_up: info.gave_up,
        }
    }
}

impl From<State> for StateDto {
    fn from(state: State) -> Self {
        match state {
            State::NotStarted => StateDto::NotStarted,
            State::Running => StateDto::Running,
            State::Starting => StateDto::Starting,
            State::NotReady => StateDto::NotReady,
            State::Stopping => StateDto::Stopping,
            State::Exited(code) => StateDto::Exited { code },
            State::Waiting => StateDto::Waiting,
            State::Blocked => StateDto::Blocked,
            State::Restarting {
                delay,
                attempt,
                max,
            } => StateDto::Restarting {
                delay_ms: delay.as_millis() as u64,
                attempt,
                max,
            },
        }
    }
}

impl From<&Wait> for WaitDto {
    fn from(wait: &Wait) -> Self {
        match wait {
            Wait::On(sessions) => WaitDto::On {
                sessions: sessions.clone(),
            },
            Wait::Blocked { dependency, cause } => WaitDto::Blocked {
                dependency: dependency.clone(),
                cause: (*cause).into(),
            },
            Wait::LaunchFailed(message) => WaitDto::LaunchFailed {
                message: message.clone(),
            },
        }
    }
}

impl From<Cause> for CauseDto {
    fn from(cause: Cause) -> Self {
        match cause {
            Cause::NotStarted => CauseDto::NotStarted,
            Cause::Exited(code) => CauseDto::Exited { code },
            Cause::NotReady => CauseDto::NotReady,
            Cause::Blocked => CauseDto::Blocked,
            Cause::Changed => CauseDto::Changed,
            Cause::Restarting { attempt, max } => CauseDto::Restarting { attempt, max },
            Cause::GaveUp(restarts) => CauseDto::GaveUp { restarts },
        }
    }
}

/// Ce qui compte comme un changement pour `watch` : tout, sauf ce qui bouge à chaque
/// instant (durée de vie, CPU, mémoire, compte à rebours d'une relance).
pub fn change_key(sessions: &[SessionDto]) -> String {
    let mut sessions = sessions.to_vec();
    for session in &mut sessions {
        session.uptime_ms = 0;
        if let Some(usage) = &mut session.usage {
            usage.cpu_percent = 0.0;
            usage.memory_bytes = 0;
        }
        if let StateDto::Restarting { delay_ms, .. } = &mut session.state {
            *delay_ms = 0;
        }
    }
    serde_json::to_string(&sessions).unwrap_or_default()
}

/// Inverse de [`base64`] ; refuse tout ce qui n'est pas du base64 standard bien formé.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = (index + 1) * 4 == bytes.len();
        let padding = chunk.iter().rev().take_while(|&&b| b == b'=').count();
        if padding > 2 || (padding > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for (i, &byte) in chunk.iter().enumerate() {
            let v = if i >= 4 - padding { 0 } else { value(byte)? };
            n |= v << (18 - 6 * i);
        }
        let all = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&all[..3 - padding]);
    }
    Some(out)
}

/// Base64 standard (RFC 4648, avec remplissage) : pas besoin d'une dépendance pour ça.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc_4648_vectors() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn unbase64_inverts_base64_and_refuses_garbage() {
        for input in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"\x00\xff\x1b[A",
            b"\r",
        ] {
            assert_eq!(unbase64(&base64(input)).as_deref(), Some(input));
        }
        for bad in ["Zg=", "Zg==Zg==", "Z===", "Zm 9", "Zm9*", "=Zg="] {
            assert_eq!(unbase64(bad), None, "{bad}");
        }
    }

    #[test]
    fn subscribe_takes_optional_filters_and_grep() {
        let plain = parse(r#"{"type":"subscribe","session":"web"}"#).unwrap();
        assert!(matches!(
            plain.request,
            Request::Subscribe { filters, grep: None, .. } if filters.is_empty()
        ));
        let filtered =
            parse(r#"{"type":"subscribe","session":"web","filters":["errors"],"grep":"boom"}"#)
                .unwrap();
        assert!(matches!(
            filtered.request,
            Request::Subscribe { filters, grep: Some(g), .. } if filters == ["errors"] && g == "boom"
        ));
    }

    #[test]
    fn watch_ignores_what_changes_all_the_time() {
        let mut session = SessionDto {
            name: "a".into(),
            title: None,
            short_title: None,
            group: "g".into(),
            state: StateDto::Running,
            uptime_ms: 10,
            run_id: Some(1),
            outdated: false,
            pid: Some(5),
            usage: Some(UsageDto {
                cpu_percent: 1.0,
                memory_bytes: 10,
                ports: vec![80],
            }),
            command: "x".into(),
            wait: None,
            restarts: 0,
            gave_up: None,
        };
        let before = change_key(std::slice::from_ref(&session));
        session.uptime_ms = 5000;
        session.usage.as_mut().unwrap().cpu_percent = 42.0;
        session.usage.as_mut().unwrap().memory_bytes = 99;
        assert_eq!(change_key(std::slice::from_ref(&session)), before);
        session.usage.as_mut().unwrap().ports = vec![80, 81];
        assert_ne!(change_key(std::slice::from_ref(&session)), before);
        session.usage = Some(UsageDto {
            cpu_percent: 0.0,
            memory_bytes: 0,
            ports: vec![80],
        });
        session.state = StateDto::Exited { code: 1 };
        assert_ne!(change_key(std::slice::from_ref(&session)), before);
    }

    #[test]
    fn requests_carry_their_id_and_ignore_unknown_fields() {
        let envelope = parse(r#"{"id":7,"type":"start","session":"web","future":true}"#).unwrap();
        assert_eq!(envelope.id, Some(Value::from(7)));
        let Request::Start { session, group } = envelope.request else {
            panic!("start expected");
        };
        assert!(matches!(target(session, group), Ok(Target::Session(name)) if name == "web"));
    }

    #[test]
    fn a_target_needs_exactly_one_of_session_and_group() {
        assert!(target(None, None).is_err());
        assert!(target(Some("a".into()), Some("b".into())).is_err());
        assert!(matches!(
            target(None, Some("g".into())),
            Ok(Target::Group(_))
        ));
    }

    #[test]
    fn unknown_request_types_are_rejected_with_a_message() {
        assert!(parse(r#"{"type":"explode"}"#).is_err());
        assert!(parse("pas du json").is_err());
    }

    #[test]
    fn responses_are_tagged_and_echo_the_id() {
        let mut out = Vec::new();
        let id = Value::from("abc");
        write_response(&mut out, Some(&id), &Response::Skipped { bytes: 5 }).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "{\"id\":\"abc\",\"type\":\"skipped\",\"bytes\":5}\n"
        );
        let mut out = Vec::new();
        write_response(&mut out, None, &Response::Ok).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "{\"type\":\"ok\"}\n");
    }

    #[test]
    fn states_use_a_kind_tag() {
        let json = serde_json::to_string(&StateDto::from(State::Exited(2))).unwrap();
        assert_eq!(json, r#"{"kind":"exited","code":2}"#);
        let json = serde_json::to_string(&StateDto::from(State::NotReady)).unwrap();
        assert_eq!(json, r#"{"kind":"not_ready"}"#);
    }
}
