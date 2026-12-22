//! Mesures lues avec `libproc` (macOS), qui n'a pas de `/proc`.
//!
//! On appelle `libproc` par les déclarations de `libc`, sans le crate `libproc` : celui-ci
//! génère ses bindings seulement quand la machine de build est un Mac, or les binaires
//! macOS des releases sont compilés depuis Linux.
//!
//! macOS ne donne pas l'identifiant de session d'un autre processus. Or le PTY fait du shell
//! le leader de sa session : son pid *est* l'identifiant de session. On retrouve donc les
//! processus de la session en descendant l'arbre des parents depuis ce pid, et on y ajoute
//! ceux restés dans son groupe de processus (un enfant orphelin est rattaché à `launchd`,
//! mais garde son groupe).

use std::collections::{HashMap, HashSet};

use libc::{c_int, proc_bsdinfo, proc_fdinfo, proc_taskinfo};

use super::{Process, Totals};

/// Marge sur le nombre de descripteurs annoncé, qui peut bouger entre deux appels.
const FD_SLACK: usize = 16;

/// Marge sur le nombre de processus annoncé, pour la même raison.
const PID_SLACK: usize = 64;

// Constantes de `sys/proc_info.h` absentes de `libc`.
const PROC_PIDFDSOCKETINFO: c_int = 3;
const SOCKINFO_TCP: c_int = 2;
const TSI_S_LISTEN: c_int = 1;

/// `struct socket_fdinfo` de `sys/proc_info.h`, absente de `libc`. Seuls les champs lus sont
/// nommés ; les autres sont du remplissage. À partir de `_insi_fport`, c'est la variante TCP
/// de l'union `soi_proto` : ces champs n'ont de sens que si `soi_kind` vaut `SOCKINFO_TCP`.
#[repr(C)]
struct SocketFdInfo {
    /// `pfi` (24 octets), puis `psi` jusqu'à `soi_kind`.
    _head: [u64; 32],
    soi_kind: c_int,
    _rfu: u32,
    _insi_fport: c_int,
    insi_lport: c_int,
    /// Fin de `tcpsi_ini`.
    _ini: [u64; 9],
    tcpsi_state: c_int,
    /// Fin de l'union, dimensionnée par sa plus grande variante (sockets Unix).
    _tail: [u32; 111],
}

// Le noyau refuse un tampon plus petit que sa structure, et un décalage faux donnerait des
// ports faux : on fige ici la disposition de l'en-tête d'Apple.
const _: () = {
    assert!(size_of::<SocketFdInfo>() == 792);
    assert!(std::mem::offset_of!(SocketFdInfo, soi_kind) == 256);
    assert!(std::mem::offset_of!(SocketFdInfo, insi_lport) == 268);
    assert!(std::mem::offset_of!(SocketFdInfo, tcpsi_state) == 344);
};

/// Tous les pid du système. `None` si la liste est illisible.
fn all_pids() -> Option<Vec<u32>> {
    // SAFETY: un tampon nul demande seulement le nombre de processus.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let count = usize::try_from(count).ok().filter(|&n| n > 0)?;
    let mut pids = vec![0u32; count + PID_SLACK];
    let size = size_of_val(&pids[..]) as c_int;
    // SAFETY: `size` est la taille du tampon, en octets.
    let written = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    let written = usize::try_from(written).ok().filter(|&n| n > 0)?;
    pids.truncate(written);
    Some(pids)
}

/// Lit une structure avec `proc_pidinfo`. `None` si le processus a disparu ou est illisible.
///
/// # Safety
///
/// `T` doit être la structure C que `flavor` fait remplir.
unsafe fn pid_info<T>(pid: u32, flavor: c_int) -> Option<T> {
    let mut info = std::mem::MaybeUninit::<T>::zeroed();
    let size = size_of::<T>() as c_int;
    // SAFETY: `size` est la taille du tampon ; le noyau n'écrit pas au-delà.
    let written =
        unsafe { libc::proc_pidinfo(pid as c_int, flavor, 0, info.as_mut_ptr().cast(), size) };
    // SAFETY: structure C d'entiers, entièrement remplie par le noyau.
    (written == size).then(|| unsafe { info.assume_init() })
}

fn bsd_info(pid: u32) -> Option<proc_bsdinfo> {
    // SAFETY: `PROC_PIDTBSDINFO` remplit un `proc_bsdinfo`.
    unsafe { pid_info(pid, libc::PROC_PIDTBSDINFO) }
}

fn task_info(pid: u32) -> Option<proc_taskinfo> {
    // SAFETY: `PROC_PIDTASKINFO` remplit un `proc_taskinfo`.
    unsafe { pid_info(pid, libc::PROC_PIDTASKINFO) }
}

/// Descripteurs ouverts par le processus, au plus `max`.
fn open_fds(pid: u32, max: usize) -> Option<Vec<proc_fdinfo>> {
    let empty = proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    };
    let mut fds = vec![empty; max];
    let size = size_of_val(&fds[..]) as c_int;
    let buffer = fds.as_mut_ptr().cast();
    // SAFETY: `size` est la taille du tampon, en octets.
    let written =
        unsafe { libc::proc_pidinfo(pid as c_int, libc::PROC_PIDLISTFDS, 0, buffer, size) };
    let written = usize::try_from(written).ok().filter(|&n| n > 0)?;
    fds.truncate(written / size_of::<proc_fdinfo>());
    Some(fds)
}

fn socket_info(pid: u32, fd: c_int) -> Option<SocketFdInfo> {
    let mut info = std::mem::MaybeUninit::<SocketFdInfo>::zeroed();
    let size = size_of::<SocketFdInfo>() as c_int;
    let buffer = info.as_mut_ptr().cast();
    // SAFETY: `size` est la taille du tampon ; le noyau n'écrit pas au-delà.
    let written =
        unsafe { libc::proc_pidfdinfo(pid as c_int, fd, PROC_PIDFDSOCKETINFO, buffer, size) };
    // SAFETY: structure d'entiers, initialisée à zéro puis remplie par le noyau.
    (written == size).then(|| unsafe { info.assume_init() })
}

/// Nom court du processus. `None` s'il n'existe plus.
fn process_name(pid: u32) -> Option<String> {
    let mut name = [0u8; 256];
    let size = name.len() as u32;
    // SAFETY: `size` est la taille du tampon.
    let len = unsafe { libc::proc_name(pid as c_int, name.as_mut_ptr().cast(), size) };
    let len = usize::try_from(len).ok().filter(|&n| n > 0)?;
    Some(String::from_utf8_lossy(name.get(..len)?).into_owned())
}

/// Nanosecondes par unité de temps Mach. Les temps CPU de `proc_taskinfo` sont dans cette
/// unité : elle vaut 1 sur Intel mais 125/3 sur Apple Silicon.
// `libc` marque ces symboles obsolètes au profit de `mach2`, mais ils restent corrects :
// inutile d'ajouter une dépendance pour un seul appel.
#[allow(deprecated)]
fn nanos_per_mach_tick() -> f64 {
    let (status, info) = unsafe {
        let mut info: libc::mach_timebase_info = std::mem::zeroed();
        (libc::mach_timebase_info(&mut info), info)
    };
    if status != 0 || info.denom == 0 {
        return 1.0;
    }
    f64::from(info.numer) / f64::from(info.denom)
}

/// Processus de la session de `session_id` (le shell, ses descendants, son groupe).
fn session_members(session_id: u32) -> Option<Vec<u32>> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut infos: HashMap<u32, proc_bsdinfo> = HashMap::new();
    for pid in all_pids()? {
        // Le processus peut disparaître entre la liste et la lecture : on l'ignore.
        let Some(info) = bsd_info(pid) else {
            continue;
        };
        children.entry(info.pbi_ppid).or_default().push(pid);
        infos.insert(pid, info);
    }

    // Racines de la recherche : le shell et les processus restés dans son groupe.
    let mut members: HashSet<u32> = infos
        .iter()
        .filter(|(_, info)| info.pbi_pgid == session_id)
        .map(|(&pid, _)| pid)
        .collect();
    let mut stack: Vec<u32> = members.iter().copied().collect();
    stack.push(session_id);
    let mut visited = HashSet::new();
    while let Some(pid) = stack.pop() {
        if !visited.insert(pid) {
            continue;
        }
        if infos.contains_key(&pid) {
            members.insert(pid);
        }
        stack.extend(children.get(&pid).into_iter().flatten().copied());
    }
    Some(members.into_iter().collect())
}

/// Cumule tous les processus de la session. `None` si la liste des processus est illisible.
pub fn session_totals(session_id: u32) -> Option<Totals> {
    let members = session_members(session_id)?;
    let mut mach_ticks: u64 = 0;
    let mut rss_bytes: u64 = 0;
    let mut pids = Vec::new();
    for pid in members {
        let Some(task) = task_info(pid) else {
            continue;
        };
        mach_ticks += task.pti_total_user + task.pti_total_system;
        rss_bytes += task.pti_resident_size;
        pids.push(pid);
    }
    Some(Totals {
        cpu_seconds: mach_ticks as f64 * nanos_per_mach_tick() / 1e9,
        rss_bytes,
        pids,
    })
}

/// État `SZOMB` de `pbi_status` : processus terminé, pas encore récolté.
const ZOMBIE: u32 = 5;

/// Tous les processus lisibles par l'utilisateur ; vide si la liste est illisible.
pub fn processes() -> Vec<Process> {
    all_pids()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|pid| {
            let info = bsd_info(pid)?;
            if info.pbi_status == ZOMBIE {
                return None;
            }
            // À défaut de session lisible, le groupe : un shell de session mène les deux.
            let sid = unsafe { libc::getsid(pid as i32) };
            Some(Process {
                pid,
                ppid: info.pbi_ppid,
                sid: u32::try_from(sid).unwrap_or(info.pbi_pgid),
                memory_bytes: task_info(pid).map_or(0, |task| task.pti_resident_size),
            })
        })
        .collect()
}

/// Arguments d'un processus (`sysctl KERN_PROCARGS2`) ; à défaut son nom entre crochets.
/// Vide s'il n'existe plus.
pub fn command_line(pid: u32) -> Vec<String> {
    if let Some(args) = process_args(pid) {
        return args;
    }
    match process_name(pid) {
        Some(name) => vec![format!("[{name}]")],
        None => Vec::new(),
    }
}

fn process_args(pid: u32) -> Option<Vec<String>> {
    let mut max: libc::c_int = 0;
    let mut size = std::mem::size_of_val(&max);
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: `max` et `size` décrivent le même tampon.
    let status = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            (&raw mut max).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    let mut buffer = vec![0u8; usize::try_from(max).ok()?];
    let mut size = buffer.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    // SAFETY: `size` est la taille de `buffer` ; le noyau n'écrit pas au-delà.
    let status = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    parse_args(buffer.get(..size)?)
}

/// Tampon de `KERN_PROCARGS2` : `argc`, le chemin de l'exécutable, des octets nuls de
/// remplissage, puis les `argc` arguments, chacun terminé par un nul.
fn parse_args(raw: &[u8]) -> Option<Vec<String>> {
    let argc = i32::from_ne_bytes(raw.get(..4)?.try_into().ok()?);
    let rest = &raw[4..];
    let path_end = rest.iter().position(|&b| b == 0)?;
    let start = path_end + rest[path_end..].iter().position(|&b| b != 0)?;
    let args: Vec<String> = rest[start..]
        .split(|&b| b == 0)
        .take(usize::try_from(argc).ok()?)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect();
    (!args.is_empty()).then_some(args)
}

/// Ports TCP en écoute ouverts par l'un des processus, triés.
pub fn listening_ports(pids: &[u32]) -> Vec<u16> {
    let mut ports = Vec::new();
    for &pid in pids {
        let Some(info) = bsd_info(pid) else {
            continue;
        };
        let Some(fds) = open_fds(pid, info.pbi_nfiles as usize + FD_SLACK) else {
            continue;
        };
        for fd in fds {
            if fd.proc_fdtype != libc::PROX_FDTYPE_SOCKET as u32 {
                continue;
            }
            let Some(socket) = socket_info(pid, fd.proc_fd) else {
                continue;
            };
            if socket.soi_kind == SOCKINFO_TCP && socket.tcpsi_state == TSI_S_LISTEN {
                // Le port est stocké en ordre réseau (big-endian) dans un entier de 32 bits.
                ports.push(u16::from_be(socket.insi_lport as u16));
            }
        }
    }
    ports.sort_unstable();
    ports.dedup();
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_has_memory() {
        let pid = std::process::id();
        let totals = session_totals(pid).unwrap();
        assert!(totals.rss_bytes > 0);
        assert!(totals.pids.contains(&pid));
    }

    #[test]
    fn lists_the_current_process_with_its_arguments() {
        let pid = std::process::id();
        let own = processes().into_iter().find(|p| p.pid == pid).unwrap();
        assert_eq!(own.sid, unsafe { libc::getsid(0) } as u32);
        assert_eq!(command_line(pid), std::env::args().collect::<Vec<_>>());
    }

    #[test]
    fn process_args_skip_the_path_and_the_padding() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend_from_slice(b"/bin/sh\0\0\0sh\0a b\0HOME=/tmp\0");
        assert_eq!(parse_args(&raw).unwrap(), ["sh", "a b"]);
        assert_eq!(parse_args(&raw[..3]), None);
    }

    #[test]
    fn finds_a_port_opened_by_this_process() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(listening_ports(&[std::process::id()]).contains(&port));
    }
}
