//! Mesures lues dans `/proc` (Linux).

use std::collections::HashMap;
use std::fs;

use super::{Process, Totals};

fn clock_ticks_per_second() -> f64 {
    (unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).max(1) as f64
}

fn page_size() -> u64 {
    (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).max(1) as u64
}

/// Les champs de `/proc/<pid>/stat` de tous les processus visibles. `None` si `/proc` est illisible.
fn stats() -> Option<impl Iterator<Item = (u32, Stat)>> {
    Some(fs::read_dir("/proc").ok()?.flatten().filter_map(|entry| {
        let pid = entry.file_name().to_str()?.parse().ok()?;
        // Le processus peut disparaître entre la liste et la lecture : on l'ignore.
        let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
        Some((pid, parse_stat(&stat)?))
    }))
}

/// Cumule tous les processus de la session. `None` si `/proc` est illisible.
pub fn session_totals(session_id: u32) -> Option<Totals> {
    let mut ticks = 0;
    let mut rss_pages = 0;
    let mut pids = Vec::new();
    for (pid, stat) in stats()? {
        if stat.sid == session_id {
            ticks += stat.cpu_ticks;
            rss_pages += stat.rss_pages;
            pids.push(pid);
        }
    }
    Some(Totals {
        cpu_seconds: ticks as f64 / clock_ticks_per_second(),
        rss_bytes: rss_pages * page_size(),
        pids,
    })
}

/// Tous les processus en cours ; vide si `/proc` est illisible.
pub fn processes() -> Vec<Process> {
    let page_size = page_size();
    stats()
        .into_iter()
        .flatten()
        .filter(|(_, stat)| !stat.zombie)
        .map(|(pid, stat)| Process {
            pid,
            ppid: stat.ppid,
            sid: stat.sid,
            memory_bytes: stat.rss_pages * page_size,
        })
        .collect()
}

/// Arguments d'un processus ; à défaut (thread noyau), son nom entre crochets. Vide s'il
/// n'existe plus.
pub fn command_line(pid: u32) -> Vec<String> {
    let args = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    if !args.is_empty() {
        return parse_cmdline(&args);
    }
    match fs::read_to_string(format!("/proc/{pid}/comm")) {
        Ok(name) => vec![format!("[{}]", name.trim_end())],
        Err(_) => Vec::new(),
    }
}

/// `/proc/<pid>/cmdline` : chaque argument est terminé par un octet nul.
fn parse_cmdline(raw: &[u8]) -> Vec<String> {
    raw.strip_suffix(b"\0")
        .unwrap_or(raw)
        .split(|&b| b == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

/// Ports TCP en écoute dont la socket appartient à l'un des processus. On retrouve le
/// lien par l'inode : `/proc/net/tcp*` donne inode -> port, `/proc/<pid>/fd` donne les
/// inodes que chaque processus détient.
pub fn listening_ports(pids: &[u32]) -> Vec<u16> {
    let mut by_inode = HashMap::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(content) = fs::read_to_string(table) {
            by_inode.extend(content.lines().skip(1).filter_map(parse_listener));
        }
    }
    if by_inode.is_empty() {
        return Vec::new();
    }
    let mut ports = Vec::new();
    for pid in pids {
        let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(target) = fs::read_link(fd.path()) else {
                continue;
            };
            let inode = target
                .to_str()
                .and_then(|t| t.strip_prefix("socket:["))
                .and_then(|t| t.strip_suffix(']'));
            if let Some(port) = inode
                .and_then(|i| i.parse::<u64>().ok())
                .and_then(|i| by_inode.get(&i))
            {
                ports.push(*port);
            }
        }
    }
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Ligne de `/proc/net/tcp` -> (inode, port) si la socket est en écoute (état `0A`).
fn parse_listener(line: &str) -> Option<(u64, u16)> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if *fields.get(3)? != "0A" {
        return None;
    }
    let port = u16::from_str_radix(fields.get(1)?.rsplit(':').next()?, 16).ok()?;
    Some((fields.get(9)?.parse().ok()?, port))
}

/// Ce qu'on retient d'une ligne de `/proc/<pid>/stat`.
#[derive(Debug, PartialEq)]
struct Stat {
    zombie: bool,
    ppid: u32,
    sid: u32,
    /// Temps CPU utilisateur + système, en tops d'horloge.
    cpu_ticks: u64,
    rss_pages: u64,
}

/// Le nom du processus est entre parenthèses et peut contenir des espaces : on coupe après la
/// dernière.
fn parse_stat(stat: &str) -> Option<Stat> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    let rss: i64 = fields.get(21)?.parse().ok()?;
    Some(Stat {
        zombie: *fields.first()? == "Z",
        ppid: fields.get(1)?.parse().ok()?,
        sid: fields.get(3)?.parse().ok()?,
        cpu_ticks: utime + stime,
        rss_pages: rss.max(0) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_stat_handles_spaces_in_the_name() {
        let line = "1234 (my (odd) app) S 1 1234 1234 34816 1234 4194560 100 0 0 0 7 5 0 0 20 0 1 0 100 1000000 250 18446744073709551615";
        let expected = Stat {
            zombie: false,
            ppid: 1,
            sid: 1234,
            cpu_ticks: 12,
            rss_pages: 250,
        };
        assert_eq!(parse_stat(line), Some(expected));
    }

    #[test]
    fn lists_the_current_process_with_its_arguments() {
        let pid = std::process::id();
        let own = processes().into_iter().find(|p| p.pid == pid).unwrap();
        assert_eq!(own.sid, unsafe { libc::getsid(0) } as u32);
        assert_eq!(own.ppid, std::os::unix::process::parent_id());
        assert_eq!(command_line(pid), std::env::args().collect::<Vec<_>>());
    }

    #[test]
    fn cmdline_arguments_are_nul_terminated() {
        assert_eq!(parse_cmdline(b"sh\0-c\0a b\0\0"), ["sh", "-c", "a b", ""]);
    }

    #[test]
    fn current_process_has_memory() {
        let sid = unsafe { libc::getsid(0) } as u32;
        let totals = session_totals(sid).unwrap();
        assert!(totals.rss_bytes > 0);
        assert!(totals.pids.contains(&std::process::id()));
    }

    #[test]
    fn parse_listener_keeps_only_listening_sockets() {
        let listen = "   0: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 98765 1 0000 100 0 0 10 0";
        let connected = "   1: 0100007F:1F90 0100007F:D2A4 01 00000000:00000000 00:00000000 00000000  1000        0 11111 1 0000 100 0 0 10 0";
        assert_eq!(parse_listener(listen), Some((98765, 8080)));
        assert_eq!(parse_listener(connected), None);
    }

    #[test]
    fn finds_a_port_opened_by_this_process() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(listening_ports(&[std::process::id()]).contains(&port));
    }
}
