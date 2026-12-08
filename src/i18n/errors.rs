//! Messages d'erreur et journal du daemon.

use std::fmt::{Debug, Display};
use std::path::Path;

use super::{pick, pick_static};

/// `contexte : détail` ; l'anglais ne met pas d'espace avant les deux-points.
pub fn labeled(label: impl Display, detail: impl Display) -> String {
    pick(format!("{label} : {detail}"), format!("{label}: {detail}"))
}

/// L'erreur et ses causes sur une ligne, comme `{err:#}` mais dans la ponctuation de la langue.
pub fn chain(err: &anyhow::Error) -> String {
    let causes: Vec<String> = err.chain().map(ToString::to_string).collect();
    causes.join(pick_static(" : ", ": "))
}

/// Propositions d'un même bilan, séparées par un point-virgule.
pub fn join_clauses(parts: &[String]) -> String {
    parts.join(pick_static(" ; ", "; "))
}

pub fn unknown_command(name: &str) -> String {
    pick(
        format!("commande inconnue : {name}"),
        format!("unknown command: {name}"),
    )
}

// --- Chemins et fichiers ---

pub fn read_failed(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("lecture impossible : {path}"),
        format!("cannot read: {path}"),
    )
}

pub fn dir_create_failed(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("création du dossier impossible : {path}"),
        format!("cannot create directory: {path}"),
    )
}

pub fn home_not_set() -> &'static str {
    pick_static("$HOME non défini", "$HOME is not set")
}

pub fn socket_path_too_long(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("chemin de socket trop long : {path} ; raccourcir $XDG_RUNTIME_DIR"),
        format!("socket path too long: {path}; use a shorter $XDG_RUNTIME_DIR"),
    )
}

// --- Réglages de l'utilisateur ---

pub fn invalid_settings(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("réglages invalides : {path}"),
        format!("invalid settings: {path}"),
    )
}

pub fn setting_out_of_range(key: &str, value: u32, min: u32, max: u32) -> String {
    pick(
        format!("output.{key} : {value} hors limites ({min} à {max})"),
        format!("output.{key}: {value} out of range ({min} to {max})"),
    )
}

pub fn settings_path_unknown() -> &'static str {
    pick_static(
        "$HOME non défini : chemin de ~/.config/lazyshell/config.yaml indéterminé",
        "$HOME is not set: cannot locate ~/.config/lazyshell/config.yaml",
    )
}

// --- Config du projet ---

pub fn config_not_found_in_ancestors(files: &str, dir: &Path) -> String {
    let dir = dir.display();
    pick(
        format!("fichier {files} introuvable dans {dir} et ses parents"),
        format!("no {files} file found in {dir} or its parents"),
    )
}

pub fn config_file_not_found(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("fichier de config introuvable : {path}"),
        format!("config file not found: {path}"),
    )
}

pub fn invalid_config(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("config invalide : {path}"),
        format!("invalid config: {path}"),
    )
}

pub fn invalid_duration(text: &str) -> String {
    pick(
        format!("durée invalide « {text} » (attendu : 30, 30s ou 2m)"),
        format!("invalid duration \"{text}\" (expected: 30, 30s or 2m)"),
    )
}

pub fn max_restarts_zero() -> &'static str {
    pick_static(
        "`max_restarts` vaut au moins 1 (`policy: never` pour ne pas relancer)",
        "`max_restarts` must be at least 1 (use `policy: never` to disable restarts)",
    )
}

pub fn max_delay_with_fixed_backoff() -> &'static str {
    pick_static(
        "`max_delay` ne s'applique pas à `backoff: fixed`",
        "`max_delay` does not apply to `backoff: fixed`",
    )
}

pub fn max_delay_below_delay() -> &'static str {
    pick_static(
        "`max_delay` doit être au moins égal à `delay`",
        "`max_delay` must be at least `delay`",
    )
}

pub fn no_session_defined() -> &'static str {
    pick_static(
        "aucune session définie dans la config",
        "no session defined in the config",
    )
}

pub fn duplicate_session(name: &str) -> String {
    pick(
        format!("nom de session en double : {name}"),
        format!("duplicate session name: {name}"),
    )
}

pub fn invalid_label(session: &str, field: &str) -> String {
    pick(
        format!(
            "session {session} : `{field}` invalide (vide, avec un caractère de contrôle, ou alias avec espace)"
        ),
        format!(
            "session {session}: invalid `{field}` (empty, control character, or alias with whitespace)"
        ),
    )
}

pub fn short_title_too_long(session: &str, max: usize) -> String {
    pick(
        format!("session {session} : `short_title` dépasse {max} caractères"),
        format!("session {session}: `short_title` is longer than {max} characters"),
    )
}

pub fn alias_conflict(session: &str, alias: &str) -> String {
    pick(
        format!(
            "session {session} : l'alias `{alias}` est déjà pris (par un nom de session ou un autre alias)"
        ),
        format!(
            "session {session}: alias `{alias}` is already taken (by a session name or another alias)"
        ),
    )
}

pub fn ready_on_task(name: &str) -> String {
    pick(
        format!("{name} : `ready` ne s'applique qu'à un service, pas à une session `type: task`"),
        format!("{name}: `ready` only applies to a service, not to a `type: task` session"),
    )
}

pub fn restart_always_on_task(name: &str) -> String {
    pick(
        format!(
            "{name} : `restart: always` ne s'applique qu'à un service ; une `type: task` accepte `on-failure`"
        ),
        format!(
            "{name}: `restart: always` only applies to a service; a `type: task` accepts `on-failure`"
        ),
    )
}

pub fn reset_after_on_task(name: &str) -> String {
    pick(
        format!(
            "{name} : `restart.reset_after` ne s'applique qu'à un service, pas à une session `type: task`"
        ),
        format!(
            "{name}: `restart.reset_after` only applies to a service, not to a `type: task` session"
        ),
    )
}

pub fn unknown_dependency(name: &str, dependency: &str) -> String {
    pick(
        format!("{name} : dépendance inconnue dans `depends_on` : {dependency}"),
        format!("{name}: unknown dependency in `depends_on`: {dependency}"),
    )
}

pub fn duplicate_filter(name: &str) -> String {
    pick(
        format!("nom de filtre en double : {name}"),
        format!("duplicate filter name: {name}"),
    )
}

pub fn unknown_filter_in_session(session: &str, filter: &str) -> String {
    pick(
        format!("{session} : filtre inconnu dans `filters` : {filter}"),
        format!("{session}: unknown filter in `filters`: {filter}"),
    )
}

pub fn filter_without_pattern(name: &str) -> String {
    pick(
        format!("filtre {name} : `include` ou `exclude` est requis"),
        format!("filter {name}: `include` or `exclude` is required"),
    )
}

pub fn invalid_filter_pattern(name: &str, key: &str, err: &dyn std::fmt::Display) -> String {
    pick(
        format!("filtre {name} : `{key}` n'est pas une expression régulière valide : {err}"),
        format!("filter {name}: `{key}` is not a valid regular expression: {err}"),
    )
}

pub fn unknown_filter(name: &str, available: &[String]) -> String {
    let list = if available.is_empty() {
        pick("aucun".into(), "none".into())
    } else {
        available.join(", ")
    };
    pick(
        format!("filtre inconnu : {name} (disponibles : {list})"),
        format!("unknown filter: {name} (available: {list})"),
    )
}

pub fn dependency_cycle(cycle: &str) -> String {
    pick(
        format!("dépendance circulaire : {cycle}"),
        format!("circular dependency: {cycle}"),
    )
}

// --- Fichiers d'env ---

pub fn invalid_env_file(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("fichier env invalide : {path}"),
        format!("invalid env file: {path}"),
    )
}

pub fn env_bad_format(line: usize) -> String {
    pick(
        format!("ligne {line} : format KEY=valeur attendu"),
        format!("line {line}: expected KEY=value"),
    )
}

pub fn env_bad_name(line: usize, key: &str) -> String {
    pick(
        format!("ligne {line} : nom de variable invalide « {key} »"),
        format!("line {line}: invalid variable name \"{key}\""),
    )
}

pub fn env_unclosed_quote(line: usize) -> String {
    pick(
        format!("ligne {line} : guillemet fermant manquant"),
        format!("line {line}: missing closing quote"),
    )
}

// --- Dialogue avec le daemon ---

pub fn no_daemon_for_project(socket: &Path) -> String {
    let socket = socket.display();
    pick(
        format!("aucun daemon actif pour ce projet ({socket}) ; démarrer avec `lazyshell up`"),
        format!("no active daemon for this project ({socket}); start it with `lazyshell up`"),
    )
}

pub fn connection_failed(socket: &Path, err: &dyn Display) -> String {
    let socket = socket.display();
    pick(
        format!("connexion à {socket} impossible : {err}"),
        format!("cannot connect to {socket}: {err}"),
    )
}

pub fn handshake_failed() -> &'static str {
    pick_static(
        "handshake avec le daemon impossible",
        "handshake with the daemon failed",
    )
}

pub fn incompatible_protocol(daemon: u32, client: u32) -> String {
    pick(
        format!("protocole incompatible : daemon v{daemon}, client v{client}"),
        format!("incompatible protocol: daemon v{daemon}, client v{client}"),
    )
}

pub fn stop_old_daemon(pid: &str) -> String {
    pick(
        format!("arrêter l'ancien daemon avec `kill {pid}`"),
        format!("stop the old daemon with `kill {pid}`"),
    )
}

pub fn unexpected_response(response: &dyn Debug) -> String {
    pick(
        format!("réponse du daemon inattendue : {response:?}"),
        format!("unexpected response from the daemon: {response:?}"),
    )
}

pub fn daemon_closed_connection() -> &'static str {
    pick_static(
        "le daemon a fermé la connexion",
        "the daemon closed the connection",
    )
}

pub fn daemon_connection_lost() -> &'static str {
    pick_static(
        "connexion au daemon perdue",
        "lost connection to the daemon",
    )
}

pub fn invalid_handshake() -> &'static str {
    pick_static(
        "handshake invalide : le pair n'utilise pas le protocole lazyshell",
        "invalid handshake: the peer does not speak the lazyshell protocol",
    )
}

pub fn message_too_large(bytes: u32) -> String {
    pick(
        format!("message trop volumineux ({bytes} octets)"),
        format!("message too large ({bytes} bytes)"),
    )
}

// --- Lancement du daemon ---

pub fn log_open_failed(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("ouverture du journal impossible : {path}"),
        format!("cannot open the log file: {path}"),
    )
}

pub fn daemon_spawn_failed() -> &'static str {
    pick_static("lancement du daemon impossible", "cannot start the daemon")
}

pub fn daemon_exited_at_start(status: &dyn Display) -> String {
    pick(
        format!("le daemon s'est arrêté au démarrage ({status})"),
        format!("the daemon exited during startup ({status})"),
    )
}

pub fn daemon_not_responding(secs: u64) -> String {
    pick(
        format!("le daemon ne répond pas après {secs} s"),
        format!("the daemon is not responding after {secs} s"),
    )
}

pub fn see_log(why: &str, path: &Path) -> String {
    let path = path.display();
    pick(
        format!("{why} ; journal : {path}"),
        format!("{why}; log: {path}"),
    )
}

pub fn lock_open_failed(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("ouverture du verrou impossible : {path}"),
        format!("cannot open the lock file: {path}"),
    )
}

pub fn daemon_already_active(socket: &Path) -> String {
    let socket = socket.display();
    pick(
        format!("un daemon est déjà actif pour ce projet : {socket}"),
        format!("a daemon is already active for this project: {socket}"),
    )
}

pub fn socket_create_failed(path: &Path) -> String {
    let path = path.display();
    pick(
        format!("création de la socket impossible : {path}"),
        format!("cannot create the socket: {path}"),
    )
}

// --- Sessions ---

pub fn reload_blocked(names: &str) -> String {
    pick(
        format!("rechargement refusé : sessions absentes de la config mais actives : {names}"),
        format!("reload refused: sessions removed from the config but still active: {names}"),
    )
}

pub fn unknown_target() -> &'static str {
    pick_static("cible inconnue", "unknown target")
}

pub fn no_run(name: &str) -> String {
    pick(
        format!("{name} : aucune exécution"),
        format!("{name}: no run"),
    )
}

pub fn unknown_session(name: &str) -> String {
    pick(
        format!("session inconnue : {name}"),
        format!("unknown session: {name}"),
    )
}

pub fn sessions_still_active(config: &str, secs: u64) -> String {
    pick(
        format!("{config} : sessions toujours actives après {secs} s"),
        format!("{config}: sessions still active after {secs} s"),
    )
}

// --- Mise à jour ---

pub fn exe_dir_not_found() -> &'static str {
    pick_static(
        "dossier de l'exécutable introuvable",
        "executable directory not found",
    )
}

pub fn sh_not_found(err: &dyn Display) -> String {
    pick(
        format!("sh introuvable : {err}"),
        format!("sh not found: {err}"),
    )
}

pub fn update_failed() -> &'static str {
    pick_static("échec de la mise à jour", "update failed")
}

pub fn curl_not_found(err: &dyn Display) -> String {
    pick(
        format!("curl introuvable : {err}"),
        format!("curl not found: {err}"),
    )
}

pub fn download_failed(url: &str) -> String {
    pick(
        format!("téléchargement impossible : {url}"),
        format!("download failed: {url}"),
    )
}

pub fn latest_release_unknown(url: &str) -> String {
    pick(
        format!("dernière release introuvable : {url}"),
        format!("cannot find the latest release: {url}"),
    )
}

pub fn invalid_version(version: &str) -> String {
    pick(
        format!("version illisible : {version} (attendu : v1.2.3)"),
        format!("unreadable version: {version} (expected: v1.2.3)"),
    )
}

pub fn already_up_to_date(current: &str) -> String {
    pick(
        format!("la version {current} est déjà installée"),
        format!("version {current} is already installed"),
    )
}

pub fn downgrade(current: &str, target: &str) -> String {
    pick(
        format!("{target} est plus ancienne que la version installée ({current})"),
        format!("{target} is older than the installed version ({current})"),
    )
}

pub fn use_force(error: &str) -> String {
    pick(
        format!("{error} (--force pour passer outre)"),
        format!("{error} (use --force to override)"),
    )
}

pub fn ignored_by_force(error: &str) -> String {
    pick(
        format!("ignoré (--force) : {error}"),
        format!("ignored (--force): {error}"),
    )
}

pub fn daemons_running(daemons: &[String]) -> String {
    let daemons = daemons.join(", ");
    pick(
        format!("des daemons tournent : {daemons}"),
        format!("daemons are running: {daemons}"),
    )
}

pub fn update_from_session() -> &'static str {
    pick_static(
        "impossible depuis une session lazyshell : arrêter son daemon interromprait la mise à jour ; relance la commande hors de lazyshell",
        "not possible from a lazyshell session: stopping its daemon would interrupt the update; run the command outside lazyshell",
    )
}

pub fn update_available(current: &str, target: &str) -> String {
    pick(
        format!("version {target} disponible (installée : {current})"),
        format!("version {target} is available (installed: {current})"),
    )
}

pub fn archive_not_published(archive: &str, url: &str) -> String {
    pick(
        format!("{archive} absente de la release : {url}"),
        format!("{archive} is not part of the release: {url}"),
    )
}

pub fn using_main_script(tag: &str) -> String {
    pick(
        format!("{tag} n'a pas de script d'installation : celui de main est utilisé"),
        format!("{tag} has no install script: using the one from main"),
    )
}

pub fn sessions_unknown(config: &str) -> String {
    pick(
        format!("{config} : sessions inconnues, seul le daemon sera relancé"),
        format!("{config}: unknown sessions, only the daemon will be restarted"),
    )
}

pub fn restart_failed(what: &str) -> String {
    pick(
        format!("non relancé : {what}"),
        format!("not restarted: {what}"),
    )
}

// --- Journal du daemon ---

pub fn log_daemon_started(pid: u32, socket: &Path) -> String {
    let socket = socket.display();
    pick(
        format!("démarré (pid {pid}, socket {socket})"),
        format!("started (pid {pid}, socket {socket})"),
    )
}

pub fn log_stop_signal() -> &'static str {
    pick_static(
        "signal d'arrêt reçu : arrêt des sessions",
        "stop signal received: stopping sessions",
    )
}

pub fn log_idle(secs: u64) -> String {
    pick(
        format!("inactif depuis {secs} s : arrêt"),
        format!("idle for {secs} s: stopping"),
    )
}

pub fn log_stop_requested() -> &'static str {
    pick_static("arrêt demandé", "stop requested")
}

pub fn probe_attempt_abandoned(secs: u64, command: &str) -> String {
    pick(
        format!("essai de sonde abandonné après {secs} s : {command}"),
        format!("probe attempt abandoned after {secs} s: {command}"),
    )
}

pub fn probe_timed_out(secs: u64, command: &str) -> String {
    pick(
        format!("sonde expirée après {secs} s : {command}"),
        format!("probe timed out after {secs} s: {command}"),
    )
}

pub fn probe_spawn_failed(err: &dyn Display) -> String {
    pick(
        format!("sonde impossible à lancer : {err}"),
        format!("cannot run the probe: {err}"),
    )
}
