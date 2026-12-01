use std::ops::RangeInclusive;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer};

use crate::i18n::{self, Lang};

/// Réglages globaux de l'utilisateur (par opposition au `lazyshell.yml` d'un projet).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Appliquée avant le reste, par `language()` ; déclarée ici pour être validée.
    #[allow(dead_code)]
    #[serde(default)]
    pub language: Lang,
    #[serde(default, deserialize_with = "null_as_default")]
    pub output: OutputSettings,
}

/// Limites de mémoire de la sortie des sessions (bloc `output`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutputSettings {
    /// Daemon : mémoire maximale de l'historique rejouable d'une session, en Mio.
    pub history_mb: u32,
    /// Daemon : sortie en attente maximale pour un lecteur en retard, en Mio.
    pub reader_queue_mb: u32,
    /// TUI : lignes remontables au-dessus de l'écran.
    pub scrollback_lines: u32,
}

impl Default for OutputSettings {
    fn default() -> Self {
        OutputSettings {
            history_mb: 4,
            reader_queue_mb: 8,
            scrollback_lines: 5000,
        }
    }
}

/// L'historique part en une seule trame, plafonnée à 16 Mio par le protocole.
const HISTORY_MB: RangeInclusive<u32> = 1..=15;
const READER_QUEUE_MB: RangeInclusive<u32> = 1..=256;
const SCROLLBACK_LINES: RangeInclusive<u32> = 0..=100_000;

impl OutputSettings {
    fn validate(&self) -> Result<()> {
        for (key, value, range) in [
            ("history_mb", self.history_mb, HISTORY_MB),
            ("reader_queue_mb", self.reader_queue_mb, READER_QUEUE_MB),
            ("scrollback_lines", self.scrollback_lines, SCROLLBACK_LINES),
        ] {
            if !range.contains(&value) {
                bail!(i18n::setting_out_of_range(
                    key,
                    value,
                    *range.start(),
                    *range.end()
                ));
            }
        }
        Ok(())
    }
}

/// Un bloc dont toutes les clés sont commentées est lu comme `null` : valeurs par défaut.
fn null_as_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<OutputSettings, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

impl Settings {
    /// Charge `config.yaml` du dossier de config utilisateur. Un fichier absent donne les
    /// réglages par défaut ; un fichier invalide est une erreur, pour ne pas ignorer une faute de frappe.
    pub fn load() -> Result<Settings> {
        let file = config_file()?;
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Settings::default());
            }
            Err(err) => {
                return Err(err).with_context(|| i18n::read_failed(&file));
            }
        };
        Settings::parse(&text).with_context(|| i18n::invalid_settings(&file))
    }

    fn parse(text: &str) -> Result<Settings> {
        // Un fichier vide (ou que des commentaires) est valide : serde_yaml le lit comme `null`.
        if text.trim().is_empty() {
            return Ok(Settings::default());
        }
        let settings: Settings = serde_yaml::from_str(text)?;
        settings.output.validate()?;
        Ok(settings)
    }
}

/// La seule langue, sans valider le reste : les messages sur des réglages invalides sont ainsi
/// dans la bonne langue. Anglais si elle est illisible.
pub fn language() -> Lang {
    config_file()
        .ok()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map_or_else(Lang::default, |text| language_of(&text))
}

fn language_of(text: &str) -> Lang {
    serde_yaml::from_str::<serde_yaml::Value>(text)
        .ok()
        .and_then(|value| Lang::deserialize(value.get("language")?).ok())
        .unwrap_or_default()
}

/// `$XDG_CONFIG_HOME/lazyshell/config.yaml`, sinon `~/.config/lazyshell/config.yaml`.
/// Même convention sur toutes les distros Linux (et sur macOS, où les outils en ligne de commande
/// utilisent couramment `~/.config`).
pub fn config_file() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => match std::env::var_os("HOME").filter(|dir| !dir.is_empty()) {
            Some(home) => PathBuf::from(home).join(".config"),
            None => {
                bail!(i18n::settings_path_unknown())
            }
        },
    };
    Ok(base.join("lazyshell").join("config.yaml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_defaults_to_english() {
        assert_eq!(
            serde_yaml::from_str::<Settings>("{}").unwrap().language,
            Lang::En
        );
    }

    #[test]
    fn language_is_read() {
        assert_eq!(
            serde_yaml::from_str::<Settings>("language: en")
                .unwrap()
                .language,
            Lang::En
        );
        assert_eq!(
            serde_yaml::from_str::<Settings>("language: fr")
                .unwrap()
                .language,
            Lang::Fr
        );
    }

    #[test]
    fn output_defaults_apply_to_missing_keys() {
        for text in ["", "language: fr", "output:", "output: {}"] {
            assert_eq!(
                Settings::parse(text).unwrap().output,
                OutputSettings::default(),
                "{text:?}"
            );
        }
        let output = Settings::parse("output:\n  history_mb: 12\n")
            .unwrap()
            .output;
        assert_eq!(output.history_mb, 12);
        assert_eq!(output.reader_queue_mb, 8);
        assert_eq!(output.scrollback_lines, 5000);
    }

    #[test]
    fn output_bounds_are_checked() {
        for ok in [
            "history_mb: 1",
            "history_mb: 15",
            "reader_queue_mb: 256",
            "scrollback_lines: 0",
            "scrollback_lines: 100000",
        ] {
            assert!(
                Settings::parse(&format!("output: {{{ok}}}")).is_ok(),
                "{ok}"
            );
        }
        for bad in [
            "history_mb: 0",
            "history_mb: 16",
            "reader_queue_mb: 0",
            "reader_queue_mb: 257",
            "scrollback_lines: 100001",
            "scrollback_lines: -1",
            "historique_mb: 4",
        ] {
            assert!(
                Settings::parse(&format!("output: {{{bad}}}")).is_err(),
                "{bad}"
            );
        }
        let err = Settings::parse("output: {history_mb: 16}").unwrap_err();
        assert_eq!(
            err.to_string(),
            "output.history_mb: 16 out of range (1 to 15)"
        );
    }

    #[test]
    fn language_is_found_in_invalid_settings() {
        assert_eq!(language_of("language: fr\ninconnu: 1"), Lang::Fr);
        for text in ["", "language: de", "language: [", "output: {}"] {
            assert_eq!(language_of(text), Lang::En, "{text:?}");
        }
    }

    #[test]
    fn unknown_language_or_key_is_rejected() {
        assert!(serde_yaml::from_str::<Settings>("language: de").is_err());
        assert!(serde_yaml::from_str::<Settings>("langage: en").is_err());
    }
}
