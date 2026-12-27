//! Looking for a new version and installing it, away from the window's thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use eframe::egui::Context;

use crate::update::{self, Release};

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Nobody asked yet.
    Idle,
    Checking,
    Newest,
    Available(Release),
    /// How much of the download is done, up to 1.0.
    Installing(f32),
    Installed,
    Failed(String),
}

pub struct Updater {
    pub stage: Stage,
    /// The file to replace. Asked for early: an update renames it.
    program: PathBuf,
    news: Receiver<Stage>,
    sender: Sender<Stage>,
    stopped: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Updater {
    pub fn new(program: PathBuf) -> Self {
        let (sender, news) = mpsc::channel();
        Self {
            stage: Stage::Idle,
            program,
            news,
            sender,
            stopped: Arc::default(),
            thread: None,
        }
    }

    /// Takes in what happened since the last call.
    pub fn follow(&mut self) {
        if let Some(stage) = self.news.try_iter().last() {
            self.stage = stage;
        }
    }

    pub fn check(&mut self, ctx: &Context) {
        self.stage = Stage::Checking;
        self.start(ctx, |tell| match update::check() {
            Ok(Some(release)) => tell(Stage::Available(release)),
            Ok(None) => tell(Stage::Newest),
            Err(problem) => tell(Stage::Failed(problem)),
        });
    }

    pub fn install(&mut self, ctx: &Context, release: Release) {
        self.stage = Stage::Installing(0.0);
        let (program, stopped) = (self.program.clone(), self.stopped.clone());
        self.start(ctx, move |tell| {
            let mut shown = 0;
            let result = update::install(&release, &program, |done| {
                let percent = (done * 100.0) as i32;
                if percent != shown {
                    shown = percent;
                    tell(Stage::Installing(done));
                }
                !stopped.load(Ordering::Relaxed)
            });
            tell(match result {
                Ok(()) => Stage::Installed,
                Err(problem) => Stage::Failed(problem),
            });
        });
    }

    fn start(&mut self, ctx: &Context, work: impl FnOnce(&dyn Fn(Stage)) + Send + 'static) {
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        self.thread = Some(std::thread::spawn(move || {
            work(&|stage| {
                // Fails only after the window closed.
                let _ = sender.send(stage);
                ctx.request_repaint();
            });
        }));
    }

    /// Before the window closes: stops a download, but never leaves an update
    /// half done.
    pub fn finish(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        if matches!(self.stage, Stage::Installing(_)) {
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}
