//! Progression façon `docker compose` : une ligne par session, réécrite sur place quand son
//! état change. Hors d'un terminal (agent, script), chaque changement ajoute une ligne.

use std::io::{IsTerminal, Write};

use crossterm::terminal;

/// Place laissée à l'état sur une ligne, pour juger si elle tient dans le terminal.
const STATE_ROOM: usize = 24;

/// Une ligne d'étape : icône, nom aligné, état.
pub fn line(icon: &str, name: &str, state: &str) -> String {
    format!(" {icon} {name:<20} {state}")
}

/// Un bloc de lignes, une par nom, à mettre à jour avant d'écrire autre chose.
pub struct Block {
    names: Vec<String>,
    live: bool,
}

impl Block {
    /// Affiche une ligne par nom, toutes dans le même état.
    pub fn print(names: Vec<String>, icon: &str, state: &str) -> Self {
        let mut out = std::io::stdout();
        let live = out.is_terminal() && terminal::size().is_ok_and(|size| fits(&names, size));
        for name in &names {
            let _ = writeln!(out, "{}", line(icon, name, state));
        }
        Block { names, live }
    }

    /// Change l'état de la ligne `index`.
    pub fn set(&self, index: usize, icon: &str, state: &str) {
        let text = line(icon, &self.names[index], state);
        let mut out = std::io::stdout().lock();
        if self.live {
            let up = self.names.len() - index;
            let _ = write!(out, "{}", rewrite(up, &text));
        } else {
            let _ = writeln!(out, "{text}");
        }
        let _ = out.flush();
    }
}

/// Le curseur ne remonte ni au-delà de l'écran, ni ne compte les lignes repliées : la mise à
/// jour sur place exige un bloc plus petit que l'écran et des lignes plus courtes que lui.
fn fits(names: &[String], (columns, rows): (u16, u16)) -> bool {
    let longest = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    names.len() < usize::from(rows) && 4 + longest.max(20) + STATE_ROOM <= usize::from(columns)
}

/// Remonte de `up` lignes, remplace la ligne, puis revient sous le bloc.
fn rewrite(up: usize, text: &str) -> String {
    format!("\x1b[{up}A\r\x1b[2K{text}\x1b[{up}B\r")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_rewritten_in_place_then_the_cursor_comes_back() {
        assert_eq!(rewrite(2, "ok"), "\x1b[2A\r\x1b[2Kok\x1b[2B\r");
    }

    #[test]
    fn a_block_larger_than_the_screen_is_not_rewritten() {
        let names = vec!["web".to_string(), "api".to_string()];
        assert!(fits(&names, (80, 3)));
        assert!(!fits(&names, (80, 2)));
        assert!(!fits(&names, (40, 24)));
    }
}
