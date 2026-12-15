//! Tous les textes affichés à l'utilisateur (TUI, CLI, aide, erreurs et journal du daemon), en
//! français et en anglais : aucun texte à lire ne s'écrit ailleurs.

mod errors;
pub mod help;
mod usage;

pub use errors::*;
pub use usage::*;

use std::sync::OnceLock;
use std::time::Duration;

use serde::Deserialize;

use crate::daemon::{Cause, Wait};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum Lang {
    #[serde(rename = "fr")]
    Fr,
    #[default]
    #[serde(rename = "en")]
    En,
}

static LANG: OnceLock<Lang> = OnceLock::new();

/// À appeler une fois au démarrage ; sans appel, l'anglais est utilisé.
pub fn init(lang: Lang) {
    let _ = LANG.set(lang);
}

pub fn lang() -> Lang {
    LANG.get().copied().unwrap_or_default()
}

fn pick(fr: String, en: String) -> String {
    match lang() {
        Lang::Fr => fr,
        Lang::En => en,
    }
}

fn pick_static(fr: &'static str, en: &'static str) -> &'static str {
    match lang() {
        Lang::Fr => fr,
        Lang::En => en,
    }
}

// --- États des sessions ---

pub fn stopped() -> &'static str {
    pick_static("arrêtée", "stopped")
}

pub fn stopping() -> &'static str {
    pick_static("arrêt…", "stopping…")
}

pub fn finished() -> &'static str {
    pick_static("terminée", "finished")
}

pub fn failed(code: i32) -> String {
    pick(format!("échec ({code})"), format!("failed ({code})"))
}

pub fn running(secs: u64) -> String {
    let uptime = crate::app::format_duration(secs);
    pick(
        format!("en cours ({uptime})"),
        format!("running ({uptime})"),
    )
}

pub fn starting() -> &'static str {
    pick_static("démarrage…", "starting…")
}

pub fn not_ready() -> &'static str {
    pick_static("pas prête", "not ready")
}

pub fn waiting() -> &'static str {
    pick_static("en attente", "waiting")
}

pub fn blocked() -> &'static str {
    pick_static("bloquée", "blocked")
}

/// `3`, ou `3/5` avec un maximum.
fn attempt_of(attempt: u32, max: Option<u32>) -> String {
    match max {
        Some(max) => format!("{attempt}/{max}"),
        None => attempt.to_string(),
    }
}

/// Relance automatique prévue ; le temps restant est arrondi à la seconde supérieure.
pub fn restarting(delay: Duration, attempt: u32, max: Option<u32>) -> String {
    let secs = delay.as_millis().div_ceil(1000);
    let attempt = attempt_of(attempt, max);
    pick(
        format!("relance dans {secs}s (#{attempt})"),
        format!("restarting in {secs}s (#{attempt})"),
    )
}

pub fn gave_up(restarts: u32) -> String {
    let s = if restarts > 1 { "s" } else { "" };
    pick(
        format!("abandon après {restarts} relance{s}"),
        format!("gave up after {restarts} restart{s}"),
    )
}

/// Ligne écrite dans la sortie en tête d'une exécution relancée automatiquement.
pub fn restart_notice(code: i32, attempt: u32, max: Option<u32>) -> String {
    let attempt = attempt_of(attempt, max);
    pick(
        format!("relance auto (code {code}, essai {attempt})"),
        format!("auto restart (exit code {code}, attempt {attempt})"),
    )
}

pub fn restart_gave_up_notice(restarts: u32, code: i32) -> String {
    format!(
        "{} {}",
        gave_up(restarts),
        pick(format!("(code {code})"), format!("(exit code {code})"))
    )
}

/// Ce qui retient le démarrage d'une session, en une phrase.
pub fn wait_reason(wait: &Wait) -> String {
    match wait {
        Wait::On(names) => {
            let names = names.join(", ");
            pick(format!("attend {names}"), format!("waiting for {names}"))
        }
        Wait::Blocked { dependency, cause } => {
            let cause = match cause {
                Cause::NotStarted => stopped().to_string(),
                Cause::Exited(0) => finished().to_string(),
                Cause::Exited(code) => failed(*code),
                Cause::NotReady => {
                    pick_static("pas prête (délai dépassé)", "not ready (timed out)").to_string()
                }
                Cause::Blocked => blocked().to_string(),
                Cause::Changed => pick_static(
                    "modifiée depuis sa dernière réussite",
                    "changed since it last succeeded",
                )
                .to_string(),
                Cause::Restarting { attempt, max } => {
                    let attempt = attempt_of(*attempt, *max);
                    pick(
                        format!("relance auto, essai {attempt}"),
                        format!("auto restart, attempt {attempt}"),
                    )
                }
                Cause::GaveUp(restarts) => gave_up(*restarts),
            };
            pick(
                format!("bloquée par {dependency} : {cause}"),
                format!("blocked by {dependency}: {cause}"),
            )
        }
        Wait::LaunchFailed(error) => pick(
            format!("lancement impossible : {error}"),
            format!("launch failed: {error}"),
        ),
    }
}

// --- CLI ---

pub fn no_session_running() -> &'static str {
    pick_static("aucune session en cours", "no session running")
}

pub fn no_daemon_running() -> &'static str {
    pick_static(
        "aucun daemon actif et aucun lazyshell.yml trouvé",
        "no active daemon and no lazyshell.yml found",
    )
}

pub fn no_active_daemon() -> &'static str {
    pick_static("aucun daemon actif", "no active daemon")
}

pub fn no_session_on_port(port: u16) -> String {
    pick(
        format!("aucune session n'écoute sur le port {port}"),
        format!("no session listening on port {port}"),
    )
}

/// Mention d'un daemon qui ne fait tourner aucune session.
pub fn no_process() -> &'static str {
    pick_static("aucun processus", "no process")
}

// Titres des colonnes de `ps`.

pub fn ps_process_column() -> &'static str {
    pick_static("PROCESSUS", "PROCESS")
}

pub fn ps_group_column() -> &'static str {
    pick_static("GROUPE", "GROUP")
}

pub fn ps_uptime_column() -> &'static str {
    pick_static("DURÉE", "UPTIME")
}

pub fn ps_memory_column() -> &'static str {
    pick_static("MÉMOIRE", "MEMORY")
}

pub fn ps_command_column() -> &'static str {
    pick_static("COMMANDE", "COMMAND")
}

pub fn status_header(state_width: usize) -> String {
    pick(
        format!(
            "{:<14} {:<20} {:<state_width$} {:>7} {:>6} {:>9}  PORTS",
            "GROUPE", "SESSION", "ÉTAT", "PID", "CPU", "MÉMOIRE"
        ),
        format!(
            "{:<14} {:<20} {:<state_width$} {:>7} {:>6} {:>9}  PORTS",
            "GROUP", "SESSION", "STATE", "PID", "CPU", "MEMORY"
        ),
    )
}

pub fn still_running() -> &'static str {
    pick_static("toujours en cours", "still running")
}

/// Bilan d'un `shutdown` incomplet : daemons ou sessions qui ont survécu.
pub fn still_running_after_shutdown(remaining: &[String]) -> String {
    let remaining = remaining.join(", ");
    pick(
        format!("arrêt incomplet, toujours en cours : {remaining}"),
        format!("incomplete shutdown, still running: {remaining}"),
    )
}

pub fn session_stopped(config: &str, name: &str) -> String {
    pick(
        format!("{config} : {name} arrêtée"),
        format!("{config}: {name} stopped"),
    )
}

// --- TUI ---

pub fn up_header(path: &str) -> String {
    pick(format!("[+] Démarrage {path}"), format!("[+] Up {path}"))
}

pub fn down_header(path: &str) -> String {
    pick(format!("[+] Arrêt {path}"), format!("[+] Down {path}"))
}

pub fn daemon_started() -> &'static str {
    pick_static("démarré", "started")
}

pub fn session_started() -> &'static str {
    pick_static("démarrée", "started")
}

pub fn daemon_already_running() -> &'static str {
    pick_static("déjà lancé", "already running")
}

pub fn daemon_stopped() -> &'static str {
    pick_static("arrêté", "stopped")
}

pub fn stopping_all() -> &'static str {
    pick_static("Arrêt de toutes les sessions…", "Stopping all sessions…")
}

pub fn config_reloaded(summary: &str) -> String {
    pick(
        format!("Config rechargée : {summary}"),
        format!("Config reloaded: {summary}"),
    )
}

pub fn reload_refused(err: &dyn std::fmt::Display) -> String {
    pick(
        format!("Rechargement refusé : {err}"),
        format!("Reload refused: {err}"),
    )
}

pub fn no_search() -> &'static str {
    pick_static(
        "Aucune recherche en cours (/ pour chercher)",
        "No search in progress (/ to search)",
    )
}

pub fn no_match(query: &str) -> String {
    pick(
        format!("Aucune occurrence de « {query} »"),
        format!("No match for \"{query}\""),
    )
}

pub fn no_other_match() -> &'static str {
    pick_static(
        "Pas d'autre occurrence dans ce sens",
        "No other match in this direction",
    )
}

pub fn search_prompt(input: &str) -> String {
    pick(
        format!("/{input}█   Entrée valider  Échap annuler"),
        format!("/{input}█   Enter confirm  Esc cancel"),
    )
}

pub fn attach_needs_terminal() -> &'static str {
    pick_static(
        "attach demande un terminal : l'entrée et la sortie ne doivent pas être redirigées",
        "attach needs a terminal: neither input nor output may be redirected",
    )
}

pub fn attach_detached(name: &str) -> String {
    pick(
        format!("[lazyshell] détaché de {name} (la session continue)"),
        format!("[lazyshell] detached from {name} (the session keeps running)"),
    )
}

pub fn attach_ended(name: &str) -> String {
    pick(
        format!("[lazyshell] {name} s'est terminée"),
        format!("[lazyshell] {name} has ended"),
    )
}

pub fn tab_terminal() -> &'static str {
    pick_static("Terminal", "Terminal")
}

pub fn terminal_hint() -> &'static str {
    pick_static(
        "Onglet Terminal : toutes les touches vont à la session   Ctrl+] ou Ctrl+P Ctrl+Q pour revenir à la sortie",
        "Terminal tab: every key goes to the session   Ctrl+] or Ctrl+P Ctrl+Q to go back to the output",
    )
}

pub fn terminal_needs_running() -> &'static str {
    pick_static(
        "Le terminal demande une session en cours d'exécution (s pour la lancer)",
        "The terminal needs a running session (s to start it)",
    )
}

pub fn terminal_needs_no_filter() -> &'static str {
    pick_static(
        "Retire le filtre de sortie (F) pour utiliser le terminal",
        "Remove the output filter (F) to use the terminal",
    )
}

pub fn footer_hints() -> &'static str {
    pick_static(
        "1/2 panneau  j/k naviguer  s lancer  x arrêter  r relancer  / chercher  i terminal  F filtre  w wrap  f plein écran  L recharger  ? aide  q quitter",
        "1/2 panel  j/k navigate  s start  x stop  r restart  / search  i terminal  F filter  w wrap  f fullscreen  L reload  ? help  q quit",
    )
}

pub fn filter_picker_title() -> &'static str {
    pick_static(" Filtre de la sortie ", " Output filter ")
}

pub fn filter_picker_hint() -> &'static str {
    pick_static(
        "j/k choisir  Entrée valider  Échap annuler",
        "j/k choose  Enter apply  Esc cancel",
    )
}

pub fn filter_none_entry() -> &'static str {
    pick_static("(aucun : toute la sortie)", "(none: all the output)")
}

pub fn no_filter_defined() -> &'static str {
    pick_static(
        "Aucun filtre défini : ajoute `filters:` dans le lazyshell.yml",
        "No filter defined: add `filters:` to lazyshell.yml",
    )
}

pub fn filter_applied(name: &str) -> String {
    pick(
        format!("Filtre « {name} » actif (F pour changer)"),
        format!("Filter \"{name}\" on (F to change)"),
    )
}

pub fn filter_cleared() -> &'static str {
    pick_static("Filtre retiré", "Filter off")
}

pub fn filter_gone(name: &str) -> String {
    pick(
        format!("Filtre « {name} » absent de la config rechargée : retiré"),
        format!("Filter \"{name}\" is not in the reloaded config: removed"),
    )
}

pub fn filter_tag(name: &str) -> String {
    pick(format!("filtre : {name}"), format!("filter: {name}"))
}

pub fn sessions_title() -> &'static str {
    pick_static(" Sessions ", " Sessions ")
}

pub fn daemons_title() -> &'static str {
    pick_static(" Projets ", " Projects ")
}

pub fn daemon_running(count: usize) -> String {
    match count {
        0 => "—".to_string(),
        n => pick(format!("{n} en cours"), format!("{n} running")),
    }
}

pub fn daemon_switched(label: &str) -> String {
    pick(format!("projet : {label}"), format!("project: {label}"))
}

pub fn daemon_empty(label: &str) -> String {
    pick(
        format!("{label} : aucune session dans ce projet"),
        format!("{label}: no session in this project"),
    )
}

pub fn command_title() -> &'static str {
    pick_static(" Commande ", " Command ")
}

pub fn tab_output() -> &'static str {
    pick_static("Sortie", "Output")
}

pub fn tab_env() -> &'static str {
    pick_static("Env", "Env")
}

pub fn tab_usage() -> &'static str {
    pick_static("Conso", "Usage")
}

pub fn usage_pid() -> &'static str {
    "PID"
}

pub fn usage_cpu() -> &'static str {
    "CPU"
}

pub fn usage_memory() -> &'static str {
    pick_static("Mémoire", "Memory")
}

pub fn usage_ports() -> &'static str {
    "Ports"
}

pub fn usage_uptime() -> &'static str {
    pick_static("En marche", "Uptime")
}

pub fn usage_empty() -> &'static str {
    pick_static(
        "Session arrêtée : aucune consommation à afficher",
        "Session stopped: no usage to show",
    )
}

pub fn env_empty() -> &'static str {
    pick_static(
        "Aucune variable définie pour cette session",
        "No variables set for this session",
    )
}

pub fn help_title() -> &'static str {
    pick_static(" Aide ", " Help ")
}

pub fn session_stopped_hint() -> &'static str {
    pick_static(
        "Session arrêtée — s pour la lancer",
        "Session stopped — press s to start it",
    )
}

const HELP_FR: &str = "\
1 / 2      panneau Projets / Sessions (Entrée ou clic : changer de projet)
j/k ↑/↓    session (ou projet) suivant / précédent
s          lancer
x          arrêter (SIGTERM, puis SIGKILL après 10 s)
r          relancer
S / X / R  lancer / arrêter / relancer tout le groupe
PgUp/PgDn  défiler la sortie
molette    défiler la sortie
glisser    sélectionner et copier le texte du panneau
g / G      début de l'historique / retour au direct
Tab / clic basculer entre les onglets Sortie, Terminal, Env et Conso
w          soft-wrap on/off (off : lignes tronquées)
f          plein écran on/off (Échap : quitter)
←/→        défiler horizontalement (wrap off)
i / Entrée onglet Terminal : les touches vont à la session (Ctrl+] ou Ctrl+P Ctrl+Q : sortir)
/          chercher dans la sortie (Entrée : occurrence la plus récente)
n / N      occurrence plus ancienne / plus récente   Échap : effacer
F          filtrer la sortie (filtres du lazyshell.yml)
L          recharger la config (sessions en cours inchangées)
~          (dans la liste) config modifiée : relancer pour l'appliquer
↻N         (dans la liste) N relances automatiques d'affilée
q          quitter la TUI (les sessions continuent)
Q          arrêter toutes les sessions et le daemon

Touche quelconque pour fermer.";

const HELP_EN: &str = "\
1 / 2      Projects / Sessions panel (Enter or click: switch project)
j/k ↑/↓    next / previous session (or project)
s          start
x          stop (SIGTERM, then SIGKILL after 10 s)
r          restart
S / X / R  start / stop / restart the whole group
PgUp/PgDn  scroll the output
wheel      scroll the output
drag       select and copy the panel text
g / G      top of history / back to live
Tab / click switch between the Output, Terminal, Env and Usage tabs
w          soft-wrap on/off (off: lines truncated)
f          fullscreen on/off (Esc: leave)
←/→        scroll horizontally (wrap off)
i / Enter  Terminal tab: keys go to the session (Ctrl+] or Ctrl+P Ctrl+Q: leave)
/          search the output (Enter: most recent match)
n / N      older / newer match   Esc: clear
F          filter the output (filters from lazyshell.yml)
L          reload the config (running sessions unchanged)
~          (in the list) config changed: restart to apply it
↻N         (in the list) N automatic restarts in a row
q          quit the TUI (sessions keep running)
Q          stop all sessions and the daemon

Press any key to close.";

pub fn wrap_state(on: bool) -> &'static str {
    match on {
        true => pick_static("Soft-wrap activé", "Soft-wrap on"),
        false => pick_static(
            "Soft-wrap désactivé (←/→ pour défiler)",
            "Soft-wrap off (←/→ to scroll)",
        ),
    }
}

pub fn fullscreen_state(on: bool) -> &'static str {
    match on {
        true => pick_static(
            "Plein écran (f ou Échap pour quitter)",
            "Fullscreen (f or Esc to leave)",
        ),
        false => pick_static("Plein écran désactivé", "Fullscreen off"),
    }
}

pub fn copied(chars: usize) -> String {
    pick(
        format!("{chars} caractères copiés"),
        format!("{chars} characters copied"),
    )
}

pub fn nowrap_tag() -> &'static str {
    pick_static("sans wrap", "no wrap")
}

pub fn help_text() -> &'static str {
    pick_static(HELP_FR, HELP_EN)
}

// --- Rapport de rechargement ---

pub fn reload_added() -> &'static str {
    pick_static("ajoutées", "added")
}

pub fn reload_removed() -> &'static str {
    pick_static("retirées", "removed")
}

pub fn reload_changed() -> &'static str {
    pick_static(
        "modifiées (effet au prochain démarrage)",
        "changed (applied on next start)",
    )
}

pub fn reload_restart() -> &'static str {
    pick_static(
        "relance auto modifiée (effet immédiat)",
        "restart policy changed (applied now)",
    )
}

pub fn reload_limits() -> &'static str {
    pick_static("limites de sortie modifiées", "output limits changed")
}

pub fn output_skipped(size: &str) -> String {
    pick(
        format!("{size} de sortie ignorés : lecteur trop lent"),
        format!("{size} of output skipped: reader too slow"),
    )
}

pub fn view_reloaded() -> &'static str {
    pick_static(
        "sortie rechargée : l'affichage avait pris trop de retard",
        "output reloaded: the display had fallen too far behind",
    )
}

pub fn reload_no_change() -> &'static str {
    pick_static("aucun changement", "no changes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_texts_have_the_same_height() {
        // La hauteur de la fenêtre d'aide est fixe : les deux langues doivent tenir dedans.
        assert_eq!(HELP_FR.lines().count(), HELP_EN.lines().count());
    }
}
