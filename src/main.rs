mod api;
mod app;
mod attach;
mod cli_text;
mod client;
mod config;
mod daemon;
mod envfile;
mod filter;
mod i18n;
mod keys;
mod launcher;
mod paths;
mod plain;
mod progress;
mod protocol;
mod ps;
mod search;
mod settings;
mod shutdown;
mod update;

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::{Args as ClapArgs, Parser, Subcommand};

use client::{Client, StreamEvent};
use daemon::{Command, SessionInfo, State, Target};
use i18n::help;

/// Le daemon laisse 10 s à une session avant le SIGKILL.
const KILL_WAIT: Duration = Duration::from_secs(15);
/// Largeur minimale de la colonne d'état de `status`.
const STATE_WIDTH: usize = 16;

#[derive(Parser)]
#[command(
    version,
    about = help::about(),
    args_conflicts_with_subcommands = true,
    disable_help_subcommand = true
)]
struct Args {
    #[arg(help = help::config_path(), value_name = help::path_value())]
    path: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cli>,
}

#[derive(Subcommand)]
enum Cli {
    #[command(about = help::daemon())]
    Daemon {
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
        #[arg(long, help = help::daemon_auto_exit())]
        auto_exit: bool,
    },
    #[command(about = help::status())]
    Status {
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
    },
    #[command(about = help::ps())]
    Ps(ps::Options),
    #[command(about = help::kill())]
    Kill {
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
        #[arg(short, long, conflicts_with = "path", help = help::kill_all())]
        all: bool,
    },
    #[command(about = help::start())]
    Start(TargetArgs),
    #[command(about = help::stop())]
    Stop(TargetArgs),
    #[command(about = help::restart())]
    Restart(TargetArgs),
    #[command(about = help::logs())]
    Logs {
        #[arg(
            help = help::session_name(),
            value_name = help::name_value(),
            required_unless_present = "list_filters"
        )]
        name: Option<String>,
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
        #[arg(short, long, help = help::logs_follow())]
        follow: bool,
        #[arg(short = 'n', long, value_name = "N", value_parser = parse_count, help = help::logs_lines())]
        lines: Option<usize>,
        #[arg(long, help = help::logs_raw())]
        raw: bool,
        #[arg(short = 'F', long = "filter", value_name = help::filter_value(), help = help::logs_filter())]
        filters: Vec<String>,
        #[arg(long, conflicts_with_all = ["filters", "follow", "lines", "raw"], help = help::logs_list_filters())]
        list_filters: bool,
    },
    #[command(about = help::attach())]
    Attach {
        #[arg(help = help::session_name(), value_name = help::name_value())]
        name: String,
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
    },
    #[command(about = help::env())]
    Env {
        #[arg(help = help::session_name(), value_name = help::name_value())]
        name: String,
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
    },
    #[command(about = help::reload())]
    Reload {
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
    },
    #[command(about = help::up())]
    Up {
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
    },
    #[command(about = help::api())]
    Api {
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
    },
    #[command(about = help::down())]
    Down {
        #[arg(help = help::config_path(), value_name = help::path_value())]
        path: Option<PathBuf>,
    },
    #[command(about = help::shutdown())]
    Shutdown,
    #[command(about = help::update())]
    Update {
        #[arg(long, value_name = "TAG", help = help::update_version())]
        version: Option<String>,
        #[arg(short, long, help = help::update_force())]
        force: bool,
        #[arg(long, conflicts_with = "force", help = help::update_check())]
        check: bool,
    },
    // Remplace la sous-commande `help` de clap, qui ne se traduit pas.
    #[command(about = help::help())]
    Help {
        #[arg(help = help::help_command(), value_name = help::command_value())]
        command: Option<String>,
    },
}

#[derive(ClapArgs)]
struct TargetArgs {
    #[arg(help = help::target_name(), value_name = help::name_value())]
    name: String,
    #[arg(short, long, help = help::target_group())]
    group: bool,
    #[arg(help = help::config_path(), value_name = help::path_value())]
    path: Option<PathBuf>,
}

fn parse_count(text: &str) -> Result<usize, &'static str> {
    text.parse().map_err(|_| help::invalid_count())
}

impl TargetArgs {
    fn target(&self) -> Target {
        if self.group {
            Target::Group(self.name.clone())
        } else {
            Target::Session(resolve_alias(&self.name, self.path.as_deref()))
        }
    }
}

/// Remplace un alias de session par son `name`. Sans config lisible, ou pour un nom
/// inconnu, l'entrée reste telle quelle : le daemon donnera l'erreur.
fn resolve_alias(input: &str, path: Option<&std::path::Path>) -> String {
    let file = config::Config::resolve_file(path.unwrap_or(std::path::Path::new(".")));
    match file.and_then(|file| config::Config::parse(&file)) {
        Ok(config) => config.resolve_name(input).to_string(),
        Err(_) => input.to_string(),
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            // Une seule ligne « lazyshell: contexte: cause » sur stderr, code de sortie 1.
            eprintln!("lazyshell: {}", i18n::chain(&err));
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    // La langue d'abord : l'aide et les erreurs de saisie en dépendent. Elle est lue à part
    // pour que `--help` reste disponible quand les réglages sont invalides.
    i18n::init(settings::language());
    let args: Args = cli_text::parse();
    if let Some(Cli::Help { command }) = &args.command {
        return print_help(command.as_deref());
    }
    let settings = settings::Settings::load()?;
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
        Cli::Ps(options) => ps::print(options),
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
        Cli::Api { path } => {
            let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
            api::relay(&paths::socket_for(&file)?)
        }
        Cli::Down { path } => down(path),
        Cli::Shutdown => shutdown::run(),
        Cli::Update {
            version,
            force,
            check,
        } => {
            if check {
                update::check(version)
            } else {
                update::run(version, force)
            }
        }
        Cli::Logs {
            name,
            path,
            follow,
            lines,
            raw,
            filters,
            list_filters,
        } => {
            if list_filters {
                list_filters_of(name.as_deref(), path)
            } else {
                logs(
                    &name.unwrap_or_default(),
                    path,
                    follow,
                    lines,
                    raw,
                    &filters,
                )
            }
        }
        Cli::Attach { name, path } => attach::run(&name, path),
        Cli::Help { command } => print_help(command.as_deref()),
        Cli::Env { name, path } => {
            let mut out = std::io::stdout().lock();
            let name = resolve_alias(&name, path.as_deref());
            for (key, value) in connect(path)?.env(&name)? {
                if writeln!(out, "{key}={value}").is_err() {
                    break;
                }
            }
            Ok(())
        }
    }
}

/// `lazyshell help [commande]` : la même aide que `--help`.
fn print_help(name: Option<&str>) -> Result<()> {
    let mut root = cli_text::command::<Args>();
    // Donne aux sous-commandes leur nom complet dans la ligne d'usage.
    root.build();
    let command = match name {
        None => &mut root,
        Some(name) => root
            .find_subcommand_mut(name)
            .ok_or_else(|| anyhow::anyhow!(i18n::unknown_command(name)))?,
    };
    command.print_help()?;
    Ok(())
}

/// Une ligne d'étape façon `docker compose` : icône, nom aligné, état.
fn step(icon: &str, name: &str, state: &str) {
    println!("{}", progress::line(icon, name, state));
}

fn state_icon(info: &SessionInfo) -> &'static str {
    match info.state {
        State::NotStarted | State::Exited(0) => "○",
        State::Running => "●",
        State::Starting => "◐",
        State::NotReady => "⚠",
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
    let names: Vec<String> = stop_order(client.list()?)
        .into_iter()
        .map(|info| info.name)
        .collect();
    let block = progress::Block::print(names.clone(), "◌", i18n::stopping());
    for name in &names {
        client.command(Command::Stop(Target::Session(name.clone())))?;
    }
    let mut pending: Vec<(usize, String)> = names.into_iter().enumerate().collect();
    // `shutdown` attend déjà la fin des sessions, mais sans rien dire : on suit leur arrêt ici.
    let deadline = Instant::now() + KILL_WAIT;
    while !pending.is_empty() && Instant::now() < deadline {
        let active: Vec<String> = client
            .list()?
            .into_iter()
            .filter(is_active)
            .map(|info| info.name)
            .collect();
        pending.retain(|(index, name)| {
            let done = !active.contains(name);
            if done {
                block.set(*index, "✔", i18n::stopped());
            }
            !done
        });
        thread::sleep(Duration::from_millis(100));
    }
    client.shutdown()?;
    step("✔", "daemon", i18n::daemon_stopped());
    Ok(())
}

/// Affiche les filtres du `lazyshell.yml` (ceux d'une session si elle est donnée).
fn list_filters_of(session: Option<&str>, path: Option<PathBuf>) -> Result<()> {
    let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
    let config = config::Config::parse(&file)?;
    let filters: Vec<_> = match session {
        Some(name) => config.filters_for(name),
        None => config.filters.iter().collect(),
    };
    let mut out = std::io::stdout().lock();
    for filter in filters {
        if writeln!(out, "{}\t{}", filter.name, filter.describe()).is_err() {
            break;
        }
    }
    Ok(())
}

/// Écrit la sortie d'une session sur stdout : l'historique (ou ses `lines` dernières lignes),
/// puis, avec `follow`, la suite en direct jusqu'à la fin de l'exécution. Les `filters`
/// (noms du `lazyshell.yml`) ne laissent passer que les lignes qu'ils gardent, avant `lines`.
fn logs(
    name: &str,
    path: Option<PathBuf>,
    follow: bool,
    lines: Option<usize>,
    raw: bool,
    filters: &[String],
) -> Result<()> {
    let file = config::Config::resolve_file(&path.unwrap_or_else(|| ".".into()))?;
    let name = &config::Config::parse(&file)
        .map(|config| config.resolve_name(name).to_string())
        .unwrap_or_else(|_| name.to_string());
    let mut line_filter = match filters {
        [] => None,
        _ => {
            let config = config::Config::parse(&file)?;
            let mut chosen = Vec::new();
            for wanted in filters {
                match config.filters.iter().find(|f| &f.name == wanted) {
                    Some(filter) => chosen.push(filter.clone()),
                    None => {
                        let names: Vec<String> =
                            config.filters.iter().map(|f| f.name.clone()).collect();
                        bail!(i18n::unknown_filter(wanted, &names));
                    }
                }
            }
            Some(filter::LineFilter::new(chosen))
        }
    };
    let stream = Client::subscribe(&paths::socket_for(&file)?, name)?;
    let mut stripper = plain::Stripper::new();
    let mut out = std::io::stdout().lock();
    let mut first = true;
    // Le premier événement est l'historique ; les suivants sont le direct.
    loop {
        let event = stream.recv();
        let mut text = match event {
            Some(StreamEvent::Data(data)) => {
                let text = if raw { data } else { stripper.feed(&data) };
                match &mut line_filter {
                    Some(filter) => filter.feed(&text),
                    None => text,
                }
            }
            Some(StreamEvent::Skipped(bytes)) => {
                // Sur stderr, pour que stdout ne contienne que la sortie de la session. Une
                // séquence ANSI ou une ligne a pu être coupée : les filtres repartent de zéro.
                stripper = plain::Stripper::new();
                if let Some(filter) = &mut line_filter {
                    filter.reset();
                }
                let notice = i18n::output_skipped(&format_bytes(bytes));
                let _ = writeln!(std::io::stderr(), "\n[lazyshell] {notice}");
                continue;
            }
            Some(StreamEvent::End) | None => {
                // Fin du flux : la ligne incomplète retenue par le filtre est jugée à son tour.
                let rest = line_filter.as_mut().map(|f| f.finish()).unwrap_or_default();
                return write_out(&mut out, &rest);
            }
        };
        // Sans -f on s'arrête après l'historique : sa dernière ligne, même incomplète, compte.
        if !follow && let Some(filter) = &mut line_filter {
            text.extend(filter.finish());
        }
        let text = match (first, lines) {
            (true, Some(n)) => plain::last_lines(&text, n),
            _ => &text,
        };
        write_out(&mut out, text)?;
        first = false;
        if !follow {
            break;
        }
    }
    Ok(())
}

/// Écrit sur stdout. `lazyshell logs … | head` : le lecteur est parti, ce n'est pas une erreur.
fn write_out(out: &mut impl Write, text: &[u8]) -> Result<()> {
    match out.write_all(text).and_then(|()| out.flush()) {
        Err(err) if err.kind() != ErrorKind::BrokenPipe => Err(err.into()),
        _ => Ok(()),
    }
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
        State::Starting => format!(
            "{} ({})",
            i18n::starting(),
            crate::app::format_duration(info.uptime.as_secs())
        ),
        State::NotReady => i18n::not_ready().to_string(),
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
        State::Running
            | State::Starting
            | State::NotReady
            | State::Stopping
            | State::Restarting { .. }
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
                bail!(i18n::sessions_still_active(
                    &display_path(config),
                    KILL_WAIT.as_secs()
                ));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Sans `i18n::init`, tout est en anglais : un texte resté en français se voit à ses accents.
    #[test]
    fn help_is_fully_translated() {
        fn check(command: &mut clap::Command) {
            let name = command.get_name().to_string();
            assert!(command.get_about().is_some(), "{name} : sans description");
            for arg in command.get_arguments() {
                assert!(
                    arg.get_help().is_some(),
                    "{name} {} : sans aide",
                    arg.get_id()
                );
            }
            let help = command.render_long_help().to_string();
            assert!(help.is_ascii(), "{name} :\n{help}");
            command.get_subcommands_mut().for_each(check);
        }
        let mut command = cli_text::command::<Args>();
        command.clone().debug_assert();
        check(&mut command);
    }
}
