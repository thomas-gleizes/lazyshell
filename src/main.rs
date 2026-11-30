mod app;
mod client;
mod config;
mod daemon;
mod envfile;
mod i18n;
mod launcher;
mod paths;
mod plain;
mod protocol;
mod search;
mod settings;

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::{Args as ClapArgs, Parser, Subcommand};

use client::{Client, StreamEvent};
use daemon::{Command, SessionInfo, State, Target};

/// Le daemon laisse 10 s à une session avant le SIGKILL.
const KILL_WAIT: Duration = Duration::from_secs(15);
/// Largeur minimale de la colonne d'état de `status`.
const STATE_WIDTH: usize = 16;

const INSTALL_SCRIPT_URL: &str =
    "https://raw.githubusercontent.com/thomas-gleizes/lazyshell/main/install.sh";

/// Gestionnaire de processus shell en TUI : sans sous-commande, ouvre la TUI du daemon du projet.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Args {
    /// Fichier de config, ou dossier contenant lazyshell.yml (défaut : dossier courant).
    path: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cli>,
}

#[derive(Subcommand)]
enum Cli {
    /// Lance le daemon du projet au premier plan (la TUI le lance seule en arrière-plan).
    Daemon {
        path: Option<PathBuf>,
        /// S'arrête seul quand plus aucune session n'est active et qu'aucun client n'est connecté.
        #[arg(long)]
        auto_exit: bool,
    },
    /// Affiche l'état des sessions du daemon.
    Status { path: Option<PathBuf> },
    /// Liste les sessions en cours de tous les daemons, avec leur config (comme `docker ps`).
    Ps {
        /// Inclut aussi les sessions arrêtées ou terminées.
        #[arg(short, long)]
        all: bool,
    },
    /// Arrête toutes les sessions en cours d'une config (défaut : dossier courant).
    Kill {
        path: Option<PathBuf>,
        /// Vise les sessions de toutes les configs.
        #[arg(short, long, conflicts_with = "path")]
        all: bool,
    },
    /// Lance une session ou un groupe.
    Start(TargetArgs),
    /// Arrête une session ou un groupe.
    Stop(TargetArgs),
    /// Relance une session ou un groupe.
    Restart(TargetArgs),
    /// Affiche la sortie d'une session sur stdout (texte brut), pour un script ou un agent.
    Logs {
        /// Nom de la session.
        name: String,
        path: Option<PathBuf>,
        /// Reste à l'écoute de la suite, comme `tail -f` (s'arrête quand l'exécution se termine).
        #[arg(short, long)]
        follow: bool,
        /// Se limite aux N dernières lignes de l'historique (défaut : tout l'historique conservé).
        #[arg(short = 'n', long, value_name = "N")]
        lines: Option<usize>,
        /// Conserve les séquences d'échappement ANSI (couleurs, curseur) telles que émises.
        #[arg(long)]
        raw: bool,
    },
    /// Affiche les variables d'environnement injectées dans une session (`CLÉ=valeur`).
    Env {
        /// Nom de la session.
        name: String,
        path: Option<PathBuf>,
    },
    /// Relit le fichier de config et l'applique au daemon en cours.
    Reload { path: Option<PathBuf> },
    /// Lance le daemon du projet en arrière-plan, sans la TUI (il tourne jusqu'à `down`).
    Up { path: Option<PathBuf> },
    /// Arrête toutes les sessions puis le daemon.
    Down { path: Option<PathBuf> },
    /// Met à jour lazyshell vers la dernière release (relance le script d'installation).
    Update {
        /// Tag à installer (ex. v0.2.0) ; défaut : la dernière release.
        #[arg(long, value_name = "TAG")]
        version: Option<String>,
    },
}

#[derive(ClapArgs)]
struct TargetArgs {
    /// Nom de la session (ou du groupe avec --group).
    name: String,
    #[arg(short, long)]
    group: bool,
    path: Option<PathBuf>,
}

impl TargetArgs {
    fn target(&self) -> Target {
        if self.group {
            Target::Group(self.name.clone())
        } else {
            Target::Session(self.name.clone())
        }
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            // Une seule ligne « lazyshell: contexte: cause » sur stderr, code de sortie 1.
            eprintln!("lazyshell: {err:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    let settings = settings::Settings::load()?;
    i18n::init(settings.language);
    let Some(cli) = args.command else {
        let Some((file, socket)) = open_target(args.path)? else {
            println!("{}", i18n::no_daemon_running());
            return Ok(());
        };
        return app::run(&file, &socket, settings.output.scrollback_lines as usize);
    };

    match cli {
        Cli::Daemon { path, auto_exit } => {
            let path = path.unwrap_or_else(|| ".".into());
            let file = config::Config::resolve_file(&path)?;
            let socket = paths::socket_for(&file)?;
            let (config, base) = config::Config::load(&path)?;
            daemon::serve(&config, &base, &file, &socket, auto_exit, settings.output)
        }
        Cli::Ps { all } => print_ps(all),
        Cli::Kill { path, all } => kill(path, all),
        Cli::Status { path } => print_status(&mut connect(path)?),
        Cli::Start(t) => connect(t.path.clone())?.command(Command::Start(t.target())),
        Cli::Stop(t) => connect(t.path.clone())?.command(Command::Stop(t.target())),
        Cli::Restart(t) => connect(t.path.clone())?.command(Command::Restart(t.target())),
        Cli::Reload { path } => {
            println!("{}", connect(path)?.reload()?.summary());
            Ok(())
        }
        Cli::Up { path } => up(path),
        Cli::Down { path } => down(path),
        Cli::Update { version } => update(version),
        Cli::Logs {
            name,
            path,
            follow,
            lines,
            raw,
        } => logs(&name, path, follow, lines, raw),
        Cli::Env { name, path } => {
            let mut out = std::io::stdout().lock();
            for (key, value) in connect(path)?.env(&name)? {
                if writeln!(out, "{key}={value}").is_err() {
                    break;
                }
            }
            Ok(())
        }
    }
}

/// Une ligne d'étape façon `docker compose` : icône, nom aligné, état.
fn step(icon: &str, name: &str, state: &str) {
    println!(" {icon} {name:<20} {state}");
}

fn state_icon(info: &SessionInfo) -> &'static str {
    match info.state {
        State::NotStarted | State::Exited(0) => "○",
        State::Running => "●",
        State::Stopping => "◌",
        State::Waiting => "◔",
        State::Restarting { .. } => "↻",
        State::Exited(_) | State::Blocked => "✖",
    }
}

/// Lance le daemon du projet (s'il ne tourne pas) et affiche l'état de chaque session.
fn up(path: Option<PathBuf>) -> Result<()> {
    let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
    let socket = paths::socket_for(&file)?;
    println!("{}", i18n::up_header(&display_path(&file)));
    let started = launcher::ensure_daemon(&file, &socket, false)?;
    step(
        "✔",
        "daemon",
        if started {
            i18n::daemon_started()
        } else {
            i18n::daemon_already_running()
        },
    );
    // Les sessions `autostart` sont déjà lancées quand le daemon répond.
    for info in Client::connect(&socket)?.list()? {
        step(state_icon(&info), &info.name, &state_detail(&info));
    }
    Ok(())
}

/// Arrête les sessions en cours une à une (en affichant la progression), puis le daemon.
fn down(path: Option<PathBuf>) -> Result<()> {
    let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
    let mut client = Client::connect(&paths::socket_for(&file)?)?;
    println!("{}", i18n::down_header(&display_path(&file)));
    let mut pending: Vec<String> = stop_order(client.list()?)
        .into_iter()
        .map(|info| info.name)
        .collect();
    for name in &pending {
        client.command(Command::Stop(Target::Session(name.clone())))?;
        step("◌", name, i18n::stopping());
    }
    // `shutdown` attend déjà la fin des sessions, mais sans rien dire : on suit leur arrêt ici.
    let deadline = Instant::now() + KILL_WAIT;
    while !pending.is_empty() && Instant::now() < deadline {
        let active: Vec<String> = client
            .list()?
            .into_iter()
            .filter(is_active)
            .map(|info| info.name)
            .collect();
        pending.retain(|name| {
            let done = !active.contains(name);
            if done {
                step("✔", name, i18n::stopped());
            }
            !done
        });
        thread::sleep(Duration::from_millis(100));
    }
    client.shutdown()?;
    step("✔", "daemon", i18n::daemon_stopped());
    Ok(())
}

/// Écrit la sortie d'une session sur stdout : l'historique (ou ses `lines` dernières lignes),
/// puis, avec `follow`, la suite en direct jusqu'à la fin de l'exécution.
fn logs(
    name: &str,
    path: Option<PathBuf>,
    follow: bool,
    lines: Option<usize>,
    raw: bool,
) -> Result<()> {
    let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
    let stream = Client::subscribe(&paths::socket_for(&file)?, name)?;
    let mut stripper = plain::Stripper::new();
    let mut out = std::io::stdout().lock();
    let mut first = true;
    // Le premier événement est l'historique ; les suivants sont le direct.
    loop {
        let data = match stream.recv() {
            Some(StreamEvent::Data(data)) => data,
            Some(StreamEvent::Skipped(bytes)) => {
                // Sur stderr, pour que stdout ne contienne que la sortie de la session. Une
                // séquence ANSI peut avoir été coupée : le filtre repart de zéro.
                stripper = plain::Stripper::new();
                let notice = i18n::output_skipped(&format_bytes(bytes));
                let _ = writeln!(std::io::stderr(), "\n[lazyshell] {notice}");
                continue;
            }
            Some(StreamEvent::End) | None => break,
        };
        let text = if raw { data } else { stripper.feed(&data) };
        let text = match (first, lines) {
            (true, Some(n)) => plain::last_lines(&text, n),
            _ => &text,
        };
        let written = out.write_all(text).and_then(|()| out.flush());
        match written {
            Ok(()) => {}
            // `lazyshell logs … | head` : le lecteur est parti, ce n'est pas une erreur.
            Err(err) if err.kind() == ErrorKind::BrokenPipe => return Ok(()),
            Err(err) => return Err(err.into()),
        }
        first = false;
        // Sans -f, on s'arrête après l'historique.
        if !follow {
            break;
        }
    }
    Ok(())
}

/// Réinstalle le binaire courant depuis la release GitHub via `install.sh`.
/// Les daemons déjà lancés gardent l'ancienne version jusqu'à `down` puis `up`.
fn update(version: Option<String>) -> Result<()> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("dossier de l'exécutable introuvable"))?;
    let mut cmd = std::process::Command::new("sh");
    cmd.arg("-c")
        .arg(format!("curl -fsSL {INSTALL_SCRIPT_URL} | sh"))
        .env("LAZYSHELL_INSTALL_DIR", dir);
    if let Some(version) = version {
        cmd.env("LAZYSHELL_VERSION", version);
    }
    let status = cmd
        .status()
        .map_err(|err| anyhow::anyhow!("sh introuvable : {err}"))?;
    if !status.success() {
        bail!("échec de la mise à jour");
    }
    Ok(())
}

/// Daemon à ouvrir dans la TUI : (fichier de config, socket). Le daemon n'est lancé que si
/// un fichier lazyshell est trouvé (chemin donné, ou dossier courant et ses parents). Sans
/// fichier ni chemin, on retombe sur un daemon déjà lancé (de préférence un qui a des sessions
/// en cours) ; `None` s'il n'y en a aucun.
fn open_target(path: Option<PathBuf>) -> Result<Option<(PathBuf, PathBuf)>> {
    let explicit = path.is_some();
    let file = match config::Config::resolve_file(&path.unwrap_or_else(|| ".".into())) {
        Ok(file) => file,
        Err(err) if explicit => return Err(err),
        Err(_) => return running_daemon(),
    };
    let socket = paths::socket_for(&file)?;
    launcher::ensure_daemon(&file, &socket, true)?;
    Ok(Some((file, socket)))
}

/// Un daemon joignable, en préférant celui qui a des sessions actives.
fn running_daemon() -> Result<Option<(PathBuf, PathBuf)>> {
    let mut first = None;
    for (config, socket) in paths::known_daemons()? {
        let Ok(infos) = Client::connect(&socket).and_then(|mut client| client.list()) else {
            continue;
        };
        if infos.iter().any(is_active) {
            return Ok(Some((config, socket)));
        }
        first.get_or_insert((config, socket));
    }
    Ok(first)
}

fn connect(path: Option<PathBuf>) -> Result<Client> {
    let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
    Client::connect(&paths::socket_for(&file)?)
}

fn print_status(client: &mut Client) -> Result<()> {
    let infos = client.list()?;
    // La colonne d'état s'élargit pour les libellés longs (relance prévue).
    let width = infos
        .iter()
        .map(|info| state_label(info).chars().count())
        .max()
        .unwrap_or(0)
        .max(STATE_WIDTH);
    println!("{}", i18n::status_header(width));
    for info in infos {
        let (cpu, memory, mut ports) = match &info.usage {
            Some(usage) => (
                format!("{:.1}%", usage.cpu_percent),
                format_bytes(usage.memory_bytes),
                format_ports(&usage.ports),
            ),
            None => ("-".to_string(), "-".to_string(), "-".to_string()),
        };
        let pid = info.pid.map_or("-".to_string(), |pid| pid.to_string());
        // La raison d'une attente ferme la ligne, pour ne pas décaler les colonnes.
        let reason = info
            .wait
            .as_ref()
            .map(i18n::wait_reason)
            .or_else(|| info.gave_up.map(i18n::gave_up));
        if let Some(reason) = reason {
            ports = format!("{ports}  ({reason})");
        }
        println!(
            "{:<14} {:<20} {:<width$} {pid:>7} {cpu:>6} {memory:>9}  {ports}",
            info.group,
            info.name,
            state_label(&info)
        );
    }
    Ok(())
}

/// `3000,5173`, ou `-` si la session n'écoute sur aucun port.
fn format_ports(ports: &[u16]) -> String {
    if ports.is_empty() {
        return "-".to_string();
    }
    ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// Taille lisible : `512 KiB`, `38.4 MiB`, `1.2 GiB`.
fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn state_label(info: &SessionInfo) -> String {
    match info.state {
        State::NotStarted => i18n::stopped().to_string(),
        State::Running => i18n::running(info.uptime.as_secs()),
        State::Stopping => i18n::stopping().to_string(),
        State::Exited(0) => i18n::finished().to_string(),
        State::Exited(code) => i18n::failed(code),
        State::Waiting => i18n::waiting().to_string(),
        State::Blocked => i18n::blocked().to_string(),
        State::Restarting {
            delay,
            attempt,
            max,
        } => i18n::restarting(delay, attempt, max),
    }
}

/// L'état, ou la raison complète quand le démarrage est retenu ou la relance abandonnée.
fn state_detail(info: &SessionInfo) -> String {
    if let Some(wait) = &info.wait {
        return i18n::wait_reason(wait);
    }
    match info.gave_up {
        Some(restarts) => format!("{}, {}", state_label(info), i18n::gave_up(restarts)),
        None => state_label(info),
    }
}

/// Processus en cours, ou démarrage encore demandé (en attente, bloqué ou relance prévue).
fn is_active(info: &SessionInfo) -> bool {
    matches!(
        info.state,
        State::Running | State::Stopping | State::Restarting { .. }
    ) || info.wait.is_some()
}

/// Sessions à arrêter : les démarrages retenus d'abord, pour qu'aucun ne parte entre-temps.
fn stop_order(infos: Vec<SessionInfo>) -> Vec<SessionInfo> {
    let mut active: Vec<_> = infos.into_iter().filter(is_active).collect();
    active
        .sort_by_key(|info| info.wait.is_none() && !matches!(info.state, State::Restarting { .. }));
    active
}

/// Daemons joignables : (fichier de config, client). Les sockets orphelines sont ignorées.
fn live_daemons() -> Result<Vec<(PathBuf, Client)>> {
    Ok(paths::known_daemons()?
        .into_iter()
        .filter_map(|(config, socket)| Client::connect(&socket).ok().map(|client| (config, client)))
        .collect())
}

/// Remplace le dossier personnel par `~` pour garder les lignes courtes.
fn display_path(path: &std::path::Path) -> String {
    match std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|home| path.strip_prefix(home).ok().map(|p| p.to_path_buf()))
    {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn print_ps(all: bool) -> Result<()> {
    let mut rows = Vec::new();
    for (config, mut client) in live_daemons()? {
        let config = display_path(&config);
        for info in client.list()? {
            if all || is_active(&info) {
                rows.push((config.clone(), info));
            }
        }
    }
    if rows.is_empty() {
        println!("{}", i18n::no_session_running());
        return Ok(());
    }
    let width = rows
        .iter()
        .map(|(config, _)| config.chars().count())
        .max()
        .unwrap_or(0)
        .max("CONFIG".len());
    println!("{}", i18n::ps_header(width));
    for (config, info) in rows {
        println!(
            "{config:<width$}  {:<14} {:<20} {}",
            info.group,
            info.name,
            state_detail(&info)
        );
    }
    Ok(())
}

/// Arrête les sessions en cours de la config visée (ou de toutes avec `--all`) et attend
/// qu'elles soient réellement terminées (SIGTERM, puis SIGKILL côté daemon après un délai).
fn kill(path: Option<PathBuf>, all: bool) -> Result<()> {
    let mut daemons = if all {
        live_daemons()?
    } else {
        let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
        vec![(file.clone(), Client::connect(&paths::socket_for(&file)?)?)]
    };

    let mut killed = 0;
    for (config, client) in &mut daemons {
        let active = stop_order(client.list()?);
        for info in &active {
            client.command(Command::Stop(Target::Session(info.name.clone())))?;
        }
        let deadline = Instant::now() + KILL_WAIT;
        while client.list()?.iter().any(is_active) {
            if Instant::now() >= deadline {
                bail!(
                    "{} : sessions toujours actives après {} s",
                    display_path(config),
                    KILL_WAIT.as_secs()
                );
            }
            thread::sleep(Duration::from_millis(100));
        }
        for info in &active {
            println!(
                "{}",
                i18n::session_stopped(&display_path(config), &info.name)
            );
        }
        killed += active.len();
    }
    if killed == 0 {
        println!("{}", i18n::no_session_running());
    }
    Ok(())
}
