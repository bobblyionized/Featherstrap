//! Windows.Graphics.Capture on the target window. Captures only that window (so the
//! overlay never feeds back into itself) and tells us each time it shows a new frame.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use windows::core::{factory, IInspectable, Interface};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Direct3D11::{ID3D11Texture2D, D3D11_TEXTURE2D_DESC};
use windows::Win32::System::Threading::SetEvent;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use crate::dump::trace;

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub(crate) struct Frame {
    frame: Direct3D11CaptureFrame,
    pub texture: ID3D11Texture2D,
    /// Size of the whole window content, whatever part of it the texture holds.
    pub content: SizeInt32,
    /// Size of the texture (the pool's size when the frame was made).
    pub texture_size: SizeInt32,
    /// Performance-counter time of the frame, 100 ns units.
    pub time: i64,
}

impl Drop for Frame {
    fn drop(&mut self) {
        // Hands the buffer back to the pool.
        let _ = self.frame.Close();
    }
}

pub(crate) struct Capture {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: i64,
    size: SizeInt32,
    buffers: i32,
}

impl Capture {
    /// Starts capturing `hwnd`. Each time the window shows a new frame, `arrived` gets the
    /// time (see `now_ticks`) and `event` is set; the frames are then read with `next_frame`.
    ///
    /// `buffers`: how many frames can exist at once. `size`: the pool's size, None for the
    /// whole window. A pool smaller than the window holds the window's top-left corner and
    /// is only told about frames that change something inside that corner, so for counting
    /// frames it has to reach into the client area (see `session::corner`).
    pub(crate) fn start(device: &IDirect3DDevice, hwnd: HWND, event: HANDLE, arrived: Arc<AtomicI64>, buffers: i32, size: Option<SizeInt32>) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().context("window capture is not available")?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd) }.context("cannot capture the window")?;
        let item_size = item.Size().unwrap_or_default();
        let size = size.unwrap_or(item_size);
        let size = SizeInt32 { Width: size.Width.max(1), Height: size.Height.max(1) };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(device, FORMAT, buffers, size).context("frame pool")?;

        // Runs on a thread of the capture system: do next to nothing here.
        let event = event.0 as usize;
        let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
            arrived.store(crate::win::now_ticks(), Ordering::Relaxed);
            unsafe {
                let _ = SetEvent(HANDLE(event as *mut _));
            }
            Ok(())
        });
        let token = pool.FrameArrived(&handler).context("frame event")?;

        let session = pool.CreateCaptureSession(&item).context("capture session")?;
        // Each of these is missing on some Windows builds; the capture works without them.
        let cursor = session.SetIsCursorCaptureEnabled(false);
        let border = session.SetIsBorderRequired(false);
        // Do not let the capture cap itself below the display refresh rate.
        let interval = session.SetMinUpdateInterval(TimeSpan { Duration: 10_000 });
        trace!(
            "capture: pool {}x{} x{}, cursor off {}, border off {}, min interval {}",
            size.Width,
            size.Height,
            buffers,
            cursor.is_ok(),
            border.is_ok(),
            interval.is_ok()
        );
        session.StartCapture().context("start capture")?;
        Ok(Self { device: device.clone(), pool, session, token, size, buffers })
    }

    /// The next waiting frame, if any.
    pub(crate) fn next_frame(&self) -> Option<Frame> {
        let frame = self.pool.TryGetNextFrame().ok()?;
        let read = || -> windows::core::Result<(ID3D11Texture2D, SizeInt32, SizeInt32, i64)> {
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            let texture_size = SizeInt32 { Width: desc.Width as i32, Height: desc.Height as i32 };
            Ok((texture, frame.ContentSize()?, texture_size, frame.SystemRelativeTime()?.Duration))
        };
        match read() {
            Ok((texture, content, texture_size, time)) => Some(Frame { frame, texture, content, texture_size, time }),
            Err(_) => {
                let _ = frame.Close();
                None
            }
        }
    }

    /// The capture time of the next waiting frame, if any; the frame goes straight back to
    /// the pool. For counting frames without looking at them.
    pub(crate) fn next_time(&self) -> Option<i64> {
        let frame = self.pool.TryGetNextFrame().ok()?;
        let time = frame.SystemRelativeTime().map(|t| t.Duration).unwrap_or(0);
        let _ = frame.Close();
        Some(time)
    }

    /// Makes the pool this size, with this many buffers, if it is not already: later
    /// frames come from the new pool. Returns true when the pool was rebuilt.
    pub(crate) fn fit(&mut self, size: SizeInt32, buffers: i32) -> bool {
        if size.Width < 1 || size.Height < 1 || (size == self.size && buffers == self.buffers) {
            return false;
        }
        if self.pool.Recreate(&self.device, FORMAT, buffers, size).is_err() {
            return false;
        }
        self.size = size;
        self.buffers = buffers;
        true
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // Closing the session can block for good while this thread still owns a visible
        // overlay window and the captured window has just been destroyed (seen on Windows 11
        // build 26300). So: close on a helper thread, keep this thread's messages moving
        // meanwhile, and give up waiting after two seconds rather than never return.
        let (pool, session, token) = (self.pool.clone(), self.session.clone(), self.token);
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let helper = std::thread::Builder::new().name("fs-overlay-capture-close".into()).spawn(move || {
            let runtime = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            let _ = pool.RemoveFrameArrived(token);
            let _ = session.Close();
            let _ = pool.Close();
            drop((pool, session));
            if runtime {
                unsafe { RoUninitialize() };
            }
            let _ = done.send(());
        });
        if helper.is_ok() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while matches!(wait.try_recv(), Err(TryRecvError::Empty)) {
                if Instant::now() >= deadline {
                    trace!("capture: close did not finish, leaving it behind");
                    break;
                }
                crate::win::wait_and_pump(None, 5);
            }
        }
    }
}
