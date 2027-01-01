# Contributing

Thank you for looking in here. Reports about problems and about PCs on which
barometer works help as much as code: choose a form under
[New issue](https://github.com/KetchupBoi7/barometer/issues/new/choose).

For anything bigger than a small fix, please open an issue first, so that nobody works
on something that doesn't fit.

## Building

You need [Rust](https://rustup.rs) for `x86_64-pc-windows-msvc` (or
`aarch64-pc-windows-msvc`) and the Visual Studio build tools with "Desktop development
with C++".

```
cargo run -p barometer -- --config scratch.toml --verbose
```

With `--config` it has settings and a widget of its own, beside the one that you use.

## Before a pull request

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

GitHub runs the same, and then uses the program on several versions of Windows with
`scripts/on-screen.ps1`. Pictures of how it looked there are at the end of each run.

- New settings and new readings need a line in [CHANGELOG.md](CHANGELOG.md).
- No new dependencies without a very good reason. There are five, and the program is a
  single small file because of that.
- Nothing goes online unless the user turned that on.
- Nothing that needs administrator rights or a driver.

## How it is organized

| | |
|---|---|
| `crates/core` | Everything that can be worked out without Windows: settings, layouts, colors, alerts, formats, languages. Most tests are here |
| `crates/app/src/widget` | The window on the taskbar, its mouse, menu and profiles |
| `crates/app/src/sensors` | Collects readings on a thread of its own, and only those that something shows |
| `crates/app/src/panel.rs` | The details |
| `crates/app/src/settings_window` | The settings, a separate process with one file per page |
| `crates/app/src/links` | The web page, lights and Discord |
| `crates/app/src/update.rs` | Updates |
| `scripts` | For releases, packages, pictures and the tests on a real desktop |
| `docs` | The guide, and `index.html`, a page about barometer for GitHub Pages |

Some facts that are hard to find out again:

- The widget is a child window of the taskbar, so its thread shares input with Explorer.
  Nothing slow may happen there. Sensors, the panel and the settings have their own
  threads or processes.
- The widget never activates itself. It answers `WM_MOUSEACTIVATE` with
  `MA_NOACTIVATE`.
- Asking a sleeping laptop graphics card for its temperature wakes it up. `driver.rs`
  looks at its power state first.
- The four ready-made layouts must look exactly as in the first version. Tests compare
  their measurements.

### A new reading

1. Add a line to the table in `crates/core/src/reading.rs`.
2. Collect it in `crates/app/src/sensors`. If it is missing, return a reason from
   `crates/core/src/explain.rs`, with what helps.
3. The settings, alerts, history, links and commands know it by themselves.

### The settings window

Its tests draw every page without a screen, open everything that can be opened, in both
languages and at two widths, and fail if texts overlap or are cut off. To look at the
pages yourself:

```powershell
$env:BAROMETER_PICTURES = "$PWD\pictures"
$env:BAROMETER_EXAMPLE = "1"     # made-up readings
$env:BAROMETER_PAGES = "content,alerts"
cargo test -p barometer pictures
```

With the same folder set, `cargo test -p barometer draws_` makes the pictures of the
looks and the details, and each step of the demo at the top of the README. None of them
are packed. `scripts/pictures.py` packs them, and joins the steps of the demo:

```
python scripts/pictures.py docs/demo.png pictures/demo-??.png
```

### Translating

`crates/core/src/uk.txt` has each English text, followed by its translation on the next
line. A test fails for every text without one. For another language, copy the file, and
add it to `Language` in `settings.rs` and to `lang.rs`. Short words matter: the tests of
the settings window say what doesn't fit.

## Building the same file

A release can be built again byte for byte, to check that it has nothing in it that
isn't in this code:

```
git checkout v0.3.0
cargo build -p barometer --release --locked
```

Use the versions of Rust, the C++ build tools and the Windows SDK that the notes of the
release name. Then compare the SHA-256 of `target\release\barometer.exe` with the one
there.

## Publishing a version

1. Set the version in `Cargo.toml`, and the date in `CHANGELOG.md`.
2. Push a tag such as `v0.3.0`. GitHub builds both files, tests them on every version of
   Windows that it has, and prepares a draft of the release with the notes from the
   changelog.
3. Look at the draft, try the file, and press **Publish release**. Only then do
   installed copies see it. A tag such as `v0.4.0-beta.1` makes a pre-release, which only
   copies with **Also test versions** turned on see.
4. The workflow **Packages** then tries the new version with Scoop and Chocolatey. Scoop
   needs nothing else. For winget and Chocolatey, download the files that the workflow
   kept and send them in from an account there: a pull request to
   [winget-pkgs](https://github.com/microsoft/winget-pkgs), and `choco push`.

### Signing updates

Without this, an installed copy trusts what GitHub says about a release. With it, updates
also need a signature that only the owner of the key can make. `scripts/update-key.ps1`
explains how to make a key and where to put it. Copies built before that don't ask for
signatures yet.
