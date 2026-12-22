//! `lazyshell shutdown` : arrête tous les daemons, tous projets confondus, et leurs sessions.
//!
//! Chaque daemon reçoit un SIGTERM : il arrête alors ses sessions puis sort. À la différence de
//! la requête `Shutdown`, le signal vaut pour toutes les versions du protocole, et le daemon va
//! au bout même si cette commande disparaît avant, lancée depuis l'une de ses sessions.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use crate::client::Client;
use crate::daemon::State;
use crate::{KILL_WAIT, daemon, display_path, i18n, is_active, paths, progress, ps, step};

/// Attente maximale des noms de sessions : un daemon figé ne doit pas bloquer l'arrêt des autres.
const ASK_WAIT: Duration = Duration::from_secs(2);

pub struct Target {
    pub pid: u32,
    pub config: PathBuf,
    socket: PathBuf,
}

/// Les daemons qui tournent, tous projets confondus.
pub fn running() -> Result<Vec<Target>> {
    let mut targets = Vec::new();
    for (config, socket) in paths::known_daemons()? {
        if let Some(pid) = ps::daemon_pid(&socket) {
            targets.push(Target {
                pid,
                config,
                socket,
            });
        }
    }
    Ok(targets)
}

/// De quoi relancer un daemon après son arrêt.
pub struct Snapshot {
    pub config: PathBuf,
    pub socket: PathBuf,
    pub auto_exit: bool,
    /// Sessions lancées ou en attente de l'être ; `None` si le daemon ne les donne pas.
    pub sessions: Option<Vec<String>>,
}

/// À prendre avant l'arrêt.
pub fn snapshot(target: &Target) -> Snapshot {
    let sessions = Client::connect_within(&target.socket, Some(ASK_WAIT))
        .and_then(|mut client| client.list())
        .ok()
        .map(|infos| {
            infos
                .into_iter()
                .filter(|info| is_active(info) && info.state != State::Stopping)
                .map(|info| info.name)
                .collect()
        });
    Snapshot {
        config: target.config.clone(),
        socket: target.socket.clone(),
        auto_exit: daemon::command_line(target.pid)
            .iter()
            .any(|arg| arg == "--auto-exit"),
        sessions,
    }
}

/// Vrai si la commande tourne dans une session d'un de ces daemons : les arrêter l'arrêterait
/// aussi, avant qu'elle ait fini.
pub fn hosted_by(targets: &[Target]) -> bool {
    let own = parent_of_own_session();
    targets.iter().any(|target| Some(target.pid) == own)
}

pub fn run() -> Result<()> {
    let mut targets = running()?;
    if targets.is_empty() {
        println!("{}", i18n::no_active_daemon());
        return Ok(());
    }
    own_daemon_last(&mut targets, parent_of_own_session());

    // Un échec n'empêche pas d'arrêter les daemons suivants.
    let mut remaining = Vec::new();
    for target in &targets {
        remaining.extend(stop(target));
    }
    if !remaining.is_empty() {
        bail!("{}", i18n::still_running_after_shutdown(&remaining));
    }
    Ok(())
}

/// Le parent du chef de notre session système : lancée depuis une session lazyshell, c'est le
/// daemon de celle-ci.
fn parent_of_own_session() -> Option<u32> {
    let session = u32::try_from(unsafe { libc::getsid(0) }).ok()?;
    let processes = daemon::processes();
    processes.iter().find(|p| p.pid == session).map(|p| p.ppid)
}

/// Arrêter le daemon qui nous héberge nous arrête aussi : il passe après tous les autres.
fn own_daemon_last(targets: &mut [Target], own: Option<u32>) {
    targets.sort_by_key(|target| Some(target.pid) == own);
}

/// Arrête un daemon en affichant la progression ; renvoie ce qui tourne encore.
fn stop(target: &Target) -> Vec<String> {
    let config = display_path(&target.config);
    println!("{}", i18n::down_header(&config));
    // Les noms ne servent qu'à l'affichage : un daemon d'une autre version n'en donne pas.
    let sessions: Vec<(String, u32)> = Client::connect_within(&target.socket, Some(ASK_WAIT))
        .and_then(|mut client| client.list())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|info| Some((info.name, info.pid?)))
        .collect();

    let names = sessions.iter().map(|(name, _)| name.clone()).collect();
    let block = progress::Block::print(names, "◌", i18n::stopping());
    // Les sessions pas encore vues arrêtées, avec leur ligne dans le bloc.
    let mut pending: Vec<(usize, u32)> = sessions.iter().map(|s| s.1).enumerate().collect();
    let mut mark_stopped = || {
        pending.retain(|&(index, pid)| {
            let running = is_running(pid);
            if !running {
                block.set(index, "✔", i18n::stopped());
            }
            running
        });
    };

    // Arrêté entre-temps (`--auto-exit`) : ne pas signaler un PID peut-être déjà réattribué.
    if ps::daemon_pid(&target.socket) == Some(target.pid) {
        // SAFETY: simple envoi de signal ; un processus disparu donne une erreur sans effet.
        unsafe {
            libc::kill(target.pid as libc::pid_t, libc::SIGTERM);
        }
        // Jamais de SIGKILL : les sessions d'un daemon tué ainsi resteraient orphelines.
        let deadline = Instant::now() + KILL_WAIT;
        while is_running(target.pid) {
            mark_stopped();
            if Instant::now() >= deadline {
                step("✖", "daemon", i18n::still_running());
                return vec![format!("{config} (PID {})", target.pid)];
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    mark_stopped();
    let mut remaining = Vec::new();
    for (index, pid) in pending {
        let name = &sessions[index].0;
        block.set(index, "✖", i18n::still_running());
        remaining.push(i18n::labeled(&config, format!("{name} (PID {pid})")));
    }
    step("✔", "daemon", i18n::daemon_stopped());
    remaining
}

/// Un zombie ne tourne plus.
fn is_running(pid: u32) -> bool {
    daemon::processes().iter().any(|p| p.pid == pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daemon_hosting_the_command_is_stopped_last() {
        let order = |own| {
            let mut targets: Vec<Target> = [10, 20, 30]
                .into_iter()
                .map(|pid| Target {
                    pid,
                    config: PathBuf::new(),
                    socket: PathBuf::new(),
                })
                .collect();
            own_daemon_last(&mut targets, own);
            targets.iter().map(|t| t.pid).collect::<Vec<_>>()
        };
        assert_eq!(order(Some(10)), [20, 30, 10]);
        // Lancée hors de lazyshell : l'ordre ne change pas.
        assert_eq!(order(Some(1)), [10, 20, 30]);
        assert_eq!(order(None), [10, 20, 30]);
    }
}
