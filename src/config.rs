use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, de};

use crate::filter::Filter;
use crate::i18n;

const DEFAULT_FILES: [&str; 2] = ["lazyshell.yml", "lazyshell.yaml"];
/// Longueur maximale (en caractères) d'un `short_title`.
pub const SHORT_TITLE_MAX: usize = 12;
const DEFAULT_READY_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_RESTART_DELAY: Duration = Duration::from_secs(1);
const DEFAULT_RESTART_MAX_DELAY: Duration = Duration::from_secs(60);
const DEFAULT_RESET_AFTER: Duration = Duration::from_secs(10);

#[derive(Debug, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub groups: Vec<GroupConfig>,
    pub shell: Option<String>,
    /// Fichiers d'env (`.env`) appliqués à toutes les sessions.
    #[serde(default)]
    pub env_file: EnvFiles,
    /// Variables en ligne appliquées à toutes les sessions.
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// Filtres de lignes nommés, utilisables par `logs --filter` et la TUI.
    #[serde(default)]
    pub filters: Vec<Filter>,
    pub sessions: Vec<SessionConfig>,
}

/// Niveau de la config qui a donné sa valeur à une variable : le dernier à l'écrire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnvSource {
    Root,
    Group,
    Session,
}

impl EnvSource {
    /// Le mot de la config, identique dans toutes les langues.
    pub fn label(self) -> &'static str {
        match self {
            EnvSource::Root => "root",
            EnvSource::Group => "group",
            EnvSource::Session => "session",
        }
    }
}

/// Un chemin ou une liste de chemins ; les suivants surchargent les précédents.
/// Un fichier absent est ignoré.
#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
pub enum EnvFiles {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}

impl EnvFiles {
    fn paths(&self) -> &[String] {
        match self {
            EnvFiles::None => &[],
            EnvFiles::One(path) => std::slice::from_ref(path),
            EnvFiles::Many(paths) => paths,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct GroupConfig {
    pub name: String,
    /// Fichiers d'env des sessions du groupe ; surchargent ceux de la racine.
    #[serde(default)]
    pub env_file: EnvFiles,
    /// Variables en ligne des sessions du groupe.
    #[serde(default)]
    pub env: HashMap<String, String>,
}

/// Nature d'une session : détermine ce qu'attendent les sessions qui en dépendent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Reste lancée : les dépendants attendent son lancement (ou sa sonde `ready`).
    #[default]
    Service,
    /// Se termine : les dépendants attendent le code de sortie 0.
    Task,
}

/// Sonde de disponibilité d'un service : `command` est rejouée jusqu'à réussir.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadyConfig {
    pub command: String,
    /// Délai, compté depuis le lancement, au-delà duquel le service est déclaré non prêt.
    #[serde(default = "default_ready_timeout", deserialize_with = "duration")]
    pub timeout: Duration,
}

fn default_ready_timeout() -> Duration {
    DEFAULT_READY_TIMEOUT
}

/// `30`, `30s` ou `2m` ; strictement positif.
fn duration<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Seconds(u64),
        Text(String),
    }
    let (value, text) = match Raw::deserialize(deserializer)? {
        Raw::Seconds(seconds) => (Some(seconds), seconds.to_string()),
        Raw::Text(text) => {
            let (number, unit) = match text.strip_suffix('m') {
                Some(number) => (number, 60),
                None => (text.strip_suffix('s').unwrap_or(&text), 1),
            };
            let value = number.parse::<u64>().ok().and_then(|n| n.checked_mul(unit));
            (value, text)
        }
    };
    value
        .filter(|&seconds| seconds > 0 && seconds <= u64::from(u32::MAX))
        .map(Duration::from_secs)
        .ok_or_else(|| de::Error::custom(i18n::invalid_duration(&text)))
}

fn optional_duration<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Duration>, D::Error> {
    duration(deserializer).map(Some)
}

/// Quelles sorties d'un processus entraînent sa relance automatique.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestartPolicy {
    #[default]
    Never,
    /// Code de sortie différent de 0 (signal compris).
    OnFailure,
    /// Toute sortie.
    Always,
}

/// Évolution de l'attente d'une relance à la suivante.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backoff {
    /// Doublée à chaque relance, jusqu'à `max_delay`.
    #[default]
    Exponential,
    /// Toujours `delay`.
    Fixed,
}

/// Relance automatique : `restart: on-failure`, ou un bloc de réglages. Un arrêt demandé
/// par l'utilisateur ne relance jamais.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartConfig {
    pub policy: RestartPolicy,
    /// Nombre maximal de relances d'affilée ; `None` : illimité.
    pub max_restarts: Option<u32>,
    /// Attente avant la première relance.
    pub delay: Duration,
    /// Plafond de l'attente en `backoff: exponential`.
    pub max_delay: Duration,
    pub backoff: Backoff,
    /// Durée de fonctionnement d'un service qui remet le compteur à zéro, si précisée.
    pub reset_after: Option<Duration>,
}

impl Default for RestartConfig {
    fn default() -> Self {
        RestartConfig {
            policy: RestartPolicy::Never,
            max_restarts: None,
            delay: DEFAULT_RESTART_DELAY,
            max_delay: DEFAULT_RESTART_MAX_DELAY,
            backoff: Backoff::default(),
            reset_after: None,
        }
    }
}

impl RestartConfig {
    /// La politique demande-t-elle de relancer après cette sortie ?
    pub fn wants(&self, code: i32) -> bool {
        match self.policy {
            RestartPolicy::Never => false,
            RestartPolicy::OnFailure => code != 0,
            RestartPolicy::Always => true,
        }
    }

    /// Attente avant la relance qui suit `done` relances déjà faites d'affilée.
    pub fn delay_before(&self, done: u32) -> Duration {
        match self.backoff {
            Backoff::Fixed => self.delay,
            Backoff::Exponential => 2u32
                .checked_pow(done)
                .and_then(|factor| self.delay.checked_mul(factor))
                .map_or(self.max_delay, |delay| delay.min(self.max_delay)),
        }
    }

    pub fn reset_after(&self) -> Duration {
        self.reset_after.unwrap_or(DEFAULT_RESET_AFTER)
    }
}

/// Forme détaillée de `restart`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestartBlock {
    policy: RestartPolicy,
    max_restarts: Option<u32>,
    #[serde(default, deserialize_with = "optional_duration")]
    delay: Option<Duration>,
    #[serde(default, deserialize_with = "optional_duration")]
    max_delay: Option<Duration>,
    #[serde(default)]
    backoff: Backoff,
    #[serde(default, deserialize_with = "optional_duration")]
    reset_after: Option<Duration>,
}

impl RestartBlock {
    fn resolve(self) -> Result<RestartConfig, &'static str> {
        if self.max_restarts == Some(0) {
            return Err(i18n::max_restarts_zero());
        }
        let delay = self.delay.unwrap_or(DEFAULT_RESTART_DELAY);
        if self.max_delay.is_some() && self.backoff == Backoff::Fixed {
            return Err(i18n::max_delay_with_fixed_backoff());
        }
        // Par défaut, le plafond ne passe jamais sous la première attente.
        let max_delay = self
            .max_delay
            .unwrap_or_else(|| delay.max(DEFAULT_RESTART_MAX_DELAY));
        if max_delay < delay {
            return Err(i18n::max_delay_below_delay());
        }
        Ok(RestartConfig {
            policy: self.policy,
            max_restarts: self.max_restarts,
            delay,
            max_delay,
            backoff: self.backoff,
            reset_after: self.reset_after,
        })
    }
}

// Écrit à la main : un `enum` `untagged` remplacerait l'erreur précise (clé inconnue,
// durée invalide…) par « aucune variante ne correspond ».
impl<'de> Deserialize<'de> for RestartConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_yaml::Value::deserialize(deserializer)?;
        let config = if value.is_mapping() {
            RestartBlock::deserialize(value)
                .map_err(|err| err.to_string())
                .and_then(|block| block.resolve().map_err(str::to_string))
        } else {
            RestartPolicy::deserialize(value)
                .map(|policy| RestartConfig {
                    policy,
                    ..Default::default()
                })
                .map_err(|err| err.to_string())
        };
        config.map_err(|err| de::Error::custom(i18n::labeled("restart", err)))
    }
}

#[derive(Debug, Deserialize)]
pub struct SessionConfig {
    pub name: String,
    /// Nom affiché par la TUI à la place de `name` (qui reste l'identifiant).
    pub title: Option<String>,
    /// Version courte de `title`, affichée dans la liste quand `title` ne tient pas.
    pub short_title: Option<String>,
    /// Raccourci de `name`, accepté par la CLI (`start`, `stop`, `restart`, `logs`, `env`).
    pub alias: Option<String>,
    pub group: Option<String>,
    pub cwd: Option<String>,
    pub command: String,
    /// Fichiers d'env propres à la session ; surchargent la racine et le groupe.
    #[serde(default)]
    pub env_file: EnvFiles,
    /// Variables en ligne : surchargent tout le reste.
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// Origine de chaque variable de `env`, remplie à la résolution.
    #[serde(skip)]
    pub env_sources: HashMap<String, EnvSource>,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default, rename = "type")]
    pub kind: Kind,
    /// Sessions à lancer, et à attendre, avant celle-ci.
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub ready: Option<ReadyConfig>,
    #[serde(default)]
    pub restart: RestartConfig,
    /// Filtres proposés pour cette session ; vide : tous.
    #[serde(default)]
    pub filters: Vec<String>,
}

impl Config {
    /// Trouve le fichier de config : le chemin lui-même, ou `lazyshell.yml` dans le dossier.
    /// Le chemin renvoyé est absolu : il identifie le projet (socket du daemon).
    pub fn resolve_file(path: &Path) -> Result<PathBuf> {
        let file = if path.is_dir() {
            Self::find_in_ancestors(path).with_context(|| {
                i18n::config_not_found_in_ancestors(&DEFAULT_FILES.join(" / "), path)
            })?
        } else {
            path.to_path_buf()
        };
        file.canonicalize()
            .with_context(|| i18n::config_file_not_found(&file))
    }

    /// Cherche la config dans `dir`, puis dans ses parents jusqu'au dossier personnel (inclus).
    /// Si `dir` n'est pas sous le dossier personnel (ou s'il est inconnu), seul `dir` est examiné :
    /// on ne remonte jamais jusqu'à `/`.
    fn find_in_ancestors(dir: &Path) -> Option<PathBuf> {
        let dir = dir.canonicalize().ok()?;
        let home = std::env::var_os("HOME").and_then(|h| PathBuf::from(h).canonicalize().ok());
        let in_home = home.as_ref().is_some_and(|h| dir.starts_with(h));

        for current in dir.ancestors() {
            if let Some(found) = DEFAULT_FILES
                .iter()
                .map(|n| current.join(n))
                .find(|c| c.is_file())
            {
                return Some(found);
            }
            if !in_home || Some(current) == home.as_deref() {
                break;
            }
        }
        None
    }

    /// Charge la config. Retourne aussi le dossier de base servant à résoudre les `cwd` relatifs.
    pub fn load(path: &Path) -> Result<(Config, PathBuf)> {
        let file = Self::resolve_file(path)?;
        let mut config = Self::parse(&file)?;
        let base = file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        config.resolve_env(&base)?;
        Ok((config, base))
    }

    /// Lit et valide le fichier sans résoudre les fichiers d'env : suffit aux lecteurs qui ne
    /// lancent rien (filtres de `logs` et de la TUI). `file` est déjà résolu.
    pub fn parse(file: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(file).with_context(|| i18n::read_failed(file))?;
        let config: Config =
            serde_yaml::from_str(&text).with_context(|| i18n::invalid_config(file))?;
        config.validate()?;
        Ok(config)
    }

    /// Filtres proposés pour une session : ceux qu'elle déclare, ou tous.
    pub fn filters_for(&self, session: &str) -> Vec<&Filter> {
        let wanted = self
            .sessions
            .iter()
            .find(|s| s.name == self.resolve_name(session))
            .map(|s| s.filters.as_slice())
            .unwrap_or_default();
        self.filters
            .iter()
            .filter(|f| wanted.is_empty() || wanted.contains(&f.name))
            .collect()
    }

    /// Nom de la session désignée par `input` : un `name`, ou un `alias` (le `name` prime).
    /// Une entrée inconnue est rendue telle quelle : le daemon refusera.
    pub fn resolve_name<'a>(&'a self, input: &'a str) -> &'a str {
        if self.sessions.iter().any(|s| s.name == input) {
            return input;
        }
        self.sessions
            .iter()
            .find(|s| s.alias.as_deref() == Some(input))
            .map_or(input, |s| s.name.as_str())
    }

    /// Fusionne dans `env` de chaque session, niveau après niveau : racine, puis groupe, puis
    /// session ; à chaque niveau, les fichiers puis les variables en ligne.
    /// Les chemins relatifs partent du dossier de la config.
    fn resolve_env(&mut self, base: &Path) -> Result<()> {
        type Env = HashMap<String, (String, EnvSource)>;
        fn layer(
            env: &mut Env,
            source: EnvSource,
            base: &Path,
            files: &EnvFiles,
            inline: &HashMap<String, String>,
        ) -> Result<()> {
            let mut vars = HashMap::new();
            for path in files.paths() {
                vars.extend(crate::envfile::load(&base.join(path))?);
            }
            vars.extend(inline.clone());
            env.extend(vars.into_iter().map(|(k, v)| (k, (v, source))));
            Ok(())
        }

        let mut global = Env::new();
        layer(
            &mut global,
            EnvSource::Root,
            base,
            &self.env_file,
            &self.env,
        )?;
        for session in &mut self.sessions {
            let mut env = global.clone();
            for group in &self.groups {
                if session.group.as_ref() == Some(&group.name) {
                    layer(
                        &mut env,
                        EnvSource::Group,
                        base,
                        &group.env_file,
                        &group.env,
                    )?;
                }
            }
            let (files, inline) = (&session.env_file, &session.env);
            layer(&mut env, EnvSource::Session, base, files, inline)?;
            session.env_sources = env.iter().map(|(k, v)| (k.clone(), v.1)).collect();
            session.env = env.into_iter().map(|(k, v)| (k, v.0)).collect();
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.sessions.is_empty() {
            bail!(i18n::no_session_defined());
        }
        let mut seen = HashSet::new();
        for session in &self.sessions {
            if !seen.insert(&session.name) {
                bail!(i18n::duplicate_session(&session.name));
            }
        }
        self.validate_labels()?;
        let mut filter_names = HashSet::new();
        for filter in &self.filters {
            if !filter_names.insert(&filter.name) {
                bail!(i18n::duplicate_filter(&filter.name));
            }
        }
        for session in &self.sessions {
            if let Some(unknown) = session.filters.iter().find(|f| !filter_names.contains(f)) {
                bail!(i18n::unknown_filter_in_session(&session.name, unknown));
            }
            if session.kind == Kind::Task && session.ready.is_some() {
                bail!(i18n::ready_on_task(&session.name));
            }
            if session.kind == Kind::Task {
                if session.restart.policy == RestartPolicy::Always {
                    bail!(i18n::restart_always_on_task(&session.name));
                }
                if session.restart.reset_after.is_some() {
                    bail!(i18n::reset_after_on_task(&session.name));
                }
            }
            if let Some(unknown) = session.depends_on.iter().find(|d| !seen.contains(d)) {
                bail!(i18n::unknown_dependency(&session.name, unknown));
            }
        }
        self.check_cycles()
    }

    /// `title`, `short_title` et `alias` : non vides, sans caractère de contrôle ; l'alias
    /// sans espace et distinct de tout `name` et de tout autre alias ; `short_title` court.
    fn validate_labels(&self) -> Result<()> {
        let names: HashSet<&str> = self.sessions.iter().map(|s| s.name.as_str()).collect();
        let mut aliases = HashSet::new();
        for session in &self.sessions {
            let fields = [
                ("title", &session.title),
                ("short_title", &session.short_title),
                ("alias", &session.alias),
            ];
            for (field, value) in fields {
                let Some(value) = value else { continue };
                if value.trim().is_empty() || value.chars().any(char::is_control) {
                    bail!(i18n::invalid_label(&session.name, field));
                }
            }
            if let Some(short) = &session.short_title
                && short.chars().count() > SHORT_TITLE_MAX
            {
                bail!(i18n::short_title_too_long(&session.name, SHORT_TITLE_MAX));
            }
            if let Some(alias) = &session.alias {
                if alias.chars().any(char::is_whitespace) {
                    bail!(i18n::invalid_label(&session.name, "alias"));
                }
                if names.contains(alias.as_str()) || !aliases.insert(alias.as_str()) {
                    bail!(i18n::alias_conflict(&session.name, alias));
                }
            }
        }
        Ok(())
    }

    /// Refuse les dépendances circulaires, en citant la boucle trouvée.
    fn check_cycles(&self) -> Result<()> {
        fn visit<'a>(
            name: &'a str,
            deps: &HashMap<&'a str, &'a [String]>,
            path: &mut Vec<&'a str>,
            done: &mut HashSet<&'a str>,
        ) -> Result<()> {
            if let Some(start) = path.iter().position(|&n| n == name) {
                let mut cycle = path[start..].to_vec();
                cycle.push(name);
                bail!(i18n::dependency_cycle(&cycle.join(" → ")));
            }
            if done.contains(name) {
                return Ok(());
            }
            path.push(name);
            for dep in deps.get(name).copied().unwrap_or_default() {
                visit(dep, deps, path, done)?;
            }
            path.pop();
            done.insert(name);
            Ok(())
        }

        let deps: HashMap<&str, &[String]> = self
            .sessions
            .iter()
            .map(|s| (s.name.as_str(), s.depends_on.as_slice()))
            .collect();
        let mut done = HashSet::new();
        for session in &self.sessions {
            visit(&session.name, &deps, &mut Vec::new(), &mut done)?;
        }
        Ok(())
    }

    pub fn shell(&self) -> String {
        self.shell
            .clone()
            .or_else(|| std::env::var("SHELL").ok())
            .unwrap_or_else(|| "/bin/sh".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Result<Config> {
        let config: Config = serde_yaml::from_str(yaml)?;
        config.validate()?;
        Ok(config)
    }

    fn error(yaml: &str) -> String {
        parse(yaml).unwrap_err().to_string()
    }

    #[test]
    fn filters_are_read_and_scoped_to_sessions() {
        let config = parse(
            "filters:
  - {name: errors, include: 'ERROR|WARN'}
  - {name: quiet, exclude: health}
sessions:
  - {name: api, command: x, filters: [errors]}
  - {name: web, command: x}",
        )
        .unwrap();
        let names = |session: &str| -> Vec<String> {
            config
                .filters_for(session)
                .iter()
                .map(|f| f.name.clone())
                .collect()
        };
        assert_eq!(names("api"), ["errors"]);
        assert_eq!(names("web"), ["errors", "quiet"]);
    }

    #[test]
    fn labels_are_read_and_alias_resolves_to_name() {
        let config = parse(
            "sessions:
  - {name: api-gateway, title: API Gateway, short_title: Gateway, alias: gw, command: x}
  - {name: web, command: x}",
        )
        .unwrap();
        let api = &config.sessions[0];
        assert_eq!(api.title.as_deref(), Some("API Gateway"));
        assert_eq!(api.short_title.as_deref(), Some("Gateway"));
        assert_eq!(config.resolve_name("gw"), "api-gateway");
        assert_eq!(config.resolve_name("api-gateway"), "api-gateway");
        assert_eq!(config.resolve_name("inconnu"), "inconnu");
    }

    #[test]
    fn invalid_labels_are_refused() {
        let with = |fields: &str| {
            error(&format!(
                "sessions:\n  - {{name: a, command: x{fields}}}\n  - {{name: b, command: x, alias: bb}}"
            ))
        };
        assert!(with(", alias: ''").contains("alias"));
        assert!(with(", alias: 'a b'").contains("alias"));
        assert!(with(", alias: b").contains("b"));
        assert!(with(", alias: bb").contains("bb"));
        assert!(with(", title: ' '").contains("title"));
        assert!(with(", short_title: 'trop long pour la liste'").contains("short_title"));
    }

    #[test]
    fn invalid_filters_are_refused() {
        let with = |filters: &str, session: &str| {
            error(&format!(
                "filters: {filters}\nsessions:\n  - {{name: a, command: x{session}}}"
            ))
        };
        assert!(with("[{name: f}]", "").contains("include"));
        assert!(with("[{name: f, include: '('}]", "").contains("include"));
        assert!(with("[{name: f, include: a, nope: 1}]", "").contains("nope"));
        assert!(with("[{name: f, include: a}, {name: f, exclude: b}]", "").contains("f"));
        assert!(with("[{name: f, include: a}]", ", filters: [g]").contains("g"));
    }

    #[test]
    fn dependencies_are_read_with_defaults() {
        let config = parse(
            "sessions:
  - {name: install, type: task, command: x}
  - {name: db, command: x, ready: {command: y}}
  - {name: api, command: x, depends_on: [install, db]}",
        )
        .unwrap();
        assert_eq!(config.sessions[0].kind, Kind::Task);
        assert_eq!(config.sessions[1].kind, Kind::Service);
        let ready = config.sessions[1].ready.as_ref().unwrap();
        assert_eq!(ready.timeout, Duration::from_secs(60));
        assert_eq!(config.sessions[2].depends_on, ["install", "db"]);
    }

    #[test]
    fn ready_timeout_formats() {
        let timeout = |value: &str| {
            parse(&format!(
                "sessions: [{{name: a, command: x, ready: {{command: y, timeout: {value}}}}}]"
            ))
            .map(|c| c.sessions[0].ready.as_ref().unwrap().timeout.as_secs())
        };
        assert_eq!(timeout("30").unwrap(), 30);
        assert_eq!(timeout("45s").unwrap(), 45);
        assert_eq!(timeout("2m").unwrap(), 120);
        for invalid in ["0", "0s", "-1", "1h", "abc", "''"] {
            assert!(timeout(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn invalid_dependencies_are_rejected() {
        assert!(
            error("sessions: [{name: a, command: x, depends_on: [b]}]")
                .contains("unknown dependency")
        );
        assert!(error("sessions: [{name: a, command: x, depends_on: [a]}]").contains("a → a"));
        let cycle = error(
            "sessions:
  - {name: a, command: x, depends_on: [b]}
  - {name: b, command: x, depends_on: [c]}
  - {name: c, command: x, depends_on: [b]}",
        );
        assert!(cycle.contains("b → c → b"), "{cycle}");
        assert!(
            error("sessions: [{name: a, type: task, command: x, ready: {command: y}}]")
                .contains("ready")
        );
    }

    #[test]
    fn shared_dependency_is_not_a_cycle() {
        parse(
            "sessions:
  - {name: web, command: x, depends_on: [install, api]}
  - {name: api, command: x, depends_on: [install]}
  - {name: install, command: x}",
        )
        .unwrap();
    }

    #[test]
    fn unknown_type_or_ready_key_is_rejected() {
        assert!(parse("sessions: [{name: a, command: x, type: job}]").is_err());
        assert!(
            parse("sessions: [{name: a, command: x, ready: {command: y, timout: 3}}]").is_err()
        );
    }

    fn restart(value: &str) -> Result<RestartConfig> {
        parse(&format!(
            "sessions: [{{name: a, command: x, restart: {value}}}]"
        ))
        .map(|mut config| config.sessions.remove(0).restart)
    }

    #[test]
    fn restart_is_read_in_both_forms() {
        let absent = parse("sessions: [{name: a, command: x}]").unwrap();
        assert_eq!(absent.sessions[0].restart, RestartConfig::default());

        let short = restart("on-failure").unwrap();
        assert_eq!(short.policy, RestartPolicy::OnFailure);
        assert_eq!(short.max_restarts, None);
        assert_eq!(short.delay, Duration::from_secs(1));
        assert_eq!(short.max_delay, Duration::from_secs(60));
        assert_eq!(short.backoff, Backoff::Exponential);
        assert_eq!(short.reset_after(), Duration::from_secs(10));
        assert_eq!(restart("{policy: on-failure}").unwrap(), short);

        let block = restart(
            "{policy: always, max_restarts: 5, delay: 2, max_delay: 2m, backoff: exponential, reset_after: 20s}",
        )
        .unwrap();
        assert_eq!(block.policy, RestartPolicy::Always);
        assert_eq!(block.max_restarts, Some(5));
        assert_eq!(block.delay, Duration::from_secs(2));
        assert_eq!(block.max_delay, Duration::from_secs(120));
        assert_eq!(block.reset_after(), Duration::from_secs(20));

        // Une première attente longue relève le plafond par défaut.
        let long = restart("{policy: always, delay: 5m}").unwrap();
        assert_eq!(long.max_delay, Duration::from_secs(300));
    }

    #[test]
    fn restart_delays_follow_the_backoff() {
        let delays = |value: &str| {
            let config = restart(value).unwrap();
            [0, 1, 2, 3, 40].map(|done| config.delay_before(done).as_secs())
        };
        assert_eq!(delays("on-failure"), [1, 2, 4, 8, 60]);
        assert_eq!(
            delays("{policy: always, delay: 3, max_delay: 10}"),
            [3, 6, 10, 10, 10]
        );
        assert_eq!(
            delays("{policy: always, delay: 3, backoff: fixed}"),
            [3, 3, 3, 3, 3]
        );
    }

    #[test]
    fn invalid_restart_settings_are_explained() {
        for (value, expected) in [
            ("sometimes", "sometimes"),
            ("{max_restarts: 3}", "policy"),
            ("{policy: always, max_restart: 3}", "max_restart"),
            ("{policy: always, max_restarts: 0}", "max_restarts"),
            ("{policy: always, delay: 500ms}", "invalid duration"),
            ("{policy: always, delay: 0}", "invalid duration"),
            ("{policy: always, delay: 10, max_delay: 5}", "max_delay"),
            ("{policy: always, backoff: fixed, max_delay: 5}", "fixed"),
            ("{policy: always, backoff: linear}", "linear"),
        ] {
            let message = format!("{:#}", restart(value).unwrap_err());
            assert!(message.contains(expected), "{value} : {message}");
        }
    }

    #[test]
    fn a_task_restarts_on_failure_only() {
        let task = |value: &str| {
            parse(&format!(
                "sessions: [{{name: a, type: task, command: x, restart: {value}}}]"
            ))
        };
        assert!(task("on-failure").is_ok());
        assert!(task("never").is_ok());
        assert!(
            task("always")
                .unwrap_err()
                .to_string()
                .contains("restart: always")
        );
        assert!(
            task("{policy: on-failure, reset_after: 5}")
                .unwrap_err()
                .to_string()
                .contains("reset_after")
        );
    }
}

/// Le schéma JSON de `lazyshell.yml` (`schema/lazyshell.schema.json`) nourrit l'autocomplétion
/// des IDE : ces tests l'empêchent de dériver des structures ci-dessus.
#[cfg(test)]
mod schema_tests {
    use super::*;
    use serde_json::Value;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    const SCHEMA: &str = include_str!("../schema/lazyshell.schema.json");

    #[derive(Debug)]
    struct Stop;
    impl std::fmt::Display for Stop {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("stop")
        }
    }
    impl std::error::Error for Stop {}
    impl de::Error for Stop {
        fn custom<T: std::fmt::Display>(_: T) -> Self {
            Stop
        }
    }

    /// Désérialiseur qui ne fait que relever la liste des champs qu'un `#[derive(Deserialize)]`
    /// annonce à `deserialize_struct`, sous leur nom dans le YAML (`rename` compris).
    struct Probe<'a>(&'a RefCell<Vec<&'static str>>);

    impl<'de> Deserializer<'de> for Probe<'_> {
        type Error = Stop;
        fn deserialize_any<V: de::Visitor<'de>>(self, _: V) -> Result<V::Value, Stop> {
            Err(Stop)
        }
        fn deserialize_struct<V: de::Visitor<'de>>(
            self,
            _: &'static str,
            fields: &'static [&'static str],
            _: V,
        ) -> Result<V::Value, Stop> {
            self.0.borrow_mut().extend_from_slice(fields);
            Err(Stop)
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
            byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct map
            enum identifier ignored_any
        }
    }

    fn fields_of<T: for<'de> Deserialize<'de>>() -> BTreeSet<String> {
        let fields = RefCell::new(Vec::new());
        let _ = T::deserialize(Probe(&fields));
        fields.into_inner().into_iter().map(String::from).collect()
    }

    fn parse(yaml: &str) -> Result<Config> {
        let config: Config = serde_yaml::from_str(yaml)?;
        config.validate()?;
        Ok(config)
    }

    fn schema() -> Value {
        serde_json::from_str(SCHEMA).expect("le schéma est du JSON valide")
    }

    fn keys(properties: &Value) -> BTreeSet<String> {
        properties.as_object().unwrap().keys().cloned().collect()
    }

    #[test]
    fn schema_properties_match_the_structs() {
        let schema = schema();
        let session = &schema["definitions"]["session"]["properties"];
        let checks = [
            ("racine", fields_of::<Config>(), keys(&schema["properties"])),
            ("session", fields_of::<SessionConfig>(), keys(session)),
            (
                "ready",
                fields_of::<ReadyConfig>(),
                keys(&session["ready"]["properties"]),
            ),
            (
                "restart",
                fields_of::<RestartBlock>(),
                keys(&session["restart"]["oneOf"][1]["properties"]),
            ),
            (
                "groups",
                fields_of::<GroupConfig>(),
                keys(&schema["properties"]["groups"]["items"]["properties"]),
            ),
            (
                "filters",
                fields_of::<crate::filter::RawFilter>(),
                keys(&schema["properties"]["filters"]["items"]["properties"]),
            ),
        ];
        for (name, from_code, from_schema) in checks {
            assert!(!from_code.is_empty(), "{name} : aucun champ relevé");
            assert_eq!(from_code, from_schema, "{name} : schéma et code divergent");
        }
    }

    fn strings(value: &Value) -> Vec<&str> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect()
    }

    #[test]
    fn schema_enums_are_the_values_the_config_accepts() {
        let schema = schema();
        let defs = &schema["definitions"];
        let session = &defs["session"]["properties"];
        for kind in strings(&session["type"]["enum"]) {
            parse(&format!(
                "sessions:\n  - {{name: a, command: x, type: {kind}}}"
            ))
            .unwrap();
        }
        for policy in strings(&defs["restart_policy"]["enum"]) {
            let kind = if policy == "always" {
                "service"
            } else {
                "task"
            };
            parse(&format!(
                "sessions:\n  - {{name: a, command: x, type: {kind}, restart: {policy}}}"
            ))
            .unwrap();
        }
        for backoff in strings(&session["restart"]["oneOf"][1]["properties"]["backoff"]["enum"]) {
            parse(&format!(
                "sessions:\n  - {{name: a, command: x, restart: {{policy: always, backoff: {backoff}}}}}"
            ))
            .unwrap();
        }
        // Et rien d'autre : une valeur hors schéma est refusée par le code aussi.
        assert!(parse("sessions:\n  - {name: a, command: x, type: daemon}").is_err());
        assert!(parse("sessions:\n  - {name: a, command: x, restart: sometimes}").is_err());
    }

    #[test]
    fn env_layers_go_from_root_to_group_to_session() {
        let dir = std::env::temp_dir().join(format!("lazyshell-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("root.env"), "A=root-file\nB=root-file").unwrap();
        std::fs::write(dir.join("group.env"), "C=group-file\nD=group-file").unwrap();
        std::fs::write(dir.join("session.env"), "E=session-file\nF=session-file").unwrap();
        let mut config = parse(
            r#"
env_file: root.env
env: {B: root, C: root}
groups:
  - name: back
    env_file: group.env
    env: {D: group, E: group}
sessions:
  - {name: api, command: x, group: back, env_file: session.env, env: {F: session}}
  - {name: web, command: x}
"#,
        )
        .unwrap();
        config.resolve_env(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let api = &config.sessions[0];
        for (key, value, source) in [
            ("A", "root-file", EnvSource::Root),
            ("B", "root", EnvSource::Root),
            ("C", "group-file", EnvSource::Group),
            ("D", "group", EnvSource::Group),
            ("E", "session-file", EnvSource::Session),
            ("F", "session", EnvSource::Session),
        ] {
            assert_eq!(api.env[key], value, "{key}");
            assert_eq!(api.env_sources[key], source, "{key}");
        }
        let web = &config.sessions[1].env;
        assert_eq!(web["C"], "root");
        assert!(!web.contains_key("D"));
    }

    #[test]
    fn schema_example_with_every_key_is_accepted() {
        let config = parse(
            r#"
shell: /bin/sh
env_file: [.env, .env.local]
env: {LOG: info}
groups:
  - name: back
    env_file: .env.back
    env: {LOG: debug}
filters:
  - name: errors
    include: ERROR
  - name: quiet
    exclude: health
sessions:
  - name: install
    type: task
    command: pnpm install
  - name: api
    title: API
    short_title: API
    alias: a
    group: back
    cwd: ./api
    command: pnpm dev
    env_file: .env.api
    env: {PORT: "8080", DEBUG: true, RETRIES: 3}
    autostart: true
    depends_on: [install]
    ready: {command: curl -f localhost:8080, timeout: 30s}
    restart: {policy: on-failure, max_restarts: 3, delay: 2s, max_delay: 1m, backoff: exponential, reset_after: 20}
    filters: [errors, quiet]
"#,
        )
        .unwrap();
        assert_eq!(config.sessions.len(), 2);
    }
}
