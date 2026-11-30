use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, de};

const DEFAULT_FILES: [&str; 2] = ["lazyshell.yml", "lazyshell.yaml"];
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
    pub sessions: Vec<SessionConfig>,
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
        .ok_or_else(|| {
            de::Error::custom(format!(
                "durée invalide « {text} » (attendu : 30, 30s ou 2m)"
            ))
        })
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
            return Err("`max_restarts` vaut au moins 1 (`policy: never` pour ne pas relancer)");
        }
        let delay = self.delay.unwrap_or(DEFAULT_RESTART_DELAY);
        if self.max_delay.is_some() && self.backoff == Backoff::Fixed {
            return Err("`max_delay` ne s'applique pas à `backoff: fixed`");
        }
        // Par défaut, le plafond ne passe jamais sous la première attente.
        let max_delay = self
            .max_delay
            .unwrap_or_else(|| delay.max(DEFAULT_RESTART_MAX_DELAY));
        if max_delay < delay {
            return Err("`max_delay` doit être au moins égal à `delay`");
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
        config.map_err(|err| de::Error::custom(format!("restart : {err}")))
    }
}

#[derive(Debug, Deserialize)]
pub struct SessionConfig {
    pub name: String,
    pub group: Option<String>,
    pub cwd: Option<String>,
    pub command: String,
    /// Fichiers d'env propres à la session ; surchargent ceux de la racine.
    #[serde(default)]
    pub env_file: EnvFiles,
    /// Variables en ligne : surchargent tous les fichiers d'env.
    #[serde(default)]
    pub env: HashMap<String, String>,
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
}

impl Config {
    /// Trouve le fichier de config : le chemin lui-même, ou `lazyshell.yml` dans le dossier.
    /// Le chemin renvoyé est absolu : il identifie le projet (socket du daemon).
    pub fn resolve_file(path: &Path) -> Result<PathBuf> {
        let file = if path.is_dir() {
            Self::find_in_ancestors(path).with_context(|| {
                format!(
                    "fichier {} introuvable dans {} et ses parents",
                    DEFAULT_FILES.join(" / "),
                    path.display()
                )
            })?
        } else {
            path.to_path_buf()
        };
        file.canonicalize()
            .with_context(|| format!("fichier de config introuvable : {}", file.display()))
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
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("lecture impossible : {}", file.display()))?;
        let mut config: Config = serde_yaml::from_str(&text)
            .with_context(|| format!("config invalide : {}", file.display()))?;
        config.validate()?;

        let base = file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        config.resolve_env(&base)?;
        Ok((config, base))
    }

    /// Fusionne dans `env` de chaque session : fichiers racine < fichiers de la session < `env` en ligne.
    /// Les chemins relatifs partent du dossier de la config.
    fn resolve_env(&mut self, base: &Path) -> Result<()> {
        let mut global = HashMap::new();
        for path in self.env_file.paths() {
            global.extend(crate::envfile::load(&base.join(path))?);
        }
        for session in &mut self.sessions {
            let mut env = global.clone();
            for path in session.env_file.paths() {
                env.extend(crate::envfile::load(&base.join(path))?);
            }
            env.extend(std::mem::take(&mut session.env));
            session.env = env;
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.sessions.is_empty() {
            bail!("aucune session définie dans la config");
        }
        let mut seen = HashSet::new();
        for session in &self.sessions {
            if !seen.insert(&session.name) {
                bail!("nom de session en double : {}", session.name);
            }
        }
        for session in &self.sessions {
            if session.kind == Kind::Task && session.ready.is_some() {
                bail!(
                    "{} : `ready` ne s'applique qu'à un service, pas à une session `type: task`",
                    session.name
                );
            }
            if session.kind == Kind::Task {
                if session.restart.policy == RestartPolicy::Always {
                    bail!(
                        "{} : `restart: always` ne s'applique qu'à un service ; une `type: task` accepte `on-failure`",
                        session.name
                    );
                }
                if session.restart.reset_after.is_some() {
                    bail!(
                        "{} : `restart.reset_after` ne s'applique qu'à un service, pas à une session `type: task`",
                        session.name
                    );
                }
            }
            if let Some(unknown) = session.depends_on.iter().find(|d| !seen.contains(d)) {
                bail!(
                    "{} : dépendance inconnue dans `depends_on` : {unknown}",
                    session.name
                );
            }
        }
        self.check_cycles()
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
                bail!("dépendance circulaire : {}", cycle.join(" → "));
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
                .contains("dépendance inconnue")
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
            ("{policy: always, delay: 500ms}", "durée invalide"),
            ("{policy: always, delay: 0}", "durée invalide"),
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
