//! `lazyshell update` : réinstalle le binaire courant depuis la release GitHub via `install.sh`.
//!
//! Rien n'est touché tant que la version demandée n'est pas plus récente que celle installée,
//! que la release n'est pas publiée pour cette machine et qu'aucun daemon ne tourne. `--force`
//! passe outre la version et les daemons : ils sont arrêtés, puis relancés.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

use crate::shutdown::{self, Snapshot};
use crate::{display_path, i18n, launcher, step};

const RAW_URL: &str = "https://raw.githubusercontent.com/thomas-gleizes/lazyshell";
const RELEASES_URL: &str = "https://github.com/thomas-gleizes/lazyshell/releases";
/// Délais de `curl`, en secondes : aucune des réponses attendues ici n'est volumineuse.
const TIMEOUTS: [&str; 4] = ["--connect-timeout", "10", "--max-time", "30"];
/// Code de sortie de `curl -f` quand le serveur répond par une erreur HTTP (404…).
const CURL_HTTP_ERROR: i32 = 22;

/// L'ordre des champs fait l'ordre des versions : une préversion (`1.2.3-dev.abc`, `release`
/// faux) précède la release du même numéro.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    release: bool,
}

impl Version {
    /// `1.2.3`, avec ou sans `v` devant ni suffixe de préversion.
    fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (numbers, release) = match text.split_once('-') {
            Some((numbers, suffix)) if !suffix.is_empty() => (numbers, false),
            Some(_) => return None,
            None => (text, true),
        };
        let mut parts = numbers.split('.').map(|part| part.parse().ok());
        let version = Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
            release,
        };
        parts.next().is_none().then_some(version)
    }
}

/// `lazyshell update --check` : compare sans rien installer ni regarder les daemons.
pub fn check(version: Option<String>) -> Result<()> {
    let target = match version {
        Some(tag) => normalize(tag),
        None => latest_tag()?,
    };
    let current = env!("CARGO_PKG_VERSION");
    let message = match compare(current, &target) {
        Ok(Change::Upgrade) => i18n::update_available(current, &target),
        Ok(Change::Same) => i18n::already_up_to_date(current),
        Ok(Change::Downgrade) => i18n::downgrade(current, &target),
        Err(err) => bail!(err),
    };
    println!("{message}");
    Ok(())
}

pub fn run(version: Option<String>, force: bool) -> Result<()> {
    // Lu avant l'installation : ensuite, le fichier en cours d'exécution est supprimé.
    let exe = std::env::current_exe()?.canonicalize()?;
    let dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!(i18n::exe_dir_not_found()))?;

    // La dernière release est résolue ici : la version contrôlée est celle qui sera installée.
    let target = match version {
        Some(tag) => Some(normalize(tag)),
        None => match latest_tag() {
            Ok(tag) => Some(tag),
            Err(err) => {
                overridable(err.to_string(), force)?;
                None
            }
        },
    };
    if let Some(target) = &target
        && let Err(err) = check_newer(env!("CARGO_PKG_VERSION"), target)
    {
        overridable(err, force)?;
    }
    // Même avec --force : sans archive, l'installation échouerait de toute façon.
    check_published(target.as_deref())?;

    let daemons = shutdown::running()?;
    if !daemons.is_empty() {
        // Même avec --force : l'arrêt nous emporterait avant l'installation.
        if shutdown::hosted_by(&daemons) {
            bail!(i18n::update_from_session());
        }
        if !force {
            let list: Vec<String> = daemons
                .iter()
                .map(|d| format!("{} (PID {})", display_path(&d.config), d.pid))
                .collect();
            bail!(i18n::use_force(&i18n::daemons_running(&list)));
        }
    }

    // Téléchargé avant tout arrêt : un échec réseau laisse les daemons en place. Avec un
    // `curl … | sh`, il passerait de plus pour un succès (`sh` reçoit un script vide).
    let script = install_script(target.as_deref())?;
    let stopped: Vec<Snapshot> = daemons.iter().map(shutdown::snapshot).collect();
    if !daemons.is_empty() {
        shutdown::run()?;
    }

    // Les daemons sont relancés même si l'installation échoue : l'ancien binaire est là.
    let installed = install(&script, dir, target.as_deref());
    let new = dir.join("lazyshell");
    let restarted = restart(if installed.is_ok() { &new } else { &exe }, &stopped);
    installed.and(restarted)
}

fn install(script: &str, dir: &Path, target: Option<&str>) -> Result<()> {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(script).env("LAZYSHELL_INSTALL_DIR", dir);
    match target {
        Some(target) => cmd.env("LAZYSHELL_VERSION", target),
        None => cmd.env_remove("LAZYSHELL_VERSION"),
    };
    let status = cmd
        .status()
        .map_err(|err| anyhow::anyhow!(i18n::sh_not_found(&err)))?;
    if !status.success() {
        bail!(i18n::update_failed());
    }
    Ok(())
}

/// Relance les daemons arrêtés puis leurs sessions. Un échec n'empêche pas de continuer.
fn restart(exe: &Path, daemons: &[Snapshot]) -> Result<()> {
    let mut failed = Vec::new();
    for daemon in daemons {
        let config = display_path(&daemon.config);
        println!("{}", i18n::up_header(&config));
        if daemon.sessions.is_none() {
            eprintln!("lazyshell: {}", i18n::sessions_unknown(&config));
        }
        match launcher::ensure_daemon_with(exe, &daemon.config, &daemon.socket, daemon.auto_exit) {
            Ok(_) => step("✔", "daemon", i18n::daemon_started()),
            Err(err) => {
                eprintln!("lazyshell: {}", i18n::chain(&err));
                failed.push(config);
                continue;
            }
        }
        for name in daemon.sessions.iter().flatten() {
            // Par le nouveau binaire : son protocole peut différer du nôtre.
            let started = Command::new(exe)
                .args(["start", "--", name])
                .arg(&daemon.config)
                .status()
                .is_ok_and(|status| status.success());
            if started {
                step("✔", name, i18n::session_started());
            } else {
                failed.push(i18n::labeled(&config, name));
            }
        }
    }
    if !failed.is_empty() {
        bail!(i18n::restart_failed(&failed.join(", ")));
    }
    Ok(())
}

/// Un contrôle en échec arrête la mise à jour, sauf avec `--force` qui se contente de prévenir.
fn overridable(error: String, force: bool) -> Result<()> {
    if !force {
        bail!(i18n::use_force(&error));
    }
    eprintln!("lazyshell: {}", i18n::ignored_by_force(&error));
    Ok(())
}

/// Les tags publiés commencent par `v` : on l'ajoute à un numéro de version qui ne l'a pas.
fn normalize(tag: String) -> String {
    if !tag.starts_with('v') && Version::parse(&tag).is_some() {
        format!("v{tag}")
    } else {
        tag
    }
}

#[derive(Debug, PartialEq)]
enum Change {
    Upgrade,
    Same,
    Downgrade,
}

fn compare(current: &str, target: &str) -> Result<Change, String> {
    let installed = Version::parse(current).ok_or_else(|| i18n::invalid_version(current))?;
    let wanted = Version::parse(target).ok_or_else(|| i18n::invalid_version(target))?;
    Ok(match wanted.cmp(&installed) {
        std::cmp::Ordering::Greater => Change::Upgrade,
        std::cmp::Ordering::Equal => Change::Same,
        std::cmp::Ordering::Less => Change::Downgrade,
    })
}

/// Seule une version plus récente que l'installée est cohérente.
fn check_newer(current: &str, target: &str) -> Result<(), String> {
    match compare(current, target)? {
        Change::Upgrade => Ok(()),
        Change::Same => Err(i18n::already_up_to_date(current)),
        Change::Downgrade => Err(i18n::downgrade(current, target)),
    }
}

/// Nom de l'archive publiée pour cette machine, comme le calcule `install.sh`.
fn archive_name(os: &str, arch: &str) -> Option<String> {
    let os = match os {
        "linux" => "linux",
        "macos" => "darwin",
        _ => return None,
    };
    let arch = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return None,
    };
    Some(format!("lazyshell_{os}_{arch}.tar.gz"))
}

/// Vérifie que la release existe et contient notre archive, d'après son `checksums.txt`.
fn check_published(tag: Option<&str>) -> Result<()> {
    // Système non publié : `install.sh` le dira.
    let Some(archive) = archive_name(std::env::consts::OS, std::env::consts::ARCH) else {
        return Ok(());
    };
    let url = match tag {
        Some(tag) => format!("{RELEASES_URL}/download/{tag}/checksums.txt"),
        None => format!("{RELEASES_URL}/latest/download/checksums.txt"),
    };
    let checksums = curl(&["-fsSL"], &url)?;
    if !lists(&checksums, &archive) {
        bail!(i18n::archive_not_published(&archive, &url));
    }
    Ok(())
}

fn lists(checksums: &str, archive: &str) -> bool {
    checksums
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some(archive))
}

/// Le script publié avec la version installée ; celui de `main` si ce tag n'en a pas.
fn install_script(tag: Option<&str>) -> Result<String> {
    let main = format!("{RAW_URL}/main/install.sh");
    let Some(tag) = tag else {
        return curl(&["-fsSL"], &main);
    };
    let url = format!("{RAW_URL}/{tag}/install.sh");
    match try_curl(&["-fsSL"], &url)? {
        Ok(script) => Ok(script),
        // Seulement si le fichier n'existe pas : une panne réseau reste une erreur.
        Err(Some(CURL_HTTP_ERROR)) => {
            eprintln!("lazyshell: {}", i18n::using_main_script(tag));
            curl(&["-fsSL"], &main)
        }
        Err(_) => bail!(i18n::download_failed(&url)),
    }
}

fn latest_tag() -> Result<String> {
    // `-I` et `-w` : on ne veut que l'adresse atteinte après la redirection.
    let args = ["-fsSLI", "-o", "/dev/null", "-w", "%{url_effective}"];
    let url = curl(&args, &format!("{RELEASES_URL}/latest"))?;
    tag_of(&url)
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!(i18n::latest_release_unknown(&url)))
}

/// Sans release publiée, GitHub redirige vers la liste, qui ne désigne aucun tag.
fn tag_of(url: &str) -> Option<&str> {
    let (_, tag) = url.trim().split_once("/releases/tag/")?;
    (!tag.is_empty()).then_some(tag)
}

/// La sortie de `curl` ; ses messages d'erreur vont directement au terminal.
fn curl(args: &[&str], url: &str) -> Result<String> {
    try_curl(args, url)?.map_err(|_| anyhow::anyhow!(i18n::download_failed(url)))
}

/// Comme `curl`, en gardant son code de sortie en cas d'échec.
fn try_curl(args: &[&str], url: &str) -> Result<Result<String, Option<i32>>> {
    let output = Command::new("curl")
        .args(TIMEOUTS)
        .args(args)
        .arg(url)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|err| anyhow::anyhow!(i18n::curl_not_found(&err)))?;
    if !output.status.success() {
        return Ok(Err(output.status.code()));
    }
    Ok(Ok(String::from_utf8(output.stdout)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_number() {
        let parse = |text| Version::parse(text).unwrap();
        assert_eq!(parse("v1.2.3"), parse("1.2.3"));
        assert!(parse("2.10.0") > parse("2.9.9"));
        assert!(parse("3.0.0") > parse("2.99.99"));
        assert!(parse("1.2.3-dev.abc1234") < parse("1.2.3"));
        assert!(parse("1.2.3-dev.abc1234") > parse("1.2.2"));
    }

    #[test]
    fn malformed_versions_are_rejected() {
        for text in ["", "v", "1.2", "1.2.3.4", "1.2.x", "1.2.3-", "nightly"] {
            assert_eq!(Version::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_version_number_gets_the_tag_prefix() {
        for (given, tag) in [
            ("2.7.0", "v2.7.0"),
            ("v2.7.0", "v2.7.0"),
            ("2.7.0-rc.1", "v2.7.0-rc.1"),
            ("nightly", "nightly"),
        ] {
            assert_eq!(normalize(given.to_owned()), tag);
        }
    }

    #[test]
    fn only_a_newer_version_is_consistent() {
        assert!(check_newer("2.6.1", "v2.7.0").is_ok());
        assert!(check_newer("2.6.1", "v2.6.1").is_err());
        assert!(check_newer("2.6.1", "v2.6.0").is_err());
        assert!(check_newer("2.6.1", "nightly").is_err());
        assert_eq!(compare("2.6.1", "v2.6.1"), Ok(Change::Same));
    }

    #[test]
    fn the_archive_is_named_like_the_published_ones() {
        let name = |os, arch| archive_name(os, arch);
        assert_eq!(
            name("macos", "aarch64").as_deref(),
            Some("lazyshell_darwin_arm64.tar.gz")
        );
        assert_eq!(
            name("linux", "x86_64").as_deref(),
            Some("lazyshell_linux_amd64.tar.gz")
        );
        assert_eq!(name("freebsd", "x86_64"), None);
        assert_eq!(name("linux", "riscv64"), None);
    }

    #[test]
    fn the_archive_must_be_listed_in_the_checksums() {
        let checksums = "abc  lazyshell_linux_amd64.tar.gz\n";
        assert!(lists(checksums, "lazyshell_linux_amd64.tar.gz"));
        assert!(!lists(checksums, "lazyshell_linux_arm64.tar.gz"));
    }

    #[test]
    fn the_latest_tag_is_read_from_the_redirected_url() {
        let base = "https://github.com/owner/repo/releases";
        assert_eq!(tag_of(&format!("{base}/tag/v2.6.1")), Some("v2.6.1"));
        assert_eq!(tag_of(base), None);
        assert_eq!(tag_of(&format!("{base}/tag/")), None);
    }
}
