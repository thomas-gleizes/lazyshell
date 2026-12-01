//! Erreurs de saisie des arguments, reformulées en français (clap les écrit déjà en anglais).

use clap::error::ErrorKind;

/// Ce que clap dit d'une erreur de saisie.
pub struct UsageError {
    pub kind: ErrorKind,
    pub argument: Option<String>,
    pub value: Option<String>,
    pub subcommand: Option<String>,
    /// L'argument déjà donné avec lequel `argument` est incompatible.
    pub conflict: Option<String>,
    pub valid_values: Option<String>,
    pub suggestion: Option<String>,
    pub reason: Option<String>,
    pub usage: Option<String>,
}

/// Le message complet, en français.
pub fn usage_error(error: &UsageError) -> String {
    let text = |field: &Option<String>| field.clone().unwrap_or_default();
    let (argument, value) = (text(&error.argument), text(&error.value));
    let mut message = match error.kind {
        ErrorKind::UnknownArgument => format!("argument inattendu « {argument} »"),
        ErrorKind::InvalidSubcommand => {
            format!("commande inconnue « {} »", text(&error.subcommand))
        }
        ErrorKind::MissingRequiredArgument => {
            format!("argument obligatoire manquant : {argument}")
        }
        ErrorKind::InvalidValue if value.is_empty() => {
            format!("une valeur est requise pour « {argument} »")
        }
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => {
            format!("valeur invalide « {value} » pour « {argument} »")
        }
        ErrorKind::ArgumentConflict if error.conflict.as_ref() == error.argument.as_ref() => {
            format!("« {argument} » ne peut être donné qu'une fois")
        }
        ErrorKind::ArgumentConflict => format!(
            "« {argument} » est incompatible avec « {} »",
            text(&error.conflict)
        ),
        ErrorKind::InvalidUtf8 => "argument en UTF-8 invalide".to_string(),
        _ => "arguments invalides".to_string(),
    };
    message = format!("erreur : {message}");
    if let Some(reason) = &error.reason {
        message.push_str(&format!(" : {reason}"));
    }
    if let Some(values) = error.valid_values.as_ref().filter(|v| !v.is_empty()) {
        message.push_str(&format!("\n  valeurs possibles : {values}"));
    }
    if let Some(suggestion) = &error.suggestion {
        message.push_str(&format!("\n\n  astuce : essayer plutôt « {suggestion} »"));
    }
    if let Some(usage) = &error.usage {
        message.push_str(&format!("\n\n{usage}"));
    }
    message.push_str("\n\nPour en savoir plus : --help");
    message
}
