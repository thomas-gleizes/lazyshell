use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::SetTitle;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};
use ratatui::{DefaultTerminal, Frame};
use tui_term::vt100;
use tui_term::widget::{Cell as _, PseudoTerminal};

use crate::client::{Client, Stream, StreamEvent};
use crate::config::Config;
use crate::config::EnvSource;
use crate::daemon::{Command, SessionInfo, State, Target};
use crate::filter::{Filter, LineFilter};
use crate::protocol::EnvVar;
use crate::{i18n, keys, paths, search};

/// Hauteur du panneau de la commande (cadre compris).
const COMMAND_HEIGHT: u16 = 3;
const PAGE_SCROLL: usize = 10;
const WHEEL_SCROLL: usize = 3;
/// Défilement horizontal (colonnes par appui) quand le soft-wrap est désactivé.
const HSCROLL_STEP: usize = 8;
/// Largeur du terminal émulé quand le soft-wrap est désactivé : au-delà, les lignes se replient.
const NOWRAP_COLS: u16 = 200;
/// Évents de flux traités par tour de boucle, pour que l'interface reste réactive.
const EVENTS_PER_TICK: usize = 256;
/// Délai minimal avant de recharger une sortie dont des morceaux manquent : sous un
/// déluge continu, la recharger sans pause empêcherait de rien lire.
const LAG_RELOAD_DELAY: Duration = Duration::from_secs(2);
/// Intervalle entre deux relevés des autres daemons (connexion + liste de leurs sessions).
const DAEMON_REFRESH: Duration = Duration::from_secs(2);
/// Nombre maximal de lignes du panneau des daemons avant qu'il ne défile.
const DAEMON_ROWS: usize = 5;

/// Sortie de la session affichée : flux du daemon, écran émulé et défilement local.
struct View {
    session: String,
    run_id: u64,
    stream: Stream,
    parser: vt100::Parser,
    /// Taille (lignes, colonnes) du terminal émulé et du PTY, plus large que le panneau sans wrap.
    size: (u16, u16),
    scroll: usize,
    /// Recherche en cours : texte et ligne (depuis la plus ancienne) du dernier résultat.
    query: Option<String>,
    found_at: Option<usize>,
    opened_at: Instant,
    /// Des morceaux de sortie manquent : la vue est à recharger.
    lagged: bool,
    /// Filtre de lignes appliqué avant l'écran émulé (le filtre actif de l'App à l'ouverture).
    lines: Option<LineFilter>,
}

/// Sélecteur du filtre de sortie (`F`) : l'entrée 0 retire le filtre, les suivantes sont `filters`.
struct FilterPicker {
    filters: Vec<Filter>,
    selected: usize,
}

#[derive(Clone, Copy)]
enum Jump {
    Newest,
    Older,
    Newer,
}

/// Onglet du panneau de droite.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Output,
    /// La même sortie, mais le clavier va à la session (voir `App::terminal_ready`).
    Terminal,
    Env,
    Usage,
}

impl Tab {
    /// Dans l'ordre d'affichage ; le terminal, à part, est en dernier.
    const ALL: [Tab; 4] = [Tab::Output, Tab::Env, Tab::Usage, Tab::Terminal];

    fn label(self) -> &'static str {
        match self {
            Tab::Output => i18n::tab_output(),
            Tab::Terminal => i18n::tab_terminal(),
            Tab::Env => i18n::tab_env(),
            Tab::Usage => i18n::tab_usage(),
        }
    }

    fn next(self) -> Tab {
        match self {
            Tab::Output => Tab::Env,
            Tab::Env => Tab::Usage,
            // Le terminal n'est pas dans le tour des onglets : on y entre avec `i`.
            Tab::Usage | Tab::Terminal => Tab::Output,
        }
    }

    fn previous(self) -> Tab {
        match self {
            Tab::Output | Tab::Terminal => Tab::Usage,
            Tab::Env => Tab::Output,
            Tab::Usage => Tab::Env,
        }
    }
}

/// Daemon lazyshell joignable : un par fichier de config.
struct DaemonEntry {
    config: PathBuf,
    socket: PathBuf,
    /// Libellé court (dossier de la config), allongé si deux daemons portent le même.
    label: String,
    /// Sessions en cours d'exécution dans ce daemon.
    running: usize,
}

/// Panneau de gauche qui reçoit les touches de navigation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Daemons,
    Sessions,
}

struct App {
    /// Fichier de config et socket du daemon affiché.
    config_file: PathBuf,
    socket: PathBuf,
    control: Client,
    /// Copie de l'état des sessions, rafraîchie à chaque tour de boucle.
    infos: Vec<SessionInfo>,
    selected: usize,
    view: Option<View>,
    /// Lignes d'historique du terminal émulé (réglage `output.scrollback_lines`).
    scrollback_lines: usize,
    tab: Tab,
    /// Daemons connus (dont l'affiché), rafraîchis toutes les `DAEMON_REFRESH`.
    daemons: Vec<DaemonEntry>,
    daemons_checked: Instant,
    /// Daemon surligné dans le panneau (Entrée pour basculer dessus).
    daemon_sel: usize,
    focus: Focus,
    daemons_area: Rect,
    daemons_state: ListState,
    /// Zones cliquables des onglets, mises à jour à chaque affichage.
    tab_areas: Vec<(Tab, Rect)>,
    /// Zone de la liste des sessions, état de défilement et session de chaque ligne (None = titre de groupe).
    list_area: Rect,
    list_state: ListState,
    list_rows: Vec<Option<usize>>,
    /// Variables de la session sélectionnée (onglet Env) et défilement depuis le haut.
    env: Vec<EnvVar>,
    env_scroll: usize,
    /// Soft-wrap de la sortie (`w`) ; désactivé, les lignes sont tronquées et défilent horizontalement.
    wrap: bool,
    /// Décalage horizontal (colonnes) de la sortie quand le wrap est désactivé.
    hscroll: usize,
    /// Saisie de recherche en cours (`/`).
    input: Option<String>,
    /// Filtre de lignes actif, commun à toutes les sessions affichées.
    filter: Option<Filter>,
    picker: Option<FilterPicker>,
    show_help: bool,
    message: Option<String>,
    quit: bool,
    shutdown_requested: bool,
    /// Plein écran (`f`) : la sortie occupe tout le terminal, la liste est masquée.
    fullscreen: bool,
    /// Séquence de sortie de l'onglet Terminal en cours de frappe (`Ctrl+P` retenu).
    detach: keys::Detach,
    /// Intérieur du panneau de droite (sortie ou Env), mis à jour à chaque affichage.
    out_inner: Rect,
    /// Sélection à la souris dans le panneau, en coordonnées d'écran.
    selection: Option<Selection>,
    /// Texte actuellement sélectionné, relu dans le tampon à chaque affichage.
    selected_text: String,
    /// Dernier titre envoyé au terminal (évite de le renvoyer à chaque tour de boucle).
    title: String,
}

/// Sélection au glisser : `anchor` là où le bouton a été pressé, `cursor` la position courante.
#[derive(Clone, Copy)]
struct Selection {
    anchor: (u16, u16),
    cursor: (u16, u16),
    dragging: bool,
}

impl Selection {
    /// Bornes dans l'ordre de lecture (début, fin).
    fn ordered(&self) -> ((u16, u16), (u16, u16)) {
        let (a, c) = (self.anchor, self.cursor);
        if (a.1, a.0) <= (c.1, c.0) {
            (a, c)
        } else {
            (c, a)
        }
    }
}

pub fn run(config_file: &Path, socket: &Path, scrollback_lines: usize) -> Result<()> {
    let mut control = Client::connect(socket)?;
    let mut app = App {
        infos: control.list()?,
        control,
        config_file: config_file.to_path_buf(),
        socket: socket.to_path_buf(),
        daemons: Vec::new(),
        daemons_checked: Instant::now(),
        daemon_sel: 0,
        focus: Focus::Sessions,
        daemons_area: Rect::default(),
        daemons_state: ListState::default(),
        selected: 0,
        view: None,
        scrollback_lines,
        tab: Tab::Output,
        tab_areas: Vec::new(),
        list_area: Rect::default(),
        list_state: ListState::default(),
        list_rows: Vec::new(),
        env: Vec::new(),
        env_scroll: 0,
        wrap: true,
        hscroll: 0,
        input: None,
        filter: None,
        picker: None,
        show_help: false,
        message: None,
        quit: false,
        shutdown_requested: false,
        fullscreen: false,
        detach: keys::Detach::default(),
        out_inner: Rect::default(),
        selection: None,
        selected_text: String::new(),
        title: String::new(),
    };
    let mut terminal = ratatui::init();
    execute!(std::io::stdout(), EnableMouseCapture)?;
    let result = app.event_loop(&mut terminal);
    // Titre vide : le terminal reprend son titre par défaut.
    let _ = execute!(std::io::stdout(), DisableMouseCapture, SetTitle(""));
    ratatui::restore();
    result
}

/// En plein écran, la liste n'a plus de place (zone vide) et la sortie prend tout.
/// Retourne (liste, sortie, commande, pied) ; la commande occupe toute la largeur en bas.
fn layout(area: Rect, fullscreen: bool) -> (Rect, Rect, Rect, Rect) {
    let [main, command, footer] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(COMMAND_HEIGHT),
        Constraint::Length(1),
    ])
    .areas(area);
    if fullscreen {
        return (Rect::default(), main, command, footer);
    }
    let [left, right] =
        Layout::horizontal([Constraint::Length(32), Constraint::Min(20)]).areas(main);
    (left, right, command, footer)
}

/// Taille (lignes, colonnes) utile du panneau de sortie pour un terminal donné.
fn output_size(area: Rect, fullscreen: bool) -> (u16, u16) {
    let (_, right, _, _) = layout(area, fullscreen);
    let inner = Block::new().borders(Borders::ALL).inner(right);
    (inner.height.max(1), inner.width.max(1))
}

impl App {
    fn current(&self) -> &SessionInfo {
        &self.infos[self.selected]
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            self.infos = self
                .control
                .list()
                .context(i18n::daemon_connection_lost())?;
            self.selected = self.selected.min(self.infos.len() - 1);
            self.refresh_daemons();
            let size = terminal.size()?;
            self.sync_view(output_size(
                Rect::new(0, 0, size.width, size.height),
                self.fullscreen,
            ));
            self.sync_env();
            self.update_title();
            terminal.draw(|frame| self.draw(frame))?;

            if self.shutdown_requested {
                self.control.shutdown()?;
                break;
            }
            if event::poll(Duration::from_millis(50))? {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key(key),
                    Event::Mouse(mouse) => match mouse.kind {
                        MouseEventKind::ScrollUp => self.wheel(mouse.column, mouse.row, true),
                        MouseEventKind::ScrollDown => self.wheel(mouse.column, mouse.row, false),
                        MouseEventKind::Down(MouseButton::Left) => {
                            self.click(mouse.column, mouse.row)
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            self.drag(mouse.column, mouse.row)
                        }
                        MouseEventKind::Up(MouseButton::Left) => self.release(),
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Met à jour le titre de l'onglet du terminal (séquence OSC 2) : « ● lazyshell · projet · session » (l'icône est l'état de la session).
    /// Le projet est omis tant que les daemons ne sont pas relevés.
    fn update_title(&mut self) {
        let mut parts = vec!["lazyshell".to_string()];
        if let Some(entry) = self.daemons.iter().find(|d| d.socket == self.socket) {
            parts.push(entry.label.clone());
        }
        if let Some(info) = self.infos.get(self.selected) {
            parts.push(info.name.clone());
        }
        let mut title = parts.join(" · ");
        if let Some(info) = self.infos.get(self.selected) {
            // Pas de couleur dans un titre : l'échec a son propre symbole (✖) plutôt qu'un ● rouge.
            let icon = match info.state {
                State::NotStarted | State::Exited(0) => '○',
                State::Running => '●',
                State::Starting => '◐',
                State::NotReady => '⚠',
                State::Stopping => '◌',
                State::Waiting => '◔',
                State::Restarting { .. } => '↻',
                State::Exited(_) | State::Blocked => '✖',
            };
            title.insert_str(0, &format!("{icon} "));
        }
        if title != self.title {
            let _ = execute!(std::io::stdout(), SetTitle(title.as_str()));
            self.title = title;
        }
    }

    /// Relève les daemons joignables : celui affiché (état déjà connu) et les autres, auxquels
    /// on se connecte brièvement. Les sockets orphelines et les protocoles incompatibles sont ignorés.
    fn refresh_daemons(&mut self) {
        if !self.daemons.is_empty() && self.daemons_checked.elapsed() < DAEMON_REFRESH {
            return;
        }
        self.daemons_checked = Instant::now();
        let highlighted = self.daemons.get(self.daemon_sel).map(|d| d.socket.clone());
        let active = |infos: &[SessionInfo]| {
            infos
                .iter()
                .filter(|info| {
                    matches!(
                        info.state,
                        State::Running | State::Starting | State::NotReady | State::Stopping
                    )
                })
                .count()
        };
        let mut entries = Vec::new();
        for (config, socket) in paths::known_daemons().unwrap_or_default() {
            let running = if socket == self.socket {
                active(&self.infos)
            } else {
                match Client::connect(&socket).and_then(|mut client| client.list()) {
                    Ok(infos) => active(&infos),
                    Err(_) => continue,
                }
            };
            entries.push(DaemonEntry {
                config,
                socket,
                label: String::new(),
                running,
            });
        }
        // Daemon sans fichier de config enregistré : il reste affiché, c'est celui où l'on est.
        if !entries.iter().any(|entry| entry.socket == self.socket) {
            entries.push(DaemonEntry {
                config: self.config_file.clone(),
                socket: self.socket.clone(),
                label: String::new(),
                running: active(&self.infos),
            });
            entries.sort_by(|a, b| a.config.cmp(&b.config));
        }
        let labels: Vec<String> = entries
            .iter()
            .map(|entry| daemon_label(&entry.config, 1))
            .collect();
        for (entry, label) in entries.iter_mut().zip(&labels) {
            entry.label = if labels.iter().filter(|other| *other == label).count() > 1 {
                daemon_label(&entry.config, 2)
            } else {
                label.clone()
            };
        }
        let keep = highlighted.unwrap_or_else(|| self.socket.clone());
        self.daemon_sel = entries
            .iter()
            .position(|entry| entry.socket == keep)
            .unwrap_or(0);
        self.daemons = entries;
    }

    /// Bascule la TUI sur un autre daemon : nouvelle connexion de contrôle, sélection et
    /// vue remises à zéro. Sans effet (et message d'erreur) si le daemon ne répond plus.
    fn switch_daemon(&mut self, index: usize) {
        let Some(entry) = self.daemons.get(index) else {
            return;
        };
        if entry.socket == self.socket {
            return;
        }
        let (config, socket, label) = (
            entry.config.clone(),
            entry.socket.clone(),
            entry.label.clone(),
        );
        let connected = Client::connect(&socket).and_then(|mut client| {
            let infos = client.list()?;
            Ok((client, infos))
        });
        match connected {
            Ok((client, infos)) if !infos.is_empty() => {
                self.control = client;
                self.infos = infos;
                self.config_file = config;
                self.socket = socket;
                self.selected = 0;
                self.view = None;
                self.env.clear();
                self.env_scroll = 0;
                self.hscroll = 0;
                self.selection = None;
                self.focus = Focus::Sessions;
                self.message = Some(i18n::daemon_switched(&label));
                self.daemons_checked = Instant::now() - DAEMON_REFRESH;
            }
            Ok(_) => self.message = Some(i18n::daemon_empty(&label)),
            Err(err) => self.message = Some(i18n::labeled(&label, &err)),
        }
    }

    /// Aligne la vue sur la session sélectionnée et son exécution courante, applique
    /// la taille du panneau et absorbe le flux reçu.
    fn sync_view(&mut self, pane: (u16, u16)) {
        let size = self.emulated_size(pane);
        let info = self.current().clone();
        let stale = match &self.view {
            Some(view) => view.session != info.name || Some(view.run_id) != info.run_id,
            None => true,
        };
        if stale {
            self.view = None;
            if info.run_id.is_some() {
                self.open_view(&info.name, size);
            }
        }

        let Some(view) = &mut self.view else { return };
        if view.size != size {
            view.parser.screen_mut().set_size(size.0, size.1);
            view.size = size;
            let _ = self.control.resize(&view.session, size.0, size.1);
        }
        for _ in 0..EVENTS_PER_TICK {
            match view.stream.try_recv() {
                Some(StreamEvent::Data(data)) => match &mut view.lines {
                    Some(lines) => view.parser.process(&lines.feed(&data)),
                    None => view.parser.process(&data),
                },
                Some(StreamEvent::Skipped(_)) => {
                    if let Some(lines) = &mut view.lines {
                        lines.reset();
                    }
                    // CAN interrompt une séquence d'échappement coupée par le manque.
                    view.parser.process(b"\x18\x1b[0m\r\n");
                    view.lagged = true;
                }
                Some(StreamEvent::End) | None => break,
            }
        }
        // Pas pendant qu'on remonte l'historique : la lecture en cours serait perdue.
        if view.lagged && view.scroll == 0 && view.opened_at.elapsed() >= LAG_RELOAD_DELAY {
            self.reload_view(size);
        }
    }

    /// Rouvre la vue pour repartir de l'historique du daemon, sans perdre la recherche.
    fn reload_view(&mut self, size: (u16, u16)) {
        let Some(mut old) = self.view.take() else {
            return;
        };
        self.open_view(&old.session, size);
        match &mut self.view {
            Some(view) => {
                view.query = old.query;
                self.message = Some(i18n::view_reloaded().into());
            }
            // Réouverture refusée (le message dit pourquoi) : on garde l'affichage actuel.
            None => {
                old.lagged = false;
                self.view = Some(old);
            }
        }
    }

    /// Rafraîchit les variables de la session sélectionnée quand l'onglet Env est affiché.
    fn sync_env(&mut self) {
        if self.tab != Tab::Env {
            return;
        }
        let name = self.current().name.clone();
        match self.control.env_with_sources(&name) {
            Ok(vars) => self.env = vars,
            Err(err) => {
                self.env.clear();
                self.message = Some(err.to_string());
            }
        }
    }

    fn set_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.env_scroll = 0;
        }
    }

    /// Molette : sur la liste elle déplace la sélection, ailleurs elle défile la sortie.
    fn wheel(&mut self, column: u16, row: u16, up: bool) {
        self.selection = None;
        if self.daemons_area.contains((column, row).into()) {
            let last = self.daemons.len().saturating_sub(1);
            self.daemon_sel = if up {
                self.daemon_sel.saturating_sub(1)
            } else {
                (self.daemon_sel + 1).min(last)
            };
            self.focus = Focus::Daemons;
        } else if self.list_area.contains((column, row).into()) {
            let last = self.infos.len() - 1;
            self.selected = if up {
                self.selected.saturating_sub(1)
            } else {
                (self.selected + 1).min(last)
            };
        } else {
            let step = WHEEL_SCROLL as isize;
            self.scroll_by(if up { step } else { -step });
        }
    }

    fn click(&mut self, column: u16, row: u16) {
        let pos = (column, row).into();
        self.selection = None;
        if self.out_inner.contains(pos) {
            self.selection = Some(Selection {
                anchor: (column, row),
                cursor: (column, row),
                dragging: true,
            });
            return;
        }
        if self.daemons_area.contains(pos) {
            let inner = Block::new().borders(Borders::ALL).inner(self.daemons_area);
            self.focus = Focus::Daemons;
            if inner.contains(pos) {
                let index = self.daemons_state.offset() + (row - inner.y) as usize;
                if index < self.daemons.len() {
                    self.daemon_sel = index;
                    self.switch_daemon(index);
                }
            }
            return;
        }
        if self.list_area.contains(pos) {
            let inner = Block::new().borders(Borders::ALL).inner(self.list_area);
            self.focus = Focus::Sessions;
            if inner.contains(pos) {
                let index = self.list_state.offset() + (row - inner.y) as usize;
                if let Some(&Some(session)) = self.list_rows.get(index) {
                    self.selected = session;
                }
            }
            return;
        }
        let hit = self
            .tab_areas
            .iter()
            .find(|(_, area)| area.contains((column, row).into()));
        if let Some(&(tab, _)) = hit {
            self.set_tab(tab);
        }
    }

    /// Étend la sélection en cours, la position est ramenée dans le panneau.
    fn drag(&mut self, column: u16, row: u16) {
        let inner = self.out_inner;
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let x = column.clamp(inner.x, inner.right() - 1);
        let y = row.clamp(inner.y, inner.bottom() - 1);
        if let Some(sel) = self.selection.as_mut().filter(|sel| sel.dragging) {
            sel.cursor = (x, y);
        }
    }

    /// Relâchement : un simple clic n'a rien sélectionné, un glisser copie le texte.
    fn release(&mut self) {
        let Some(sel) = &mut self.selection else {
            return;
        };
        sel.dragging = false;
        if sel.anchor == sel.cursor {
            self.selection = None;
            return;
        }
        if !self.selected_text.is_empty() {
            copy_to_clipboard(&self.selected_text);
            self.message = Some(i18n::copied(self.selected_text.chars().count()));
        }
    }

    /// Surligne la sélection et en relit le texte dans le tampon déjà dessiné.
    fn apply_selection(&mut self, frame: &mut Frame) {
        self.selected_text.clear();
        let Some(sel) = self.selection else { return };
        let inner = self.out_inner.intersection(frame.area());
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let ((sx, sy), (ex, ey)) = sel.ordered();
        let buf = frame.buffer_mut();
        let mut lines = Vec::new();
        for y in sy.max(inner.y)..=ey.min(inner.bottom() - 1) {
            let from = if y == sy { sx } else { inner.x };
            let to = if y == ey { ex } else { inner.right() - 1 };
            let mut line = String::new();
            for x in from.max(inner.x)..=to.min(inner.right() - 1) {
                let cell = &mut buf[(x, y)];
                line.push_str(cell.symbol());
                cell.set_style(Style::new().add_modifier(Modifier::REVERSED));
            }
            lines.push(line.trim_end().to_string());
        }
        self.selected_text = lines.join("\n").trim_end().to_string();
    }

    fn open_view(&mut self, session: &str, size: (u16, u16)) {
        // Le PTY prend la taille du panneau avant le rejeu, pour un affichage cohérent.
        let _ = self.control.resize(session, size.0, size.1);
        match Client::subscribe(&self.socket, session) {
            Ok(stream) => {
                self.view = Some(View {
                    session: session.to_string(),
                    run_id: stream.run_id,
                    stream,
                    parser: vt100::Parser::new(size.0, size.1, self.scrollback_lines),
                    size,
                    scroll: 0,
                    query: None,
                    found_at: None,
                    opened_at: Instant::now(),
                    lagged: false,
                    lines: self.filter.clone().map(|f| LineFilter::new(vec![f])),
                });
            }
            Err(err) => self.message = Some(i18n::labeled(session, &err)),
        }
    }

    /// Onglet Terminal actif : le clavier va à la session affichée, qui doit tourner, sans
    /// filtre de sortie (il cacherait une partie de ce qu'elle écrit).
    fn terminal_ready(&self) -> bool {
        let info = self.current();
        self.tab == Tab::Terminal
            && self.filter.is_none()
            && matches!(
                info.state,
                State::Running | State::Starting | State::NotReady
            )
            && self
                .view
                .as_ref()
                .is_some_and(|view| view.session == info.name)
    }

    /// Pourquoi l'onglet Terminal ne reçoit pas le clavier, s'il est affiché sans le recevoir.
    fn terminal_blocked(&self) -> Option<&'static str> {
        if self.tab != Tab::Terminal || self.terminal_ready() {
            return None;
        }
        Some(if self.filter.is_some() {
            i18n::terminal_needs_no_filter()
        } else {
            i18n::terminal_needs_running()
        })
    }

    /// Onglet Terminal : tout est transmis à la session, sauf `Ctrl+]` ou `Ctrl+P Ctrl+Q`, qui
    /// ramènent à la sortie.
    fn on_terminal_key(&mut self, key: KeyEvent) {
        let Some(view) = &mut self.view else { return };
        let Some(bytes) = keys::encode(key, view.parser.screen().application_cursor()) else {
            return;
        };
        let (bytes, leave) = self.detach.process(&bytes);
        if leave {
            self.set_tab(Tab::Output);
        }
        let Some(view) = &mut self.view else { return };
        if bytes.is_empty() {
            return;
        }
        // On tape sur le direct : plus de retour en arrière dans l'historique.
        view.scroll = 0;
        let session = view.session.clone();
        if let Err(err) = self.control.input(&session, bytes) {
            self.message = Some(i18n::labeled(&session, &err));
            self.set_tab(Tab::Output);
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        self.message = None;
        if self.show_help {
            self.show_help = false;
            return;
        }
        if self.picker.is_some() {
            self.on_picker_key(key);
            return;
        }
        if self.input.is_some() {
            self.on_search_key(key);
            return;
        }
        if self.terminal_ready() {
            self.on_terminal_key(key);
            return;
        }
        let last = self.infos.len() - 1;
        let name = self.current().name.clone();
        let group = self.current().group.clone();
        let session = || Target::Session(name.clone());
        let group = || Target::Group(group.clone());
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::Char('Q') => {
                self.message = Some(i18n::stopping_all().into());
                self.shutdown_requested = true;
            }
            KeyCode::Char('L') => match self.control.reload() {
                Ok(report) => {
                    self.message = Some(i18n::config_reloaded(&report.summary()));
                    self.refresh_filter();
                }
                Err(err) => self.message = Some(i18n::reload_refused(&err)),
            },
            KeyCode::Char('i') => self.set_tab(Tab::Terminal),
            KeyCode::Enter if self.focus == Focus::Sessions => self.set_tab(Tab::Terminal),
            KeyCode::Char('F') => self.open_picker(),
            KeyCode::Tab => self.set_tab(self.tab.next()),
            KeyCode::BackTab => self.set_tab(self.tab.previous()),
            KeyCode::Char('/') => self.input = Some(String::new()),
            KeyCode::Char('n') => self.jump(Jump::Older),
            KeyCode::Char('N') => self.jump(Jump::Newer),
            KeyCode::Esc => {
                let searching = self.view.as_ref().is_some_and(|view| view.query.is_some());
                if let Some(view) = &mut self.view {
                    view.query = None;
                    view.found_at = None;
                }
                // Sans recherche à effacer, Échap quitte le plein écran.
                if self.fullscreen && !searching {
                    self.toggle_fullscreen();
                }
            }
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Char('w') => self.toggle_wrap(),
            KeyCode::Char('f') => self.toggle_fullscreen(),
            KeyCode::Left if !self.wrap => self.hscroll = self.hscroll.saturating_sub(HSCROLL_STEP),
            KeyCode::Right if !self.wrap => self.hscroll += HSCROLL_STEP,
            KeyCode::Char('1') => self.focus = Focus::Daemons,
            KeyCode::Char('2') => self.focus = Focus::Sessions,
            KeyCode::Enter if self.focus == Focus::Daemons => self.switch_daemon(self.daemon_sel),
            KeyCode::Char('j') | KeyCode::Down if self.focus == Focus::Daemons => {
                self.daemon_sel = (self.daemon_sel + 1).min(self.daemons.len().saturating_sub(1))
            }
            KeyCode::Char('k') | KeyCode::Up if self.focus == Focus::Daemons => {
                self.daemon_sel = self.daemon_sel.saturating_sub(1)
            }
            KeyCode::Char('j') | KeyCode::Down => self.selected = (self.selected + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Char('s') => self.send(Command::Start(session())),
            KeyCode::Char('x') => self.send(Command::Stop(session())),
            KeyCode::Char('r') => self.send(Command::Restart(session())),
            KeyCode::Char('S') => self.send(Command::Start(group())),
            KeyCode::Char('X') => self.send(Command::Stop(group())),
            KeyCode::Char('R') => self.send(Command::Restart(group())),
            KeyCode::PageUp => self.scroll_by(PAGE_SCROLL as isize),
            KeyCode::PageDown => self.scroll_by(-(PAGE_SCROLL as isize)),
            KeyCode::Char('g') => self.scroll_by(isize::MAX / 2),
            KeyCode::Char('G') => self.scroll_by(isize::MIN / 2),
            _ => {}
        }
    }

    /// Ouvre le sélecteur avec les filtres de la session affichée, relus dans le fichier.
    fn open_picker(&mut self) {
        let config = match Config::parse(&self.config_file) {
            Ok(config) => config,
            Err(err) => return self.message = Some(format!("{err:#}")),
        };
        let filters: Vec<Filter> = config
            .filters_for(&self.current().name)
            .into_iter()
            .cloned()
            .collect();
        if filters.is_empty() {
            self.message = Some(i18n::no_filter_defined().into());
            return;
        }
        // L'entrée 0 retire le filtre ; le filtre actif est présélectionné.
        let selected = self
            .filter
            .as_ref()
            .and_then(|active| filters.iter().position(|f| f.name == active.name))
            .map_or(0, |index| index + 1);
        self.picker = Some(FilterPicker { filters, selected });
    }

    fn on_picker_key(&mut self, key: KeyEvent) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.picker = None,
            KeyCode::Char('j') | KeyCode::Down => {
                picker.selected = (picker.selected + 1).min(picker.filters.len())
            }
            KeyCode::Char('k') | KeyCode::Up => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Enter => {
                let chosen = picker
                    .selected
                    .checked_sub(1)
                    .map(|i| picker.filters[i].clone());
                self.picker = None;
                self.message = Some(match &chosen {
                    Some(filter) => i18n::filter_applied(&filter.name),
                    None => i18n::filter_cleared().into(),
                });
                self.set_filter(chosen);
            }
            _ => {}
        }
    }

    /// Change de filtre. La vue est rouverte : le rejeu de l'historique repasse dans le filtre.
    fn set_filter(&mut self, filter: Option<Filter>) {
        self.filter = filter;
        self.view = None;
    }

    /// Après un rechargement : le filtre actif est relu dans le fichier (ses motifs ont pu changer).
    fn refresh_filter(&mut self) {
        let Some(active) = self.filter.take() else {
            return;
        };
        let fresh = Config::parse(&self.config_file)
            .ok()
            .and_then(|config| config.filters.into_iter().find(|f| f.name == active.name));
        if fresh.is_none() {
            self.message = Some(i18n::filter_gone(&active.name));
        }
        self.set_filter(fresh);
    }

    fn on_search_key(&mut self, key: KeyEvent) {
        let Some(input) = &mut self.input else { return };
        match key.code {
            KeyCode::Esc => self.input = None,
            KeyCode::Enter => {
                let query = std::mem::take(input);
                self.input = None;
                if let Some(view) = &mut self.view {
                    view.query = (!query.is_empty()).then_some(query);
                    view.found_at = None;
                }
                self.jump(Jump::Newest);
            }
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => input.push(c),
            _ => {}
        }
    }

    /// Va à l'occurrence suivante de la recherche : la plus récente, ou la plus
    /// ancienne / plus récente que la précédente.
    fn jump(&mut self, jump: Jump) {
        let Some(view) = &mut self.view else { return };
        let Some(query) = view.query.clone() else {
            if !matches!(jump, Jump::Newest) {
                self.message = Some(i18n::no_search().into());
            }
            return;
        };
        let lines = search::history_lines(&mut view.parser);
        let found = search::matching_lines(&lines, &query);
        let target = match (jump, view.found_at) {
            (Jump::Older, Some(at)) => found.iter().rev().find(|&&line| line < at),
            (Jump::Newer, Some(at)) => found.iter().find(|&&line| line > at),
            (Jump::Newest, _) | (_, None) => found.last(),
        };
        match target {
            Some(&line) => {
                view.found_at = Some(line);
                // Le défilement se compte depuis le bas : on place l'occurrence au milieu.
                let from_bottom = lines.len() - 1 - line;
                view.scroll = from_bottom.saturating_sub(view.size.0 as usize / 2);
            }
            None if found.is_empty() => self.message = Some(i18n::no_match(&query)),
            None => self.message = Some(i18n::no_other_match().into()),
        }
    }

    /// Taille du terminal émulé pour un panneau donné : sa largeur avec wrap, fixe sans.
    fn emulated_size(&self, pane: (u16, u16)) -> (u16, u16) {
        if self.wrap {
            pane
        } else {
            (pane.0, NOWRAP_COLS.max(pane.1))
        }
    }

    /// Bascule le soft-wrap. La vue est rouverte : le rejeu de l'historique se fait ainsi
    /// à la nouvelle largeur plutôt que sur un écran déjà replié.
    fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.hscroll = 0;
        self.view = None;
        self.message = Some(i18n::wrap_state(self.wrap).into());
    }

    /// Bascule le plein écran. Comme pour le wrap, la vue est rouverte pour rejouer
    /// l'historique à la nouvelle largeur.
    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        self.view = None;
        self.message = Some(i18n::fullscreen_state(self.fullscreen).into());
    }

    /// Défile vers le passé (`delta` > 0, sortie) ou vers le haut (onglet Env) ; négatif en sens inverse.
    fn scroll_by(&mut self, delta: isize) {
        match self.tab {
            Tab::Output | Tab::Terminal => {
                if let Some(view) = &mut self.view {
                    view.scroll = view.scroll.saturating_add_signed(delta);
                }
            }
            Tab::Env => self.env_scroll = self.env_scroll.saturating_add_signed(-delta),
            Tab::Usage => {}
        }
    }

    fn send(&mut self, command: Command) {
        if let Err(err) = self.control.command(command) {
            self.message = Some(err.to_string());
        }
    }

    fn draw(&mut self, frame: &mut Frame) {
        let (left, right, command, footer) = layout(frame.area(), self.fullscreen);

        if self.fullscreen {
            self.list_area = Rect::default();
            self.daemons_area = Rect::default();
        } else {
            let rows = self.daemons.len().clamp(1, DAEMON_ROWS) as u16;
            let [daemons, sessions] =
                Layout::vertical([Constraint::Length(rows + 2), Constraint::Min(3)]).areas(left);
            self.draw_daemons(frame, daemons);
            self.draw_list(frame, sessions);
        }
        self.draw_output(frame, right);
        self.out_inner = Block::new().borders(Borders::ALL).inner(right);
        self.apply_selection(frame);
        self.draw_command(frame, command);

        let text = match (&self.input, &self.message) {
            (Some(input), _) => i18n::search_prompt(input),
            (None, Some(message)) => message.clone(),
            (None, None) if self.terminal_ready() => i18n::terminal_hint().to_string(),
            (None, None) if self.terminal_blocked().is_some() => {
                self.terminal_blocked().unwrap_or_default().to_string()
            }
            (None, None) => i18n::footer_hints().to_string(),
        };
        frame.render_widget(
            Paragraph::new(text).style(Style::new().fg(Color::DarkGray)),
            footer,
        );

        if self.show_help {
            self.draw_help(frame);
        }
        if self.picker.is_some() {
            self.draw_picker(frame);
        }
    }

    /// Commande de la session sélectionnée, qu'elle tourne ou non.
    fn draw_command(&self, frame: &mut Frame, area: Rect) {
        // La raison d'une attente s'affiche dans le titre, même sous une ancienne sortie.
        let mut title = vec![Span::raw(i18n::command_title())];
        let info = self.current();
        let reason = info
            .wait
            .as_ref()
            .map(i18n::wait_reason)
            .or_else(|| info.gave_up.map(i18n::gave_up));
        if let Some(reason) = reason {
            title.push(Span::styled(
                format!("· {reason} "),
                Style::new().fg(Color::Yellow),
            ));
        }
        // Une commande multiligne tient sur une seule ligne d'affichage.
        let command = self.current().command.trim().replace('\n', " ↵ ");
        let line = Line::from(vec![
            Span::styled("$ ", Style::new().fg(Color::Cyan)),
            Span::raw(command),
        ]);
        frame.render_widget(
            Paragraph::new(line).block(Block::new().borders(Borders::ALL).title(Line::from(title))),
            area,
        );
    }

    fn draw_daemons(&mut self, frame: &mut Frame, area: Rect) {
        let items: Vec<ListItem> = self
            .daemons
            .iter()
            .map(|entry| {
                let current = entry.socket == self.socket;
                let (symbol, color) = if entry.running > 0 {
                    ("●", Color::Green)
                } else {
                    ("○", Color::DarkGray)
                };
                let name_style = if current {
                    Style::new().add_modifier(Modifier::BOLD)
                } else {
                    Style::new()
                };
                Line::from(vec![
                    Span::raw(if current { "▸ " } else { "  " }),
                    Span::styled(format!("{symbol} "), Style::new().fg(color)),
                    Span::styled(entry.label.clone(), name_style),
                    Span::styled(
                        format!("  {}", i18n::daemon_running(entry.running)),
                        Style::new().fg(Color::DarkGray),
                    ),
                ])
                .into()
            })
            .collect();
        let focused = self.focus == Focus::Daemons;
        let list = List::new(items)
            .block(
                Block::new()
                    .borders(Borders::ALL)
                    .border_style(focus_style(focused))
                    .title(i18n::daemons_title()),
            )
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        self.daemons_area = area;
        // Hors focus, seul le repère ▸ marque le daemon courant.
        self.daemons_state
            .select(focused.then_some(self.daemon_sel));
        frame.render_stateful_widget(list, area, &mut self.daemons_state);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let mut items = Vec::new();
        self.list_rows.clear();
        let mut selected_row = 0;
        let mut last_group: Option<&str> = None;
        for (pos, session) in self.infos.iter().enumerate() {
            if last_group != Some(session.group.as_str()) {
                items.push(ListItem::new(Line::styled(
                    session.group.to_uppercase(),
                    Style::new().add_modifier(Modifier::BOLD).fg(Color::Cyan),
                )));
                self.list_rows.push(None);
                last_group = Some(session.group.as_str());
            }
            self.list_rows.push(Some(pos));
            if pos == self.selected {
                selected_row = items.len();
            }
            let (symbol, color, label) = status_display(session);
            // Colonnes de la liste hors cadre, symbole et état (séparés par deux espaces).
            let room = (area.width as usize).saturating_sub(2 + 2 + 2 + label.chars().count());
            let name = Span::raw(list_label(session, room));
            // L'état est calé à droite : le vide va entre le nom et lui.
            let gap = " ".repeat(2 + room.saturating_sub(name.width()));
            items.push(ListItem::new(Line::from(vec![
                Span::styled(format!("{symbol} "), Style::new().fg(color)),
                name,
                Span::raw(gap),
                Span::styled(label, Style::new().fg(Color::DarkGray)),
            ])));
        }
        let list = List::new(items)
            .block(
                Block::new()
                    .borders(Borders::ALL)
                    .border_style(focus_style(self.focus == Focus::Sessions))
                    .title(i18n::sessions_title()),
            )
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        self.list_area = area;
        self.list_state.select(Some(selected_row));
        frame.render_stateful_widget(list, area, &mut self.list_state);
    }

    fn draw_output(&mut self, frame: &mut Frame, area: Rect) {
        let title = self.current().title_or_name().to_string();
        let mut spans = vec![Span::raw(format!(" {title} "))];
        // Le titre démarre une colonne après le coin du cadre.
        let mut x = area.x + 1 + spans[0].width() as u16;
        self.tab_areas.clear();
        for tab in Tab::ALL {
            if tab == Tab::Terminal {
                // À part des onglets du tour (`Tab`) : on y entre avec `i`.
                spans.push(Span::styled(" │", Style::new().fg(Color::DarkGray)));
                x += 2;
            }
            let label = format!(" {} ", tab.label());
            let width = label.chars().count() as u16;
            let style = if tab == self.tab {
                Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                Style::new().fg(Color::DarkGray)
            };
            self.tab_areas.push((tab, Rect::new(x, area.y, width, 1)));
            spans.push(Span::styled(label, style));
            x += width;
        }
        let shows_output = matches!(self.tab, Tab::Output | Tab::Terminal);
        if let (true, Some(filter)) = (shows_output, &self.filter) {
            spans.push(Span::styled(
                format!(" · {} ", i18n::filter_tag(&filter.name)),
                Style::new().fg(Color::Yellow),
            ));
        }
        if shows_output && !self.wrap {
            spans.push(Span::raw(format!(" · {} ", i18n::nowrap_tag())));
        }
        let block = Block::new().borders(Borders::ALL).title(Line::from(spans));
        match self.tab {
            Tab::Env => return self.draw_env(frame, area, block),
            Tab::Usage => return self.draw_usage(frame, area, block),
            Tab::Output | Tab::Terminal => {}
        }
        let interactive = self.terminal_ready();
        let Some(view) = &mut self.view else {
            let hint = match &self.infos[self.selected].wait {
                Some(wait) => i18n::wait_reason(wait),
                None => i18n::session_stopped_hint().to_string(),
            };
            frame.render_widget(
                Paragraph::new(hint)
                    .wrap(ratatui::widgets::Wrap { trim: false })
                    .block(block),
                area,
            );
            return;
        };

        view.parser.screen_mut().set_scrollback(view.scroll);
        // set_scrollback borne la valeur : on la relit pour ne pas dépasser l'historique.
        view.scroll = view.parser.screen().scrollback();
        let inner = block.inner(area);
        let (_, cols) = view.parser.screen().size();
        let hscroll = if self.wrap {
            0
        } else {
            self.hscroll.min(cols.saturating_sub(inner.width) as usize)
        };
        self.hscroll = hscroll;
        if self.wrap {
            frame.render_widget(PseudoTerminal::new(view.parser.screen()).block(block), area);
        } else {
            frame.render_widget(block, area);
            draw_columns(frame, view.parser.screen(), inner, hscroll);
        }
        if let Some(query) = &view.query {
            let highlight = Style::new().bg(Color::Yellow).fg(Color::Black);
            for (row, text) in view.parser.screen().rows(0, cols).enumerate() {
                let y = inner.y + row as u16;
                if y >= inner.bottom() {
                    break;
                }
                for (start, len) in search::match_columns(&text, query) {
                    let Some(start) = start.checked_sub(hscroll) else {
                        continue;
                    };
                    let x = inner.x + start as u16;
                    if x < inner.right() {
                        let width = (len as u16).min(inner.right() - x);
                        frame
                            .buffer_mut()
                            .set_style(Rect::new(x, y, width, 1), highlight);
                    }
                }
            }
        }
        // Mode terminal : le curseur du programme, là où les prochaines touches apparaîtront.
        if interactive && view.scroll == 0 && !view.parser.screen().hide_cursor() {
            let (row, col) = view.parser.screen().cursor_position();
            let x = (col as usize)
                .checked_sub(hscroll)
                .map(|x| inner.x + x as u16);
            let y = inner.y + row;
            if let Some(x) = x.filter(|&x| x < inner.right() && y < inner.bottom()) {
                frame.set_cursor_position((x, y));
            }
        }
        view.parser.screen_mut().set_scrollback(0);
    }

    fn draw_env(&mut self, frame: &mut Frame, area: Rect, block: Block) {
        let inner = block.inner(area);
        let max_scroll = self.env.len().saturating_sub(inner.height as usize);
        self.env_scroll = self.env_scroll.min(max_scroll);
        let lines: Vec<Line> = if self.env.is_empty() {
            vec![Line::styled(
                i18n::env_empty(),
                Style::new().fg(Color::DarkGray),
            )]
        } else {
            self.env
                .iter()
                .skip(self.env_scroll)
                .map(|var| {
                    let color = match var.source {
                        EnvSource::Root => Color::Magenta,
                        EnvSource::Group => Color::Yellow,
                        EnvSource::Session => Color::Green,
                    };
                    Line::from(vec![
                        Span::styled(format!("{:<8}", var.source.label()), Style::new().fg(color)),
                        Span::styled(var.name.clone(), Style::new().fg(Color::Cyan)),
                        Span::styled("=", Style::new().fg(Color::DarkGray)),
                        // Une valeur multiligne reste sur une seule ligne d'affichage.
                        Span::raw(var.value.replace('\n', "\\n")),
                    ])
                })
                .collect()
        };
        frame.render_widget(Paragraph::new(lines).block(block), area);
    }

    /// Consommation actuelle de la session sélectionnée, relue dans `infos` (rafraîchie à chaque tour).
    fn draw_usage(&self, frame: &mut Frame, area: Rect, block: Block) {
        let info = self.current();
        let label =
            |text: &str| Span::styled(format!("{:<12}", text), Style::new().fg(Color::Cyan));
        let lines = match &info.usage {
            Some(usage) => vec![
                Line::from(vec![
                    label(i18n::usage_pid()),
                    Span::raw(info.pid.map_or("-".to_string(), |p| p.to_string())),
                ]),
                Line::from(vec![
                    label(i18n::usage_cpu()),
                    Span::raw(format!("{:.1} %", usage.cpu_percent)),
                ]),
                Line::from(vec![
                    label(i18n::usage_memory()),
                    Span::raw(crate::format_bytes(usage.memory_bytes)),
                ]),
                Line::from(vec![
                    label(i18n::usage_ports()),
                    Span::raw(crate::format_ports(&usage.ports)),
                ]),
                Line::from(vec![
                    label(i18n::usage_uptime()),
                    Span::raw(i18n::running(info.uptime.as_secs())),
                ]),
            ],
            None => vec![Line::styled(
                i18n::usage_empty(),
                Style::new().fg(Color::DarkGray),
            )],
        };
        frame.render_widget(Paragraph::new(lines).block(block), area);
    }

    fn draw_picker(&self, frame: &mut Frame) {
        let Some(picker) = &self.picker else { return };
        let mut items = vec![ListItem::new(i18n::filter_none_entry())];
        items.extend(picker.filters.iter().map(|f| {
            ListItem::new(Line::from(vec![
                Span::raw(format!("{}  ", f.name)),
                Span::styled(f.describe(), Style::new().fg(Color::DarkGray)),
            ]))
        }));
        let height = (items.len() as u16 + 4).min(frame.area().height);
        let area = frame
            .area()
            .centered(Constraint::Percentage(60), Constraint::Length(height));
        let block = Block::new()
            .borders(Borders::ALL)
            .title(i18n::filter_picker_title())
            .title_bottom(i18n::filter_picker_hint());
        let list = List::new(items)
            .block(block)
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
            .highlight_symbol("▶ ");
        let mut state = ListState::default().with_selected(Some(picker.selected));
        frame.render_widget(ratatui::widgets::Clear, area);
        frame.render_stateful_widget(list, area, &mut state);
    }

    fn draw_help(&self, frame: &mut Frame) {
        let text = i18n::help_text();
        let area = frame
            .area()
            .centered(Constraint::Length(74), Constraint::Length(27));
        frame.render_widget(ratatui::widgets::Clear, area);
        frame.render_widget(
            Paragraph::new(text)
                .block(Block::new().borders(Borders::ALL).title(i18n::help_title())),
            area,
        );
    }
}

/// Dessine la fenêtre de `area` sur l'écran émulé, à partir de la colonne `hscroll`.
fn draw_columns(frame: &mut Frame, screen: &vt100::Screen, area: Rect, hscroll: usize) {
    for y in 0..area.height {
        for x in 0..area.width {
            if let Some(cell) = screen.cell(y, hscroll as u16 + x) {
                cell.apply(&mut frame.buffer_mut()[(area.x + x, area.y + y)]);
            }
        }
    }
}

/// Cadre du panneau qui a le focus : cyan, les autres gardent le style par défaut.
fn focus_style(focused: bool) -> Style {
    if focused {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new()
    }
}

/// Libellé d'un daemon : les `depth` derniers dossiers du chemin de sa config.
fn daemon_label(config: &Path, depth: usize) -> String {
    let parts: Vec<&str> = config
        .parent()
        .map(|dir| {
            dir.components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect()
        })
        .unwrap_or_default();
    let start = parts.len().saturating_sub(depth);
    let label = parts[start..].join("/");
    if label.is_empty() || label == "/" {
        config.display().to_string()
    } else {
        label
    }
}

/// Libellé d'une session dans la liste, sur `room` colonnes au plus : le titre (sinon le
/// nom) s'il tient, sinon le `short_title`, sinon le tout tronqué avec « … ».
fn list_label(session: &SessionInfo, room: usize) -> String {
    let full = session.title_or_name();
    if full.chars().count() <= room {
        return full.to_string();
    }
    let short = session.short_title.as_deref().unwrap_or(full);
    if short.chars().count() <= room {
        return short.to_string();
    }
    let keep = room.saturating_sub(1);
    let mut cut: String = short.chars().take(keep).collect();
    if room > 0 {
        cut.push('…');
    }
    cut
}

/// Symbole, couleur et texte d'une session dans la liste.
fn status_display(session: &SessionInfo) -> (&'static str, Color, String) {
    let (symbol, color, mut label) = match session.state {
        State::NotStarted => ("○", Color::DarkGray, i18n::stopped().into()),
        State::Running if session.outdated => (
            "●",
            Color::Green,
            format!("{} ~", format_duration(session.uptime.as_secs())),
        ),
        State::Running => ("●", Color::Green, format_duration(session.uptime.as_secs())),
        State::Starting => (
            "◐",
            Color::Yellow,
            format!(
                "{} {}",
                i18n::starting(),
                format_duration(session.uptime.as_secs())
            ),
        ),
        State::NotReady => ("⚠", Color::Yellow, i18n::not_ready().into()),
        State::Stopping => ("◌", Color::Yellow, i18n::stopping().into()),
        State::Exited(0) => ("○", Color::DarkGray, i18n::finished().into()),
        State::Exited(code) => ("●", Color::Red, i18n::failed(code)),
        State::Waiting => ("◔", Color::Yellow, i18n::waiting().into()),
        State::Blocked => ("✖", Color::Red, i18n::blocked().into()),
        State::Restarting {
            delay,
            attempt,
            max,
        } => {
            // Le numéro de l'essai est déjà dans le texte : pas de `↻N` en plus.
            let label = i18n::restarting(delay, attempt, max);
            return ("↻", Color::Yellow, label);
        }
    };
    if session.restarts > 0 {
        label = format!("{label} ↻{}", session.restarts);
    }
    (symbol, color, label)
}

pub fn format_duration(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m{:02}s", secs / 60, secs % 60),
        3600..86_400 => format!("{}h{:02}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d{:02}h", secs / 86_400, secs % 86_400 / 3600),
    }
}

#[cfg(test)]
mod format_duration_tests {
    use super::format_duration;

    #[test]
    fn picks_seconds_minutes_hours_then_days() {
        assert_eq!(format_duration(45), "45s");
        assert_eq!(format_duration(185), "3m05s");
        assert_eq!(format_duration(4500), "1h15m");
        assert_eq!(format_duration(86_399), "23h59m");
        assert_eq!(format_duration(86_400), "1d00h");
        assert_eq!(format_duration(183_600), "2d03h");
    }
}

/// Copie `text` dans le presse-papiers : séquence OSC 52 (comprise par la plupart des
/// terminaux, dont Windows Terminal sous WSL) et, en renfort, un utilitaire système s'il existe.
fn copy_to_clipboard(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = out.flush();
    // Sous WSL, le presse-papiers Windows : le texte passe en base64 pour garder UTF-8 et les
    // retours à la ligne. La ligne de commande Windows est limitée à ~32 000 caractères.
    let encoded = base64(text.as_bytes());
    if encoded.len() < 24_000 {
        let script = format!(
            "Set-Clipboard -Value ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{encoded}')))"
        );
        let child = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            // Attendu dans un thread pour ne pas bloquer la TUI ni laisser de processus zombie.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return;
        }
    }
    for (program, args) in [
        ("wl-copy", &[][..]),
        ("xclip", &["-selection", "clipboard"][..]),
        ("xsel", &["-ib"][..]),
    ] {
        let child = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            // Ces outils restent parfois en arrière-plan pour servir la sélection : on ne les attend pas.
            return;
        }
    }
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{base64, list_label};
    use crate::daemon::{SessionInfo, State};
    use std::time::Duration;

    fn info(name: &str, title: Option<&str>, short: Option<&str>) -> SessionInfo {
        SessionInfo {
            name: name.into(),
            title: title.map(Into::into),
            short_title: short.map(Into::into),
            group: String::new(),
            state: State::NotStarted,
            uptime: Duration::ZERO,
            run_id: None,
            outdated: false,
            pid: None,
            usage: None,
            command: String::new(),
            wait: None,
            restarts: 0,
            gave_up: None,
        }
    }

    #[test]
    fn list_label_falls_back_from_title_to_short_title_to_truncation() {
        let s = info("api", Some("API Gateway"), Some("Gateway"));
        assert_eq!(list_label(&s, 20), "API Gateway");
        assert_eq!(list_label(&s, 8), "Gateway");
        assert_eq!(list_label(&s, 5), "Gate…");
        assert_eq!(list_label(&info("api", None, None), 20), "api");
        assert_eq!(list_label(&info("longname", None, None), 4), "lon…");
        assert_eq!(list_label(&info("longname", None, Some("lg")), 4), "lg");
    }

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
