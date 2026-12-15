//! Aide de la ligne de commande (`--help`) et erreurs de saisie des arguments.

use super::pick_static;

// --- Habillage généré par clap ---

/// Titre de la ligne d'usage, deux-points compris.
pub fn usage_heading() -> &'static str {
    pick_static("Usage :", "Usage:")
}

/// Les titres de section n'ont pas de deux-points : clap les ajoute (d'où l'espace en français).
pub fn arguments_heading() -> &'static str {
    pick_static("Arguments ", "Arguments")
}

pub fn options_heading() -> &'static str {
    pick_static("Options ", "Options")
}

pub fn commands_heading() -> &'static str {
    pick_static("Commandes ", "Commands")
}

/// Les deux formes de la commande sans sous-commande ; la seconde ligne s'aligne sur la première.
pub fn root_usage() -> &'static str {
    pick_static(
        "lazyshell [CHEMIN]\n        lazyshell <COMMANDE>",
        "lazyshell [PATH]\n       lazyshell <COMMAND>",
    )
}

pub fn help_flag() -> &'static str {
    pick_static("Affiche l'aide", "Print help")
}

pub fn version_flag() -> &'static str {
    pick_static("Affiche la version", "Print version")
}

// --- Noms des valeurs ---

pub fn command_value() -> &'static str {
    pick_static("COMMANDE", "COMMAND")
}

pub fn path_value() -> &'static str {
    pick_static("CHEMIN", "PATH")
}

pub fn name_value() -> &'static str {
    pick_static("NOM", "NAME")
}

pub fn criterion_value() -> &'static str {
    pick_static("CRITERE", "CRITERION")
}

// --- Commandes et arguments ---

pub fn about() -> &'static str {
    pick_static(
        "Gestionnaire de processus shell en TUI : sans sous-commande, ouvre la TUI du daemon du projet",
        "Shell process manager with a TUI: without a subcommand, opens the TUI of the project daemon",
    )
}

pub fn config_path() -> &'static str {
    pick_static(
        "Fichier de config, ou dossier contenant lazyshell.yml (défaut : dossier courant)",
        "Config file, or directory containing lazyshell.yml (default: current directory)",
    )
}

pub fn daemon() -> &'static str {
    pick_static(
        "Lance le daemon du projet au premier plan (la TUI le lance seule en arrière-plan)",
        "Run the project daemon in the foreground (the TUI starts it in the background itself)",
    )
}

pub fn daemon_auto_exit() -> &'static str {
    pick_static(
        "S'arrête seul quand plus aucune session n'est active et qu'aucun client n'est connecté",
        "Exit once no session is active and no client is connected",
    )
}

pub fn status() -> &'static str {
    pick_static(
        "Affiche l'état des sessions du daemon",
        "Show the state of the daemon sessions",
    )
}

pub fn ps() -> &'static str {
    pick_static(
        "Affiche en arbre les sessions en cours, sous chaque daemon actif",
        "Show running sessions as a tree, under each active daemon",
    )
}

pub fn ps_path() -> &'static str {
    pick_static(
        "Se limite au daemon de ce projet : fichier de config, ou dossier (défaut : tous)",
        "Only the daemon of this project: config file or directory (default: all)",
    )
}

pub fn ps_all() -> &'static str {
    pick_static(
        "Affiche aussi tous les sous-processus des sessions",
        "Also show every child process of the sessions",
    )
}

pub fn ps_port() -> &'static str {
    pick_static(
        "N'affiche que les sessions qui écoutent sur ce port TCP (code de sortie 1 sinon)",
        "Only show sessions listening on this TCP port (exit code 1 if none)",
    )
}

pub fn ps_long() -> &'static str {
    pick_static(
        "Ajoute les colonnes du groupe et de la durée d'exécution",
        "Add the group and uptime columns",
    )
}

pub fn ps_sort() -> &'static str {
    pick_static(
        "Classe les sessions de chaque daemon, de la plus gourmande à la moins gourmande : cpu (CPU de la session) ou mem (mémoire de tous ses processus)",
        "Sort the sessions of each daemon, heaviest first: cpu (session CPU) or mem (memory of all its processes)",
    )
}

pub fn ps_no_trunc() -> &'static str {
    pick_static(
        "Ne coupe pas les commandes à la largeur du terminal",
        "Do not truncate commands to the terminal width",
    )
}

pub fn ps_json() -> &'static str {
    pick_static(
        "Sortie JSON, avec tous les champs, pour un script ou un agent",
        "JSON output with every field, for a script or an agent",
    )
}

pub fn kill() -> &'static str {
    pick_static(
        "Arrête toutes les sessions en cours d'une config (défaut : dossier courant)",
        "Stop all running sessions of a config (default: current directory)",
    )
}

pub fn kill_all() -> &'static str {
    pick_static(
        "Vise les sessions de toutes les configs",
        "Target the sessions of every config",
    )
}

pub fn start() -> &'static str {
    pick_static(
        "Lance une session ou un groupe",
        "Start a session or a group",
    )
}

pub fn stop() -> &'static str {
    pick_static(
        "Arrête une session ou un groupe",
        "Stop a session or a group",
    )
}

pub fn restart() -> &'static str {
    pick_static(
        "Relance une session ou un groupe",
        "Restart a session or a group",
    )
}

pub fn target_name() -> &'static str {
    pick_static(
        "Nom de la session (ou du groupe avec --group)",
        "Session name (or group name with --group)",
    )
}

pub fn target_group() -> &'static str {
    pick_static(
        "Vise un groupe au lieu d'une session",
        "Target a group instead of a session",
    )
}

pub fn logs() -> &'static str {
    pick_static(
        "Affiche la sortie d'une session sur stdout (texte brut), pour un script ou un agent",
        "Print the output of a session to stdout (plain text), for a script or an agent",
    )
}

pub fn session_name() -> &'static str {
    pick_static("Nom de la session", "Session name")
}

pub fn logs_follow() -> &'static str {
    pick_static(
        "Reste à l'écoute de la suite, comme `tail -f` (s'arrête quand l'exécution se termine)",
        "Keep following the output, like `tail -f` (ends when the run ends)",
    )
}

pub fn logs_lines() -> &'static str {
    pick_static(
        "Se limite aux N dernières lignes de l'historique (défaut : tout l'historique conservé)",
        "Only the last N lines of history (default: all retained history)",
    )
}

pub fn logs_raw() -> &'static str {
    pick_static(
        "Conserve les séquences d'échappement ANSI (couleurs, curseur) telles qu'émises",
        "Keep ANSI escape sequences (colors, cursor) as emitted",
    )
}

pub fn filter_value() -> &'static str {
    pick_static("FILTRE", "FILTER")
}

pub fn logs_filter() -> &'static str {
    pick_static(
        "Ne garde que les lignes passant le filtre nommé du `lazyshell.yml` (répétable : tous doivent passer), avant `-n`",
        "Only keep the lines passing the named filter from `lazyshell.yml` (repeatable: all must pass), applied before `-n`",
    )
}

pub fn logs_list_filters() -> &'static str {
    pick_static(
        "Liste les filtres disponibles (ceux de la session si elle est donnée) et quitte",
        "List the available filters (those of the session if given) and exit",
    )
}

pub fn attach() -> &'static str {
    pick_static(
        "Se connecte au terminal d'une session, clavier compris (Ctrl+] ou Ctrl+P Ctrl+Q pour se détacher, la session continue)",
        "Attach to a session's terminal, keyboard included (Ctrl+] or Ctrl+P Ctrl+Q to detach, the session keeps running)",
    )
}

pub fn env() -> &'static str {
    pick_static(
        "Affiche les variables d'environnement injectées dans une session (`CLÉ=valeur`)",
        "Show the environment variables injected into a session (`KEY=value`)",
    )
}

pub fn reload() -> &'static str {
    pick_static(
        "Relit le fichier de config et l'applique au daemon en cours",
        "Reread the config file and apply it to the running daemon",
    )
}

pub fn up() -> &'static str {
    pick_static(
        "Lance le daemon du projet en arrière-plan, sans la TUI (il tourne jusqu'à `down`)",
        "Start the project daemon in the background, without the TUI (runs until `down`)",
    )
}

pub fn api() -> &'static str {
    pick_static(
        "Relie stdin/stdout à l'API JSON du daemon (pour un IDE ou un script, ex. depuis Windows via wsl.exe)",
        "Bridge stdin/stdout to the daemon's JSON API (for an IDE or a script, e.g. from Windows through wsl.exe)",
    )
}

pub fn down() -> &'static str {
    pick_static(
        "Arrête toutes les sessions puis le daemon",
        "Stop all sessions, then the daemon",
    )
}

pub fn shutdown() -> &'static str {
    pick_static(
        "Arrête tous les daemons et leurs sessions, tous projets confondus",
        "Stop every daemon and its sessions, across all projects",
    )
}

pub fn update() -> &'static str {
    pick_static(
        "Met à jour lazyshell vers la dernière release (relance le script d'installation)",
        "Update lazyshell to the latest release (runs the install script again)",
    )
}

pub fn update_version() -> &'static str {
    pick_static(
        "Tag à installer (ex. v0.2.0) ; défaut : la dernière release",
        "Tag to install (e.g. v0.2.0); default: the latest release",
    )
}

pub fn update_force() -> &'static str {
    pick_static(
        "Ignore les contrôles de version ; arrête tous les daemons, puis les relance",
        "Ignore version checks; stop every daemon, then restart them",
    )
}

pub fn update_check() -> &'static str {
    pick_static(
        "Indique seulement si une version plus récente existe, sans rien installer",
        "Only tell whether a newer version exists, without installing anything",
    )
}

pub fn help() -> &'static str {
    pick_static(
        "Affiche l'aide de lazyshell ou d'une commande",
        "Print help for lazyshell or one of its commands",
    )
}

pub fn help_command() -> &'static str {
    pick_static("Commande à décrire", "Command to describe")
}

// --- Erreurs de saisie ---

pub fn invalid_port() -> &'static str {
    pick_static(
        "port attendu entre 1 et 65535",
        "expected a port between 1 and 65535",
    )
}

pub fn invalid_count() -> &'static str {
    pick_static(
        "nombre entier positif attendu",
        "expected a non-negative integer",
    )
}
