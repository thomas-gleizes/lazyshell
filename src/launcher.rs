use std::fs::OpenOptions;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::config::Config;
use crate::{i18n, paths};

const START_TIMEOUT: Duration = Duration::from_secs(5);
/// Si le daemon s'est déjà arrêté (verrou perdu, erreur), on n'attend pas tout le délai.
const EXITED_GRACE: Duration = Duration::from_secs(1);

/// S'assure qu'un daemon répond pour ce projet, en lançant au besoin un daemon détaché
/// du terminal (nouvelle session). Avec `auto_exit`, il s'arrêtera seul quand il n'aura plus
/// rien à faire ; sinon il tourne jusqu'à `lazyshell down`.
/// Renvoie `true` si un daemon a été lancé, `false` s'il tournait déjà.
pub fn ensure_daemon(config_file: &Path, socket: &Path, auto_exit: bool) -> Result<bool> {
    ensure_daemon_with(&std::env::current_exe()?, config_file, socket, auto_exit)
}

/// Comme `ensure_daemon`, avec le binaire à lancer : après une mise à jour, `current_exe`
/// désigne l'ancien fichier, supprimé.
pub fn ensure_daemon_with(
    exe: &Path,
    config_file: &Path,
    socket: &Path,
    auto_exit: bool,
) -> Result<bool> {
    if is_up(socket) {
        return Ok(false);
    }
    // Une config invalide est signalée ici, dans le terminal, et non dans le journal.
    Config::load(config_file)?;

    let log_path = paths::log_for(config_file)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| i18n::log_open_failed(&log_path))?;
    let mut command = Command::new(exe);
    command.arg("daemon");
    if auto_exit {
        command.arg("--auto-exit");
    }
    command
        .arg(config_file)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // Nouvelle session : le daemon survit à la fermeture du terminal (pas de SIGHUP).
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command.spawn().context(i18n::daemon_spawn_failed())?;

    let mut deadline = Instant::now() + START_TIMEOUT;
    let mut exited: Option<ExitStatus> = None;
    loop {
        if is_up(socket) {
            return Ok(true);
        }
        if exited.is_none() {
            exited = child.try_wait()?;
            if exited.is_some() {
                deadline = deadline.min(Instant::now() + EXITED_GRACE);
            }
        }
        if Instant::now() >= deadline {
            let why = match exited {
                Some(status) => i18n::daemon_exited_at_start(&status),
                None => i18n::daemon_not_responding(START_TIMEOUT.as_secs()),
            };
            bail!(i18n::see_log(&why, &log_path));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn is_up(socket: &Path) -> bool {
    UnixStream::connect(socket).is_ok()
}
