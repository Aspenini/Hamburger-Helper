//! App state and everything the buttons do. No drawing here.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{CloseResponse, FileDialogOptions, TextEdit, Tx, Waker};

use crate::model::{Config, Game, LastUpload, clean_app_id, clean_itch_page, data_dir};
use crate::tools::{self, Cancel};
use crate::ui::Look;
use crate::upload::{Event, Plan, Step, StepState};

const MAX_LOG_LINES: usize = 500;

pub enum Msg {
    SteamSignIn(String, Result<(), String>),
    ItchSignIn(Result<(), String>),
    Upload(Event),
}

#[derive(Default)]
pub struct BuildForm {
    pub id: u64,
    pub folder: PathBuf,
    pub depot: TextEdit,
    pub channel: TextEdit,
}

/// The text fields for the selected game. `App::commit` copies them back into the config.
#[derive(Default)]
pub struct Form {
    pub name: TextEdit,
    pub app_id: TextEdit,
    pub branch: TextEdit,
    pub itch_page: TextEdit,
    pub skip: TextEdit,
    pub version: TextEdit,
    pub builds: Vec<BuildForm>,
}

pub struct Job {
    pub game: usize,
    pub plan: Plan,
    pub steps: Vec<Step>,
    pub log: Vec<String>,
    pub cancel: Cancel,
    pub finished: bool,
}

impl Job {
    pub fn all_done(&self) -> bool {
        self.finished && self.steps.iter().all(|s| s.state == StepState::Done)
    }

    pub fn cancelling(&self) -> bool {
        !self.finished && self.cancel.load(Ordering::Relaxed)
    }
}

pub struct App {
    pub look: Look,
    pub dir: PathBuf,
    pub config: Config,
    pub form: Form,
    pub test_run: bool,
    pub accounts_open: bool,
    pub steam_user: TextEdit,
    pub steam_busy: bool,
    pub steam_error: Option<String>,
    pub itch_ok: bool,
    pub itch_busy: Option<Cancel>,
    pub itch_error: Option<String>,
    pub show_problems: bool,
    pub confirm_delete: bool,
    pub show_log: bool,
    pub notice: Option<String>,
    pub job: Option<Job>,
    next_id: u64,
    waker: Option<Waker>,
    sender: Sender<Msg>,
    inbox: Receiver<Msg>,
}

impl App {
    pub fn start() -> App {
        App::open(data_dir(), tools::itch_signed_in())
    }

    pub fn open(dir: PathBuf, itch_ok: bool) -> App {
        let (config, notice) = Config::load(&dir);
        let (sender, inbox) = mpsc::channel();
        let mut app = App {
            look: Look::new(),
            steam_user: TextEdit::new(&config.steam_user),
            dir,
            config,
            form: Form::default(),
            test_run: false,
            accounts_open: false,
            steam_busy: false,
            steam_error: None,
            itch_ok,
            itch_busy: None,
            itch_error: None,
            show_problems: false,
            confirm_delete: false,
            show_log: false,
            notice,
            job: None,
            next_id: 0,
            waker: None,
            sender,
            inbox,
        };
        app.fill_form();
        app
    }

    pub fn setup(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    pub fn game(&self) -> Option<&Game> {
        self.config.games.get(self.config.selected)
    }

    fn game_mut(&mut self) -> Option<&mut Game> {
        self.config.games.get_mut(self.config.selected)
    }

    fn save(&mut self) {
        if let Err(e) = self.config.save(&self.dir) {
            self.notice = Some(format!("Couldn't save your settings: {e}"));
        }
    }

    fn fill_form(&mut self) {
        let game = self.game().cloned().unwrap_or_default();
        self.form = Form {
            name: TextEdit::new(&game.name),
            app_id: TextEdit::new(&game.app_id),
            branch: TextEdit::new(&game.branch),
            itch_page: TextEdit::new(&game.itch_page),
            skip: TextEdit::new(&game.skip),
            version: TextEdit::new(&game.version),
            builds: Vec::new(),
        };
        for b in &game.builds {
            self.next_id += 1;
            self.form.builds.push(BuildForm {
                id: self.next_id,
                folder: b.folder.clone(),
                depot: TextEdit::new(&b.depot),
                channel: TextEdit::new(&b.channel),
            });
        }
    }

    /// Copies the text fields into the selected game and saves.
    pub fn commit(&mut self) {
        // Pasted store links become just the part we need.
        for (edit, clean) in [(&mut self.form.app_id, clean_app_id as fn(&str) -> String), (&mut self.form.itch_page, clean_itch_page)] {
            let cleaned = clean(&edit.text);
            if edit.text.contains("://") && !cleaned.contains("://") && cleaned != edit.text {
                edit.replace_text(&cleaned);
            }
        }
        let trimmed = |e: &TextEdit| e.text.trim().to_owned();
        let form = &self.form;
        let Some(game) = self.config.games.get_mut(self.config.selected) else { return };
        game.name = trimmed(&form.name);
        game.app_id = trimmed(&form.app_id);
        game.branch = trimmed(&form.branch);
        game.itch_page = clean_itch_page(&form.itch_page.text);
        game.skip = trimmed(&form.skip);
        game.version = trimmed(&form.version);
        for (build, fields) in game.builds.iter_mut().zip(&form.builds) {
            build.depot = trimmed(&fields.depot);
            build.channel = trimmed(&fields.channel);
        }
        self.save();
    }

    pub fn select(&mut self, index: usize) {
        self.config.selected = index;
        self.show_problems = false;
        self.fill_form();
        self.save();
    }

    pub fn add_game(&mut self, name: &str) {
        self.config.games.push(Game { name: name.into(), ..Game::default() });
        self.select(self.config.games.len() - 1);
    }

    pub fn delete_game(&mut self) {
        self.confirm_delete = false;
        if self.config.selected < self.config.games.len() {
            self.config.games.remove(self.config.selected);
        }
        self.select(self.config.selected.min(self.config.games.len().saturating_sub(1)));
    }

    pub fn toggle_steam(&mut self) {
        if let Some(g) = self.game_mut() {
            g.steam = !g.steam;
        }
        self.save();
    }

    pub fn toggle_itch(&mut self) {
        if let Some(g) = self.game_mut() {
            g.itch = !g.itch;
        }
        self.save();
    }

    pub fn add_folders(&mut self, paths: &[PathBuf]) {
        let folders: Vec<_> = paths.iter().filter(|p| p.is_dir()).cloned().collect();
        if folders.is_empty() {
            self.notice = Some("Drop the whole folder with your exported game, not a file.".into());
            return;
        }
        if self.game().is_none() {
            let name = folders[0].file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.add_game(&name);
        }
        self.commit();
        if let Some(game) = self.game_mut() {
            for folder in folders {
                if !game.builds.iter().any(|b| b.folder == folder) {
                    game.add_build(folder);
                }
            }
        }
        self.fill_form();
        self.save();
    }

    pub fn remove_build(&mut self, id: u64) {
        let Some(i) = self.form.builds.iter().position(|b| b.id == id) else { return };
        self.form.builds.remove(i);
        if let Some(game) = self.game_mut() {
            game.builds.remove(i);
        }
        self.save();
    }

    pub fn build_form(&mut self, id: u64) -> Option<&mut BuildForm> {
        self.form.builds.iter_mut().find(|b| b.id == id)
    }

    /// Asks for a folder. With an `id` it replaces that build's folder, otherwise it adds one.
    pub fn pick_folder(&mut self, id: Option<u64>, tx: &mut Tx) {
        let near = match id {
            Some(id) => self.build_form(id).map(|b| b.folder.clone()),
            None => self.form.builds.last().map(|b| b.folder.clone()),
        };
        let options = FileDialogOptions {
            title: "Choose your exported game folder".into(),
            directory: near.and_then(|f| f.parent().map(Path::to_path_buf)).filter(|p| p.is_dir()),
            ..Default::default()
        };
        tx.open_folder(options, move |s: &mut App, picked, _| match (picked, id) {
            (Ok(Some(folder)), None) => s.add_folders(&[folder]),
            (Ok(Some(folder)), Some(id)) => {
                let Some(i) = s.form.builds.iter().position(|b| b.id == id) else { return };
                s.form.builds[i].folder.clone_from(&folder);
                if let Some(game) = s.game_mut() {
                    game.builds[i].folder = folder;
                }
                s.save();
            }
            (Ok(None), _) => {}
            (Err(e), _) => s.notice = Some(format!("Couldn't open the folder picker: {e}")),
        });
    }

    /// Runs `work` in the background and delivers its answer to `poll`.
    fn background(&self, work: impl FnOnce(&dyn Fn(Msg)) + Send + 'static) {
        let (sender, waker) = (self.sender.clone(), self.waker.clone());
        thread::spawn(move || {
            work(&|msg| {
                let _ = sender.send(msg);
                if let Some(wake) = &waker {
                    wake();
                }
            });
        });
    }

    pub fn steam_sign_in(&mut self) {
        if self.steam_busy {
            return;
        }
        (self.steam_busy, self.steam_error) = (true, None);
        let (dir, user) = (self.dir.clone(), self.steam_user.text.trim().to_owned());
        self.background(move |send| {
            let result = tools::steam_sign_in(&dir, &user);
            send(Msg::SteamSignIn(user, result));
        });
    }

    pub fn itch_sign_in(&mut self) {
        if self.itch_busy.is_some() {
            return;
        }
        let cancel = Cancel::default();
        (self.itch_busy, self.itch_error) = (Some(cancel.clone()), None);
        let dir = self.dir.clone();
        self.background(move |send| send(Msg::ItchSignIn(tools::itch_sign_in(&dir, &cancel))));
    }

    /// Signs out, then straight back in so another account can be used.
    pub fn itch_switch(&mut self) {
        if self.itch_busy.is_some() {
            return;
        }
        let cancel = Cancel::default();
        (self.itch_busy, self.itch_error) = (Some(cancel.clone()), None);
        let dir = self.dir.clone();
        self.background(move |send| {
            send(Msg::ItchSignIn(tools::itch_sign_out(&dir).and_then(|()| tools::itch_sign_in(&dir, &cancel))));
        });
    }

    pub fn close_accounts(&mut self) {
        self.accounts_open = false;
        if let Some(cancel) = &self.itch_busy {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Things to fix before uploading, sign-ins included.
    pub fn problems(&self) -> Vec<String> {
        let Some(game) = self.game() else { return Vec::new() };
        let mut out = game.problems();
        if game.steam && !self.config.steam_signed_in {
            out.push("Sign in to Steam under Accounts.".into());
        }
        if game.itch && !self.itch_ok {
            out.push("Sign in to itch.io under Accounts.".into());
        }
        out
    }

    pub fn upload(&mut self) {
        if self.job.is_some() {
            return;
        }
        self.commit();
        let Some(game) = self.game().cloned() else { return };
        if !self.problems().is_empty() {
            self.show_problems = true;
            // Everything about the game is fine, so signing in is all that's left.
            self.accounts_open = game.problems().is_empty();
            return;
        }
        self.show_problems = false;
        self.show_log = false;
        let plan = Plan { data: self.dir.clone(), game, steam_user: self.config.steam_user.clone(), test_run: self.test_run };
        let cancel = Cancel::default();
        self.job = Some(Job {
            game: self.config.selected,
            steps: plan.steps(),
            plan: plan.clone(),
            log: Vec::new(),
            cancel: cancel.clone(),
            finished: false,
        });
        self.background(move |send| plan.run(&cancel, &|event| send(Msg::Upload(event))));
    }

    pub fn cancel_upload(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub fn close_job(&mut self) {
        if self.job.as_ref().is_some_and(|j| j.finished) {
            self.job = None;
        }
    }

    fn on_upload(&mut self, event: Event) {
        let Some(job) = &mut self.job else { return };
        match event {
            Event::Step(i, state) => job.steps[i].state = state,
            Event::Detail(i, detail) => job.steps[i].detail = detail,
            Event::Log(line) => {
                if job.log.len() >= MAX_LOG_LINES {
                    job.log.remove(0);
                }
                job.log.push(line);
            }
            Event::Finished => {
                job.finished = true;
                let done = |prefix: &str| {
                    let mut steps = job.steps.iter().filter(|s| s.title.starts_with(prefix)).peekable();
                    steps.peek().is_some() && steps.all(|s| s.state == StepState::Done)
                };
                let stores: Vec<String> = ["Steam", "itch.io"].into_iter().filter(|s| done(s)).map(Into::into).collect();
                let needs_steam = job.steps.iter().any(|s| matches!(&s.state, StepState::Failed(e) if e.contains("sign in again")));
                if !job.plan.test_run && !stores.is_empty() {
                    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                    let last = LastUpload { version: job.plan.game.version.clone(), unix, stores };
                    if let Some(game) = self.config.games.get_mut(job.game) {
                        game.last = Some(last);
                    }
                }
                if needs_steam {
                    self.config.steam_signed_in = false;
                }
                self.save();
            }
        }
    }

    pub fn poll(&mut self, _now: f64, _tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.inbox.try_recv() {
            changed = true;
            match msg {
                Msg::SteamSignIn(user, result) => {
                    self.steam_busy = false;
                    self.config.steam_signed_in = result.is_ok();
                    self.steam_error = result.err();
                    if self.config.steam_signed_in {
                        self.config.steam_user = user;
                    }
                    self.save();
                }
                Msg::ItchSignIn(result) => {
                    self.itch_busy = None;
                    self.itch_ok = tools::itch_signed_in();
                    self.itch_error = result.err().filter(|e| e != tools::CANCELLED);
                }
                Msg::Upload(event) => self.on_upload(event),
            }
        }
        changed
    }

    /// Closing mid-upload would leave the tools running with nobody watching.
    pub fn on_close(&mut self, _tx: &mut Tx) -> CloseResponse {
        if self.job.as_ref().is_some_and(|j| !j.finished) {
            self.notice = Some("Still uploading. Cancel the upload first if you want to quit.".into());
            return CloseResponse::Defer;
        }
        CloseResponse::Close
    }
}

pub fn time_ago(unix: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let secs = now.saturating_sub(unix);
    let (n, unit) = match secs {
        0..60 => return "just now".into(),
        60..3600 => (secs / 60, "minute"),
        3600..86400 => (secs / 3600, "hour"),
        _ => (secs / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}
