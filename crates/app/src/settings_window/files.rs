//! Windows' own dialogs for choosing files and folders.
//!
//! They wait for an answer, so each runs on a thread of its own and the window
//! stays alive behind it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{Context, Id};
use windows::core::{Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileDialog, ShellExecuteW, FOS_FORCEFILESYSTEM,
    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use barometer_core::lang::tr;

/// What is asked for.
#[derive(Clone, Copy, Debug)]
pub enum Ask {
    /// A file of some kind: its name in English and the patterns, such as
    /// `*.toml`.
    Open(&'static str, &'static str),
    /// Where to put a file: a name for it, then as above.
    Save(&'static str, &'static str, &'static str),
    Folder,
}

/// One dialog at a time, and who asked for it.
pub struct Files {
    /// The settings file, which tells whose window this is.
    config: PathBuf,
    open: Option<(Id, Receiver<Option<PathBuf>>)>,
}

impl Files {
    pub fn new(config: PathBuf) -> Self {
        Self { config, open: None }
    }

    /// Opens a dialog. The answer comes in a later frame.
    pub fn ask(&mut self, ctx: &Context, id: Id, ask: Ask) {
        if self.open.is_some() {
            return;
        }
        let (sender, answer) = mpsc::channel();
        let owner = super::find(&self.config).map(|window| window.0 as isize);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let owner = owner.map(|window| HWND(window as _));
            let _ = sender.send(show(owner, ask).ok());
            ctx.request_repaint();
        });
        self.open = Some((id, answer));
    }

    /// The file that was chosen for `id`, once.
    pub fn answer(&mut self, id: Id) -> Option<PathBuf> {
        let (asked, answer) = self.open.as_ref()?;
        if *asked != id {
            return None;
        }
        let answer = match answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        self.open = None;
        answer
    }
}

fn show(owner: Option<HWND>, ask: Ask) -> Result<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let class = match ask {
            Ask::Save(..) => &FileSaveDialog,
            _ => &FileOpenDialog,
        };
        let dialog: IFileDialog = CoCreateInstance(class, None, CLSCTX_INPROC_SERVER)?;
        let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
        // They have to live until the dialog is closed.
        let (kind, patterns);
        match ask {
            Ask::Open(name, pattern) | Ask::Save(_, name, pattern) => {
                (kind, patterns) = (HSTRING::from(tr(name)), HSTRING::from(pattern));
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: PCWSTR(kind.as_ptr()),
                    pszSpec: PCWSTR(patterns.as_ptr()),
                }])?;
            }
            Ask::Folder => options |= FOS_PICKFOLDERS,
        }
        if let Ask::Save(name, _, pattern) = ask {
            dialog.SetFileName(&HSTRING::from(name))?;
            let ending = pattern.trim_start_matches("*.");
            dialog.SetDefaultExtension(&HSTRING::from(ending))?;
        }
        dialog.SetOptions(options)?;
        dialog.Show(owner)?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_hstring();
        CoTaskMemFree(Some(name.0.cast()));
        Ok(PathBuf::from(path.to_os_string()))
    }
}

/// Shows a folder in Explorer or a page in the browser.
pub fn open(target: &str) {
    let none = PCWSTR::null();
    let (verb, target) = (HSTRING::from("open"), HSTRING::from(target));
    unsafe { ShellExecuteW(None, &verb, &target, none, none, SW_SHOWNORMAL) };
}

pub fn open_folder(folder: &Path) {
    // Nothing was kept there yet.
    let _ = std::fs::create_dir_all(folder);
    open(&folder.to_string_lossy());
}
