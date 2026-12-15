//! Filtres de lignes prédéfinis (`filters:` de `lazyshell.yml`), appliqués à la sortie d'une
//! session par `logs --filter` et par la TUI.
//!
//! Un filtre garde une ligne si elle correspond à `include` (quand il est donné) et ne
//! correspond pas à `exclude`. Le test porte sur le texte sans séquences ANSI, mais la ligne
//! est émise telle qu'elle est arrivée (couleurs comprises).

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Deserializer, de};

use crate::{i18n, plain};

/// Une ligne plus longue que cela sans saut de ligne (barre de progression en `\r`…) est
/// traitée comme complète, pour que la mémoire reste bornée.
const MAX_PENDING: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct Filter {
    pub name: String,
    include: Option<Regex>,
    exclude: Option<Regex>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawFilter {
    name: String,
    include: Option<String>,
    exclude: Option<String>,
}

fn compile(name: &str, key: &str, pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .map_err(|err| i18n::invalid_filter_pattern(name, key, &err))
}

impl Filter {
    fn from_raw(raw: RawFilter) -> Result<Filter, String> {
        if raw.include.is_none() && raw.exclude.is_none() {
            return Err(i18n::filter_without_pattern(&raw.name));
        }
        let include = raw
            .include
            .as_deref()
            .map(|p| compile(&raw.name, "include", p))
            .transpose()?;
        let exclude = raw
            .exclude
            .as_deref()
            .map(|p| compile(&raw.name, "exclude", p))
            .transpose()?;
        Ok(Filter {
            name: raw.name,
            include,
            exclude,
        })
    }

    /// Filtre ad hoc : ne garde que les lignes qui correspondent à `pattern` (sans tenir
    /// compte de la casse). Sert à la recherche des clients, sans passer par le `lazyshell.yml`.
    pub fn grep(pattern: &str) -> Result<Filter, String> {
        Filter::from_raw(RawFilter {
            name: "grep".to_string(),
            include: Some(pattern.to_string()),
            exclude: None,
        })
    }

    /// Les motifs, pour l'affichage : `include: … · exclude: …`.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(re) = &self.include {
            parts.push(format!("include: {}", re.as_str()));
        }
        if let Some(re) = &self.exclude {
            parts.push(format!("exclude: {}", re.as_str()));
        }
        parts.join(" · ")
    }

    /// Le filtre garde-t-il cette ligne (texte brut, sans ANSI) ?
    pub fn accepts(&self, text: &str) -> bool {
        self.include.as_ref().is_none_or(|re| re.is_match(text))
            && !self.exclude.as_ref().is_some_and(|re| re.is_match(text))
    }
}

impl<'de> Deserialize<'de> for Filter {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Filter::from_raw(RawFilter::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

/// Applique des filtres (tous doivent garder la ligne) à un flux d'octets arrivant par
/// morceaux : la dernière ligne incomplète est retenue jusqu'à son saut de ligne.
pub struct LineFilter {
    filters: Vec<Filter>,
    pending: Vec<u8>,
}

impl LineFilter {
    pub fn new(filters: Vec<Filter>) -> Self {
        LineFilter {
            filters,
            pending: Vec::new(),
        }
    }

    /// Les lignes complètes de `input` (avec ce qui restait du morceau précédent) qui passent.
    pub fn feed(&mut self, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut rest = input;
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            self.pending.extend_from_slice(&rest[..=end]);
            rest = &rest[end + 1..];
            self.emit(&mut out);
        }
        self.pending.extend_from_slice(rest);
        if self.pending.len() > MAX_PENDING {
            self.emit(&mut out);
        }
        out
    }

    /// Fin du flux : la ligne incomplète restante est jugée comme les autres.
    pub fn finish(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        self.emit(&mut out);
        out
    }

    /// Oublie la ligne retenue (flux interrompu : elle ne sera jamais complétée).
    pub fn reset(&mut self) {
        self.pending.clear();
    }

    fn emit(&mut self, out: &mut Vec<u8>) {
        if self.pending.is_empty() {
            return;
        }
        let text = plain::Stripper::new().feed(&self.pending);
        let text = String::from_utf8_lossy(&text);
        if self.filters.iter().all(|f| f.accepts(&text)) {
            out.extend_from_slice(&self.pending);
        }
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(name: &str, include: Option<&str>, exclude: Option<&str>) -> Filter {
        Filter::from_raw(RawFilter {
            name: name.into(),
            include: include.map(Into::into),
            exclude: exclude.map(Into::into),
        })
        .unwrap()
    }

    fn run(filters: Vec<Filter>, chunks: &[&[u8]]) -> String {
        let mut lines = LineFilter::new(filters);
        let mut out: Vec<u8> = chunks.iter().flat_map(|c| lines.feed(c)).collect();
        out.extend(lines.finish());
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn include_ignores_case_and_exclude_wins() {
        let errors = filter("errors", Some("error|warn"), None);
        assert_eq!(
            run(vec![errors], &[b"ok\nERROR x\nwarn y\n"]),
            "ERROR x\nwarn y\n"
        );
        let both = filter("both", Some("error"), Some("health"));
        assert_eq!(
            run(vec![both], &[b"error a\nerror health\nfine\n"]),
            "error a\n"
        );
    }

    #[test]
    fn filters_combine_with_and() {
        let filters = vec![
            filter("a", Some("api"), None),
            filter("b", None, Some("GET /health")),
        ];
        assert_eq!(
            run(filters, &[b"api GET /health\napi POST /x\nweb POST /x\n"]),
            "api POST /x\n"
        );
    }

    #[test]
    fn lines_may_span_chunks_and_keep_their_colors() {
        let errors = filter("errors", Some("^error"), None);
        let out = run(
            vec![errors],
            &[b"\x1b[31mer", b"ror\x1b[0m a\r\nok\n", b"error"],
        );
        assert_eq!(out, "\x1b[31merror\x1b[0m a\r\nerror");
    }

    #[test]
    fn needs_a_pattern_and_a_valid_one() {
        let none = RawFilter {
            name: "x".into(),
            include: None,
            exclude: None,
        };
        assert!(Filter::from_raw(none).is_err());
        let bad = RawFilter {
            name: "x".into(),
            include: Some("(".into()),
            exclude: None,
        };
        assert!(Filter::from_raw(bad).is_err());
    }
}
