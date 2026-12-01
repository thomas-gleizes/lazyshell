//! Habillage de la ligne de commande dans la langue choisie : clap génère en anglais les titres
//! de l'aide, les options `--help` / `--version` et les erreurs de saisie.

use clap::error::{ContextKind, ErrorKind};
use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches};

use crate::i18n::{self, Lang};

/// La commande de `T`, entièrement traduite. À construire après `i18n::init`.
pub fn command<T: CommandFactory>() -> Command {
    localize(T::command())
        .override_usage(i18n::help::root_usage())
        .disable_version_flag(true)
        .arg(
            Arg::new("version")
                .short('V')
                .long("version")
                .action(ArgAction::Version)
                .help(i18n::help::version_flag())
                .help_heading(i18n::help::options_heading()),
        )
}

/// Équivalent de `T::parse()` : affiche l'aide ou l'erreur puis quitte si besoin.
pub fn parse<T: CommandFactory + FromArgMatches>() -> T {
    command::<T>()
        .try_get_matches()
        .and_then(|matches| T::from_arg_matches(&matches))
        .unwrap_or_else(|err| exit(err))
}

fn localize(mut cmd: Command) -> Command {
    let names: Vec<String> = cmd
        .get_subcommands()
        .map(|sub| sub.get_name().to_string())
        .collect();
    for name in names {
        cmd = cmd.mut_subcommand(name, localize);
    }
    // Gras souligné comme les autres titres ; clap retire ces codes hors d'un terminal.
    let template = format!(
        "{{before-help}}{{about-with-newline}}\n\x1b[1m\x1b[4m{}\x1b[0m {{usage}}\n\n{{all-args}}{{after-help}}",
        i18n::help::usage_heading()
    );
    cmd.mut_args(|arg| {
        let heading = if arg.is_positional() {
            i18n::help::arguments_heading()
        } else {
            i18n::help::options_heading()
        };
        arg.help_heading(heading)
    })
    .disable_help_flag(true)
    .arg(
        Arg::new("help")
            .short('h')
            .long("help")
            .action(ArgAction::Help)
            .help(i18n::help::help_flag())
            .help_heading(i18n::help::options_heading()),
    )
    .subcommand_help_heading(i18n::help::commands_heading())
    .subcommand_value_name(i18n::help::command_value())
    .help_template(template)
}

/// Aide et version passent telles quelles ; en français, les erreurs sont reformulées.
fn exit(err: clap::Error) -> ! {
    let is_help =
        !err.use_stderr() || err.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand;
    if is_help || i18n::lang() == Lang::En {
        err.exit();
    }
    let value = |kind| err.get(kind).map(ToString::to_string);
    let usage = value(ContextKind::Usage)
        .map(|usage| usage.replacen("Usage:", i18n::help::usage_heading(), 1));
    let reason = std::error::Error::source(&err).map(ToString::to_string);
    eprintln!(
        "{}",
        i18n::usage_error(&i18n::UsageError {
            kind: err.kind(),
            argument: value(ContextKind::InvalidArg),
            value: value(ContextKind::InvalidValue),
            subcommand: value(ContextKind::InvalidSubcommand),
            valid_values: value(ContextKind::ValidValue),
            conflict: value(ContextKind::PriorArg),
            suggestion: value(ContextKind::SuggestedArg)
                .or_else(|| value(ContextKind::SuggestedSubcommand))
                .or_else(|| value(ContextKind::SuggestedValue)),
            reason,
            usage,
        })
    );
    std::process::exit(err.exit_code());
}
