//! Limites de mémoire de la sortie, communes à tout le daemon : fixées au démarrage puis
//! à chaque rechargement, lues quand une exécution ou un lecteur est créé.

use std::sync::Mutex;

use crate::settings::OutputSettings;

const MIB: usize = 1024 * 1024;

/// `None` : valeurs par défaut.
static CURRENT: Mutex<Option<OutputSettings>> = Mutex::new(None);

/// Remplace les limites et renvoie les précédentes.
pub fn replace(limits: OutputSettings) -> OutputSettings {
    CURRENT.lock().unwrap().replace(limits).unwrap_or_default()
}

fn current() -> OutputSettings {
    CURRENT.lock().unwrap().unwrap_or_default()
}

/// Octets maximaux de l'historique d'une exécution.
pub fn history_bytes() -> usize {
    current().history_mb as usize * MIB
}

/// Octets maximaux en attente pour un lecteur.
pub fn reader_queue_bytes() -> usize {
    current().reader_queue_mb as usize * MIB
}
