//! Mise en texte brut de la sortie d'un PTY pour la CLI (agents, scripts) : retire les
//! séquences d'échappement ANSI et normalise les fins de ligne.

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Text,
    /// Après `ESC`.
    Escape,
    /// Dans une séquence `ESC [ … <octet final>`.
    Csi,
    /// Dans une chaîne `ESC ] … (BEL | ESC \)` (titre de fenêtre, lien…).
    Osc,
    /// `ESC` rencontré dans une chaîne OSC : attend `\`.
    OscEscape,
    /// Séquence `ESC <intermédiaire> <final>` (ex. `ESC ( B`) : un octet de plus à ignorer.
    Skip,
}

/// Filtre à état : la sortie arrive par morceaux, une séquence peut être coupée entre deux.
pub struct Stripper {
    state: State,
    /// Le dernier octet émis était un `\r` en attente (devenu `\n` s'il n'est pas suivi de `\n`).
    pending_cr: bool,
    /// Garde les séquences de couleur et de style (`ESC [ … m`).
    keep_colors: bool,
    /// Paramètres de la séquence CSI en cours, relevés si les couleurs sont gardées.
    csi: Vec<u8>,
}

impl Stripper {
    pub fn new() -> Self {
        Stripper {
            state: State::Text,
            pending_cr: false,
            keep_colors: false,
            csi: Vec::new(),
        }
    }

    pub fn feed(&mut self, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len());
        for &byte in input {
            match self.state {
                State::Text => self.text(byte, &mut out),
                State::Escape => {
                    self.csi.clear();
                    self.state = match byte {
                        b'[' => State::Csi,
                        b']' => State::Osc,
                        0x20..=0x2f => State::Skip,
                        _ => State::Text,
                    }
                }
                State::Csi => {
                    if (0x40..=0x7e).contains(&byte) {
                        self.state = State::Text;
                        let style = byte == b'm'
                            && self
                                .csi
                                .iter()
                                .all(|b| matches!(b, b'0'..=b'9' | b';' | b':'));
                        if self.keep_colors && style {
                            out.extend_from_slice(b"\x1b[");
                            out.extend_from_slice(&self.csi);
                            out.push(b'm');
                        }
                    } else if self.keep_colors {
                        self.csi.push(byte);
                    }
                }
                State::Osc => match byte {
                    0x07 => self.state = State::Text,
                    0x1b => self.state = State::OscEscape,
                    _ => {}
                },
                State::OscEscape => {
                    self.state = if byte == b'\\' {
                        State::Text
                    } else {
                        State::Osc
                    }
                }
                State::Skip => self.state = State::Text,
            }
        }
        out
    }

    fn text(&mut self, byte: u8, out: &mut Vec<u8>) {
        // Un `\r` seul (barre de progression qui se réécrit) devient un saut de ligne ;
        // `\r\n` n'en donne qu'un.
        if self.pending_cr {
            self.pending_cr = false;
            out.push(b'\n');
            if byte == b'\n' {
                return;
            }
        }
        match byte {
            0x1b => self.state = State::Escape,
            b'\r' => self.pending_cr = true,
            b'\n' | b'\t' => out.push(byte),
            // Autres caractères de contrôle (BEL, backspace…) : ignorés. Les octets UTF-8 passent.
            0x00..=0x1f | 0x7f => {}
            _ => out.push(byte),
        }
    }
}

/// La fin d'une sortie, prête à être rejouée en tête de la suivante : au plus `max_lines`
/// lignes et `max_bytes` octets. Les couleurs restent ; tout ce qui déplace le curseur,
/// efface l'écran ou change de mode est retiré, pour que le terminal n'en hérite pas.
pub fn carry_over(raw: &[u8], max_lines: usize, max_bytes: usize) -> Vec<u8> {
    let mut stripper = Stripper {
        keep_colors: true,
        ..Stripper::new()
    };
    let mut text = stripper.feed(raw);
    if text.last().is_some_and(|&b| b != b'\n') {
        text.push(b'\n');
    }
    let mut tail = last_lines(&text, max_lines);
    if tail.len() > max_bytes {
        let cut = tail.len() - max_bytes;
        // On coupe de préférence sur une fin de ligne, sinon entre deux caractères UTF-8.
        let start = match tail[cut..].iter().position(|&b| b == b'\n') {
            Some(newline) if cut + newline + 1 < tail.len() => cut + newline + 1,
            _ => (cut..tail.len())
                .find(|&i| tail[i] & 0xc0 != 0x80)
                .unwrap_or(tail.len()),
        };
        tail = &tail[start..];
    }
    // Un terminal attend `\r\n` : un `\n` seul descendrait sans revenir en début de ligne.
    let mut out = Vec::with_capacity(tail.len() + max_lines);
    for &byte in tail {
        if byte == b'\n' {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

/// Les `n` dernières lignes de `text` (la fin de ligne finale ne compte pas comme une ligne).
pub fn last_lines(text: &[u8], n: usize) -> &[u8] {
    if n == 0 {
        return &[];
    }
    let body = text.strip_suffix(b"\n").unwrap_or(text);
    let mut seen = 0;
    for (index, &byte) in body.iter().enumerate().rev() {
        if byte == b'\n' {
            seen += 1;
            if seen == n {
                return &text[index + 1..];
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(chunks: &[&[u8]]) -> String {
        let mut stripper = Stripper::new();
        let out: Vec<u8> = chunks.iter().flat_map(|c| stripper.feed(c)).collect();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn removes_colors_and_osc() {
        assert_eq!(strip(&[b"\x1b[31mrouge\x1b[0m ok\r\n"]), "rouge ok\n");
        assert_eq!(strip(&[b"\x1b]0;titre\x07texte\x1b]8;;u\x1b\\!"]), "texte!");
        assert_eq!(strip(&["é\x1b(B".as_bytes()]), "é");
    }

    #[test]
    fn sequences_may_span_chunks() {
        assert_eq!(strip(&[b"a\x1b[3", b"1mb\r", b"\nc"]), "ab\nc");
    }

    #[test]
    fn lone_cr_becomes_newline() {
        assert_eq!(strip(&[b"10%\r50%\r100%\n"]), "10%\n50%\n100%\n");
    }

    #[test]
    fn carried_output_keeps_colors_and_nothing_else() {
        let raw = b"\x1b[?1049h\x1b[2J\x1b[H\x1b[31mrouge\x1b[0m\r\n\x1b]0;titre\x07fin\x1b[5C";
        assert_eq!(
            carry_over(raw, 10, 1000),
            b"\x1b[31mrouge\x1b[0m\r\nfin\r\n"
        );
        assert_eq!(carry_over(b"", 10, 1000), b"");
    }

    #[test]
    fn carried_output_is_bounded() {
        assert_eq!(carry_over(b"a\nb\nc\n", 2, 1000), b"b\r\nc\r\n");
        assert_eq!(carry_over(b"aaaa\nbb\n", 10, 5), b"bb\r\n");
        // Une seule ligne trop longue : coupée sans casser un caractère.
        assert_eq!(carry_over("ééé".as_bytes(), 10, 4), "é\r\n".as_bytes());
    }

    #[test]
    fn carried_output_survives_replay_in_a_terminal() {
        use tui_term::vt100;

        let mut parser = vt100::Parser::new(10, 40, 100);
        parser.process(&carry_over(
            b"avant\r\n\x1b[?1049hplein \xc3\xa9cran\r\n\x1b[2J",
            10,
            1000,
        ));
        parser.process(b"suite\r\n");
        assert!(!parser.screen().alternate_screen());
        assert_eq!(parser.screen().contents(), "avant\nplein écran\nsuite");
    }

    #[test]
    fn tail_lines() {
        assert_eq!(last_lines(b"a\nb\nc\n", 2), b"b\nc\n");
        assert_eq!(last_lines(b"a\nb\nc", 2), b"b\nc");
        assert_eq!(last_lines(b"a\nb\n", 10), b"a\nb\n");
        assert_eq!(last_lines(b"a\nb\n", 0), b"");
    }
}
