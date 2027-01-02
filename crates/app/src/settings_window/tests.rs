//! Uses the window without a screen: draws it, reads what it says and presses
//! what is on it.
//!
//! With BAROMETER_PICTURES set to a folder, `take_pictures` keeps what the
//! pages look like. Other variables choose which, and what to press first.

use super::canvas::Canvas;
use super::pages::{Page, PAGE_COUNT};
use super::*;
use crate::{chronicle, clock};
use barometer_core::action::Action;
use barometer_core::clock::Stamp;
use barometer_core::config::{Profile, Trigger};
use barometer_core::item::{self, Item, Look};
use barometer_core::lang::Language;
use barometer_core::png;
use barometer_core::reading::Reading;
use barometer_core::record::{self, Row, Session, KEPT};
use barometer_core::settings::{Background, LayoutMode};
use eframe::egui::epaint::{ClippedShape, Shape};

/// A window that nobody can see.
pub struct Screen {
    pub window: Window,
    ctx: Context,
    size: Vec2,
    time: f64,
    canvas: Canvas,
    shapes: Vec<ClippedShape>,
    controls: Vec<Control>,
    folder: PathBuf,
}

/// Something written in the window.
#[derive(Debug)]
pub struct Shown {
    pub words: String,
    pub area: Rect,
    /// Outside of this, nothing of it can be seen.
    clip: Rect,
}

impl Shown {
    fn is_visible(&self) -> bool {
        self.clip.contains(self.area.center())
    }
}

/// Something to press or type in, as a screen reader sees it.
#[derive(Debug)]
pub struct Control {
    pub name: String,
    pub area: Rect,
    kind: Role,
    /// Shows or hides something below it.
    opens: bool,
}

impl Control {
    fn of(node: &accesskit::Node) -> Option<Self> {
        let bounds = node.bounds()?;
        let corner = |x: f64, y: f64| pos2(x as f32, y as f32);
        (node.supports_action(accesskit::Action::Click) && !node.is_disabled()).then(|| Self {
            name: node.label().unwrap_or_default().to_owned(),
            area: Rect::from_min_max(corner(bounds.x0, bounds.y0), corner(bounds.x1, bounds.y1)),
            kind: node.role(),
            opens: node.role() == Role::Button && node.toggled().is_some(),
        })
    }
}

/// Like the screen of most laptops.
const SCALE: f32 = 1.25;

impl Screen {
    pub fn new(name: &str, size: Vec2, settings: &str) -> Self {
        let name = format!("barometer-window-{}-{name}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let config = folder.join("config.toml");
        std::fs::write(&config, settings).unwrap();
        let ctx = Context::default();
        assert!(look::apply(&ctx));
        ctx.set_zoom_factor(1.0);
        ctx.enable_accesskit();
        let start = Start {
            config,
            page: None,
            program: folder.join("barometer.exe"),
            updated: Arc::default(),
        };
        let window = Window::new(start, &ctx);
        let mut screen = Self {
            window,
            ctx,
            size,
            time: 0.0,
            canvas: Canvas::default(),
            shapes: Vec::new(),
            controls: Vec::new(),
            folder,
        };
        screen.settle();
        screen
    }

    pub fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.1;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            events,
            ..RawInput::default()
        };
        let viewport = input.viewports.entry(ViewportId::ROOT).or_default();
        viewport.native_pixels_per_point = Some(SCALE);
        let window = &mut self.window;
        let output = self.ctx.run_ui(input, |ui| window.show(ui));
        self.canvas.take(output.textures_delta);
        self.shapes = output.shapes;
        if let Some(update) = output.platform_output.accesskit_update {
            let nodes = update.nodes.iter();
            self.controls = nodes.filter_map(|(_, node)| Control::of(node)).collect();
        }
    }

    /// Lets things that move arrive.
    pub fn settle(&mut self) {
        for _ in 0..3 {
            self.frame(Vec::new());
        }
    }

    pub fn open(&mut self, page: Page) {
        self.window.go_to(page);
        self.settle();
    }

    pub fn shown(&self) -> Vec<Shown> {
        fn collect(shape: &Shape, clip: Rect, shown: &mut Vec<Shown>) {
            match shape {
                Shape::Text(text) if !text.galley.text().trim().is_empty() => shown.push(Shown {
                    words: text.galley.text().to_owned(),
                    area: text.visual_bounding_rect(),
                    clip,
                }),
                Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, clip, shown)),
                _ => {}
            }
        }
        let mut shown = Vec::new();
        for shape in &self.shapes {
            collect(&shape.shape, shape.clip_rect, &mut shown);
        }
        shown
    }

    pub fn has(&self, words: &str) -> bool {
        self.shown().iter().any(|s| s.words == words)
    }

    pub fn press_at(&mut self, pos: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::default(),
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    /// Presses the first thing with these words on it.
    pub fn press(&mut self, words: &str) {
        let shown = self.shown();
        let found = shown.iter().find(|s| s.words == words && s.is_visible());
        let Some(found) = found else {
            let all: Vec<&str> = shown.iter().map(|s| s.words.as_str()).collect();
            panic!("nothing says {words:?} here: {all:#?}");
        };
        self.press_at(found.area.center());
    }

    /// Presses the control that a screen reader calls this.
    pub fn press_control(&mut self, name: &str) {
        let found = self.controls.iter().find(|control| control.name == name);
        let Some(found) = found else {
            let all: Vec<&str> = self.controls.iter().map(|c| c.name.as_str()).collect();
            panic!("nothing is called {name:?} here: {all:#?}");
        };
        self.press_at(found.area.center());
    }

    pub fn has_control(&self, name: &str) -> bool {
        self.controls.iter().any(|control| control.name == name)
    }

    pub fn write(&mut self, words: &str) {
        self.frame(vec![Event::Text(words.into())]);
        self.settle();
    }

    /// What the file says once every change is in it.
    pub fn saved(&mut self) -> Config {
        self.wait("saving", |screen| screen.window.unsaved_since.is_none());
        let (config, problems) = store::load(&self.window.path);
        assert!(problems.is_empty(), "{problems:?}");
        config
    }

    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
        self.settle();
    }

    /// Waits for what other threads bring.
    fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(started.elapsed().as_secs() < 20, "no {what}");
            std::thread::sleep(Duration::from_millis(50));
            self.frame(Vec::new());
        }
        self.settle();
    }

    /// What nobody should see: text that is cut off or runs into other text,
    /// and egui's own complaints. Nor should there be a control without a name,
    /// as a screen reader could not tell what it is.
    pub fn problems(&self) -> Vec<String> {
        let mut shown = self.shown();
        shown.retain(Shown::is_visible);
        let mut problems = Vec::new();
        for (index, text) in shown.iter().enumerate() {
            let words = &text.words;
            if words.contains(" use of ") && words.contains(" ID ") {
                problems.push(words.clone());
            }
            let (area, clip) = (text.area, text.clip);
            let cut_off = area.left() < clip.left() - 1.0 || area.right() > clip.right() + 1.0;
            // What is typed can be longer than its box, which scrolls.
            let typed = |control: &Control| {
                control.kind == Role::TextInput && control.area.expand(1.0).contains_rect(clip)
            };
            if cut_off && !self.controls.iter().any(typed) {
                problems.push(format!("cut off: {words:?}"));
            }
            for other in &shown[index + 1..] {
                let both = text.area.intersect(other.area);
                if both.width() > 2.0 && both.height() > 2.0 && text.clip == other.clip {
                    problems.push(format!("{words:?} runs into {:?}", other.words));
                }
            }
        }
        let named = |c: &&Control| c.kind == Role::ScrollBar || !c.name.trim().is_empty();
        let nameless = self.controls.iter().filter(|control| !named(control));
        problems.extend(nameless.map(|control| format!("no name: {control:?}")));
        problems
    }

    pub fn save_picture(&self, file: &Path) {
        let shapes = self.ctx.tessellate(self.shapes.clone(), SCALE);
        let size = (self.size * SCALE).round();
        let size = [size.x as usize, size.y as usize];
        let pixels = self.canvas.paint(&shapes, size, SCALE);
        let picture = png::write(size[0] as u32, size[1] as u32, &pixels);
        std::fs::write(file, picture).unwrap();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn pages() -> impl Iterator<Item = Page> {
    (0..PAGE_COUNT).filter_map(Page::at)
}

const USUAL: Vec2 = vec2(980.0, 720.0);

/// As if barometer had run for three days, with a break and two games.
fn write_history(config: &Path) {
    let folder = chronicle::folder(config);
    std::fs::create_dir_all(&folder).unwrap();
    let now = clock::now().minutes();
    let at = |minute: i64| {
        let (time, mut values) = (minute as f64, [None; KEPT.len()]);
        for (index, value) in values.iter_mut().enumerate() {
            let wave = (time / 40.0 + index as f64).sin() + (time / 7.0).sin() / 3.0;
            let average = (34.0 + 17.0 * wave).max(1.0);
            *value = Some((average, average + 9.0 + 5.0 * (time / 3.0).cos()));
        }
        Row {
            time: Stamp::from_minutes(minute),
            values,
        }
    };
    let mut days = std::collections::BTreeMap::<String, String>::new();
    for minute in (now - 3 * 1440..now).filter(|minute| !(now - 300..now - 200).contains(minute)) {
        let row = at(minute);
        let file = days.entry(row.time.date());
        let text = file.or_insert_with(|| record::header() + "\n");
        *text += &format!("{}\n", row.to_csv());
    }
    for (day, text) in days {
        std::fs::write(folder.join(format!("{day}.csv")), text).unwrap();
    }
    let mut games = Session::header() + "\n";
    for (name, start, minutes) in [("Elden Ring", 2000, 94), ("Factorio", 400, 31)] {
        let Row { time, values } = at(now - start);
        let name = name.into();
        let session = Session {
            name,
            start: time,
            minutes,
            values,
        };
        games += &format!("{}\n", session.to_csv());
    }
    std::fs::write(folder.join("games.csv"), games).unwrap();
}

#[test]
fn lists_the_default_font() {
    let fonts = installed_fonts().unwrap();
    assert!(fonts.iter().any(|name| name.starts_with("Segoe UI")));
}

/// As much as there can be: every reading, every kind of profile, and everything
/// switched on that has settings of its own.
fn everything(language: Language) -> Config {
    let mut config = Config::default();
    let usual = &mut config.base;
    usual.language = language;
    usual.preferred_layout = LayoutMode::Custom;
    let readings = Reading::ALL.iter();
    usual.items = readings.map(|r| Item::new(*r, Look::Graph)).collect();
    usual.items[1].source = "HWiNFO / CPU [#0]: a long name / Core temperatures".into();
    usual.views = item::ready_made_views();
    usual.adaptive_colors = false;
    usual.background = Background::Card;
    usual.border = true;
    (usual.floating, usual.server, usual.server_network) = (true, true, true);
    (usual.open_rgb, usual.discord, usual.check_updates) = (true, true, true);
    usual.left_click = Action::Run("\"C:\\Program Files\\A program\\program.exe\" -a".into());
    (usual.keep_awake, usual.black_off) = (true, true);
    usual.hide_hotkey = "Ctrl+Alt+Shift+F11".into();
    usual.rules[0].sound = "C:\\Sounds\\bell.wav".into();
    usual.rules[0].action = Action::Run("notepad".into());
    config.add_widget();
    let triggers = [
        Trigger::ByHand,
        Trigger::Game,
        Trigger::Battery,
        Trigger::Apps,
        Trigger::Hours,
    ];
    config.profiles = triggers
        .map(|when| Profile {
            name: format!("{when:?}"),
            when,
            action: Action::Run("notepad".into()),
            ..Profile::default()
        })
        .into();
    config
}

/// Opens everything that can be opened on these pages, one after the other.
fn look_everywhere(language: Language, width: f32, pages: &[Page]) {
    let settings = everything(language).to_toml();
    let name = format!("everywhere-{}-{width}-{:?}", language.code(), pages[0]);
    let mut screen = Screen::new(&name, vec2(width, 7000.0), &settings);
    write_history(&screen.window.path);
    screen.wait("lists", |screen| screen.window.incoming_lists.is_none());
    screen.wait("readings", |screen| {
        screen.window.preview.latest().is_some()
    });
    let (mut problems, mut looked) = (Vec::new(), 0);
    let mut look = |screen: &Screen, place: &str| {
        looked += 1;
        let found = screen.problems().into_iter();
        problems.extend(found.map(|problem| format!("{place}: {problem}")));
    };
    let mut lists = std::collections::BTreeSet::new();
    for page in pages.iter().copied() {
        screen.open(page);
        look(&screen, &format!("{page:?}"));
        let openings = screen.controls.iter().filter(|control| control.opens);
        let openings: Vec<String> = openings.map(|control| control.name.clone()).collect();
        for opening in std::iter::once(None).chain(openings.into_iter().map(Some)) {
            if let Some(name) = opening {
                screen.press_control(&name);
                look(&screen, &format!("{page:?}, {name}"));
            }
            let boxes = screen.controls.iter().filter(|c| c.kind == Role::ComboBox);
            let boxes: Vec<String> = boxes.map(|control| control.name.clone()).collect();
            for name in boxes {
                if lists.insert((page as usize, name.clone())) {
                    screen.press_control(&name);
                    look(&screen, &format!("{page:?}, list of {name}"));
                    screen.key(Key::Escape, Modifiers::NONE);
                }
            }
        }
    }
    assert!(looked > 50, "only looked at {looked}");
    assert!(problems.is_empty(), "{problems:#?}");
    let texts = lang::missing::texts();
    assert!(texts.is_empty(), "not translated: {texts:#?}");
}

/// The first page has by far the most on it, so it is looked at on its own, at
/// the same time as the others.
const FIRST: &[Page] = &[Page::Content];
const OTHERS: &[Page] = &[
    Page::Appearance,
    Page::Position,
    Page::Mouse,
    Page::Sleep,
    Page::Alerts,
    Page::Sensors,
    Page::Profiles,
    Page::History,
    Page::Links,
    Page::Updates,
    Page::App,
    Page::Welcome,
];

#[test]
fn the_first_page_fits_into_the_window() {
    look_everywhere(Language::English, USUAL.x, FIRST);
}

#[test]
fn the_first_page_fits_into_a_narrow_window() {
    look_everywhere(Language::English, 680.0, FIRST);
}

#[test]
fn the_other_pages_fit_into_the_window() {
    assert_eq!(FIRST.len() + OTHERS.len(), PAGE_COUNT);
    look_everywhere(Language::English, USUAL.x, OTHERS);
}

#[test]
fn the_other_pages_fit_into_a_narrow_window() {
    look_everywhere(Language::English, 680.0, OTHERS);
}

/// The language counts for a whole program, so this needs one of its own.
fn in_ukrainian(test: &str) {
    let itself = std::env::current_exe().unwrap();
    let result = Command::new(itself)
        .args(["--exact", &format!("settings_window::tests::{test}")])
        .args(["--ignored", "--nocapture"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&result.stdout) + String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success() && said.contains("1 passed"),
        "{said}"
    );
}

#[test]
fn the_first_page_fits_in_ukrainian() {
    in_ukrainian("first_page_in_ukrainian");
}

#[test]
fn the_other_pages_fit_in_ukrainian() {
    in_ukrainian("other_pages_in_ukrainian");
}

#[test]
#[ignore = "another test starts it, as it changes the language"]
fn first_page_in_ukrainian() {
    look_everywhere(Language::Ukrainian, 680.0, FIRST);
}

#[test]
#[ignore = "another test starts it, as it changes the language"]
fn other_pages_in_ukrainian() {
    look_everywhere(Language::Ukrainian, 680.0, OTHERS);
}

const CONTROL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

fn english(name: &str, size: Vec2, settings: &str) -> Screen {
    Screen::new(name, size, &format!("language = \"english\"\n{settings}"))
}

/// Tall enough to see all of a page.
const TALL: Vec2 = vec2(USUAL.x, 5000.0);

#[test]
fn changes_reach_the_file_and_can_be_undone() {
    let mut screen = english("undo", USUAL, "");
    let layout = |screen: &mut Screen| screen.saved().base.preferred_layout;
    screen.press("Compact, one row");
    assert_eq!(layout(&mut screen), LayoutMode::CompactOneRow);
    screen.key(Key::Z, CONTROL);
    assert_eq!(layout(&mut screen), LayoutMode::Full);
    screen.press_control("Do it again (Ctrl+Y)");
    assert_eq!(layout(&mut screen), LayoutMode::CompactOneRow);
    screen.press_control("Put this page back to its defaults");
    assert_eq!(layout(&mut screen), LayoutMode::Full);
    assert!(!screen.has_control("Put this page back to its defaults"));
}

#[test]
fn takes_over_what_others_change() {
    let mut screen = english("others", USUAL, "");
    screen.press("Compact, one row");
    screen.saved();
    std::fs::write(&screen.window.path, "language = \"english\"\nwidth = 300\n").unwrap();
    std::thread::sleep(LOOK_AGAIN);
    let ctx = screen.ctx.clone();
    screen.window.look_at_file(&ctx);
    screen.settle();
    assert_eq!(screen.window.settings.width, 300);
    assert_eq!(screen.window.settings.preferred_layout, LayoutMode::Full);
    screen.key(Key::Z, CONTROL);
    let base = screen.saved().base;
    assert_eq!(base.width, 410);
    assert_eq!(base.preferred_layout, LayoutMode::CompactOneRow);
}

#[test]
fn a_typo_from_outside_costs_nothing() {
    let mut screen = english("typo", USUAL, "width = 500\nfontSize = 14");
    let (path, ctx) = (screen.window.path.clone(), screen.ctx.clone());
    let mut edit = |text: &str| {
        std::fs::write(&path, text).unwrap();
        std::thread::sleep(LOOK_AGAIN);
        screen.window.look_at_file(&ctx);
        screen.settle();
        let settings = &screen.window.settings;
        let told = screen.has("Parts of the settings file could not be used");
        (settings.width, settings.font_size, told)
    };
    assert_eq!(
        edit("language = \"english\"\nwidth = \"400"),
        (500, 14, true)
    );
    // It is right again, or something else replaced it.
    assert_eq!(
        edit("language = \"english\"\nwidth = 400"),
        (400, 11, false)
    );
    assert_eq!(
        edit("language = \"english\"\nwidth = 300\nmystery = 1"),
        (300, 11, true)
    );
    assert!(screen.window.needs_backup);
}

#[test]
fn keeps_a_broken_file_before_replacing_it() {
    let broken = "width = \"wide\"\nleftOffset = 77\n";
    let mut screen = english("broken", USUAL, broken);
    assert!(screen.has("Parts of the settings file could not be used"));
    screen.press("Compact, one row");
    let base = screen.saved().base;
    assert_eq!((base.width, base.left_offset), (410, 77));
    assert!(screen.has("The settings file was repaired"));
    let copy = screen.folder.join("config.toml.bak");
    assert!(std::fs::read_to_string(copy).unwrap().ends_with(broken));
}

#[test]
fn items_can_be_added_moved_and_removed() {
    let mut screen = english("items", TALL, "");
    let readings = |screen: &mut Screen| {
        let items = screen.saved().base.items;
        items.iter().map(|item| item.reading).collect::<Vec<_>>()
    };
    screen.press("Your own");
    let usual = readings(&mut screen);
    screen.press("Add an item");
    screen.write("processor speed");
    screen.press("Processor speed");
    let mut expected = usual.clone();
    expected.push(Reading::CpuSpeed);
    assert_eq!(readings(&mut screen), expected);
    // It is open to be changed.
    assert!(screen.has("Second reading"));
    screen.press_control("Earlier: Processor speed");
    expected.swap(3, 4);
    assert_eq!(readings(&mut screen), expected);
    screen.press_control("Remove: Processor speed");
    assert_eq!(readings(&mut screen), usual);
}

#[test]
fn a_profile_has_settings_of_its_own() {
    let mut screen = english("profiles", TALL, "");
    screen.open(Page::Profiles);
    screen.press("Add a profile");
    screen.press("Gaming");
    assert_eq!(screen.saved().profiles.len(), 1);
    screen.press_control("Change");
    assert_eq!(screen.window.page, Page::Content);
    assert!(screen.has("Differs from the settings for everything."));
    screen.press("Compact, one row");
    let config = screen.saved();
    let scope = Scope::Profile("Gaming".into());
    assert_eq!(config.base.preferred_layout, LayoutMode::Full);
    let own = config.settings(&[scope], None);
    assert_eq!(own.preferred_layout, LayoutMode::CompactOneRow);
}

#[test]
fn a_widget_comes_and_goes() {
    let mut screen = english("widgets", TALL, "");
    screen.open(Page::Profiles);
    screen.press_control("Add: Another widget");
    let name = screen.saved().widgets[0].name.clone();
    assert_eq!(screen.window.scope, Scope::Widget(name.clone()));
    screen.press("Compact, one row");
    let config = screen.saved();
    assert!(config.is_changed(&screen.window.scope));
    assert_eq!(config.base.preferred_layout, LayoutMode::Full);
    screen.open(Page::Profiles);
    screen.press_control(&format!("Remove: Widget {name}"));
    assert!(screen.saved().widgets.is_empty());
    assert_eq!(screen.window.scope, Scope::Everything);
    screen.key(Key::Z, CONTROL);
    assert_eq!(screen.saved().widgets.len(), 1);
}

#[test]
fn alerts_can_be_added_and_removed() {
    let mut screen = english("alerts", TALL, "");
    screen.open(Page::Alerts);
    let usual = screen.window.settings.rules.clone();
    screen.press("Add an alert");
    assert_eq!(screen.saved().base.rules.len(), usual.len() + 1);
    assert!(screen.has("For at least"));
    screen.press_control("Remove: Remove this alert");
    assert_eq!(screen.saved().base.rules, usual);
}

#[test]
fn finds_settings_by_their_words() {
    let mut screen = english("search", TALL, "");
    screen.key(Key::F, CONTROL);
    screen.write("address ping");
    assert!(screen.has("Address to ping"));
    assert!(!screen.has("Wake a sleeping card"));
    screen.press_control("Address to ping");
    screen.write("example.com");
    screen.key(Key::Enter, Modifiers::NONE);
    assert_eq!(screen.saved().base.ping_host, "example.com");
    screen.press("Sensors");
    assert_eq!(screen.window.page, Page::Sensors);
    assert!(screen.window.search.is_empty());
    screen.key(Key::F, CONTROL);
    screen.write("zebra");
    assert!(screen.has("No setting has these words. Try another one."));
}

/// Not a test, but a way to look at all pages at once.
#[test]
fn take_pictures() {
    let Some(folder) = std::env::var_os("BAROMETER_PICTURES").map(PathBuf::from) else {
        return;
    };
    let given = |name: &str| std::env::var(format!("BAROMETER_{name}")).unwrap_or_default();
    let wanted = given("PAGES");
    let number = |name: &str, usual: f32| given(name).parse().unwrap_or(usual);
    let size = vec2(number("WIDTH", USUAL.x), number("HEIGHT", USUAL.y));
    let ukrainian = given("LANGUAGE") == "uk";
    let light = given("THEME") == "light";
    let settings = match given("SETTINGS") {
        file if file.is_empty() => String::new(),
        file => std::fs::read_to_string(file).unwrap(),
    };
    let presses = given("PRESS");
    let language = if ukrainian {
        Language::Ukrainian
    } else {
        Language::English
    };
    let code = language.code();
    std::fs::create_dir_all(&folder).unwrap();
    let mut screen = Screen::new("pictures", size, &settings);
    screen.window.config.base.language = language;
    screen.window.reselect();
    lang::choose(language);
    screen
        .ctx
        .set_theme(if light { Theme::Light } else { Theme::Dark });
    if !given("HISTORY").is_empty() {
        write_history(&screen.window.path);
    }
    screen.wait("lists", |screen| screen.window.incoming_lists.is_none());
    screen.wait("readings", |screen| {
        screen.window.preview.latest().is_some()
    });
    if !given("EXAMPLE").is_empty() {
        let settings = screen.window.settings.clone();
        screen.window.preview.use_example(&settings);
    }
    for page in pages() {
        let name = format!("{page:?}").to_lowercase();
        if !wanted.is_empty() && !wanted.split(',').any(|wanted| wanted == name) {
            continue;
        }
        screen.open(page);
        for words in presses.split('|').filter(|words| !words.is_empty()) {
            screen.press(words);
        }
        // For readings that only this page needs.
        for _ in 0..number("WAIT", 0.0) as usize {
            std::thread::sleep(Duration::from_millis(100));
            screen.frame(Vec::new());
        }
        let look = if light { "light" } else { "dark" };
        let name = format!("{}{name}-{look}-{code}.png", given("NAME"));
        screen.save_picture(&folder.join(name));
    }
}
