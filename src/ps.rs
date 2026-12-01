//! `lazyshell ps` : l'arbre des processus réellement en cours, une racine par daemon actif.
//! Sous chaque daemon, une ligne par session ; avec `-a`, aussi tous leurs sous-processus.
//!
//! La liste vient du système et non de la config : le daemon n'est interrogé que pour le nom
//! et le CPU de ses sessions. Sans réponse (protocole d'une autre version), l'arbre reste complet.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::Path;

use anyhow::Result;

use crate::client::Client;
use crate::daemon::{self, Process};
use crate::{display_path, format_bytes, format_ports, i18n, paths};

struct Daemon {
    pid: u32,
    folder: String,
    /// Sessions en cours annoncées par le daemon, dans son ordre d'affichage ; `None` s'il ne
    /// répond pas (protocole d'une autre version).
    sessions: Option<Vec<Session>>,
}

struct Session {
    pid: u32,
    name: String,
    cpu_percent: Option<f32>,
}

/// Ce qu'on ne lit que pour les lignes affichées.
struct Details {
    command: String,
    ports: Vec<u16>,
}

/// Une ligne de processus, avant mise en colonnes.
struct Row {
    /// Branche de l'arbre, nom de session éventuel et PID.
    label: String,
    cpu: String,
    memory: String,
    ports: String,
    command: String,
}

enum Line {
    Daemon(String),
    Process(Row),
}

/// `all` : affiche aussi les sous-processus de chaque session.
pub fn print(all: bool) -> Result<()> {
    // Les daemons sont interrogés avant le relevé : les PID qu'ils annoncent y figureront.
    let mut found = Vec::new();
    for (config, socket) in paths::known_daemons()? {
        let Some(pid) = daemon_pid(&socket) else {
            continue;
        };
        let sessions = Client::connect(&socket)
            .and_then(|mut client| client.list())
            .ok()
            .map(|infos| {
                infos
                    .into_iter()
                    .filter_map(|info| {
                        Some(Session {
                            pid: info.pid?,
                            name: info.name,
                            cpu_percent: info.usage.map(|usage| usage.cpu_percent),
                        })
                    })
                    .collect()
            });
        let folder = display_path(config.parent().unwrap_or(&config));
        found.push(Daemon {
            pid,
            folder,
            sessions,
        });
    }

    let mut out = std::io::stdout().lock();
    let lines = if found.is_empty() {
        vec![i18n::no_active_daemon().to_string()]
    } else {
        render(&found, &daemon::processes(), all, |pid, measured| Details {
            command: daemon::command_line(pid).join(" "),
            ports: daemon::listening_ports(measured),
        })
    };
    for line in lines {
        // `lazyshell ps | head` : le lecteur est parti, ce n'est pas une erreur.
        if writeln!(out, "{line}").is_err() {
            break;
        }
    }
    Ok(())
}

/// PID du daemon de cette socket, noté dans son verrou. Les fichiers d'un daemon tué restent :
/// on vérifie que la socket répond et que ce PID désigne toujours un daemon. Prendre le verrou
/// pour le savoir ferait échouer un daemon qui démarre au même instant.
fn daemon_pid(socket: &Path) -> Option<u32> {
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

/// Les lignes à afficher : l'en-tête, puis chaque daemon suivi de ses sessions. `details` reçoit
/// le PID de la ligne et ceux dont elle montre les ports.
fn render(
    daemons: &[Daemon],
    processes: &[Process],
    all: bool,
    details: impl Fn(u32, &[u32]) -> Details,
) -> Vec<String> {
    let mut lines = Vec::new();
    for daemon in daemons {
        let sessions = session_roots(daemon, processes);
        let mut root = format!("daemon {}  {}", daemon.pid, printable(&daemon.folder));
        if sessions.is_empty() {
            root = format!("{root}  ({})", i18n::no_process());
        }
        lines.push(Line::Daemon(root));
        let tree = Tree {
            daemon,
            processes,
            all,
            details: &details,
        };
        for (index, &pid) in sessions.iter().enumerate() {
            tree.session(pid, index + 1 == sessions.len(), &mut lines);
        }
    }
    columns(lines)
}

/// Les processus racines des sessions : ceux qu'annonce le daemon, dans son ordre. S'il ne
/// répond pas, ses enfants directs qui mènent leur propre session système, ce qui laisse les
/// sondes `ready` (simples chefs de groupe) de côté.
fn session_roots(daemon: &Daemon, processes: &[Process]) -> Vec<u32> {
    let mut children = processes.iter().filter(|p| p.ppid == daemon.pid);
    match &daemon.sessions {
        Some(sessions) => {
            let children: HashSet<u32> = children.map(|p| p.pid).collect();
            sessions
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

struct Tree<'a, F> {
    daemon: &'a Daemon,
    processes: &'a [Process],
    all: bool,
    details: &'a F,
}

impl<F: Fn(u32, &[u32]) -> Details> Tree<'_, F> {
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

    fn session(&self, root: u32, last: bool, lines: &mut Vec<Line>) {
        let members = self.members(root);
        if !self.all {
            // Une seule ligne : elle cumule la mémoire et les ports de toute la session, que le
            // seul processus racine (souvent un shell) ne refléterait pas.
            let (mut pids, mut memory) = (Vec::new(), 0);
            for process in self.processes {
                if members.contains(&process.pid) {
                    pids.push(process.pid);
                    memory += process.memory_bytes;
                }
            }
            if let Some(process) = self.find(root) {
                lines.push(self.line(process, "", last, memory, &pids));
            }
            return;
        }

        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for process in self.processes {
            if process.pid != root && members.contains(&process.pid) {
                // Un orphelin est rattaché directement à la session.
                let parent = if members.contains(&process.ppid) {
                    process.ppid
                } else {
                    root
                };
                children.entry(parent).or_default().push(process.pid);
            }
        }
        for pids in children.values_mut() {
            pids.sort_unstable();
        }
        self.node(root, "", last, &children, lines);
    }

    /// Un processus et, sous lui, ses enfants.
    fn node(
        &self,
        pid: u32,
        indent: &str,
        last: bool,
        children: &HashMap<u32, Vec<u32>>,
        lines: &mut Vec<Line>,
    ) {
        let Some(process) = self.find(pid) else {
            return;
        };
        lines.push(self.line(process, indent, last, process.memory_bytes, &[pid]));

        let indent = format!("{indent}{}", if last { "   " } else { "│  " });
        let next = children.get(&pid).map_or(&[][..], Vec::as_slice);
        for (index, &child) in next.iter().enumerate() {
            self.node(child, &indent, index + 1 == next.len(), children, lines);
        }
    }

    fn find(&self, pid: u32) -> Option<&Process> {
        self.processes.iter().find(|p| p.pid == pid)
    }

    /// La ligne d'un processus, avec la mémoire donnée et les ports de `measured`.
    fn line(
        &self,
        process: &Process,
        indent: &str,
        last: bool,
        memory: u64,
        measured: &[u32],
    ) -> Line {
        let pid = process.pid;
        let branch = if last { "└─" } else { "├─" };
        // Seule la racine d'une session porte son nom et son CPU.
        let session = self
            .daemon
            .sessions
            .iter()
            .flatten()
            .find(|s| s.pid == pid && process.ppid == self.daemon.pid);
        let name = session.map_or(String::new(), |s| format!("{} ", printable(&s.name)));
        let details = (self.details)(pid, measured);
        Line::Process(Row {
            label: format!("{indent}{branch} {name}{pid}"),
            cpu: session
                .and_then(|s| s.cpu_percent)
                .map_or(String::new(), |cpu| format!("{cpu:.1}%")),
            memory: format_bytes(memory),
            ports: format_ports(&details.ports),
            command: printable(&details.command),
        })
    }
}

/// Un argument peut contenir des retours à la ligne ou des séquences d'échappement : ils
/// casseraient l'arbre, ou piloteraient le terminal.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Aligne les colonnes des processus ; les lignes de daemon restent libres.
fn columns(lines: Vec<Line>) -> Vec<String> {
    let rows = || {
        lines.iter().filter_map(|line| match line {
            Line::Process(row) => Some(row),
            Line::Daemon(_) => None,
        })
    };
    let width = |field: fn(&Row) -> &str| rows().map(|row| field(row).chars().count()).max();
    let label = width(|row| &row.label);
    let ports = width(|row| &row.ports).unwrap_or(0).max("PORTS".len());

    let mut out = Vec::with_capacity(lines.len() + 1);
    // Sans aucun processus, il n'y a pas de colonnes à nommer.
    let label = label.map(|width| width.max(i18n::ps_process_column().chars().count()));
    if let Some(label) = label {
        out.push(i18n::ps_header(label, ports));
    }
    let label = label.unwrap_or(0);
    for line in &lines {
        out.push(match line {
            Line::Daemon(text) => text.clone(),
            Line::Process(row) => format!(
                "{:<label$} {:>6} {:>9}  {:<ports$}  {}",
                row.label, row.cpu, row.memory, row.ports, row.command
            ),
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
        let sessions = sessions
            .iter()
            .map(|&(pid, name)| Session {
                pid,
                name: name.to_string(),
                cpu_percent: Some(1.5),
            })
            .collect();
        Daemon {
            pid: 100,
            folder: "~/demo".to_string(),
            sessions: Some(sessions),
        }
    }

    /// Un daemon d'une autre version, qu'on ne peut pas interroger.
    fn silent_daemon() -> Daemon {
        Daemon {
            sessions: None,
            ..daemon(&[])
        }
    }

    /// Les lignes de l'arbre complet sans les colonnes de mesure : branche, nom, PID et commande.
    fn tree(daemon: Daemon, processes: &[Process]) -> Vec<String> {
        let lines = render(&[daemon], processes, true, |pid, _| Details {
            command: format!("cmd{pid}"),
            ports: Vec::new(),
        });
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
                "daemon 100  ~/demo",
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
        let lines = render(&[sessions], &processes, false, |pid, measured| Details {
            command: format!("cmd{pid}"),
            // Le port est ouvert par un sous-processus.
            ports: if measured.contains(&241) {
                vec![3000]
            } else {
                Vec::new()
            },
        });
        assert_eq!(
            lines,
            [
                "PROCESS       CPU    MEMORY  PORTS  COMMAND",
                "daemon 100  ~/demo",
                "├─ api 235   1.5%   4.0 KiB  3000   cmd235",
                "└─ web 238   1.5%   1.0 KiB  -      cmd238",
            ]
        );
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
                "daemon 100  ~/demo",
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
                "daemon 100  ~/demo",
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
            ["daemon 100  ~/demo", "├─ 210 cmd210", "└─ 220 cmd220"]
        );
    }

    #[test]
    fn says_when_a_daemon_runs_nothing() {
        assert_eq!(
            tree(daemon(&[]), &[process(100, 1, 100)]),
            ["daemon 100  ~/demo  (no process)"]
        );
    }

    #[test]
    fn aligns_columns_and_neutralizes_control_characters() {
        let processes = [process(200, 100, 200), process(201, 200, 200)];
        let lines = render(&[daemon(&[(200, "api")])], &processes, true, |pid, _| {
            Details {
                command: "a\nb\x1b[2J".to_string(),
                ports: if pid == 201 { vec![3000] } else { Vec::new() },
            }
        });
        assert_eq!(
            lines,
            [
                "PROCESS       CPU    MEMORY  PORTS  COMMAND",
                "daemon 100  ~/demo",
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
