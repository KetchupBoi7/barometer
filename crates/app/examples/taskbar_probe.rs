//! Feasibility check: can a separate process draw a transparent, click-through
//! widget on the Windows 11 taskbar?
//!
//! cargo run --example taskbar_probe -- [child|overlay] [left px] [seconds]

use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const HEIGHT: f32 = 38.0;
const WIDTH: f32 = 240.0;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, w, l)
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..length as usize])
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let child = args.first().map(String::as_str) != Some("overlay");
    let left: i32 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(450);
    let seconds: u64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(20);

    unsafe {
        let taskbar = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())?;
        let mut bar = RECT::default();
        GetWindowRect(taskbar, &mut bar)?;
        let scale = GetDpiForWindow(taskbar) as f32 / 96.0;
        let (width, height) = (
            (WIDTH * scale).round() as i32,
            (HEIGHT * scale).round() as i32,
        );
        let top = (bar.bottom - bar.top - height) / 2;

        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("BarometerProbe"),
            ..Default::default()
        };
        RegisterClassW(&class);

        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = if child {
            CreateWindowExW(
                ex,
                w!("BarometerProbe"),
                w!("barometer probe"),
                WS_CHILD,
                left,
                top,
                width,
                height,
                Some(taskbar),
                None,
                Some(instance.into()),
                None,
            )?
        } else {
            CreateWindowExW(
                ex | WS_EX_TOPMOST,
                w!("BarometerProbe"),
                w!("barometer probe"),
                WS_POPUP,
                bar.left + left,
                bar.top + top,
                width,
                height,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        println!(
            "mode={} hwnd={hwnd:?} scale={scale}",
            if child { "child" } else { "overlay" }
        );

        // A 32-bit top-down bitmap that Direct2D draws into and Windows blends.
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0)?;
        SelectObject(dc, bitmap.into());

        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0 * scale,
            dpiY: 96.0 * scale,
            ..Default::default()
        })?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let format = dwrite.CreateTextFormat(
            w!("Segoe UI Variable Text"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            11.0,
            w!("en-us"),
        )?;

        let start = Instant::now();
        let mut last = u64::MAX;
        let mut message = MSG::default();
        while start.elapsed() < Duration::from_secs(seconds) {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let tick = start.elapsed().as_secs();
            if tick != last {
                last = tick;
                let bounds = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                };
                target.BindDC(dc, &bounds)?;
                target.BeginDraw();
                target.Clear(Some(&D2D1_COLOR_F::default()));
                let white = target.CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.96,
                    },
                    None,
                )?;
                let blue = target.CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 0.47,
                        g: 0.66,
                        b: 1.0,
                        a: 0.78,
                    },
                    None,
                )?;
                let text: Vec<u16> = format!("barometer test {tick}s").encode_utf16().collect();
                target.DrawText(
                    &text,
                    &format,
                    &D2D_RECT_F {
                        left: 6.0,
                        top: 2.0,
                        right: WIDTH,
                        bottom: 18.0,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let progress = 6.0 + (WIDTH - 12.0) * (tick as f32 / seconds as f32);
                target.FillRectangle(
                    &D2D_RECT_F {
                        left: 6.0,
                        top: 28.0,
                        right: progress,
                        bottom: 29.25,
                    },
                    &blue,
                );
                target.EndDraw(None, None)?;

                let updated = UpdateLayeredWindow(
                    hwnd,
                    None,
                    None,
                    Some(&SIZE {
                        cx: width,
                        cy: height,
                    }),
                    Some(dc),
                    Some(&POINT::default()),
                    COLORREF(0),
                    Some(&BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    }),
                    ULW_ALPHA,
                );
                if tick == 0 {
                    SetWindowPos(
                        hwnd,
                        Some(HWND_TOP),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    )?;
                }
                let mut now = RECT::default();
                let _ = GetWindowRect(hwnd, &mut now);
                let centre = POINT {
                    x: (now.left + now.right) / 2,
                    y: (now.top + now.bottom) / 2,
                };
                let hit = WindowFromPoint(centre);
                println!(
                    "{tick:>3}s alive={} visible={} draw={} rect=({},{},{},{}) click goes to={}{} above={}",
                    IsWindow(Some(hwnd)).as_bool(),
                    IsWindowVisible(hwnd).as_bool(),
                    if updated.is_ok() { "ok".into() } else { format!("{updated:?}") },
                    now.left,
                    now.top,
                    now.right,
                    now.bottom,
                    class_name(hit),
                    if hit == hwnd { " (US: not click-through)" } else { "" },
                    GetWindow(hwnd, GW_HWNDPREV).map(class_name).unwrap_or_else(|_| "nothing".into()),
                );
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        if IsWindow(Some(hwnd)).as_bool() {
            DestroyWindow(hwnd)?;
        }
    }
    Ok(())
}
