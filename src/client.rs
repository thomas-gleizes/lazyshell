use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

use crate::daemon::{Command, ReloadReport, SessionInfo};
use crate::i18n;
use crate::paths;
use crate::protocol::EnvVar;
use crate::protocol::{
    Request, Response, VERSION, read_handshake, read_message, write_handshake, write_message,
};

/// Trames reçues d'avance, au plus. Une file pleine suspend la lecture de la socket : le
/// retard remonte au daemon, seul endroit où de la sortie est abandonnée.
const STREAM_QUEUE: usize = 16;

pub struct Client {
    stream: UnixStream,
}

impl Client {
    pub fn connect(socket: &Path) -> Result<Self> {
        Client::connect_within(socket, None)
    }

    /// Comme `connect`, avec `timeout` pour borner chaque attente d'une réponse du daemon.
    pub fn connect_within(socket: &Path, timeout: Option<Duration>) -> Result<Self> {
        let mut stream = UnixStream::connect(socket).map_err(|err| match err.kind() {
            // Pas de socket, ou socket orpheline : aucun daemon n'écoute.
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => {
                anyhow!(i18n::no_daemon_for_project(socket))
            }
            _ => anyhow!(i18n::connection_failed(socket, &err)),
        })?;
        stream.set_read_timeout(timeout)?;
        write_handshake(&mut stream)?;
        let daemon_version = read_handshake(&mut stream).context(i18n::handshake_failed())?;
        if daemon_version != VERSION {
            let pid = std::fs::read_to_string(paths::lock_for(socket)).unwrap_or_default();
            let mut message = vec![i18n::incompatible_protocol(daemon_version, VERSION)];
            if !pid.trim().is_empty() {
                message.push(i18n::stop_old_daemon(pid.trim()));
            }
            bail!(i18n::join_clauses(&message));
        }
        Ok(Client { stream })
    }

    pub fn list(&mut self) -> Result<Vec<SessionInfo>> {
        match self.call(Request::List)? {
            Response::Infos(infos) => Ok(infos),
            other => bail!(i18n::unexpected_response(&other)),
        }
    }

    pub fn command(&mut self, command: Command) -> Result<()> {
        self.expect_ok(Request::Command(command))
    }

    pub fn resize(&mut self, session: &str, rows: u16, cols: u16) -> Result<()> {
        self.expect_ok(Request::Resize {
            session: session.to_string(),
            rows,
            cols,
        })
    }

    /// Écrit des touches sur l'entrée du processus de la session.
    pub fn input(&mut self, session: &str, data: Vec<u8>) -> Result<()> {
        self.expect_ok(Request::Input {
            session: session.to_string(),
            data,
        })
    }

    pub fn env(&mut self, session: &str) -> Result<Vec<(String, String)>> {
        let vars = self.env_with_sources(session)?;
        Ok(vars.into_iter().map(|v| (v.name, v.value)).collect())
    }

    pub fn env_with_sources(&mut self, session: &str) -> Result<Vec<EnvVar>> {
        match self.call(Request::Env {
            session: session.to_string(),
        })? {
            Response::Env(vars) => Ok(vars),
            other => bail!(i18n::unexpected_response(&other)),
        }
    }

    pub fn reload(&mut self) -> Result<ReloadReport> {
        match self.call(Request::Reload)? {
            Response::Reloaded(report) => Ok(report),
            other => bail!(i18n::unexpected_response(&other)),
        }
    }

    pub fn shutdown(&mut self) -> Result<()> {
        self.expect_ok(Request::Shutdown)
    }

    /// Ouvre une connexion dédiée au flux de sortie d'une session.
    pub fn subscribe(socket: &Path, session: &str) -> Result<Stream> {
        let mut client = Client::connect(socket)?;
        let run_id = match client.call(Request::Subscribe {
            session: session.to_string(),
        })? {
            Response::Subscribed { run_id } => run_id,
            other => bail!(i18n::unexpected_response(&other)),
        };
        let mut reader = client.stream.try_clone()?;
        let (tx, rx) = mpsc::sync_channel(STREAM_QUEUE);
        thread::spawn(move || {
            loop {
                let event = match read_message::<Response>(&mut reader) {
                    Ok(Some(Response::Output(data))) => StreamEvent::Data(data),
                    Ok(Some(Response::Skipped { bytes })) => StreamEvent::Skipped(bytes),
                    Ok(Some(Response::Ping)) => continue,
                    // StreamEnd, connexion fermée ou erreur : la sortie est terminée.
                    _ => StreamEvent::End,
                };
                let end = matches!(event, StreamEvent::End);
                if tx.send(event).is_err() || end {
                    break;
                }
            }
        });
        Ok(Stream {
            run_id,
            rx,
            socket: client.stream,
        })
    }

    fn expect_ok(&mut self, request: Request) -> Result<()> {
        match self.call(request)? {
            Response::Ok => Ok(()),
            other => bail!(i18n::unexpected_response(&other)),
        }
    }

    /// Envoie une requête et attend sa réponse ; `Response::Error` devient une erreur.
    fn call(&mut self, request: Request) -> Result<Response> {
        write_message(&mut self.stream, &request)?;
        match read_message(&mut self.stream)?.context(i18n::daemon_closed_connection())? {
            Response::Error(message) => bail!("{message}"),
            response => Ok(response),
        }
    }
}

pub enum StreamEvent {
    Data(Vec<u8>),
    /// Des octets manquent à cet endroit du flux : le lecteur était trop en retard.
    Skipped(u64),
    End,
}

/// Flux de sortie d'une exécution : l'historique d'abord, puis le direct.
pub struct Stream {
    pub run_id: u64,
    rx: Receiver<StreamEvent>,
    socket: UnixStream,
}

impl Stream {
    /// Attend le prochain événement ; `None` si le flux est rompu (équivaut à une fin).
    pub fn recv(&self) -> Option<StreamEvent> {
        self.rx.recv().ok()
    }

    /// Attend au plus `timeout` le prochain événement.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<StreamEvent, mpsc::RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    pub fn try_recv(&self) -> Option<StreamEvent> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Stream {
    /// Ferme la connexion : le thread de lecture se débloque et le daemon libère l'abonné.
    fn drop(&mut self) {
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}
