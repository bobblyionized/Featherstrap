//! Manual test target for the overlay: a window that presents like a game (D3D11, flip
//! model, vsync) and shows a white bar sweeping across a dark background, with a coloured
//! square in each corner of the client area.
//!
//! moving-bar [--size <w>x<h>] [--maximized] [--borderless] [--seconds <n>] [--foreground]
//!            [--speed <px per frame>] [--still-after <seconds>] [--away <from> <to>] [--fps <n>]
//!            [--resize <seconds>] [--minimize <from> <to>] [--delay <seconds>] [--load <n>]
//!            [--bar <px>] [--pps <px per second>] [--fps-after <seconds> <n>] [--hitch <seconds> <ms>]
//!            [--pos <x>,<y>] [--no-activate] [--tearing]
//!
//! --bar: width of the bar (default 60).
//! --pps: move the bar by the clock at that many pixels a second instead of a fixed step per frame,
//!        so it has the same speed at any frame rate.
//! --fps-after: switch to that frame rate at that time.
//! --hitch: at that time, stall once for that many milliseconds.
//! --tearing: with --fps, present the way an uncapped game does (tearing allowed, no wait for the compositor).
//! --pos / --no-activate: where to put the window, and show it without taking the keyboard
//!        (use with FS_OVERLAY_TEST_ANY_FOREGROUND=1 on the overlay side).
//! --minimize: minimize the window between those two times, then restore it.
//! --delay: wait that long before creating the window.
//! --load: fill the whole window n extra times per frame, to keep the GPU as busy as a game would.
//! --resize: at that time move the window by 40 px and make it 160x120 larger; a second later maximize it.
//! --fps: present without vsync at that rate (a game running below the refresh rate).
//! --still-after: stop presenting after that many seconds (like a loading screen).
//! --away: give the foreground to the desktop between those two times, then take it back.
//!
//! Once a second it prints: t=<s> frames=<presented> fg=<1 if foreground> clicks=<left clicks received>

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, Interface};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11DeviceContext1, ID3D11RenderTargetView, ID3D11Texture2D, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, DXGI_PRESENT, DXGI_PRESENT_ALLOW_TEARING, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetForegroundWindow, GetShellWindow, LoadCursorW,
    PeekMessageW, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, ShowWindow, TranslateMessage, CW_USEDEFAULT, IDC_ARROW, MSG,
    PM_REMOVE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE, WM_DESTROY, WM_LBUTTONDOWN, WM_QUIT, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

static CLICKS: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_LBUTTONDOWN => {
            CLICKS.fetch_add(1, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn main() -> windows::core::Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut size, mut maximized, mut borderless, mut seconds, mut foreground) = ((960, 600), false, false, None::<f64>, false);
    let (mut speed, mut still_after, mut away) = (24i32, None::<f64>, None::<(f64, f64)>);
    let mut is_away = false;
    let mut fps = None::<f64>;
    let (mut resize, mut resized) = (None::<f64>, 0);
    let (mut minimize, mut minimized, mut delay, mut load) = (None::<(f64, f64)>, false, 0f64, 0u32);
    let (mut bar_w, mut pps, mut fps_after, mut hitch) = (60i32, None::<f64>, None::<(f64, f64)>, None::<(f64, u64)>);
    let (mut pos, mut no_activate, mut tearing) = (None::<(i32, i32)>, false, false);
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("missing value");
        match arg.as_str() {
            "--size" => {
                let v = value();
                let (w, h) = v.split_once('x').expect("--size <w>x<h>");
                size = (w.parse().expect("width"), h.parse().expect("height"));
            }
            "--maximized" => maximized = true,
            "--borderless" => borderless = true,
            "--seconds" => seconds = Some(value().parse().expect("seconds")),
            "--foreground" => foreground = true,
            "--speed" => speed = value().parse().expect("speed"),
            "--still-after" => still_after = Some(value().parse().expect("seconds")),
            "--minimize" => minimize = Some((value().parse().expect("seconds"), value().parse().expect("seconds"))),
            "--delay" => delay = value().parse().expect("seconds"),
            "--load" => load = value().parse().expect("count"),
            "--bar" => bar_w = value().parse().expect("px"),
            "--pps" => pps = Some(value().parse().expect("px per second")),
            "--fps-after" => fps_after = Some((value().parse().expect("seconds"), value().parse().expect("fps"))),
            "--hitch" => hitch = Some((value().parse().expect("seconds"), value().parse().expect("ms"))),
            "--pos" => {
                let v = value();
                let (x, y) = v.split_once(',').expect("--pos <x>,<y>");
                pos = Some((x.parse().expect("x"), y.parse().expect("y")));
            }
            "--no-activate" => no_activate = true,
            "--tearing" => tearing = true,
            "--resize" => resize = Some(value().parse().expect("seconds")),
            "--fps" => fps = Some(value().parse().expect("fps")),
            "--away" => away = Some((value().parse().expect("seconds"), value().parse().expect("seconds"))),
            other => panic!("unknown argument {other}"),
        }
    }

    println!("started pid={}", std::process::id());
    std::thread::sleep(Duration::from_secs_f64(delay));
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("FsOverlayMovingBar"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("FsOverlayMovingBar"),
            w!("fs-overlay moving bar"),
            if borderless { WS_POPUP } else { WS_OVERLAPPEDWINDOW },
            pos.map_or(if borderless { 0 } else { CW_USEDEFAULT }, |p| p.0),
            pos.map_or(if borderless { 0 } else { CW_USEDEFAULT }, |p| p.1),
            size.0,
            size.1,
            None,
            None,
            Some(instance.into()),
            None,
        )?;

        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let device = device.expect("device");
        let context: ID3D11DeviceContext1 = context.expect("context").cast()?;
        let dxgi: IDXGIDevice = device.cast()?;
        let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            // Without vsync a third buffer keeps Present from waiting for the compositor.
            BufferCount: if fps.is_some() || fps_after.is_some() { 3 } else { 2 },
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            Flags: if tearing { DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32 } else { 0 },
            ..Default::default()
        };
        let swap_chain = factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)?;

        let _ = ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else if no_activate { SW_SHOWNOACTIVATE } else { SW_SHOW });
        let take_foreground = || {
            if GetForegroundWindow() != hwnd {
                let _ = SetForegroundWindow(hwnd);
            }
            if GetForegroundWindow() != hwnd {
                // A tap of Alt lifts the foreground lock for this process.
                keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
                keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
                let _ = SetForegroundWindow(hwnd);
            }
        };
        if foreground {
            take_foreground();
        }
        println!("hwnd={:?} pid={}", hwnd.0, std::process::id());

        let mut target: Option<ID3D11RenderTargetView> = None;
        let mut target_size = (0i32, 0i32);
        let started = Instant::now();
        let mut next_frame = started;
        let (mut frames, mut reported, mut bar_x) = (0u32, 0u64, 0i32);
        loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let elapsed = started.elapsed();
            if seconds.is_some_and(|s| elapsed.as_secs_f64() >= s) {
                return Ok(());
            }
            if elapsed.as_secs() > reported {
                reported = elapsed.as_secs();
                println!(
                    "t={} frames={} fg={} clicks={}",
                    reported,
                    frames,
                    (GetForegroundWindow() == hwnd) as u8,
                    CLICKS.load(Ordering::Relaxed)
                );
                frames = 0;
            }
            if let Some((from, to)) = away {
                let now = elapsed.as_secs_f64();
                if !is_away && now >= from && now < to {
                    let _ = SetForegroundWindow(GetShellWindow());
                    is_away = true;
                } else if is_away && now >= to {
                    take_foreground();
                    is_away = false;
                }
            }
            if let Some((from, to)) = minimize {
                let now = elapsed.as_secs_f64();
                if !minimized && now >= from && now < to {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    minimized = true;
                } else if minimized && now >= to {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    take_foreground();
                    minimized = false;
                }
            }
            if let Some(at) = resize {
                let now = elapsed.as_secs_f64();
                if resized == 0 && now >= at {
                    let mut outer = RECT::default();
                    GetWindowRect(hwnd, &mut outer)?;
                    SetWindowPos(hwnd, None, outer.left + 40, outer.top + 40, outer.right - outer.left + 160, outer.bottom - outer.top + 120, SWP_NOZORDER | SWP_NOACTIVATE)?;
                    resized = 1;
                } else if resized == 1 && now >= at + 1.0 {
                    let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
                    resized = 2;
                }
            }
            // A game that stops presenting (loading screen): the picture stays as it is.
            if still_after.is_some_and(|s| elapsed.as_secs_f64() >= s) {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }

            if let Some((at, rate)) = fps_after {
                if elapsed.as_secs_f64() >= at {
                    if fps.is_none() {
                        next_frame = Instant::now();
                    }
                    fps = Some(rate);
                    fps_after = None;
                }
            }
            if let Some((at, ms)) = hitch {
                if elapsed.as_secs_f64() >= at {
                    std::thread::sleep(Duration::from_millis(ms));
                    next_frame = Instant::now();
                    hitch = None;
                }
            }

            let mut client = RECT::default();
            GetClientRect(hwnd, &mut client)?;
            let (w, h) = (client.right.max(1), client.bottom.max(1));
            if target.is_none() || target_size != (w, h) {
                target = None;
                context.OMSetRenderTargets(None, None);
                let flags = if tearing { DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING } else { DXGI_SWAP_CHAIN_FLAG(0) };
                swap_chain.ResizeBuffers(0, w as u32, h as u32, DXGI_FORMAT_UNKNOWN, flags)?;
                let buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
                device.CreateRenderTargetView(&buffer, None, Some(&mut target))?;
                target_size = (w, h);
            }
            let view = target.as_ref().expect("target");

            let grey = 32.0 / 255.0;
            // Rectangle fills (not whole-view clears, which the driver can shortcut).
            let halves = [RECT { left: 0, top: 0, right: w / 2, bottom: h }, RECT { left: w / 2, top: 0, right: w, bottom: h }];
            for i in 0..load {
                let shade = (i % 7) as f32 / 255.0;
                context.ClearView(view, &[shade, shade, shade, 1.0], Some(&halves));
            }
            context.ClearView(view, &[grey, grey, grey, 1.0], None);
            bar_x = match pps {
                Some(pps) => ((elapsed.as_secs_f64() * pps) as i64).rem_euclid((w + bar_w) as i64) as i32,
                None => (bar_x + speed).rem_euclid(w + bar_w),
            };
            let bar = RECT { left: bar_x - bar_w, top: h / 4, right: bar_x, bottom: h * 3 / 4 };
            context.ClearView(view, &[1.0, 1.0, 1.0, 1.0], Some(&[bar]));
            let m = 16;
            context.ClearView(view, &[1.0, 0.0, 0.0, 1.0], Some(&[RECT { left: 0, top: 0, right: m, bottom: m }]));
            context.ClearView(view, &[0.0, 1.0, 0.0, 1.0], Some(&[RECT { left: w - m, top: 0, right: w, bottom: m }]));
            context.ClearView(view, &[0.0, 0.0, 1.0, 1.0], Some(&[RECT { left: 0, top: h - m, right: m, bottom: h }]));
            context.ClearView(view, &[1.0, 1.0, 0.0, 1.0], Some(&[RECT { left: w - m, top: h - m, right: w, bottom: h }]));
            match fps {
                Some(fps) => {
                    swap_chain.Present(0, if tearing { DXGI_PRESENT_ALLOW_TEARING } else { DXGI_PRESENT(0) }).ok()?;
                    next_frame += Duration::from_secs_f64(1.0 / fps.max(1.0));
                    std::thread::sleep(next_frame.saturating_duration_since(Instant::now()));
                }
                None => swap_chain.Present(1, DXGI_PRESENT(0)).ok()?,
            }
            frames += 1;
        }
    }
}
