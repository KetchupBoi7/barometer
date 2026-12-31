//! Looking for versions and installing one, away from the window's thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use eframe::egui::Context;

use barometer_core::version::Version;

use crate::update::{self, Release};
use crate::{clock, store};

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Nobody asked yet.
    Idle,
    Checking,
    /// The list is there.
    Listed,
    /// How much of the download is done, up to 1.0.
    Installing(Version, f32),
    /// Waits for the next start of barometer.
    Prepared(Version),
    Installed,
    Failed(String),
}

enum News {
    Stage(Stage),
    Releases(Vec<Release>),
}

type Teller<'a> = &'a dyn Fn(News);

pub struct Updater {
    pub stage: Stage,
    /// Every version there is, the newest first.
    pub releases: Vec<Release>,
    /// The file to replace. Asked for early: an update renames it.
    program: PathBuf,
    config: PathBuf,
    news: Receiver<News>,
    sender: Sender<News>,
    stopped: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Updater {
    pub fn new(program: PathBuf, config: PathBuf) -> Self {
        let (sender, news) = mpsc::channel();
        Self {
            stage: Stage::Idle,
            releases: Vec::new(),
            program,
            config,
            news,
            sender,
            stopped: Arc::default(),
            thread: None,
        }
    }

    /// The tool that has to do it instead, if one installed barometer.
    pub fn manager(&self) -> Option<&'static str> {
        update::manager(&self.program)
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.stage,
            Stage::Checking | Stage::Installing(..) | Stage::Installed
        )
    }

    /// Takes in what happened since the last call.
    pub fn follow(&mut self) {
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Stage(stage) => self.stage = stage,
                News::Releases(releases) => {
                    self.releases = releases;
                    self.stage = Stage::Listed;
                }
            }
        }
    }

    pub fn check(&mut self, ctx: &Context) {
        self.stage = Stage::Checking;
        let config = self.config.clone();
        self.start(ctx, move |tell| match update::releases() {
            Ok(releases) => {
                let now = clock::now().to_string();
                let _ = store::change_notes(&config, |notes| notes.last_check = now);
                tell(News::Releases(releases));
            }
            Err(problem) => tell(News::Stage(Stage::Failed(problem))),
        });
    }

    pub fn install(&mut self, ctx: &Context, release: Release) {
        let version = release.version;
        self.stage = Stage::Installing(version, 0.0);
        let (program, stopped) = (self.program.clone(), self.stopped.clone());
        self.start(ctx, move |tell| {
            let mut shown = 0;
            let result = update::install(&release, &program, |done| {
                let percent = (done * 100.0) as i32;
                if percent != shown {
                    shown = percent;
                    tell(News::Stage(Stage::Installing(version, done)));
                }
                !stopped.load(Ordering::Relaxed)
            });
            tell(News::Stage(match result {
                Ok(()) => Stage::Installed,
                Err(problem) => Stage::Failed(problem),
            }));
        });
    }

    /// Fetches it now, and lets it take over when barometer starts again.
    pub fn prepare(&mut self, ctx: &Context, release: Release) {
        let version = release.version;
        self.stage = Stage::Installing(version, 0.0);
        let (program, config) = (self.program.clone(), self.config.clone());
        self.start(ctx, move |tell| {
            let result = update::prepare(&release, &program, &config);
            tell(News::Stage(match result {
                Ok(()) => Stage::Prepared(version),
                Err(problem) => Stage::Failed(problem),
            }));
        });
    }

    pub fn install_file(&mut self, ctx: &Context, file: PathBuf) {
        self.stage = Stage::Checking;
        let program = self.program.clone();
        self.start(ctx, move |tell| {
            tell(News::Stage(match update::install_file(&file, &program) {
                Ok(_) => Stage::Installed,
                Err(problem) => Stage::Failed(problem),
            }));
        });
    }

    fn start(&mut self, ctx: &Context, work: impl FnOnce(Teller) + Send + 'static) {
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        self.thread = Some(std::thread::spawn(move || {
            work(&|news| {
                // Fails only after the window closed.
                let _ = sender.send(news);
                ctx.request_repaint();
            });
        }));
    }

    /// Before the window closes: stops a download, but never leaves an update
    /// half done.
    pub fn finish(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        if matches!(self.stage, Stage::Installing(..)) {
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}
