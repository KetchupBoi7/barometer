//! The icon in the notification area, its menu, and notifications.
//!
//! It has its own thread. The widget's thread shares input handling with
//! Explorer, so an open menu there could hold up the whole taskbar.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::action::Action;
use barometer_core::alert::AlertLevel;
use barometer_core::color::{Color, Palette, Theme};
use barometer_core::config::Config;
use barometer_core::item::View;
use barometer_core::lang::{fill, tr};
use barometer_core::layout::{Face, Rect};
use barometer_core::settings::{LayoutMode, Settings};
use barometer_core::state::{Align, Scene, Shape, Text};

use crate::library::{Library, PowerMode};
use crate::render::{Around, Canvas, FontStyle, Renderer};
use crate::widget::{Order, WidgetLink};
use crate::{log, monitors, note, settings_window, startup, store, taskbar};

const CLASS: PCWSTR = w!("BarometerTray");
const ICON_EVENT: u32 = WM_APP + 1;
const NEWS: u32 = WM_APP + 2;
const RETRY: usize = 1;
/// The number build.rs gives the program's own icon.
const ICON_RESOURCE: usize = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

/// What the icon looks like.
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Logo,
    Number {
        text: String,
        level: AlertLevel,
    },
    /// The latest values from 0 to 100.
    Graph {
        shares: Vec<u8>,
        level: AlertLevel,
    },
}

/// What the icon and its menu show.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// Shown while the pointer rests on the icon.
    pub tip: String,
    pub icon: Icon,
    pub light: bool,
    pub hidden: bool,
    pub snoozed: bool,
    pub alerts: bool,
    pub awake: bool,
    pub profile: String,
    pub chosen_profile: String,
    pub view: usize,
}

/// A notification of Windows.
#[derive(Clone, Debug, Default)]
pub struct Message {
    pub title: String,
    pub text: String,
    /// The page of the settings that a click opens. Otherwise it shows the
    /// details of the readings.
    pub opens: Option<&'static str>,
}

enum News {
    Status(Box<Status>),
    Notify(Message),
    /// Open the menu here.
    Menu(POINT),
}

struct State {
    widget: WidgetLink,
    config: PathBuf,
    news: Receiver<News>,
    instance: HINSTANCE,
    taskbar_created: u32,
    status: Option<Status>,
    icon: HICON,
    /// Only made if the icon shows more than the logo.
    renderer: Option<Renderer>,
    /// What a click on the last notification opens.
    opens: Option<&'static str>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub struct Tray {
    window: isize,
    news: Sender<News>,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    pub fn start(widget: WidgetLink, config: PathBuf) -> Self {
        let (news, receiver) = mpsc::channel();
        let (sender, window) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            if let Err(error) = run(widget, config, receiver, &sender) {
                note!("no tray icon: {error}");
            }
        });
        Self {
            window: window.recv().unwrap_or_default(),
            news,
            thread: Some(thread),
        }
    }

    pub fn link(&self) -> TrayLink {
        TrayLink {
            window: self.window,
            news: self.news.clone(),
            last: None,
        }
    }
}

impl Drop for Tray {
    /// Removes the icon. Otherwise it stays until the pointer passes over it.
    fn drop(&mut self) {
        if self.window != 0 {
            post(self.window, WM_CLOSE);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reaches the icon from the widget's thread.
#[derive(Clone)]
pub struct TrayLink {
    window: isize,
    news: Sender<News>,
    last: Option<Status>,
}

impl TrayLink {
    pub fn tell(&mut self, status: Status) {
        if self.last.as_ref() != Some(&status) {
            self.last = Some(status.clone());
            self.send(News::Status(Box::new(status)));
        }
    }

    pub fn notify(&self, message: Message) {
        self.send(News::Notify(message));
    }

    pub fn menu(&self, at: POINT) {
        // Otherwise the menu could not close when clicking elsewhere.
        unsafe {
            let window = HWND(self.window as *mut _);
            let _ = AllowSetForegroundWindow(GetCurrentProcessId());
            let _ = SetForegroundWindow(window);
        }
        self.send(News::Menu(at));
    }

    fn send(&self, news: News) {
        let _ = self.news.send(news);
        post(self.window, NEWS);
    }
}

fn post(window: isize, message: u32) {
    // Fails if there is no icon, which leaves nothing to tell.
    let window = Some(HWND(window as *mut _));
    let _ = unsafe { PostMessageW(window, message, WPARAM(0), LPARAM(0)) };
}

fn run(
    widget: WidgetLink,
    config: PathBuf,
    news: Receiver<News>,
    started: &Sender<isize>,
) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        });
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE.set(Some(State {
            widget,
            config,
            news,
            instance,
            taskbar_created,
            status: None,
            icon: HICON::default(),
            renderer: None,
            opens: None,
        }));
        // Top level, because only those hear about a new taskbar.
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("barometer"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        let _ = started.send(window.0 as isize);
        follow_dark_mode();
        with_state(|state| state.add_icon(window));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// Classic menus are white even in dark mode unless a program asks. Windows
/// offers no documented way, so this quietly does nothing if it's missing.
fn follow_dark_mode() {
    const SET_PREFERRED_APP_MODE: u16 = 135;
    const ALLOW_DARK: i32 = 1;
    let set_mode: Option<unsafe extern "system" fn(i32) -> i32> = Library::system("uxtheme.dll")
        .and_then(|library| unsafe { library.numbered(SET_PREFERRED_APP_MODE) });
    if let Some(set_mode) = set_mode {
        unsafe { set_mode(ALLOW_DARK) };
    }
}

fn with_state<T>(action: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|state| Some(action(state.try_borrow_mut().ok()?.as_mut()?)))
}

fn describe(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

/// Copies as much of a text as fits, with a zero at the end.
fn put(slot: &mut [u16], text: &str) {
    let room = slot.len() - 1;
    for (slot, letter) in slot[..room].iter_mut().zip(text.encode_utf16()) {
        *slot = letter;
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        ICON_EVENT => match l.0 as u32 & 0xffff {
            NIN_SELECT | NIN_KEYSELECT => open_settings(None),
            NIN_BALLOONUSERCLICK => match with_state(|state| (state.opens, state.widget.clone())) {
                Some((Some(page), _)) => open_settings(Some(page)),
                Some((None, widget)) => widget.send(Order::Do(Action::Details)),
                None => {}
            },
            WM_CONTEXTMENU => {
                let at = POINT {
                    x: i32::from(w.0 as u16 as i16),
                    y: i32::from((w.0 >> 16) as u16 as i16),
                };
                show_menu(window, at);
            }
            _ => {}
        },
        NEWS => {
            // The menu must not open while the state is borrowed.
            while let Some(Ok(news)) = with_state(|state| state.news.try_recv()) {
                match news {
                    News::Status(status) => {
                        with_state(|state| state.follow(window, *status));
                    }
                    News::Notify(message) => {
                        with_state(|state| state.notify(window, &message));
                    }
                    News::Menu(at) => show_menu(window, at),
                }
            }
        }
        WM_TIMER | WM_DISPLAYCHANGE => {
            with_state(|state| state.add_icon(window));
        }
        WM_CLOSE => {
            let _ = Shell_NotifyIconW(NIM_DELETE, &describe(window));
            let _ = DestroyWindow(window);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => {
            let created = with_state(|state| state.taskbar_created);
            if message != 0 && created == Some(message) {
                with_state(|state| state.add_icon(window));
            } else {
                return DefWindowProcW(window, message, w, l);
            }
        }
    }
    LRESULT(0)
}

impl State {
    fn follow(&mut self, window: HWND, status: Status) {
        let looks = |status: &Status| (status.icon.clone(), status.light);
        let same_icon = self.status.as_ref().map(looks) == Some(looks(&status));
        self.status = Some(status);
        let mut data = describe(window);
        data.uFlags = NIF_TIP | NIF_SHOWTIP;
        let mut old = None;
        if !same_icon {
            data.uFlags |= NIF_ICON;
            old = self.renew_icon();
            data.hIcon = self.icon;
        }
        put(&mut data.szTip, &self.tip());
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        remove(old);
    }

    fn tip(&self) -> String {
        let tip = self.status.as_ref().map(|status| status.tip.clone());
        tip.unwrap_or_else(|| "barometer".into())
    }

    fn add_icon(&mut self, window: HWND) {
        let old = self.renew_icon();
        let mut data = describe(window);
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = ICON_EVENT;
        data.hIcon = self.icon;
        put(&mut data.szTip, &self.tip());
        unsafe {
            // Clears one left over from before, which would make adding fail.
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            if Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
                let _ = KillTimer(Some(window), RETRY);
            } else {
                // While signing in, the taskbar may not be ready yet.
                log!("tray icon not accepted, trying again");
                SetTimer(Some(window), RETRY, 2000, None);
            }
        }
        remove(old);
    }

    /// Makes the icon for the current status, and returns the one before.
    fn renew_icon(&mut self) -> Option<HICON> {
        let dpi = taskbar::find().map_or(96, |bar| unsafe { GetDpiForWindow(bar) });
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) };
        let new = self.draw_icon(size).or_else(|| self.logo(size))?;
        let old = std::mem::replace(&mut self.icon, new);
        (!old.is_invalid()).then_some(old)
    }

    fn logo(&self, size: i32) -> Option<HICON> {
        let name = PCWSTR(ICON_RESOURCE as *const u16);
        let instance = Some(self.instance);
        let loaded = unsafe { LoadImageW(instance, name, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) };
        Some(HICON(loaded.ok()?.0))
    }

    /// `None` if it should be the logo.
    fn draw_icon(&mut self, size: i32) -> Option<HICON> {
        let status = self.status.as_ref()?;
        if status.icon == Icon::Logo {
            return None;
        }
        if self.renderer.is_none() {
            self.renderer = Renderer::new().ok();
        }
        let renderer = self.renderer.as_mut()?;
        draw_number_or_graph(renderer, &status.icon, status.light, size)
            .map_err(|error| note!("the tray icon could not be drawn: {error}"))
            .ok()
    }

    fn notify(&mut self, window: HWND, message: &Message) {
        self.opens = message.opens;
        let mut data = describe(window);
        data.uFlags = NIF_INFO;
        // Sounds are the alerts' own business.
        data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        put(&mut data.szInfoTitle, &message.title);
        put(&mut data.szInfo, &message.text);
        let logo = self.logo(unsafe { GetSystemMetrics(SM_CXICON) });
        data.hBalloonIcon = logo.unwrap_or_default();
        if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool() {
            note!("Windows took no notification: {}", message.title);
        }
        remove(logo);
    }
}

fn remove(icon: Option<HICON>) {
    if let Some(icon) = icon {
        let _ = unsafe { DestroyIcon(icon) };
    }
}

fn draw_number_or_graph(
    renderer: &mut Renderer,
    icon: &Icon,
    light: bool,
    size: i32,
) -> Result<HICON> {
    let theme = Theme {
        light,
        ..Theme::default()
    };
    let palette = Palette::resolve(&Settings::default(), theme);
    let full = f64::from(size);
    let colored = |level: &AlertLevel, normal: Color| match level {
        AlertLevel::Normal => normal,
        AlertLevel::Warning => palette.warning,
        AlertLevel::Critical => palette.critical,
    };
    let style = FontStyle {
        family: "Segoe UI",
        bold: true,
        outline: false,
    };
    let mut scene = Scene::default();
    let mut font_size = full * 0.8;
    let mode = LayoutMode::CompactOneRow;
    match icon {
        Icon::Logo => {}
        Icon::Number { text, level } => {
            // As large as fits: "100" needs smaller letters than "7".
            let font = renderer.font(style, font_size, mode)?;
            let (width, _) = renderer.measure(&font, text, Face::Label);
            font_size *= (full / width.max(1.0)).min(1.0);
            scene.texts.push(Text {
                rect: Rect {
                    x: -full,
                    y: 0.0,
                    width: 3.0 * full,
                    height: full,
                },
                text: text.clone(),
                face: Face::Label,
                align: Align::Center,
                color: colored(level, palette.text),
                opacity: 1.0,
            });
        }
        Icon::Graph { shares, level } => {
            let whole = Rect {
                x: 0.0,
                y: 0.0,
                width: full,
                height: full,
            };
            scene.back.push(Shape::Box {
                rect: whole,
                radius: full * 0.12,
                color: palette.text,
                opacity: 0.18,
            });
            let color = colored(level, palette.graph);
            // The newest one is at the right edge.
            for (place, share) in shares.iter().rev().take(size as usize / 2).enumerate() {
                let height = (f64::from(*share) / 100.0 * full).round().max(1.0);
                scene.back.push(Shape::Box {
                    rect: Rect {
                        x: full - 2.0 * (place + 1) as f64,
                        y: full - height,
                        width: 2.0,
                        height,
                    },
                    radius: 0.0,
                    color,
                    opacity: 1.0,
                });
            }
        }
    }
    let font = renderer.font(style, font_size, mode)?;
    let canvas = Canvas {
        width: full,
        height: full,
        scale: full / 16.0,
    };
    let surface = renderer.draw(canvas, &scene, &font, Around::default())?;
    let image = icon_image(&surface.rgba(), size as u32);
    const VERSION: u32 = 0x0003_0000;
    unsafe { CreateIconFromResourceEx(&image, true, VERSION, size, size, LR_DEFAULTCOLOR) }
}

/// A picture the way icon files have it: from the bottom row up, and with
/// colours that aren't multiplied by their opacity.
fn icon_image(premultiplied: &[u8], size: u32) -> Vec<u8> {
    let mask = (size.div_ceil(32) * 4 * size) as usize;
    let mut image = Vec::with_capacity(40 + premultiplied.len() + mask);
    image.extend(40u32.to_le_bytes());
    image.extend(size.to_le_bytes());
    image.extend((size * 2).to_le_bytes()); // Colours and mask together.
    image.extend(1u16.to_le_bytes());
    image.extend(32u16.to_le_bytes());
    image.extend([0; 24]);
    for row in premultiplied.chunks_exact((size * 4) as usize).rev() {
        for pixel in row.as_chunks::<4>().0 {
            let alpha = u32::from(pixel[3]);
            let straight = |channel: u8| match alpha {
                0 => 0,
                _ => (u32::from(channel) * 255 / alpha).min(255) as u8,
            };
            image.extend([
                straight(pixel[2]),
                straight(pixel[1]),
                straight(pixel[0]),
                pixel[3],
            ]);
        }
    }
    image.resize(image.len() + mask, 0);
    image
}

fn open_settings(page: Option<&str>) {
    let Some(config) = with_state(|state| state.config.clone()) else {
        return;
    };
    if let Err(error) = settings_window::open(&config, page) {
        note!("the settings could not open: {error}");
    }
}

/// What a line in the menu does.
enum Choice {
    Settings(Option<&'static str>),
    Order(Order),
    Layout(LayoutMode),
    /// On this monitor, or on all of them.
    Screen(Option<i32>),
    Power(PowerMode),
    Startup(bool),
    Exit,
}

struct Menu<'a> {
    handle: HMENU,
    choices: &'a mut Vec<Choice>,
}

impl Menu<'_> {
    fn item(&mut self, text: &str, checked: bool, choice: Choice) {
        self.choices.push(choice);
        let id = self.choices.len();
        let checked = if checked { MF_CHECKED } else { MF_UNCHECKED };
        self.append(MF_STRING | checked, id, text);
    }

    fn append(&self, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
        // A single "&" would underline the letter after it.
        let text = HSTRING::from(text.replace('&', "&&"));
        let _ = unsafe { AppendMenuW(self.handle, flags, id, &text) };
    }

    fn line(&self) {
        let _ = unsafe { AppendMenuW(self.handle, MF_SEPARATOR, 0, PCWSTR::null()) };
    }

    fn inside(&mut self, text: &str, items: impl FnOnce(&mut Menu)) {
        let Ok(handle) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        items(&mut Menu {
            handle,
            choices: self.choices,
        });
        // It is destroyed together with the menu around it.
        self.append(MF_POPUP | MF_STRING, handle.0 as usize, text);
    }
}

fn fill_menu(menu: &mut Menu, config: &Config, status: Option<&Status>, starts: bool) {
    let settings = &config.base;
    menu.item(tr("Settings"), false, Choice::Settings(None));
    let _ = unsafe { SetMenuDefaultItem(menu.handle, 0, 1) };
    let details = Choice::Order(Order::Do(Action::Details));
    menu.item(tr("Details"), false, details);
    menu.line();
    menu.inside(tr("Layout"), |menu| {
        for (mode, title) in [
            (LayoutMode::Full, "Full"),
            (LayoutMode::NoGraphs, "Without graphs"),
            (LayoutMode::CompactTwoRows, "Compact, two rows"),
            (LayoutMode::CompactOneRow, "Compact, one row"),
            (LayoutMode::Custom, "My own"),
        ] {
            let checked = settings.preferred_layout == mode;
            menu.item(tr(title), checked, Choice::Layout(mode));
        }
    });
    menu.inside(tr("View"), |menu| {
        for index in 0..settings.view_count() {
            let name = view_name(settings.view(index).as_ref(), index);
            let checked = status.is_some_and(|status| status.view == index);
            menu.item(&name, checked, Choice::Order(Order::ShowView(index)));
        }
    });
    let screens = monitors::all();
    if screens.len() > 1 {
        menu.inside(tr("Screen"), |menu| {
            for screen in &screens {
                let checked = !settings.all_monitors && settings.monitor == screen.number;
                let name = fill(tr("Monitor {}"), &[&screen.number.to_string()]);
                menu.item(&name, checked, Choice::Screen(Some(screen.number)));
            }
            let all = tr("All monitors");
            menu.item(all, settings.all_monitors, Choice::Screen(None));
        });
    }
    if !config.profiles.is_empty() {
        menu.inside(tr("Profile"), |menu| {
            let chosen = status.map_or("", |status| status.chosen_profile.as_str());
            let choice = |name: &str| Choice::Order(Order::UseProfile(name.into()));
            menu.item(tr("Automatic"), chosen.is_empty(), choice(""));
            menu.line();
            for profile in &config.profiles {
                let checked = if chosen.is_empty() {
                    status.is_some_and(|status| status.profile == profile.name)
                } else {
                    chosen == profile.name
                };
                menu.item(&profile.name, checked, choice(&profile.name));
            }
        });
    }
    if let Some(now) = PowerMode::now() {
        menu.inside(tr("Power mode"), |menu| {
            for mode in [
                PowerMode::Efficiency,
                PowerMode::Balanced,
                PowerMode::Performance,
            ] {
                menu.item(tr(mode.name()), mode == now, Choice::Power(mode));
            }
        });
    }
    menu.line();
    let order = |action| Choice::Order(Order::Do(action));
    let awake = status.is_some_and(|status| status.awake);
    menu.item(tr("Keep the PC awake"), awake, order(Action::Awake));
    let black = order(Action::BlackScreens);
    menu.item(tr("Turn the screens black"), false, black);
    menu.line();
    menu.item(tr("Move the widget"), false, order(Action::Move));
    let hidden = status.is_some_and(|status| status.hidden);
    menu.item(tr("Hide the widget"), hidden, order(Action::Toggle));
    if settings.alerts {
        let snoozed = status.is_some_and(|status| status.snoozed);
        let minutes = settings.snooze_minutes.to_string();
        let text = fill(tr("No alerts for {} minutes"), &[&minutes]);
        menu.item(&text, snoozed, order(Action::Snooze));
    }
    menu.line();
    let updates = Choice::Settings(Some("updates"));
    menu.item(tr("Check for updates"), false, updates);
    menu.item(tr("Start with Windows"), starts, Choice::Startup(!starts));
    menu.line();
    menu.item(tr("Exit"), false, Choice::Exit);
}

pub fn view_name(view: Option<&View>, index: usize) -> String {
    match view {
        Some(view) if !view.name.is_empty() => tr(&view.name).to_owned(),
        _ if index == 0 => tr("The usual one").to_owned(),
        _ => fill(tr("View {}"), &[&(index + 1).to_string()]),
    }
}

fn show_menu(window: HWND, at: POINT) {
    let known = with_state(|state| {
        (
            state.config.clone(),
            state.widget.clone(),
            state.status.clone(),
        )
    });
    let Some((path, widget, status)) = known else {
        return;
    };
    let (config, _) = store::load(&path);
    let starts = startup::enabled(&path);
    let Ok(handle) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let mut choices = Vec::new();
    let mut menu = Menu {
        handle,
        choices: &mut choices,
    };
    fill_menu(&mut menu, &config, status.as_ref(), starts);
    let chosen = unsafe {
        // Without this the menu stays open when clicking elsewhere.
        let _ = SetForegroundWindow(window);
        // Windows turns it around where it would leave the screen.
        let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let chosen = TrackPopupMenuEx(handle, flags.0, at.x, at.y, window, None);
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(handle);
        chosen.0 as usize
    };
    if chosen == 0 || chosen > choices.len() {
        return;
    }
    let change = |change: &dyn Fn(&mut Settings)| match store::change(&path, |config| {
        change(&mut config.base)
    }) {
        Ok(()) => widget.reload(),
        Err(error) => {
            note!("the settings could not be saved: {error}");
            // Says so if there is a mistake in the file.
            widget.reload();
        }
    };
    match choices.swap_remove(chosen - 1) {
        Choice::Settings(page) => open_settings(page),
        Choice::Order(order) => widget.send(order),
        Choice::Layout(mode) => change(&|settings| settings.preferred_layout = mode),
        Choice::Screen(number) => change(&|settings| {
            settings.all_monitors = number.is_none();
            settings.monitor = number.unwrap_or(settings.monitor);
        }),
        Choice::Power(mode) => {
            if !mode.set() {
                note!("Windows didn't change the power mode");
            }
        }
        Choice::Startup(start) => {
            if let Err(error) = startup::set(&path, start) {
                note!("could not change startup: {error}");
            }
        }
        Choice::Exit => widget.close(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_have_straight_colours() {
        // One row is red at half opacity, the other one invisible.
        let picture = [128, 0, 0, 128, 128, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 0];
        let image = icon_image(&picture, 2);
        assert_eq!(image.len(), 40 + 16 + 8);
        assert_eq!(&image[4..12], &[2, 0, 0, 0, 4, 0, 0, 0]);
        assert_eq!(&image[40..48], &[0; 8]);
        assert_eq!(&image[48..52], &[0, 0, 255, 128]);
    }

    #[test]
    fn draws_numbers_and_graphs() {
        let mut renderer = Renderer::new().unwrap();
        for icon in [
            Icon::Number {
                text: "100".into(),
                level: AlertLevel::Critical,
            },
            Icon::Graph {
                shares: vec![0, 50, 100],
                level: AlertLevel::Normal,
            },
        ] {
            let icon = draw_number_or_graph(&mut renderer, &icon, false, 20).unwrap();
            remove(Some(icon));
        }
    }

    #[test]
    fn copies_what_fits() {
        let mut slot = [1u16; 4];
        put(&mut slot, "abcdef");
        assert_eq!(slot, [97, 98, 99, 1]);
        let mut slot = [0u16; 4];
        put(&mut slot, "ab");
        assert_eq!(slot, [97, 98, 0, 0]);
    }
}
