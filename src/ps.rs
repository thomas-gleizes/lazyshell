//! `lazyshell ps` : l'arbre des processus réellement en cours, une racine par daemon actif (ou
//! le seul daemon du projet donné). Sous chaque daemon, une ligne par session ; avec `-a`, aussi
//! tous leurs sous-processus.
//!
//! La liste vient du système et non de la config : le daemon n'est interrogé que pour le nom
//! et le CPU de ses sessions. Sans réponse (protocole d'une autre version), l'arbre reste complet.
//!
//! Trois temps : interroger les daemons, construire la vue à partir des processus, l'afficher en
//! texte ou en JSON.

use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use serde::Serialize;

use crate::app::format_duration;
use crate::client::Client;
use crate::config::Config;
use crate::daemon::{self, Process};
use crate::i18n::help;
use crate::{display_path, format_bytes, format_ports, i18n, paths};

#[derive(clap::Args)]
pub struct Options {
    #[arg(help = help::ps_path(), value_name = help::path_value())]
    path: Option<PathBuf>,
    #[arg(short, long, help = help::ps_all())]
    all: bool,
    #[arg(long, value_name = "PORT", value_parser = parse_port, help = help::ps_port())]
    port: Option<u16>,
    #[arg(short, long, help = help::ps_long())]
    long: bool,
    // La liste des valeurs est dans l'aide : celle de clap ne se traduit pas.
    #[arg(
        long,
        value_enum,
        value_name = help::criterion_value(),
        hide_possible_values = true,
        help = help::ps_sort()
    )]
    sort: Option<Sort>,
    #[arg(long, help = help::ps_no_trunc())]
    no_trunc: bool,
    #[arg(long, help = help::ps_json())]
    json: bool,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Sort {
    // CPU de la session.
    Cpu,
    // Mémoire de tous ses processus.
    Mem,
}

fn parse_port(text: &str) -> Result<u16, &'static str> {
    text.parse()
        .ok()
        .filter(|&port| port > 0)
        .ok_or_else(help::invalid_port)
}

/// Un daemon actif, et ce qu'il dit de lui.
struct Daemon {
    pid: u32,
    config: PathBuf,
    /// Sessions en cours annoncées, dans son ordre d'affichage ; `None` s'il ne répond pas
    /// (protocole d'une autre version).
    announced: Option<Vec<Announced>>,
}

struct Announced {
    pid: u32,
    name: String,
    group: String,
    uptime: Duration,
    cpu_percent: Option<f32>,
}

/// Ce qu'on lit des processus, une fois les daemons interrogés.
struct System<'a> {
    processes: &'a [Process],
    command: &'a dyn Fn(u32) -> Vec<String>,
    /// Ports en écoute ouverts par l'un de ces processus.
    ports: &'a dyn Fn(&[u32]) -> Vec<u16>,
}

/// Les trois vues sont aussi le format de `--json` : renommer un champ casse les scripts.
#[derive(Serialize)]
struct DaemonView {
    pid: u32,
    folder: PathBuf,
    sessions: Vec<SessionView>,
}

#[derive(Serialize)]
struct SessionView {
    name: Option<String>,
    group: Option<String>,
    uptime_secs: Option<u64>,
    cpu_percent: Option<f32>,
    /// Cumul de tous les processus de la session, comme `ports`.
    memory_bytes: u64,
    ports: Vec<u16>,
    /// Le processus racine de la session.
    process: ProcessView,
}

/// Un processus, avec sa seule consommation.
#[derive(Serialize)]
struct ProcessView {
    pid: u32,
    memory_bytes: u64,
    ports: Vec<u16>,
    command: Vec<String>,
    /// `None` quand les sous-processus ne sont pas demandés.
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<Vec<ProcessView>>,
}

/// Une ligne de processus, avant mise en colonnes.
struct Row {
    /// Branche de l'arbre, nom de session éventuel et PID.
    label: String,
    group: String,
    uptime: String,
    cpu: String,
    memory: String,
    ports: String,
    command: String,
}

enum Line {
    Daemon(String),
    Process(Row),
}

pub fn print(options: Options) -> Result<()> {
    let wanted = match &options.path {
        Some(path) => Some(paths::socket_for(&Config::resolve_file(path)?)?),
        None => None,
    };
    // Les daemons sont interrogés avant le relevé : les PID qu'ils annoncent y figureront.
    let mut found = Vec::new();
    for (config, socket) in paths::known_daemons()? {
        if wanted.as_ref().is_some_and(|wanted| *wanted != socket) {
            continue;
        }
        let Some(pid) = daemon_pid(&socket) else {
            continue;
        };
        let announced = Client::connect(&socket)
            .and_then(|mut client| client.list())
            .ok()
            .map(|infos| {
                infos
                    .into_iter()
                    .filter_map(|info| {
                        Some(Announced {
                            pid: info.pid?,
                            name: info.name,
                            group: info.group,
                            uptime: info.uptime,
                            cpu_percent: info.usage.map(|usage| usage.cpu_percent),
                        })
                    })
                    .collect()
            });
        found.push(Daemon {
            pid,
            config,
            announced,
        });
    }

    // Le daemon demandé ne tourne pas : même erreur que `status`.
    if let Some(socket) = &wanted
        && found.is_empty()
    {
        Client::connect(socket)?;
    }

    let processes = daemon::processes();
    let system = System {
        processes: &processes,
        command: &daemon::command_line,
        ports: &daemon::listening_ports,
    };
    let mut views = collect(&found, &system, options.all);
    if let Some(port) = options.port {
        keep_port(&mut views, port);
    }
    if let Some(by) = options.sort {
        sort_sessions(&mut views, by);
    }
    // Comme `lsof`, un port que personne n'écoute est un échec ; en JSON, après la liste vide.
    let unused_port = options.port.filter(|_| views.is_empty());

    let mut out = std::io::stdout().lock();
    // Seul un terminal limite la largeur : un script reçoit les commandes entières.
    let width = if options.no_trunc || !out.is_terminal() {
        None
    } else {
        crossterm::terminal::size()
            .ok()
            .map(|(columns, _)| usize::from(columns))
            .filter(|&columns| columns > 0)
    };
    let lines = if options.json {
        vec![serde_json::to_string_pretty(&views)?]
    } else if unused_port.is_some() {
        Vec::new()
    } else if views.is_empty() {
        vec![i18n::no_active_daemon().to_string()]
    } else {
        render(&views, options.long, width)
    };
    for line in lines {
        // `lazyshell ps | head` : le lecteur est parti, ce n'est pas une erreur.
        if writeln!(out, "{line}").is_err() {
            break;
        }
    }
    if let Some(port) = unused_port {
        bail!("{}", i18n::no_session_on_port(port));
    }
    Ok(())
}

/// PID du daemon de cette socket, noté dans son verrou. Les fichiers d'un daemon tué restent :
/// on vérifie que la socket répond et que ce PID désigne toujours un daemon. Prendre le verrou
/// pour le savoir ferait échouer un daemon qui démarre au même instant.
pub fn daemon_pid(socket: &Path) -> Option<u32> {
    UnixStream::connect(socket).ok()?;
    let pid = std::fs::read_to_string(paths::lock_for(socket))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    is_daemon(&daemon::command_line(pid)).then_some(pid)
}

fn is_daemon(args: &[String]) -> bool {
    let [program, subcommand, ..] = args else {
        return false;
    };
    let name = Path::new(program).file_name();
    let own = std::env::current_exe().ok();
    subcommand == "daemon"
        && name.is_some_and(|name| {
            name == "lazyshell" || own.as_deref().and_then(Path::file_name) == Some(name)
        })
}

/// La vue de chaque daemon ; avec `all`, les sous-processus de ses sessions y figurent.
fn collect(daemons: &[Daemon], system: &System, all: bool) -> Vec<DaemonView> {
    daemons
        .iter()
        .map(|daemon| DaemonView {
            pid: daemon.pid,
            folder: daemon
                .config
                .parent()
                .unwrap_or(&daemon.config)
                .to_path_buf(),
            sessions: session_roots(daemon, system.processes)
                .into_iter()
                .filter_map(|root| system.session(daemon, root, all))
                .collect(),
        })
        .collect()
}

/// Ne garde que les sessions qui écoutent sur `port`, et les daemons qui en ont.
fn keep_port(daemons: &mut Vec<DaemonView>, port: u16) {
    for daemon in daemons.iter_mut() {
        daemon
            .sessions
            .retain(|session| session.ports.contains(&port));
    }
    daemons.retain(|daemon| !daemon.sessions.is_empty());
}

/// Ordre décroissant, à égalité dans l'ordre du daemon ; un CPU inconnu passe en dernier.
fn sort_sessions(daemons: &mut [DaemonView], by: Sort) {
    for daemon in daemons {
        daemon.sessions.sort_by(|a, b| match by {
            Sort::Cpu => {
                let cpu = |s: &SessionView| s.cpu_percent.unwrap_or(-1.0);
                cpu(b).total_cmp(&cpu(a))
            }
            Sort::Mem => b.memory_bytes.cmp(&a.memory_bytes),
        });
    }
}

/// Les processus racines des sessions : ceux qu'annonce le daemon, dans son ordre. S'il ne
/// répond pas, ses enfants directs qui mènent leur propre session système, ce qui laisse les
/// sondes `ready` (simples chefs de groupe) de côté.
fn session_roots(daemon: &Daemon, processes: &[Process]) -> Vec<u32> {
    let mut children = processes.iter().filter(|p| p.ppid == daemon.pid);
    match &daemon.announced {
        Some(announced) => {
            let children: HashSet<u32> = children.map(|p| p.pid).collect();
            announced
                .iter()
                .map(|s| s.pid)
                .filter(|pid| children.contains(pid))
                .collect()
        }
        None => {
            let mut roots: Vec<u32> = children
                .by_ref()
                .filter(|p| p.sid == p.pid)
                .map(|p| p.pid)
                .collect();
            roots.sort_unstable();
            roots
        }
    }
}

impl System<'_> {
    fn session(&self, daemon: &Daemon, root: u32, all: bool) -> Option<SessionView> {
        let process = self.processes.iter().find(|p| p.pid == root)?;
        let members = self.members(root);
        let (mut pids, mut memory_bytes) = (Vec::new(), 0);
        for member in self.processes {
            if members.contains(&member.pid) {
                pids.push(member.pid);
                memory_bytes += member.memory_bytes;
            }
        }
        let children = all.then(|| self.children(root, &members));
        let announced = daemon.announced.iter().flatten().find(|s| s.pid == root);
        Some(SessionView {
            name: announced.map(|s| s.name.clone()),
            group: announced.map(|s| s.group.clone()),
            uptime_secs: announced.map(|s| s.uptime.as_secs()),
            cpu_percent: announced.and_then(|s| s.cpu_percent),
            memory_bytes,
            ports: (self.ports)(&pids),
            process: self.process(process, children.as_ref()),
        })
    }

    /// Les processus d'une session : sa racine et ses descendants, plus ceux restés dans sa
    /// session système après la mort de leur parent.
    fn members(&self, root: u32) -> HashSet<u32> {
        let mut members: HashSet<u32> = self
            .processes
            .iter()
            .filter(|p| p.sid == root)
            .map(|p| p.pid)
            .collect();
        members.insert(root);
        // Un descendant qui a fait `setsid` a quitté la session système, pas l'arbre.
        loop {
            let more: Vec<u32> = self
                .processes
                .iter()
                .filter(|p| members.contains(&p.ppid) && !members.contains(&p.pid))
                .map(|p| p.pid)
                .collect();
            if more.is_empty() {
                break;
            }
            members.extend(more);
        }
        members
    }

    /// Les membres d'une session rangés sous leur parent, par PID croissant.
    fn children(&self, root: u32, members: &HashSet<u32>) -> HashMap<u32, Vec<&Process>> {
        let mut children: HashMap<u32, Vec<&Process>> = HashMap::new();
        for process in self.processes {
            if process.pid != root && members.contains(&process.pid) {
                // Un orphelin est rattaché directement à la session.
                let parent = if members.contains(&process.ppid) {
                    process.ppid
                } else {
                    root
                };
                children.entry(parent).or_default().push(process);
            }
        }
        for processes in children.values_mut() {
            processes.sort_unstable_by_key(|p| p.pid);
        }
        children
    }

    /// Un processus et, si `children` est donné, ses descendants.
    fn process(
        &self,
        process: &Process,
        children: Option<&HashMap<u32, Vec<&Process>>>,
    ) -> ProcessView {
        ProcessView {
            pid: process.pid,
            memory_bytes: process.memory_bytes,
            ports: (self.ports)(&[process.pid]),
            command: (self.command)(process.pid),
            children: children.map(|map| {
                map.get(&process.pid)
                    .into_iter()
                    .flatten()
                    .map(|child| self.process(child, children))
                    .collect()
            }),
        }
    }
}

/// Les lignes à afficher : l'en-tête, puis chaque daemon suivi de ses sessions. `long` ajoute
/// leur groupe et leur durée ; `width`, la largeur du terminal, borne les commandes.
fn render(daemons: &[DaemonView], long: bool, width: Option<usize>) -> Vec<String> {
    let mut lines = Vec::new();
    for daemon in daemons {
        let folder = printable(&display_path(&daemon.folder));
        let mut root = format!("daemon {}  {folder}", daemon.pid);
        if daemon.sessions.is_empty() {
            root = format!("{root}  ({})", i18n::no_process());
        }
        lines.push(Line::Daemon(root));
        for (index, session) in daemon.sessions.iter().enumerate() {
            session_lines(session, index + 1 == daemon.sessions.len(), &mut lines);
        }
    }
    columns(lines, long, width)
}

fn session_lines(session: &SessionView, last: bool, lines: &mut Vec<Line>) {
    let process = &session.process;
    let name = session
        .name
        .as_ref()
        .map_or(String::new(), |name| format!("{} ", printable(name)));
    // Une ligne seule cumule la mémoire et les ports de toute la session, que son processus
    // racine (souvent un shell) ne refléterait pas.
    let (memory, ports) = match process.children {
        Some(_) => (process.memory_bytes, &process.ports),
        None => (session.memory_bytes, &session.ports),
    };
    let mut row = row(process, "", last, &name, memory, ports);
    // Un daemon qui ne répond pas ne dit ni le groupe ni la durée.
    let unknown = || "-".to_string();
    row.group = session.group.as_deref().map_or_else(unknown, printable);
    row.uptime = session.uptime_secs.map_or_else(unknown, format_duration);
    row.cpu = session
        .cpu_percent
        .map_or(String::new(), |cpu| format!("{cpu:.1}%"));
    lines.push(Line::Process(row));
    child_lines(process, if last { "   " } else { "│  " }, lines);
}

fn child_lines(parent: &ProcessView, indent: &str, lines: &mut Vec<Line>) {
    let children = parent.children.as_deref().unwrap_or_default();
    for (index, child) in children.iter().enumerate() {
        let last = index + 1 == children.len();
        let row = row(child, indent, last, "", child.memory_bytes, &child.ports);
        lines.push(Line::Process(row));
        let indent = format!("{indent}{}", if last { "   " } else { "│  " });
        child_lines(child, &indent, lines);
    }
}

fn row(
    process: &ProcessView,
    indent: &str,
    last: bool,
    name: &str,
    memory: u64,
    ports: &[u16],
) -> Row {
    let branch = if last { "└─" } else { "├─" };
    Row {
        label: format!("{indent}{branch} {name}{}", process.pid),
        group: String::new(),
        uptime: String::new(),
        cpu: String::new(),
        memory: format_bytes(memory),
        ports: format_ports(ports),
        command: printable(&process.command.join(" ")),
    }
}

/// Un argument peut contenir des retours à la ligne ou des séquences d'échappement : ils
/// casseraient l'arbre, ou piloteraient le terminal.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `text` en au plus `max` caractères, terminé par `…` s'il a fallu le couper.
fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    text.chars().take(max - 1).chain(['…']).collect()
}

/// Aligne les colonnes des processus ; les lignes de daemon restent libres.
fn columns(lines: Vec<Line>, long: bool, max_width: Option<usize>) -> Vec<String> {
    let header = Row {
        label: i18n::ps_process_column().to_string(),
        group: i18n::ps_group_column().to_string(),
        uptime: i18n::ps_uptime_column().to_string(),
        cpu: "CPU".to_string(),
        memory: i18n::ps_memory_column().to_string(),
        ports: "PORTS".to_string(),
        command: i18n::ps_command_column().to_string(),
    };
    let rows = || {
        lines.iter().filter_map(|line| match line {
            Line::Process(row) => Some(row),
            Line::Daemon(_) => None,
        })
    };
    let width = |field: fn(&Row) -> &str| {
        let cells = rows().chain([&header]);
        cells
            .map(|row| field(row).chars().count())
            .max()
            .unwrap_or(0)
    };
    let label = width(|row| &row.label);
    let group = width(|row| &row.group);
    let uptime = width(|row| &row.uptime);
    let ports = width(|row| &row.ports);
    let format = |row: &Row| {
        let mut text = format!("{:<label$}", row.label);
        if long {
            text += &format!(" {:<group$}  {:>uptime$}", row.group, row.uptime);
        }
        text += &format!(" {:>6} {:>9}  {:<ports$}  ", row.cpu, row.memory, row.ports);
        // Seule la commande est coupée : les autres colonnes restent entières.
        match max_width {
            Some(max) => {
                let room = max.saturating_sub(text.chars().count());
                text + &truncate(&row.command, room)
            }
            None => text + &row.command,
        }
    };

    let mut out = Vec::with_capacity(lines.len() + 1);
    // Sans aucun processus, il n'y a pas de colonnes à nommer.
    if rows().next().is_some() {
        out.push(format(&header));
    }
    for line in &lines {
        out.push(match line {
            Line::Daemon(text) => text.clone(),
            Line::Process(row) => format(row),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, ppid: u32, sid: u32) -> Process {
        Process {
            pid,
            ppid,
            sid,
            memory_bytes: 1024,
        }
    }

    /// Un daemon qui répond et annonce ces sessions.
    fn daemon(sessions: &[(u32, &str)]) -> Daemon {
        let announced = sessions
            .iter()
            .map(|&(pid, name)| Announced {
                pid,
                name: name.to_string(),
                group: "back".to_string(),
                uptime: Duration::from_secs(75),
                cpu_percent: Some(1.5),
            })
            .collect();
        Daemon {
            pid: 100,
            config: PathBuf::from("/srv/demo/lazyshell.yml"),
            announced: Some(announced),
        }
    }

    /// Un daemon d'une autre version, qu'on ne peut pas interroger.
    fn silent_daemon() -> Daemon {
        Daemon {
            announced: None,
            ..daemon(&[])
        }
    }

    /// La vue de ce daemon, la commande de chaque processus étant `cmd<pid>`.
    fn view(
        daemon: Daemon,
        processes: &[Process],
        all: bool,
        ports: impl Fn(&[u32]) -> Vec<u16>,
    ) -> Vec<DaemonView> {
        let system = System {
            processes,
            command: &|pid| vec![format!("cmd{pid}")],
            ports: &ports,
        };
        collect(&[daemon], &system, all)
    }

    /// Les lignes de l'arbre complet sans les colonnes de mesure : branche, nom, PID et commande.
    fn tree(daemon: Daemon, processes: &[Process]) -> Vec<String> {
        let lines = render(&view(daemon, processes, true, |_| Vec::new()), false, None);
        lines
            .iter()
            .skip(usize::from(lines[0].starts_with("PROCESS")))
            .map(|line| match line.split_once("1.0 KiB") {
                Some((left, right)) => {
                    let label = left.trim_end().trim_end_matches("1.5%").trim_end();
                    let command = right.trim_start().trim_start_matches('-').trim_start();
                    format!("{label} {command}")
                }
                None => line.clone(),
            })
            .collect()
    }

    #[test]
    fn nests_the_descendants_under_their_session() {
        let processes = [
            process(100, 1, 100),
            process(235, 100, 235),
            process(238, 100, 238),
            process(241, 235, 235),
            process(242, 235, 235),
            process(243, 242, 235),
        ];
        assert_eq!(
            tree(daemon(&[(235, "api"), (238, "web")]), &processes),
            [
                "daemon 100  /srv/demo",
                "├─ api 235 cmd235",
                "│  ├─ 241 cmd241",
                "│  └─ 242 cmd242",
                "│     └─ 243 cmd243",
                "└─ web 238 cmd238",
            ]
        );
    }

    #[test]
    fn shows_one_line_per_session_with_its_totals() {
        let processes = [
            process(100, 1, 100),
            process(235, 100, 235),
            process(238, 100, 238),
            process(241, 235, 235),
            // Orphelin et descendant parti ailleurs : comptés avec leur session.
            process(242, 1, 235),
            process(243, 241, 243),
        ];
        let sessions = daemon(&[(235, "api"), (238, "web")]);
        // Le port est ouvert par un sous-processus.
        let views = view(sessions, &processes, false, |measured| {
            if measured.contains(&241) {
                vec![3000]
            } else {
                Vec::new()
            }
        });
        let lines = render(&views, false, None);
        assert_eq!(
            lines,
            [
                "PROCESS       CPU    MEMORY  PORTS  COMMAND",
                "daemon 100  /srv/demo",
                "├─ api 235   1.5%   4.0 KiB  3000   cmd235",
                "└─ web 238   1.5%   1.0 KiB  -      cmd238",
            ]
        );
    }

    #[test]
    fn keeps_only_the_sessions_listening_on_the_port() {
        let processes = [
            process(200, 100, 200),
            process(201, 200, 200),
            process(210, 100, 210),
        ];
        // Le port est ouvert par un sous-processus de `api`.
        let listening = |pids: &[u32]| {
            if pids.contains(&201) {
                vec![3000]
            } else {
                Vec::new()
            }
        };
        let sessions = daemon(&[(200, "api"), (210, "web")]);
        let mut views = view(sessions, &processes, false, listening);
        keep_port(&mut views, 3000);
        assert_eq!(
            render(&views, false, None)[1..],
            [
                "daemon 100  /srv/demo",
                "└─ api 200   1.5%   2.0 KiB  3000   cmd200"
            ]
        );
        keep_port(&mut views, 4000);
        assert!(views.is_empty());
    }

    #[test]
    fn sorts_the_sessions_from_the_greediest() {
        let processes = [
            process(200, 100, 200),
            process(210, 100, 210),
            process(220, 100, 220),
            process(221, 220, 220),
        ];
        let sessions = daemon(&[(200, "a"), (210, "b"), (220, "c")]);
        let mut views = view(sessions, &processes, false, |_| Vec::new());
        views[0].sessions[0].cpu_percent = None;
        views[0].sessions[2].cpu_percent = Some(0.5);
        let names = |views: &[DaemonView]| -> Vec<String> {
            views[0]
                .sessions
                .iter()
                .filter_map(|s| s.name.clone())
                .collect()
        };
        sort_sessions(&mut views, Sort::Cpu);
        assert_eq!(names(&views), ["b", "c", "a"]);
        // `c` a deux processus ; `b` et `a`, à égalité, gardent leur ordre.
        sort_sessions(&mut views, Sort::Mem);
        assert_eq!(names(&views), ["c", "b", "a"]);
    }

    #[test]
    fn long_adds_the_group_and_the_uptime_of_the_sessions() {
        let processes = [process(200, 100, 200), process(201, 200, 200)];
        let views = view(daemon(&[(200, "api")]), &processes, true, |_| Vec::new());
        assert_eq!(
            render(&views, true, None),
            [
                "PROCESS    GROUP  UPTIME    CPU    MEMORY  PORTS  COMMAND",
                "daemon 100  /srv/demo",
                "└─ api 200 back    1m15s   1.5%   1.0 KiB  -      cmd200",
                "   └─ 201                         1.0 KiB  -      cmd201",
            ]
        );
        let silent = view(silent_daemon(), &processes, false, |_| Vec::new());
        assert_eq!(
            render(&silent, true, None)[2],
            "└─ 200  -           -          2.0 KiB  -      cmd200"
        );
    }

    #[test]
    fn truncates_the_commands_to_the_terminal_width() {
        let system = System {
            processes: &[process(200, 100, 200)],
            command: &|_| vec!["serveur".to_string(), "--très-long".to_string()],
            ports: &|_| Vec::new(),
        };
        let views = collect(&[daemon(&[(200, "api")])], &system, false);
        let command = |width| {
            let lines = render(&views, false, width);
            lines[2].split_once(" -      ").unwrap().1.to_string()
        };
        // Les colonnes qui précèdent la commande occupent 36 caractères.
        assert_eq!(command(None), "serveur --très-long");
        assert_eq!(command(Some(57)), "serveur --très-long");
        assert_eq!(command(Some(48)), "serveur --t…");
        // Terminal trop étroit : la commande disparaît, le reste tient.
        assert_eq!(command(Some(10)), "");
    }

    #[test]
    fn json_keeps_the_same_fields_with_or_without_sub_processes() {
        let processes = [process(200, 100, 200), process(201, 200, 200)];
        let json = |all| {
            let views = view(daemon(&[(200, "api")]), &processes, all, |pids| {
                if pids.contains(&201) {
                    vec![3000]
                } else {
                    Vec::new()
                }
            });
            serde_json::to_value(&views).unwrap()
        };
        let mut expected = serde_json::json!([{
            "pid": 100,
            "folder": "/srv/demo",
            "sessions": [{
                "name": "api",
                "group": "back",
                "uptime_secs": 75,
                "cpu_percent": 1.5,
                "memory_bytes": 2048,
                "ports": [3000],
                "process": {
                    "pid": 200,
                    "memory_bytes": 1024,
                    "ports": [],
                    "command": ["cmd200"],
                },
            }],
        }]);
        assert_eq!(json(false), expected);
        expected[0]["sessions"][0]["process"]["children"] = serde_json::json!([{
            "pid": 201,
            "memory_bytes": 1024,
            "ports": [3000],
            "command": ["cmd201"],
            "children": [],
        }]);
        assert_eq!(json(true), expected);

        let silent = view(silent_daemon(), &processes, false, |_| Vec::new());
        let session = &serde_json::to_value(&silent).unwrap()[0]["sessions"][0];
        for key in ["name", "group", "uptime_secs", "cpu_percent"] {
            assert!(session.get(key).unwrap().is_null(), "{key}");
        }
    }

    #[test]
    fn keeps_orphans_and_detached_children_hides_the_rest() {
        let processes = [
            process(100, 1, 100),
            process(200, 100, 200),
            // Orphelin resté dans la session système.
            process(201, 1, 200),
            // Descendant parti dans sa propre session système.
            process(202, 200, 202),
            process(203, 202, 202),
            // Sonde `ready` (et son enfant) : enfant du daemon sans mener de session.
            process(300, 100, 100),
            process(301, 300, 100),
            // Processus étranger.
            process(400, 1, 400),
        ];
        assert_eq!(
            tree(daemon(&[(200, "api")]), &processes),
            [
                "daemon 100  /srv/demo",
                "└─ api 200 cmd200",
                "   ├─ 201 cmd201",
                "   └─ 202 cmd202",
                "      └─ 203 cmd203",
            ]
        );
    }

    #[test]
    fn lists_the_announced_sessions_in_the_daemon_order() {
        let processes = [
            process(210, 100, 210),
            process(220, 100, 220),
            // Chef de session non annoncé (sonde vue comme telle sur certains systèmes).
            process(230, 100, 230),
        ];
        // La session 240 s'est terminée avant le relevé.
        assert_eq!(
            tree(
                daemon(&[(220, "db"), (240, "gone"), (210, "api")]),
                &processes
            ),
            [
                "daemon 100  /srv/demo",
                "├─ db 220 cmd220",
                "└─ api 210 cmd210"
            ]
        );
    }

    #[test]
    fn finds_the_sessions_of_a_silent_daemon() {
        let processes = [
            process(220, 100, 220),
            process(210, 100, 210),
            // Sonde `ready` : enfant du daemon sans mener de session.
            process(300, 100, 100),
        ];
        assert_eq!(
            tree(silent_daemon(), &processes),
            ["daemon 100  /srv/demo", "├─ 210 cmd210", "└─ 220 cmd220"]
        );
    }

    #[test]
    fn says_when_a_daemon_runs_nothing() {
        assert_eq!(
            tree(daemon(&[]), &[process(100, 1, 100)]),
            ["daemon 100  /srv/demo  (no process)"]
        );
    }

    #[test]
    fn aligns_columns_and_neutralizes_control_characters() {
        let processes = [process(200, 100, 200), process(201, 200, 200)];
        let system = System {
            processes: &processes,
            command: &|_| vec!["a\nb\x1b[2J".to_string()],
            ports: &|pids| {
                if pids == [201] {
                    vec![3000]
                } else {
                    Vec::new()
                }
            },
        };
        let lines = render(
            &collect(&[daemon(&[(200, "api")])], &system, true),
            false,
            None,
        );
        assert_eq!(
            lines,
            [
                "PROCESS       CPU    MEMORY  PORTS  COMMAND",
                "daemon 100  /srv/demo",
                "└─ api 200   1.5%   1.0 KiB  -      a b [2J",
                "   └─ 201           1.0 KiB  3000   a b [2J",
            ]
        );
    }

    #[test]
    fn recognizes_a_daemon_command_line() {
        let args = |line: &str| -> Vec<String> { line.split(' ').map(String::from).collect() };
        assert!(is_daemon(&args(
            "/usr/bin/lazyshell daemon /p/lazyshell.yml"
        )));
        assert!(is_daemon(&args("lazyshell daemon")));
        assert!(!is_daemon(&args("/usr/bin/lazyshell ps")));
        assert!(!is_daemon(&args("/usr/bin/vim daemon")));
        assert!(!is_daemon(&[]));
    }
}
