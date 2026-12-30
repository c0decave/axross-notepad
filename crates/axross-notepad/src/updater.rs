//! The Updates window (Help › Check for updates…, and in About): the check, the download with a
//! plain bar, *Restart now* - the work on threads of its own (the `axross-notepad-update` crate),
//! the window calm: no spinner, no blinking, the bar fills and nothing else moves. Nothing here
//! touches the network or a file on the window's thread.
//!
//! How the updates are looked for is the setting `update_mode` (Off, the default: nothing is ever
//! asked of GitHub; Notify: one request a day, a word when one is out; Install: fetched, checked and
//! put in place by itself, never a restart).
//!
//! *Restart now* does not start the new program beside this window: two programs would write one
//! session. The window writes the session (unsaved text included), closes, and only then starts the
//! new one (`restart.rs`).

use axross_notepad_core::session::Settings;
use axross_notepad_update::{self as update, Fetch, Install, Installed, Release, UpdateMode, Version, Web};
use egui::{RichText, Ui};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug)]
pub enum Stage {
    Idle,
    Checking,
    UpToDate(Version),
    Available(Release),
    Downloading(Version),
    Ready(Installed),
    /// Checked, but the program's folder cannot be written: the file there.
    Saved(PathBuf, Version),
    Failed(String),
}

enum Done {
    /// The answer of a check, and (for a check that may install by itself) why the program's folder
    /// cannot be written.
    Checked(Result<Release, String>, Option<String>),
    /// Another copy put a new program in place meanwhile.
    Replaced,
    Downloaded(Result<Result<Installed, (PathBuf, Version)>, String>),
}

pub struct Updater {
    pub open: bool,
    pub stage: Stage,
    install: Install,
    rx: Option<Receiver<Done>>,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    /// The check at the start found something (for the toast).
    notice: Option<String>,
    quiet: bool,
    swept: bool,
    /// How long this program runs before the one it replaced is removed (tests: shorter).
    pub keep_for: Duration,
    /// An update made this program the old one: the sweep must not remove it.
    keep_previous: Arc<AtomicBool>,
    /// Where releases come from and how they are checked (tests: a fake GitHub, their own key and self-test).
    source: Source,
    /// The last check in the background (when, by the wall clock - a machine asleep keeps the day - and
    /// whether it could not be made).
    last_check: Option<(SystemTime, bool)>,
    /// The mode as the last frame had it (a check's answer coming after *Off* was chosen does nothing).
    mode: UpdateMode,
    /// Why what is found is not put in place by itself though that is chosen.
    not_by_itself: Option<String>,
    /// Frames seen (the first start's watch ends after the first).
    frames: u32,
    /// *Restart now* was clicked: the app takes it, saves and closes.
    restart_wanted: Option<Installed>,
    /// The program in place was replaced while this one ran (said once).
    replaced: bool,
}

/// Where releases come from, how they are checked.
#[derive(Clone)]
pub struct Source {
    pub web: Arc<dyn Fetch>,
    pub keys: Vec<[u8; 32]>,
    pub cache: PathBuf,
    pub self_test: fn(&std::path::Path, Version) -> Result<(), String>,
    /// The version running (tests: an older one).
    pub current: Version,
    pub installed: fn(&Installed),
}

impl Default for Source {
    fn default() -> Self {
        Source {
            web: Arc::new(Web::default()),
            keys: update::TRUSTED_KEYS.to_vec(),
            cache: update::cache_dir(),
            self_test: update::self_test,
            current: Version::current(),
            installed: keep_own_helper,
        }
    }
}

impl Default for Updater {
    fn default() -> Self {
        Updater::new(Install::current())
    }
}

/// The mode the settings say; anything unknown is off.
pub fn mode_of(settings: &Settings) -> UpdateMode {
    UpdateMode::from_key(&settings.update_mode).unwrap_or(UpdateMode::Off)
}

/// After a new program is in place while this one runs: the highlighting helper is started from the
/// kept old program, which is this build. (Linux reaches the old one through /proc/self/exe by itself.)
fn keep_own_helper(installed: &Installed) {
    if !cfg!(target_os = "linux") {
        axross_notepad_core::hlproc::configure_helper(installed.previous.clone(), vec!["--highlight-helper".into()]);
    }
}

/// The word of a mode in the window.
pub fn mode_label(mode: UpdateMode) -> String {
    match mode {
        UpdateMode::Off => t!("update.mode.off"),
        UpdateMode::Notify => t!("update.mode.notify"),
        UpdateMode::Install => t!("update.mode.install"),
    }
}

impl Updater {
    pub fn new(install: Install) -> Updater {
        Updater::with_source(install, Source::default())
    }

    pub fn with_source(install: Install, source: Source) -> Updater {
        Updater {
            open: false,
            stage: Stage::Idle,
            install,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            done: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(0)),
            notice: None,
            quiet: false,
            swept: false,
            keep_previous: Arc::new(AtomicBool::new(false)),
            keep_for: Duration::from_secs(update::KEEP_PREVIOUS_SECS),
            restart_wanted: None,
            source,
            last_check: None,
            mode: UpdateMode::Off,
            not_by_itself: None,
            frames: 0,
            replaced: false,
        }
    }

    /// The checks in the background, as `mode` asks (each frame): at the start, then every
    /// [`update::CHECK_EVERY`] - on a thread of its own, never a restart.
    /// `AXROSS_NOTEPAD_NO_UPDATE_CHECK` turns them off. Mode *Off* asks nothing, ever.
    pub fn tick(&mut self, ctx: &egui::Context, mode: UpdateMode) {
        self.mode = mode;
        // (no usable release key pinned: nothing could be verified - no check; a weak key is none)
        if !update::usable_key(&self.source.keys) {
            return;
        }
        // (by themselves no more: a download of theirs under way stops)
        if mode != UpdateMode::Install && self.quiet && matches!(self.stage, Stage::Downloading(_)) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        let env = std::env::var(update::NO_CHECK_ENV).ok();
        if mode == UpdateMode::Off || !update::start_check_allowed(true, env.as_deref()) || !self.install.can_update() {
            return;
        }
        let since = self.last_check.map(|(at, _)| at.elapsed().unwrap_or(Duration::MAX));
        let failed = self.last_check.is_some_and(|(_, f)| f);
        if self.busy() || matches!(self.stage, Stage::Ready(_) | Stage::Saved(..)) {
            return;
        }
        if !update::check_due(since, failed) {
            // (an idle window wakes for the next one)
            let every = if failed { update::CHECK_AGAIN } else { update::CHECK_EVERY };
            ctx.request_repaint_after(every.saturating_sub(since.unwrap_or_default()));
            return;
        }
        self.last_check = Some((SystemTime::now(), false));
        self.quiet = true;
        self.not_by_itself = None;
        self.stage = Stage::Checking;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let (ctx, source, install) = (ctx.clone(), self.source.clone(), self.install.clone());
        let install_mode = mode == UpdateMode::Install;
        std::thread::spawn(move || {
            // (another copy - a second one - put the new program in place: downloaded in full and
            // refused every day after, "changed since this program started")
            let done = if install.replaced() {
                Done::Replaced
            } else {
                // (by themselves only where the program's folder can be written: else downloaded at
                // every start and never put in place - said)
                let unwritable = if install_mode { install.unwritable() } else { None };
                Done::Checked(update::latest(&*source.web), unwritable)
            };
            let _ = tx.send(done);
            ctx.request_repaint();
        });
    }

    /// What quitting now would cut off: a download asked for in the Updates window, its progress
    /// shown there. A download in the background by itself is no question (it comes again at the
    /// next start).
    pub fn quit_cuts_off(&self) -> Option<String> {
        match self.stage {
            Stage::Downloading(_) if !self.quiet => Some(t!("update.quit.downloading")),
            _ => None,
        }
    }

    /// *Restart now*, once: the new program to start when this window has closed.
    pub fn take_restart(&mut self) -> Option<Installed> {
        self.restart_wanted.take()
    }

    /// A download asked for in the Updates window under way (tests: the question before quitting).
    #[cfg(test)]
    pub fn pretend_downloading(&mut self) {
        self.quiet = false;
        self.stage = Stage::Downloading(Version::current());
    }

    /// *Restart now* clicked (tests).
    #[cfg(test)]
    pub fn want_restart(&mut self, installed: Installed) {
        self.restart_wanted = Some(installed);
    }

    /// Help › Check for updates…: the window, and the question to GitHub (the user asked).
    pub fn ask(&mut self, ctx: &egui::Context) {
        self.open = true;
        if !self.busy() && self.install.can_update() {
            self.check(ctx);
        }
    }

    /// What the start check found, once.
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    fn busy(&self) -> bool {
        matches!(self.stage, Stage::Checking | Stage::Downloading(_))
    }

    /// A check asked for (the window's button): always made, whatever the mode.
    pub fn check(&mut self, ctx: &egui::Context) {
        // (no usable release key pinned - none, or only weak ones: nothing could be verified, nothing is fetched)
        if self.busy() || !update::usable_key(&self.source.keys) {
            return;
        }
        // (a program in place, or kept beside the cache: what it offers - *Restart now* - stays)
        if matches!(self.stage, Stage::Ready(_) | Stage::Saved(..)) {
            return;
        }
        self.stage = Stage::Checking;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let (ctx, web) = (ctx.clone(), self.source.web.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Done::Checked(update::latest(&*web), None));
            ctx.request_repaint();
        });
    }

    fn download(&mut self, ctx: &egui::Context, release: Release) {
        self.stage = Stage::Downloading(release.version);
        self.cancel.store(false, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let (install, cancel, done, total, source) =
            (self.install.clone(), self.cancel.clone(), self.done.clone(), self.total.clone(), self.source.clone());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut last = 0u64;
            let result = update::download(
                &release,
                &install,
                source.current,
                &*source.web,
                &source.keys,
                &source.cache,
                &mut |d, t| {
                    done.store(d, Ordering::Relaxed);
                    total.store(t, Ordering::Relaxed);
                    // (a repaint per half per cent at most: the bar fills calmly)
                    if t > 0 && (d - last) * 200 >= t {
                        last = d;
                        ctx.request_repaint();
                    }
                },
                &cancel,
            )
            .and_then(|got| {
                if got.in_place {
                    update::install(&got, source.self_test).map(|installed| {
                        // (its first start watched, whenever it comes)
                        update::mark_first_start(&installed);
                        (source.installed)(&installed);
                        Ok(installed)
                    })
                } else {
                    Ok(Err((got.path, got.version)))
                }
            });
            let _ = tx.send(Done::Downloaded(result));
            ctx.request_repaint();
        });
    }

    /// What the threads said.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        let Ok(done) = rx.try_recv() else { return };
        self.rx = None;
        let quiet = std::mem::take(&mut self.quiet);
        self.stage = match done {
            Done::Replaced => {
                if !std::mem::replace(&mut self.replaced, true) {
                    self.notice = Some(t!("update.notice.replaced"));
                }
                Stage::Idle
            }
            // (Off chosen while it was asked: nothing more)
            Done::Checked(_, _) if quiet && self.mode == UpdateMode::Off => Stage::Idle,
            Done::Checked(Ok(release), unwritable) if release.version > self.source.current => {
                // (one that did not start here before: never put in place by itself again)
                let refused = update::refused(&self.install.target).contains(&release.version);
                if quiet {
                    self.not_by_itself = unwritable.filter(|_| self.mode == UpdateMode::Install);
                }
                let by_itself = quiet && self.mode == UpdateMode::Install && self.not_by_itself.is_none();
                if by_itself && !refused {
                    // (put in place by itself: checked, run once, renamed - and nothing restarted)
                    self.download(ctx, release);
                    self.quiet = true;
                    return;
                }
                if quiet {
                    let v = release.version;
                    self.notice = Some(if refused {
                        t!("update.notice.refused", version = v.to_string())
                    } else if let Some(why) = self.not_by_itself.as_ref() {
                        t!("update.notice.not_by_itself", version = v.to_string(), why = why.as_str())
                    } else {
                        t!("update.notice.out", version = v.to_string())
                    });
                }
                Stage::Available(release)
            }
            Done::Checked(Ok(release), _) => Stage::UpToDate(release.version),
            Done::Checked(Err(e), _) if quiet => {
                self.last_check = Some((SystemTime::now(), true));
                log::info!("the update check failed: {e}");
                Stage::Idle
            }
            Done::Checked(Err(e), _) => Stage::Failed(e),
            Done::Downloaded(Ok(Ok(installed))) => {
                // (the old program now is this one: kept until the new runs, and not removed by this one's sweep)
                self.keep_previous.store(true, Ordering::SeqCst);
                if quiet {
                    self.notice = Some(t!("update.notice.installed", version = installed.version.to_string()));
                }
                Stage::Ready(installed)
            }
            Done::Downloaded(Err(e)) if quiet => {
                log::warn!("the update was not installed: {e}");
                self.notice = Some(t!("update.notice.failed", reason = e.as_str()));
                Stage::Failed(e)
            }
            Done::Downloaded(Ok(Err((path, version)))) => {
                if quiet {
                    self.notice = Some(t!(
                        "update.notice.kept",
                        version = version.to_string(),
                        path = path.display().to_string()
                    ));
                }
                Stage::Saved(path, version)
            }
            Done::Downloaded(Err(e)) => Stage::Failed(e),
        };
    }

    /// The work in the background, each frame - from the window's logic: the checks as `mode` asks,
    /// the leftovers swept, the old program let go, what the threads said. Files are only touched
    /// on threads of their own.
    pub fn background(&mut self, ctx: &egui::Context, mode: UpdateMode) {
        self.frames = self.frames.saturating_add(1);
        if self.frames == 2 && self.install.can_update() {
            // (the first frame drawn: a first start, watched, went well)
            let target = self.install.target.clone();
            std::thread::spawn(move || update::first_start_done(&target));
        }
        self.tick(ctx, mode);
        if !self.swept {
            self.swept = true;
            if self.install.can_update() {
                let target = self.install.target.clone();
                let keep = self.keep_previous.clone();
                let keep_for = self.keep_for;
                // (only an old program there at the start is this one's to remove: not the one an
                // update made of this one meanwhile)
                let _ = std::thread::Builder::new().name("axn-update-sweep".into()).spawn(move || {
                    if let Some(folder) = target.parent() {
                        update::cleanup_downloads(folder);
                    }
                    update::cleanup_downloads(&update::cache_dir());
                    update::cleanup_asides(&target);
                    if update::previous_of(&target).exists() {
                        // (this program has run a while - not only drawn a frame: the one it
                        // replaced may go; until then it is there to be put back)
                        std::thread::sleep(keep_for);
                        if !keep.load(Ordering::SeqCst) {
                            update::cleanup_previous(&target);
                        }
                    }
                });
            }
        }
        self.poll(ctx);
    }

    /// The window; true when the setting changed.
    pub fn window(&mut self, ctx: &egui::Context, setting: &mut String) -> bool {
        if !self.open {
            return false;
        }
        let mut mode = UpdateMode::from_key(setting).unwrap_or(UpdateMode::Off);
        let mut open = true;
        let mut changed = false;
        egui::Window::new(t!("update.title"))
            .id(egui::Id::unique("axn-win-updates"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(t!("update.this_is", version = Version::current().to_string()));
                if let Some(why) = self.install.why_not() {
                    ui.label(match crate::update_cli::how_to_update(&self.install) {
                        Some(how) if self.install.externally_managed() => how,
                        _ => t!("update.not_here", why = why.as_str()),
                    });
                    ui.hyperlink_to(t!("update.releases"), update::RELEASES_PAGE);
                    return;
                }
                if !update::usable_key(&self.source.keys) {
                    // (no usable release key is pinned - none, or only weak ones: nothing could be
                    // verified, so nothing is fetched)
                    ui.label(t!("update.no_key"));
                    ui.hyperlink_to(t!("update.releases"), update::RELEASES_PAGE);
                    return;
                }
                ui.add_space(6.0);
                self.stage_ui(ui);
                ui.add_space(6.0);
                changed = mode_choice(ui, &mut mode);
            });
        if changed {
            *setting = mode.key().into();
            // (a new setting: looked for at once)
            self.last_check = None;
        }
        if !open {
            self.open = false;
            // (a download asked for here stops with its window; one by itself goes on)
            if matches!(self.stage, Stage::Downloading(_)) && !self.quiet {
                self.cancel.store(true, Ordering::Relaxed);
            }
        }
        changed
    }

    /// The entries of the About window: the button that opens the Updates window and the mode.
    /// True when the setting changed.
    pub fn settings_section(&mut self, ui: &mut Ui, setting: &mut String) -> bool {
        if ui.button(t!("update.check")).clicked() {
            self.ask(ui.ctx());
        }
        let mut mode = UpdateMode::from_key(setting).unwrap_or(UpdateMode::Off);
        let changed = mode_choice(ui, &mut mode);
        if changed {
            *setting = mode.key().into();
            // (a new setting: looked for at once)
            self.last_check = None;
        }
        changed
    }

    fn stage_ui(&mut self, ui: &mut Ui) {
        match self.stage.clone() {
            Stage::Idle | Stage::Failed(_) | Stage::UpToDate(_) => {
                match &self.stage {
                    Stage::UpToDate(v) => {
                        ui.label(t!("update.latest", version = v.to_string()));
                    }
                    Stage::Failed(e) => {
                        ui.label(RichText::new(t!("update.failed", reason = e.as_str())).strong());
                        ui.label(t!("update.as_it_was"));
                    }
                    _ => {}
                }
                if ui.button(t!("update.check_now")).clicked() {
                    self.check(ui.ctx());
                }
            }
            Stage::Checking => {
                ui.label(t!("update.asking"));
            }
            Stage::Available(release) => {
                ui.label(RichText::new(t!("update.is_out", version = release.version.to_string())).strong());
                if !release.notes.is_empty() {
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| ui.label(&release.notes));
                }
                ui.label(t!("update.explain"));
                ui.horizontal(|ui| {
                    if ui.button(t!("update.download")).clicked() {
                        self.download(ui.ctx(), release.clone());
                    }
                    ui.hyperlink_to(t!("update.release_page"), release.page());
                });
            }
            Stage::Downloading(version) => {
                let (done, total) = (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed));
                ui.label(t!("update.downloading", version = version.to_string()));
                let part = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(part).text(t!(
                    "update.progress",
                    done = done >> 20,
                    total = total >> 20
                )));
                if ui.button(t!("update.cancel")).clicked() {
                    self.cancel.store(true, Ordering::Relaxed);
                }
            }
            Stage::Ready(installed) => {
                ui.label(t!("update.in_place", version = installed.version.to_string()));
                ui.label(t!(
                    "update.old_kept",
                    previous = installed.previous.file_name().unwrap_or_default().to_string_lossy().to_string(),
                    path = installed.path.display().to_string()
                ));
                if ui.button(t!("update.restart")).clicked() {
                    self.restart_wanted = Some(installed.clone());
                }
            }
            Stage::Saved(path, version) => {
                ui.label(t!("update.saved", version = version.to_string(), path = path.display().to_string()));
            }
        }
    }
}

/// The setting: updates looked for - not at all, said, or put in place by themselves (once a day,
/// and at the start).
fn mode_choice(ui: &mut Ui, mode: &mut UpdateMode) -> bool {
    let mut changed = false;
    ui.label(t!("update.mode.title"));
    for m in UpdateMode::ALL {
        if ui
            .radio(*mode == m, mode_label(m))
            .on_hover_text(match m {
                UpdateMode::Off => t!("update.mode.off.tip"),
                UpdateMode::Notify => t!("update.mode.notify.tip"),
                UpdateMode::Install => t!("update.mode.install.tip"),
            })
            .clicked()
            && *mode != m
        {
            *mode = m;
            changed = true;
        }
    }
    changed
}
