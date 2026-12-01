//! Cœur de la supervision : possède les sessions, leurs PTY et leurs sorties.
//! L'interface (TUI) ne passe que par [`Manager`] ; ce module sera déplacé
//! derrière une socket dans un processus daemon aux jalons suivants.

mod feed;
mod limits;
mod manager;
mod probe;
mod schedule;
mod server;
mod session;
mod usage;

pub use manager::{Command, Manager, ReloadReport, SessionInfo, State, Target};
pub use schedule::{Cause, Wait};
pub use server::run as serve;
pub use session::Subscription;
pub use usage::{Process, command_line, listening_ports, processes};
