//! `lazyshell attach <session>` : le terminal de la session dans le terminal courant, clavier
//! compris, sans passer par la TUI (comme `docker attach`). Les octets tapés sont envoyés tels
//! quels au PTY de la session ; `Ctrl+]` se détache sans rien arrêter.

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use tui_term::vt100;

use crate::client::{Client, StreamEvent};
use crate::daemon::State;
use crate::{config, i18n, paths};

/// Octet de `Ctrl+]`, la touche pour se détacher.
const DETACH: u8 = 0x1d;
/// Attente maximale d'une sortie avant de regarder le clavier et la taille du terminal :
/// borne le retard d'une frappe.
const TICK: Duration = Duration::from_millis(5);

/// Terminal en mode brut sur l'écran alternatif ; rendu tel quel même si on sort par une erreur.
struct RawTerminal;

impl RawTerminal {
    fn enter() -> Result<Self> {
        enable_raw_mode()?;
        if let Err(err) = execute!(std::io::stdout(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err.into());
        }
        Ok(RawTerminal)
    }
}

impl Drop for RawTerminal {
    fn drop(&mut self) {
        let _ = execute!(std::io::stdout(), LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

/// Comment l'attachement s'est terminé.
enum End {
    /// `Ctrl+]`.
    Detached,
    /// L'exécution de la session est finie.
    SessionEnded,
}

pub fn run(name: &str, path: Option<PathBuf>) -> Result<()> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!(i18n::attach_needs_terminal());
    }
    let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
    let name = config::Config::parse(&file)
        .map(|config| config.resolve_name(name).to_string())
        .unwrap_or_else(|_| name.to_string());
    let socket = paths::socket_for(&file)?;

    let mut control = Client::connect(&socket)?;
    let running = control
        .list()?
        .into_iter()
        .find(|info| info.name == name)
        .map(|info| {
            matches!(
                info.state,
                State::Running | State::Starting | State::NotReady
            )
        });
    match running {
        None => bail!(i18n::unknown_session(&name)),
        Some(false) => bail!(i18n::no_run(&name)),
        Some(true) => {}
    }

    let (mut cols, mut rows) = crossterm::terminal::size()?;
    control.resize(&name, rows, cols)?;
    let stream = Client::subscribe(&socket, &name)?;

    // Lecteur du clavier : des octets bruts, séquences d'échappement comprises.
    let (keys, typed) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buffer = [0u8; 4096];
        while let Ok(read @ 1..) = stdin.read(&mut buffer) {
            if keys.send(buffer[..read].to_vec()).is_err() {
                break;
            }
        }
    });

    let end = {
        let _raw = RawTerminal::enter()?;
        let mut out = std::io::stdout().lock();
        // L'historique n'est pas rejoué tel quel (des écrans entiers défileraient) : il sert à
        // reconstruire l'écran courant, puis le direct est écrit au fil de l'eau.
        let mut replayed = false;
        let mut screen = vt100::Parser::new(rows, cols, 0);
        loop {
            match stream.recv_timeout(TICK) {
                Ok(StreamEvent::Data(data)) if !replayed => {
                    replayed = true;
                    screen.process(&data);
                    out.write_all(&screen.screen().state_formatted())?;
                    out.flush()?;
                }
                Ok(StreamEvent::Data(data)) => {
                    out.write_all(&data)?;
                    out.flush()?;
                }
                Ok(StreamEvent::Skipped(_)) => {}
                Ok(StreamEvent::End) | Err(RecvTimeoutError::Disconnected) => {
                    break End::SessionEnded;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            let mut detached = false;
            while let Ok(chunk) = typed.try_recv() {
                let (sent, stop) = match chunk.iter().position(|&b| b == DETACH) {
                    Some(at) => (&chunk[..at], true),
                    None => (&chunk[..], false),
                };
                if !sent.is_empty() && control.input(&name, sent.to_vec()).is_err() {
                    // La session s'est arrêtée entre-temps.
                    break;
                }
                if stop {
                    detached = true;
                    break;
                }
            }
            if detached {
                break End::Detached;
            }
            if let Ok(size) = crossterm::terminal::size()
                && size != (cols, rows)
            {
                (cols, rows) = size;
                let _ = control.resize(&name, rows, cols);
            }
        }
    };
    match end {
        End::Detached => eprintln!("{}", i18n::attach_detached(&name)),
        End::SessionEnded => eprintln!("{}", i18n::attach_ended(&name)),
    }
    Ok(())
}
