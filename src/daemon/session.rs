use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

use super::feed;
use super::limits;
use super::probe::{self, Probe, Readiness};
use super::schedule::{Cause, Wait};
use super::usage::{Sampler, Usage};
use crate::config::{EnvSource, Kind, ReadyConfig, RestartConfig, RestartPolicy, SessionConfig};
use crate::protocol::EnvVar;
use crate::{i18n, plain};

const DEFAULT_SIZE: (u16, u16) = (24, 80);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// Sortie de l'essai précédent reprise après une relance automatique.
const CARRY_LINES: usize = 200;
const CARRY_BYTES: usize = 64 * 1024;
/// Attente maximale de la fin de la sortie avant d'appliquer la politique de relance : un
/// descendant du processus peut garder le PTY ouvert indéfiniment.
const DRAIN_LIMIT: Duration = Duration::from_millis(200);

static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Stopping,
    Exited(i32),
}

/// Sortie brute d'une exécution : historique rejouable et abonnés au flux en direct.
struct Output {
    ring: Vec<u8>,
    /// Mémoire maximale de `ring`, fixée au lancement de l'exécution.
    cap: usize,
    subscribers: Vec<feed::Sender>,
    /// Le PTY est fermé : plus aucune sortie à venir.
    closed: bool,
}

impl Output {
    fn push(&mut self, chunk: &[u8]) {
        self.record(chunk);
        self.subscribers.retain(|tx| tx.send(chunk));
    }

    /// Ajoute à l'historique sans jamais réserver plus de `cap` octets : une fois plein,
    /// seule la moitié la plus récente est gardée.
    fn record(&mut self, chunk: &[u8]) {
        let keep = self.cap / 2;
        let mut chunk = chunk;
        if self.ring.len() + chunk.len() > self.cap {
            if chunk.len() >= keep {
                self.ring.clear();
                chunk = &chunk[chunk.len() - keep..];
            } else {
                // On rogne sur une fin de ligne pour ne pas rejouer une ligne coupée en deux.
                let cut = self.ring.len().saturating_sub(keep - chunk.len());
                let start = self.ring[cut..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(cut, |p| cut + p + 1);
                self.ring.drain(..start);
            }
        }
        let needed = self.ring.len() + chunk.len();
        if needed > self.ring.capacity() {
            // Doublement comme `Vec`, mais plafonné.
            let target = (2 * self.ring.capacity()).min(self.cap).max(needed);
            self.ring.reserve_exact(target - self.ring.len());
        }
        self.ring.extend_from_slice(chunk);
    }
}

/// Abonnement à la sortie d'une exécution : l'historique, puis le direct.
pub struct Subscription {
    pub run_id: u64,
    pub replay: Vec<u8>,
    /// Se ferme quand l'exécution est terminée.
    pub live: feed::Receiver,
}

/// Une exécution du processus : un nouveau `Run` est créé à chaque démarrage,
/// pour que les threads d'un ancien run ne touchent jamais l'état du suivant.
pub struct Run {
    pub id: u64,
    output: Mutex<Output>,
    pub status: Mutex<Status>,
    pub started_at: Instant,
    /// Moment où la fin du processus a été constatée.
    ended_at: OnceLock<Instant>,
    pid: u32,
    /// L'arrêt de ce processus a été demandé : sa sortie ne vaut pas réussite.
    stop_requested: AtomicBool,
    sampler: Mutex<Sampler>,
    /// Définition avec laquelle ce processus a été lancé.
    spec: Spec,
    env_sources: HashMap<String, EnvSource>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    /// Entrée du PTY : ce que les clients « terminal » tapent au clavier.
    writer: Mutex<Box<dyn Write + Send>>,
}

impl Run {
    /// Prend l'historique et s'abonne dans la même section critique : aucun octet
    /// n'est perdu ni rejoué deux fois entre les deux.
    fn subscribe(&self) -> Subscription {
        let mut output = self.output.lock().unwrap();
        let (tx, live) = feed::channel(limits::reader_queue_bytes());
        if !output.closed {
            output.subscribers.push(tx);
        }
        Subscription {
            run_id: self.id,
            replay: output.ring.clone(),
            live,
        }
    }
}

/// Ce qui définit le lancement d'une session : un changement ici ne s'applique
/// qu'au prochain démarrage.
#[derive(Clone, PartialEq, Eq)]
struct Spec {
    cwd: PathBuf,
    command: String,
    shell: String,
    env: BTreeMap<String, String>,
    ready: Option<ReadyConfig>,
}

impl Spec {
    fn new(config: &SessionConfig, base: &std::path::Path, shell: &str) -> Self {
        Spec {
            cwd: match &config.cwd {
                Some(dir) => base.join(dir),
                None => base.to_path_buf(),
            },
            command: config.command.clone(),
            shell: shell.to_string(),
            env: config
                .env
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ready: config.ready.clone(),
        }
    }
}

pub struct Session {
    pub name: String,
    pub title: Option<String>,
    pub short_title: Option<String>,
    pub group: String,
    pub kind: Kind,
    pub depends_on: Vec<String>,
    /// Démarrage demandé mais retenu par les dépendances ; `None` sinon.
    pub wait: Option<Wait>,
    /// Sonde `ready` de l'exécution en cours.
    probe: Option<Probe>,
    spec: Spec,
    /// Origine des variables de `spec` ; hors de `Spec` : en changer ne change pas le lancement.
    env_sources: HashMap<String, EnvSource>,
    /// La config a changé alors que la session tournait : elle utilise encore l'ancienne.
    pub outdated: bool,
    pub run: Option<Arc<Run>>,
    /// Dernière taille de panneau connue, appliquée aux (re)démarrages.
    size: (u16, u16),
    restart_pending: Arc<AtomicBool>,
    /// Politique de relance ; hors de `Spec` : elle s'applique tout de suite.
    restart: RestartConfig,
    /// Relances automatiques d'affilée, comptées pour l'attente et `max_restarts`.
    streak: u32,
    /// Échéance de la prochaine relance automatique.
    restart_at: Option<Instant>,
    /// `max_restarts` atteint : nombre de relances faites avant d'abandonner.
    gave_up: Option<u32>,
    /// Exécution dont la fin a déjà été examinée : chacune ne relance qu'une fois.
    handled_run: Option<u64>,
    /// Relance automatique en cours de démarrage : code de sortie qui la motive.
    retrying: Option<i32>,
    /// Relances automatiques qui ont mené à l'exécution en cours (ou dernière).
    pub restarts: u32,
}

impl Session {
    pub fn new(config: &SessionConfig, base: &std::path::Path, shell: &str) -> Self {
        Session {
            name: config.name.clone(),
            title: config.title.clone(),
            short_title: config.short_title.clone(),
            group: group_of(config),
            kind: config.kind,
            depends_on: config.depends_on.clone(),
            wait: None,
            probe: None,
            spec: Spec::new(config, base, shell),
            env_sources: config.env_sources.clone(),
            outdated: false,
            run: None,
            size: DEFAULT_SIZE,
            restart_pending: Arc::new(AtomicBool::new(false)),
            restart: config.restart.clone(),
            streak: 0,
            restart_at: None,
            gave_up: None,
            handled_run: None,
            retrying: None,
            restarts: 0,
        }
    }

    /// Applique une nouvelle définition. Renvoie `true` si le lancement ou les dépendances
    /// ont changé ; une session en cours n'est pas touchée, et n'est marquée `outdated`
    /// que si son lancement diffère.
    pub fn update(&mut self, config: &SessionConfig, base: &std::path::Path, shell: &str) -> bool {
        self.set_restart(&config.restart);
        self.group = group_of(config);
        self.title = config.title.clone();
        self.short_title = config.short_title.clone();
        let rewired = self.kind != config.kind || self.depends_on != config.depends_on;
        self.kind = config.kind;
        self.depends_on = config.depends_on.clone();
        self.env_sources = config.env_sources.clone();
        let spec = Spec::new(config, base, shell);
        if spec == self.spec {
            return rewired;
        }
        self.spec = spec;
        self.outdated = self.is_active();
        true
    }

    /// Applique une politique relue : une attente en cours garde son échéance, sauf si la
    /// relance est retirée.
    fn set_restart(&mut self, restart: &RestartConfig) {
        self.restart = restart.clone();
        if restart.policy == RestartPolicy::Never {
            self.restart_at = None;
            self.gave_up = None;
            // Une relance échue mais retenue par ses dépendances est abandonnée aussi.
            if self.retrying.take().is_some() {
                self.wait = None;
            }
        }
    }

    pub fn restart_config(&self) -> &RestartConfig {
        &self.restart
    }

    /// Prochaine relance automatique : temps restant et numéro de l'essai.
    pub fn next_restart(&self) -> Option<(Duration, u32)> {
        self.restart_at.map(|at| {
            (
                at.saturating_duration_since(Instant::now()),
                self.streak + 1,
            )
        })
    }

    pub fn gave_up(&self) -> Option<u32> {
        self.gave_up
    }

    /// Ce que la politique de relance oppose aux sessions qui dépendent de celle-ci.
    pub fn restart_cause(&self) -> Option<Cause> {
        if let Some((_, attempt)) = self.next_restart() {
            return Some(Cause::Restarting {
                attempt,
                max: self.restart.max_restarts,
            });
        }
        self.gave_up.map(Cause::GaveUp)
    }

    /// Démarrage demandé par l'utilisateur : le compteur repart de zéro et la fin de
    /// l'exécution passée n'armera plus de relance.
    pub fn reset_restarts(&mut self) {
        self.streak = 0;
        self.retrying = None;
        self.forget_exit();
    }

    /// Annule la relance prévue, ou celle qu'une exécution déjà terminée allait prévoir.
    fn forget_exit(&mut self) {
        self.restart_at = None;
        self.gave_up = None;
        if let Some(Status::Exited(_)) = self.status() {
            self.handled_run = self.run.as_ref().map(|run| run.id);
        }
    }

    /// Applique la politique de relance à une exécution qui vient de finir. Renvoie `true`,
    /// une seule fois, quand la relance prévue arrive à échéance : la session est alors en
    /// attente, et l'ordonnanceur la démarre dès que ses dépendances le permettent.
    pub fn supervise(&mut self) -> bool {
        self.examine_exit();
        if self.restart_at.is_none_or(|at| Instant::now() < at) {
            return false;
        }
        self.restart_at = None;
        let Some(Status::Exited(code)) = self.status() else {
            return false;
        };
        self.streak += 1;
        self.retrying = Some(code);
        self.wait = Some(Wait::On(Vec::new()));
        true
    }

    fn examine_exit(&mut self) {
        let Some(run) = self.run.clone() else { return };
        if self.handled_run == Some(run.id) {
            return;
        }
        let Status::Exited(code) = *run.status.lock().unwrap() else {
            return;
        };
        let Some(&ended_at) = run.ended_at.get() else {
            return;
        };
        // Les derniers octets d'abord, pour qu'une ligne d'abandon vienne après eux.
        if !run.output.lock().unwrap().closed && ended_at.elapsed() < DRAIN_LIMIT {
            return;
        }
        self.handled_run = Some(run.id);
        // Arrêt ou redémarrage demandé, ou nouveau démarrage déjà en attente.
        if run.stop_requested.load(Ordering::SeqCst)
            || self.restart_pending()
            || self.wait.is_some()
        {
            return;
        }
        if !self.restart.wants(code) {
            self.streak = 0;
            return;
        }
        // Un service resté assez longtemps en état de marche commence une nouvelle série.
        // Pour une tâche, la durée ne dit rien : elle peut échouer après un long travail.
        let ready_at = match &self.probe {
            Some(probe) => probe.ready_at(),
            None => Some(run.started_at),
        };
        if self.kind == Kind::Service
            && ready_at.is_some_and(|since| {
                ended_at.saturating_duration_since(since) >= self.restart.reset_after()
            })
        {
            self.streak = 0;
        }
        if self
            .restart
            .max_restarts
            .is_some_and(|max| self.streak >= max)
        {
            self.gave_up = Some(self.streak);
            run.output
                .lock()
                .unwrap()
                .push(&notice(&i18n::restart_gave_up_notice(self.streak, code)));
        } else {
            self.restart_at = Some(ended_at + self.restart.delay_before(self.streak));
        }
    }

    pub fn status(&self) -> Option<Status> {
        self.run.as_ref().map(|run| *run.status.lock().unwrap())
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status(), Some(Status::Running | Status::Stopping))
    }

    /// La tâche a réussi avec la définition actuelle : inutile de la rejouer.
    pub fn has_succeeded(&self) -> bool {
        !self.was_stopped()
            && self.run.as_ref().is_some_and(|run| {
                *run.status.lock().unwrap() == Status::Exited(0) && run.spec == self.spec
            })
    }

    /// L'arrêt de l'exécution en cours (ou dernière) a été demandé.
    pub fn was_stopped(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.stop_requested.load(Ordering::SeqCst))
    }

    pub fn restart_pending(&self) -> bool {
        self.restart_pending.load(Ordering::SeqCst)
    }

    /// Disponibilité de l'exécution en cours ; sans sonde, un processus lancé est prêt.
    pub fn readiness(&self) -> Readiness {
        self.probe
            .as_ref()
            .map_or(Readiness::Ready, Probe::readiness)
    }

    /// Redonne sa chance à une sonde expirée, sans relancer le service.
    pub fn rearm_probe(&mut self) {
        if let Some(probe) = &mut self.probe {
            probe.rearm();
        }
    }

    /// Lance le processus tout de suite, sans regarder les dépendances (voir `Manager`).
    pub fn start(&mut self) -> Result<()> {
        if self.is_active() {
            return Ok(());
        }
        self.restart_pending.store(false, Ordering::SeqCst);
        self.restart_at = None;
        self.gave_up = None;
        self.outdated = false;
        self.probe = None;

        let (rows, cols) = self.size;
        let pair = native_pty_system().openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let mut cmd = CommandBuilder::new(&self.spec.shell);
        cmd.args(["-c", &self.spec.command]);
        cmd.cwd(&self.spec.cwd);
        cmd.env("TERM", "xterm-256color");
        for (key, value) in &self.spec.env {
            cmd.env(key, value);
        }

        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        // Après une relance automatique, la fin de l'essai précédent reste lisible.
        let history = match (self.retrying.take(), &self.run) {
            (Some(code), Some(previous)) => {
                let output = previous.output.lock().unwrap();
                let mut history = plain::carry_over(&output.ring, CARRY_LINES, CARRY_BYTES);
                history.extend(notice(&i18n::restart_notice(
                    code,
                    self.streak,
                    self.restart.max_restarts,
                )));
                history
            }
            _ => Vec::new(),
        };
        self.restarts = self.streak;

        let started_at = Instant::now();
        let pid = child.process_id().unwrap_or(0);
        let mut output = Output {
            ring: Vec::new(),
            cap: limits::history_bytes(),
            subscribers: Vec::new(),
            closed: false,
        };
        output.record(&history);
        let run = Arc::new(Run {
            id: NEXT_RUN_ID.fetch_add(1, Ordering::Relaxed),
            output: Mutex::new(output),
            status: Mutex::new(Status::Running),
            started_at,
            ended_at: OnceLock::new(),
            pid,
            stop_requested: AtomicBool::new(false),
            sampler: Mutex::new(Sampler::new(pid, started_at)),
            spec: self.spec.clone(),
            env_sources: self.env_sources.clone(),
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
        });

        let reading = Arc::clone(&run);
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                reading.output.lock().unwrap().push(&buf[..n]);
            }
            let mut output = reading.output.lock().unwrap();
            output.closed = true;
            output.subscribers.clear();
        });

        let waiting = Arc::clone(&run);
        thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(-1);
            let _ = waiting.ended_at.set(Instant::now());
            *waiting.status.lock().unwrap() = Status::Exited(code);
        });

        self.run = Some(run);
        self.wait = None;
        self.probe = self.spec.ready.clone().map(|ready| {
            Probe::new(
                ready,
                probe::Context {
                    shell: self.spec.shell.clone(),
                    cwd: self.spec.cwd.clone(),
                    env: self.spec.env.clone(),
                },
            )
        });
        Ok(())
    }

    /// Arrêt demandé par l'utilisateur : annule aussi l'attente et le redémarrage prévus.
    pub fn cancel_and_stop(&mut self) {
        self.wait = None;
        self.restart_pending.store(false, Ordering::SeqCst);
        self.retrying = None;
        self.streak = 0;
        self.stop();
        // Après `stop` : un processus qui s'est terminé juste avant ne sera pas relancé.
        self.forget_exit();
    }

    /// SIGTERM sur tout le groupe de processus, puis SIGKILL après le délai.
    fn stop(&mut self) {
        if let Some(probe) = &mut self.probe {
            probe.cancel();
        }
        let Some(run) = &self.run else { return };
        {
            let mut status = run.status.lock().unwrap();
            if *status != Status::Running {
                return;
            }
            *status = Status::Stopping;
            run.stop_requested.store(true, Ordering::SeqCst);
        }
        signal_group(run.pid, libc::SIGTERM);

        let run = Arc::clone(run);
        thread::spawn(move || {
            let deadline = Instant::now() + STOP_TIMEOUT;
            while Instant::now() < deadline {
                if matches!(*run.status.lock().unwrap(), Status::Exited(_)) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            signal_group(run.pid, libc::SIGKILL);
        });
    }

    /// Arrête le processus en cours ; il sera relancé dès sa fin (voir `take_restart`).
    pub fn request_restart(&mut self) {
        self.restart_pending.store(true, Ordering::SeqCst);
        self.stop();
    }

    /// `true`, une seule fois, quand un redémarrage prévu peut avoir lieu.
    pub fn take_restart(&mut self) -> bool {
        !self.is_active() && self.restart_pending.swap(false, Ordering::SeqCst)
    }

    /// À appeler régulièrement : mesure la consommation et fait avancer la sonde.
    pub fn tick(&mut self) {
        // Mesure le CPU à intervalle régulier : le pourcentage est un écart entre deux relevés.
        if self.is_active() {
            let _ = self.usage();
        }
        let running = self.status() == Some(Status::Running);
        if let Some(probe) = &mut self.probe {
            if running {
                probe.poll();
            } else {
                probe.cancel();
            }
        }
    }

    /// PID du shell qui exécute la commande ; `None` si la session ne tourne pas.
    pub fn pid(&self) -> Option<u32> {
        self.run
            .as_ref()
            .filter(|run| run.pid != 0 && self.is_active())
            .map(|run| run.pid)
    }

    /// CPU, mémoire et ports de la session ; `None` si elle ne tourne pas.
    pub fn usage(&self) -> Option<Usage> {
        let run = self.run.as_ref().filter(|_| self.is_active())?;
        run.sampler.lock().unwrap().sample()
    }

    /// Ajuste la taille du PTY ; mémorisée pour les prochains démarrages.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        if self.size == (rows, cols) {
            return;
        }
        self.size = (rows, cols);
        if let Some(run) = &self.run {
            let _ = run.master.lock().unwrap().resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }

    /// Envoie des octets sur l'entrée du processus (comme des touches tapées).
    pub fn input(&self, bytes: &[u8]) -> Result<()> {
        let run = self
            .run
            .as_ref()
            .filter(|_| self.is_active())
            .ok_or_else(|| anyhow!(i18n::no_run(&self.name)))?;
        let mut writer = run.writer.lock().unwrap();
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    }

    /// Variables de l'exécution en cours (ou dernière), à défaut de la définition courante.
    pub fn env(&self) -> Vec<EnvVar> {
        let (env, sources) = match &self.run {
            // Lancement différent de la définition : on montre ce que le processus a reçu.
            Some(run) if run.spec != self.spec => (&run.spec.env, &run.env_sources),
            _ => (&self.spec.env, &self.env_sources),
        };
        env.iter()
            .map(|(name, value)| EnvVar {
                name: name.clone(),
                value: value.clone(),
                // La résolution de la config donne une origine à chaque variable.
                source: sources.get(name).copied().unwrap_or(EnvSource::Session),
            })
            .collect()
    }

    /// Commande de l'exécution en cours (ou dernière), à défaut de la définition courante.
    pub fn command(&self) -> String {
        self.run
            .as_ref()
            .map_or(&self.spec.command, |run| &run.spec.command)
            .clone()
    }

    pub fn subscribe(&self) -> Option<Subscription> {
        self.run.as_ref().map(|run| run.subscribe())
    }
}

/// Ligne d'information de lazyshell (grisée) à ajouter à la sortie d'une session.
fn notice(message: &str) -> Vec<u8> {
    format!("\x1b[0m\x1b[90m[lazyshell] {message}\x1b[0m\r\n").into_bytes()
}

fn group_of(config: &SessionConfig) -> String {
    config.group.clone().unwrap_or_else(|| "autres".to_string())
}

fn signal_group(pid: u32, signal: i32) {
    if pid == 0 {
        return;
    }
    // Le PTY fait du fils le leader de sa session : pgid == pid.
    unsafe {
        libc::kill(-(pid as i32), signal);
    }
}

/// Arrête toutes les sessions actives et attend leur fin (SIGKILL après le délai).
pub fn shutdown(sessions: &mut [Session]) {
    for session in sessions.iter_mut() {
        session.cancel_and_stop();
    }
    let deadline = Instant::now() + STOP_TIMEOUT + Duration::from_secs(1);
    while Instant::now() < deadline && sessions.iter().any(Session::is_active) {
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(cap: usize) -> Output {
        Output {
            ring: Vec::new(),
            cap,
            subscribers: Vec::new(),
            closed: false,
        }
    }

    #[test]
    fn history_never_reserves_more_than_its_cap() {
        let cap = 100_000;
        let mut output = output(cap);
        let mut written = Vec::new();
        for i in 0..20_000 {
            let line = format!("ligne {i} {}\n", "x".repeat(i % 70));
            output.push(line.as_bytes());
            written.extend_from_slice(line.as_bytes());
            assert!(output.ring.len() <= cap);
            assert!(output.ring.capacity() <= cap, "{}", output.ring.capacity());
        }
        // La fin de la sortie, à partir d'un début de ligne, et au moins près de la moitié.
        assert!(written.ends_with(&output.ring));
        assert!(output.ring.starts_with(b"ligne "));
        assert!(output.ring.len() > cap / 2 - 200);
    }

    #[test]
    fn history_keeps_the_end_of_an_oversized_chunk() {
        let mut output = output(10);
        output.push(b"abc");
        output.push(b"0123456789ABCDEF");
        assert_eq!(output.ring, b"BCDEF");
        assert!(output.ring.capacity() <= 10);
    }
}
