//! The motion blur: one full-screen pixel-shader pass per captured frame, straight into
//! the back buffer of a DirectComposition swap chain on a click-through topmost window.
//!
//! out = lerp(current, previous_out, keep), where `keep` comes from `trail.rs` (it depends
//! on the time since the previous frame, not just the setting). "previous_out" is read from the swap
//! chain itself: in a flip-sequential chain the last buffer is the frame presented last
//! time, so no history texture and no copy are needed.

use std::path::Path;

use anyhow::{anyhow, Context, Result};
use windows::core::{s, w, Interface, PCSTR};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::{HANDLE, HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_FRAME_STATISTICS, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, DXGI_USAGE_SHADER_INPUT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetLayeredWindowAttributes, SetWindowPos,
    ShowWindow, HTTRANSPARENT, HWND_TOPMOST, LWA_ALPHA, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WM_MOUSEACTIVATE, WM_NCHITTEST,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::capture::Frame;
use crate::dump::{trace, write_png};
use crate::effect::EffectChain;
use crate::profile::EffectProfile;
use crate::trail::Blend;
use crate::win::Geometry;

const SHADER: &str = r#"
Texture2D current_frame : register(t0);
Texture2D previous_out  : register(t1);
SamplerState frame_sampler : register(s0);

cbuffer Params : register(b0) {
    float4 uv_map;   // output pixel -> capture uv: uv = pixel * xy + zw
    float  keep;     // share of the previous output kept
    float  tail_cut; // extra move towards the current frame, fraction of full scale
    float2 unused;
};

float4 VS(uint id : SV_VertexID) : SV_Position {
    // One triangle that covers the screen.
    return float4(id == 2 ? 3.0 : -1.0, id == 1 ? 3.0 : -1.0, 0.0, 1.0);
}

float4 PS(float4 pixel : SV_Position) : SV_Target {
    float3 cur = current_frame.SampleLevel(frame_sampler, pixel.xy * uv_map.xy + uv_map.zw, 0).rgb;
    float3 old = previous_out.Load(int3(pixel.xy, 0)).rgb;
    // Blend light, not encoded values: square, mix, root (gamma 2.0 stands in for sRGB).
    float3 mixed = sqrt(lerp(cur * cur, old * old, keep));
    // Then go a fixed small amount further towards the current frame (at least one 8-bit
    // step). That ends a trail instead of letting it thin out into a long faint smudge,
    // keeps low-contrast detail crisp, and is what makes the 8-bit history converge at all.
    float3 rest = cur - mixed;
    return float4(mixed + sign(rest) * min(abs(rest), tail_cut), 1.0);
}
"#;

/// The D3D11 device shared by the capture and the blur pass.
pub(crate) struct Gfx {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub dxgi: IDXGIDevice,
    pub winrt: IDirect3DDevice,
}

impl Gfx {
    pub(crate) fn new() -> Result<Self> {
        unsafe {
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
            )
            .context("no Direct3D 11 device")?;
            let device = device.ok_or_else(|| anyhow!("no Direct3D 11 device"))?;
            let context = context.ok_or_else(|| anyhow!("no Direct3D 11 context"))?;
            let dxgi: IDXGIDevice = device.cast()?;
            let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            Ok(Self { device, context, dxgi, winrt })
        }
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTGetProcessSchedulingPriorityClass(process: HANDLE, class: *mut i32) -> i32;
    fn D3DKMTSetProcessSchedulingPriorityClass(process: HANDLE, class: i32) -> i32;
}

/// The GPU scheduling class of this process, raised while the blur runs and put back
/// afterwards. Realtime is granted without elevation; our GPU work is one small pass per
/// frame, so it cannot starve the game.
struct GpuClass(Option<i32>);

impl GpuClass {
    const HIGH: i32 = 4;
    const REALTIME: i32 = 5;

    unsafe fn raise() -> Self {
        // Test switch: FS_OVERLAY_GPU_CLASS=normal|high|realtime.
        let wanted = match std::env::var("FS_OVERLAY_GPU_CLASS").as_deref() {
            Ok("normal") => return Self(None),
            Ok("high") => Self::HIGH,
            _ => Self::REALTIME,
        };
        let process = GetCurrentProcess();
        let mut old = 0i32;
        if D3DKMTGetProcessSchedulingPriorityClass(process, &mut old) != 0 {
            return Self(None);
        }
        if old >= wanted {
            return Self(None);
        }
        let raised = D3DKMTSetProcessSchedulingPriorityClass(process, wanted) == 0
            || (old < Self::HIGH && D3DKMTSetProcessSchedulingPriorityClass(process, Self::HIGH) == 0);
        Self(raised.then_some(old))
    }
}

impl Drop for GpuClass {
    fn drop(&mut self) {
        if let Some(old) = self.0 {
            unsafe {
                D3DKMTSetProcessSchedulingPriorityClass(GetCurrentProcess(), old);
            }
        }
    }
}

/// Swap chain buffers. Two would do (one on screen, one being drawn), but then a Present
/// that comes before the compositor has let go of the old frame blocks until the next
/// vertical blank; a third buffer keeps the render thread from ever waiting.
const BUFFERS: u32 = 3;

/// Trace only: how long Present takes and how long after the game's own frame ours
/// reaches the screen.
#[derive(Default)]
struct Probe {
    since: Option<std::time::Instant>,
    presents: u32,
    present_ticks: i64,
    slow_presents: u32,
    /// (present count, time the captured frame was due on screen)
    pending: std::collections::VecDeque<(u32, i64)>,
    shown: u32,
    lag_ticks: i64,
    lag_max: i64,
    first_refresh: Option<(u32, u32)>,
    last_refresh: (u32, u32),
}

impl Probe {
    unsafe fn presented(&mut self, swap_chain: &IDXGISwapChain1, before: i64, frame_due: i64) {
        let took = crate::win::now_ticks() - before;
        self.presents += 1;
        self.present_ticks += took;
        if took > 40_000 {
            self.slow_presents += 1;
        }
        if let Ok(id) = swap_chain.GetLastPresentCount() {
            self.pending.push_back((id, frame_due));
            if self.pending.len() > 64 {
                self.pending.pop_front();
            }
        }
        let mut stats = DXGI_FRAME_STATISTICS::default();
        if swap_chain.GetFrameStatistics(&mut stats).is_ok() && stats.SyncQPCTime != 0 {
            // SyncQPCTime: the vertical blank at which present number PresentCount went on screen.
            while self.pending.front().is_some_and(|(id, _)| *id < stats.PresentCount) {
                self.pending.pop_front();
            }
            if self.pending.front().is_some_and(|(id, _)| *id == stats.PresentCount) {
                let (_, due) = self.pending.pop_front().unwrap_or_default();
                let lag = stats.SyncQPCTime - due;
                self.shown += 1;
                self.lag_ticks += lag;
                self.lag_max = self.lag_max.max(lag);
            }
            self.first_refresh.get_or_insert((stats.PresentCount, stats.PresentRefreshCount));
            self.last_refresh = (stats.PresentCount, stats.PresentRefreshCount);
        }
        let since = *self.since.get_or_insert_with(std::time::Instant::now);
        if since.elapsed().as_secs_f32() >= 1.0 {
            let (p0, r0) = self.first_refresh.unwrap_or_default();
            trace!(
                "present: {} calls, avg {:.2} ms, {} over 4 ms; on screen {:.1} ms after the game's frame (max {:.1}, {} matched); {} presents shown over {} refreshes",
                self.presents,
                self.present_ticks as f64 / self.presents.max(1) as f64 / 10_000.0,
                self.slow_presents,
                self.lag_ticks as f64 / self.shown.max(1) as f64 / 10_000.0,
                self.lag_max as f64 / 10_000.0,
                self.shown,
                self.last_refresh.0.wrapping_sub(p0),
                self.last_refresh.1.wrapping_sub(r0),
            );
            *self = Probe::default();
        }
    }
}

/// Where the previous output comes from.
enum History {
    /// The swap chain's own last-presented buffer (the normal, zero-copy path).
    SwapChain(ID3D11ShaderResourceView),
    /// Two textures drawn alternately and copied to the back buffer. Fallback for
    /// drivers that refuse a shader view of a swap chain buffer.
    Copy { textures: [ID3D11Texture2D; 2], targets: [ID3D11RenderTargetView; 2], views: [ID3D11ShaderResourceView; 2], next: usize },
}

struct Targets {
    back_buffer: ID3D11Texture2D,
    back_target: ID3D11RenderTargetView,
    history: History,
    width: u32,
    height: u32,
}

/// Two full-resolution textures used only when a screen effect is active: the blur (or a
/// plain resolve when blur is off) renders the composed frame into one, reading the other
/// as its history, and the effect chain grades it into the back buffer. Without an effect
/// the frame goes straight to the back buffer as before (the zero-copy `History` path).
struct Scene {
    // The render-target and shader-resource views each keep their texture alive, so the
    // textures themselves need not be held.
    targets: [ID3D11RenderTargetView; 2],
    views: [ID3D11ShaderResourceView; 2],
    /// Index to write this frame; the other index is the previous frame's output.
    next: usize,
    width: u32,
    height: u32,
}

/// Whether the last frame went through the plain blur path or the effect chain. A change
/// restarts the history, since the two paths keep it in different textures.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Fast,
    Effect,
}

pub(crate) enum Drawn {
    Ok { became_visible: bool },
    DeviceLost,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Params {
    uv_map: [f32; 4],
    keep: f32,
    tail_cut: f32,
    unused: [f32; 2],
}

pub(crate) struct BlurOverlay {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: Option<IDXGISwapChain1>,
    composition: IDCompositionDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    params_buffer: ID3D11Buffer,
    params: Option<Params>,
    point_sampler: ID3D11SamplerState,
    linear_sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,
    targets: Option<Targets>,
    /// The post-process chain, and the ping-pong textures it reads; both present only while
    /// a non-identity effect is in use.
    effect: EffectChain,
    scene: Option<Scene>,
    mode: Mode,
    /// Shader views of the capture pool's textures, by texture address.
    frame_views: Vec<(usize, ID3D11ShaderResourceView)>,
    placed: (i32, i32, i32, i32),
    rounded: Option<bool>,
    shown: bool,
    /// Frames presented since the history was last reset.
    blended: u32,
    force_copy: bool,
    _gpu_class: GpuClass,
    traced_layout: [i32; 12],
    probe: Probe,
}

impl BlurOverlay {
    pub(crate) fn new(gfx: &Gfx) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(overlay_proc),
                hInstance: instance.into(),
                lpszClassName: w!("FeatherstrapBlurOverlay"),
                ..Default::default()
            };
            RegisterClassW(&class); // fails harmlessly when already registered
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("FeatherstrapBlurOverlay"),
                w!("Featherstrap motion blur"),
                WS_POPUP,
                0,
                0,
                16,
                16,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .context("overlay window")?;

            let built = Self::build(gfx, hwnd);
            if built.is_err() {
                let _ = DestroyWindow(hwnd);
            }
            built
        }
    }

    unsafe fn build(gfx: &Gfx, hwnd: HWND) -> Result<Self> {
        let _ = SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA);

        // Our one pass must not wait behind the game's own queue when the GPU is busy.
        // Measured with a GPU-bound 55 fps window: with the default scheduling class only
        // ~36 blurred frames a second reached the screen, with the class raised all 55 did,
        // and the game itself lost nothing measurable. (Thread priority alone did not help.)
        let thread_priority = gfx.dxgi.SetGPUThreadPriority(7).or_else(|_| gfx.dxgi.SetGPUThreadPriority(2));
        let gpu_class = GpuClass::raise();
        trace!("gpu scheduling: thread priority raised {}, process class raised {}", thread_priority.is_ok(), gpu_class.0.is_some());

        let composition: IDCompositionDevice = DCompositionCreateDevice(&gfx.dxgi).context("DirectComposition")?;
        let target = composition.CreateTargetForHwnd(hwnd, true)?;
        let visual = composition.CreateVisual()?;
        target.SetRoot(&visual)?;

        let vs_code = compile(s!("VS"), s!("vs_4_0"))?;
        let ps_code = compile(s!("PS"), s!("ps_4_0"))?;
        let mut vertex_shader = None;
        let mut pixel_shader = None;
        gfx.device.CreateVertexShader(blob_bytes(&vs_code), None, Some(&mut vertex_shader))?;
        gfx.device.CreatePixelShader(blob_bytes(&ps_code), None, Some(&mut pixel_shader))?;

        let buffer_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<Params>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut params_buffer = None;
        gfx.device.CreateBuffer(&buffer_desc, None, Some(&mut params_buffer))?;

        let sampler = |filter| -> Result<ID3D11SamplerState> {
            let desc = D3D11_SAMPLER_DESC {
                Filter: filter,
                AddressU: D3D11_TEXTURE_ADDRESS_BORDER,
                AddressV: D3D11_TEXTURE_ADDRESS_BORDER,
                AddressW: D3D11_TEXTURE_ADDRESS_BORDER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut state = None;
            gfx.device.CreateSamplerState(&desc, Some(&mut state))?;
            state.ok_or_else(|| anyhow!("sampler"))
        };

        let raster_desc = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ..Default::default() };
        let mut rasterizer = None;
        gfx.device.CreateRasterizerState(&raster_desc, Some(&mut rasterizer))?;

        let effect = EffectChain::new(&gfx.device, &gfx.context)?;

        Ok(Self {
            hwnd,
            device: gfx.device.clone(),
            context: gfx.context.clone(),
            swap_chain: None,
            composition,
            _target: target,
            visual,
            vertex_shader: vertex_shader.ok_or_else(|| anyhow!("vertex shader"))?,
            pixel_shader: pixel_shader.ok_or_else(|| anyhow!("pixel shader"))?,
            params_buffer: params_buffer.ok_or_else(|| anyhow!("constant buffer"))?,
            params: None,
            point_sampler: sampler(D3D11_FILTER_MIN_MAG_MIP_POINT)?,
            linear_sampler: sampler(D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT)?,
            rasterizer: rasterizer.ok_or_else(|| anyhow!("rasterizer state"))?,
            targets: None,
            effect,
            scene: None,
            mode: Mode::Fast,
            frame_views: Vec::new(),
            placed: (0, 0, 0, 0),
            rounded: None,
            shown: false,
            blended: 0,
            force_copy: std::env::var_os("FS_OVERLAY_HISTORY_COPY").is_some(),
            _gpu_class: gpu_class,
            traced_layout: [0; 12],
            probe: Probe::default(),
        })
    }

    /// Forget the views of capture textures (the pool was rebuilt).
    pub(crate) fn forget_frames(&mut self) {
        self.frame_views.clear();
    }

    pub(crate) fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
        }
        // Whatever is in the history is stale by the time the overlay comes back.
        self.blended = 0;
    }

    /// True when the next frame drawn starts a new history (nothing to blend with yet).
    pub(crate) fn starting(&self) -> bool {
        self.blended == 0
    }

    /// Composes `frame` and presents it over the target's client area: motion blur (when
    /// `blur_on`) then the screen `effect` (when it is not identity), in that order.
    pub(crate) fn draw(&mut self, frame: &Frame, geo: &Geometry, blend: Blend, effect: &EffectProfile, blur_on: bool) -> Result<Drawn> {
        unsafe { self.draw_inner(frame, geo, blend, effect, blur_on) }
    }

    unsafe fn draw_inner(&mut self, frame: &Frame, geo: &Geometry, blend: Blend, effect: &EffectProfile, blur_on: bool) -> Result<Drawn> {
        let (width, height) = (geo.w.max(1) as u32, geo.h.max(1) as u32);
        if self.targets.as_ref().is_none_or(|t| t.width != width || t.height != height) {
            if let Err(e) = self.resize(width, height) {
                return if self.device.GetDeviceRemovedReason().is_err() { Ok(Drawn::DeviceLost) } else { Err(e) };
            }
        }
        let placed = (geo.x, geo.y, geo.w, geo.h);
        if placed != self.placed {
            let _ = SetWindowPos(self.hwnd, None, geo.x, geo.y, geo.w, geo.h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER);
            self.placed = placed;
        }
        if self.rounded != Some(geo.rounded) {
            // The capture of a window with rounded corners is black outside them. Round
            // the overlay the same way so those pixels show the real window instead.
            let preference: u32 = if geo.rounded { 2 } else { 1 }; // DWMWCP_ROUND / DWMWCP_DONOTROUND
            let no_border: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &preference as *const u32 as *const _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &no_border as *const u32 as *const _, 4);
            self.rounded = Some(geo.rounded);
        }

        // The effect path keeps its history in its own textures; switching paths starts the
        // history over so a stale picture is never blended across the change.
        let want_mode = if effect.is_identity() { Mode::Fast } else { Mode::Effect };
        if want_mode != self.mode {
            self.mode = want_mode;
            self.blended = 0;
            self.params = None;
            if want_mode == Mode::Fast {
                self.scene = None;
            }
        }

        let mut texture_desc = D3D11_TEXTURE2D_DESC::default();
        frame.texture.GetDesc(&mut texture_desc);
        let (tex_w, tex_h) = (texture_desc.Width.max(1) as f32, texture_desc.Height.max(1) as f32);
        // Normally the capture is pixel for pixel what is on screen. It is not when Windows
        // scales the window for a DPI-unaware program; then the frame is stretched to fit.
        let scale_x = frame.content.Width.max(1) as f32 / geo.frame_w.max(1) as f32;
        let scale_y = frame.content.Height.max(1) as f32 / geo.frame_h.max(1) as f32;
        let scaled = (scale_x - 1.0).abs() > 0.1 || (scale_y - 1.0).abs() > 0.1;
        let (scale_x, scale_y) = if scaled { (scale_x, scale_y) } else { (1.0, 1.0) };
        let layout = [geo.w, geo.h, geo.x, geo.y, geo.off_x, geo.off_y, geo.frame_w, geo.frame_h, frame.content.Width, frame.content.Height, tex_w as i32, tex_h as i32];
        if crate::dump::trace_on() && self.traced_layout != layout {
            self.traced_layout = layout;
            trace!(
                "layout: client {}x{} at ({},{}), offset ({},{}), frame bounds {}x{}, capture content {}x{} in texture {}x{}",
                geo.w, geo.h, geo.x, geo.y, geo.off_x, geo.off_y, geo.frame_w, geo.frame_h, frame.content.Width, frame.content.Height, tex_w, tex_h
            );
        }
        let params = Params {
            uv_map: [scale_x / tex_w, scale_y / tex_h, geo.off_x as f32 * scale_x / tex_w, geo.off_y as f32 * scale_y / tex_h],
            // With blur off (effect only) keep is 0: the pass becomes a plain resolve of the
            // captured client area into the scene texture.
            keep: if blur_on && self.blended != 0 { blend.keep } else { 0.0 },
            tail_cut: if blur_on { blend.tail_cut } else { 0.0 },
            unused: [0.0; 2],
        };
        if self.params != Some(params) {
            self.context.UpdateSubresource(&self.params_buffer, 0, None, &params as *const Params as *const _, 0, 0);
            self.params = Some(params);
        }

        let frame_view = self.frame_view(&frame.texture)?;
        let sampler = if scaled { self.linear_sampler.clone() } else { self.point_sampler.clone() };
        let viewport = D3D11_VIEWPORT { Width: width as f32, Height: height as f32, MaxDepth: 1.0, ..Default::default() };

        match self.mode {
            Mode::Fast => {
                let Some(targets) = self.targets.as_mut() else { return Err(anyhow!("no render target")) };
                let (render_target, history_view) = match &targets.history {
                    History::SwapChain(view) => (targets.back_target.clone(), view.clone()),
                    History::Copy { targets: rtvs, views, next, .. } => (rtvs[*next].clone(), views[1 - *next].clone()),
                };
                let context = &self.context;
                context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                context.IASetInputLayout(None);
                context.VSSetShader(&self.vertex_shader, None);
                context.PSSetShader(&self.pixel_shader, None);
                context.PSSetConstantBuffers(0, Some(&[Some(self.params_buffer.clone())]));
                context.PSSetSamplers(0, Some(&[Some(sampler)]));
                context.RSSetState(&self.rasterizer);
                context.RSSetViewports(Some(&[viewport]));
                context.OMSetRenderTargets(Some(&[Some(render_target)]), None);
                context.PSSetShaderResources(0, Some(&[Some(frame_view), Some(history_view)]));
                context.Draw(3, 0);
                context.PSSetShaderResources(0, Some(&[None, None]));
                context.OMSetRenderTargets(None, None);
                if let History::Copy { textures, next, .. } = &mut targets.history {
                    context.CopyResource(&targets.back_buffer, &textures[*next]);
                    *next = 1 - *next;
                }
            }
            Mode::Effect => {
                self.ensure_scene(width, height)?;
                let (prev, scene_rtv, hist_view, scene_view) = {
                    let scene = self.scene.as_ref().ok_or_else(|| anyhow!("no scene target"))?;
                    let cur = scene.next;
                    let prev = 1 - cur;
                    (prev, scene.targets[cur].clone(), scene.views[prev].clone(), scene.views[cur].clone())
                };
                let back_target = self.targets.as_ref().ok_or_else(|| anyhow!("no render target"))?.back_target.clone();
                // Blur (or plain resolve) the captured client area into this frame's scene
                // texture, reading the previous scene as history.
                let history = (self.blended != 0).then_some(hist_view);
                let context = &self.context;
                context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                context.IASetInputLayout(None);
                context.VSSetShader(&self.vertex_shader, None);
                context.PSSetShader(&self.pixel_shader, None);
                context.PSSetConstantBuffers(0, Some(&[Some(self.params_buffer.clone())]));
                context.PSSetSamplers(0, Some(&[Some(sampler)]));
                context.RSSetState(&self.rasterizer);
                context.RSSetViewports(Some(&[viewport]));
                context.OMSetRenderTargets(Some(&[Some(scene_rtv)]), None);
                context.PSSetShaderResources(0, Some(&[Some(frame_view), history]));
                context.Draw(3, 0);
                context.PSSetShaderResources(0, Some(&[None, None]));
                context.OMSetRenderTargets(None, None);
                // Grade the scene into the back buffer.
                self.effect.apply(&scene_view, &back_target, width, height, effect)?;
                if let Some(scene) = self.scene.as_mut() {
                    scene.next = prev;
                }
            }
        }

        if let Some(path) = crate::dump::frame_due() {
            if self.blended > 0 {
                if let Err(e) = self.save_back_buffer(&path) {
                    trace!("dump failed: {e:#}");
                }
            } else {
                // The frame right after a reset has no trails; try again on the next one.
                crate::dump::request(path, std::time::Duration::ZERO);
            }
        }

        // Interval 0: never wait for a vertical blank here. The compositor shows the newest
        // frame at its next pass and cannot tear; waiting would only add delay.
        let Some(swap_chain) = self.swap_chain.as_ref() else { return Err(anyhow!("no swap chain")) };
        let before = crate::dump::trace_on().then(crate::win::now_ticks);
        if swap_chain.Present(0, DXGI_PRESENT(0)).is_err() {
            return Ok(Drawn::DeviceLost);
        }
        if let Some(before) = before {
            self.probe.presented(swap_chain, before, frame.time);
        }
        self.blended = self.blended.saturating_add(1);

        // Show only once a real frame is on its way to the screen, and never activate.
        let mut became_visible = false;
        if !self.shown && self.blended >= 2 {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            self.shown = true;
            became_visible = true;
        }
        Ok(Drawn::Ok { became_visible })
    }

    unsafe fn frame_view(&mut self, texture: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
        let key = texture.as_raw() as usize;
        if let Some((_, view)) = self.frame_views.iter().find(|(k, _)| *k == key) {
            return Ok(view.clone());
        }
        let mut view = None;
        self.device.CreateShaderResourceView(texture, None, Some(&mut view)).context("view of the captured frame")?;
        let view = view.ok_or_else(|| anyhow!("view of the captured frame"))?;
        if self.frame_views.len() >= 6 {
            self.frame_views.remove(0);
        }
        self.frame_views.push((key, view.clone()));
        Ok(view)
    }

    /// Makes sure the effect-mode scene ping-pong exists at this size. Rebuilding it leaves
    /// no valid history, so the blend restarts.
    unsafe fn ensure_scene(&mut self, width: u32, height: u32) -> Result<()> {
        if self.scene.as_ref().is_some_and(|s| s.width == width && s.height == height) {
            return Ok(());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let make = || -> Result<(ID3D11Texture2D, ID3D11RenderTargetView, ID3D11ShaderResourceView)> {
            let (mut texture, mut target, mut view) = (None, None, None);
            self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.ok_or_else(|| anyhow!("scene texture"))?;
            self.device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
            self.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            Ok((texture, target.ok_or_else(|| anyhow!("scene target"))?, view.ok_or_else(|| anyhow!("scene view"))?))
        };
        let (a, b) = (make()?, make()?);
        trace!("effect: scene {width}x{height}");
        self.scene = Some(Scene { targets: [a.1, b.1], views: [a.2, b.2], next: 0, width, height });
        self.blended = 0;
        Ok(())
    }

    unsafe fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.targets = None;
        self.blended = 0;
        self.context.OMSetRenderTargets(None, None);
        self.context.Flush();

        let buffer_usage = DXGI_USAGE_RENDER_TARGET_OUTPUT | DXGI_USAGE_SHADER_INPUT;
        if let Some(swap_chain) = self.swap_chain.as_ref() {
            swap_chain.ResizeBuffers(BUFFERS, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)).context("resize swap chain")?;
        } else {
            let dxgi: IDXGIDevice = self.device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: buffer_usage,
                BufferCount: BUFFERS,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap_chain = factory.CreateSwapChainForComposition(&self.device, &desc, None).context("swap chain")?;
            self.visual.SetContent(&swap_chain)?;
            self.composition.Commit()?;
            self.swap_chain = Some(swap_chain);
        }
        let Some(swap_chain) = self.swap_chain.as_ref() else { return Err(anyhow!("no swap chain")) };

        let back_buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
        let mut back_target = None;
        self.device.CreateRenderTargetView(&back_buffer, None, Some(&mut back_target))?;
        let back_target = back_target.ok_or_else(|| anyhow!("render target"))?;

        // The last buffer is read-only and always names the frame presented last
        // (each Present renames buffer 0 to the last index and moves the others down).
        let mut previous_view = None;
        if !self.force_copy {
            if let Ok(previous) = swap_chain.GetBuffer::<ID3D11Texture2D>(BUFFERS - 1) {
                let _ = self.device.CreateShaderResourceView(&previous, None, Some(&mut previous_view));
            }
        }
        let history = match previous_view {
            Some(view) => History::SwapChain(view),
            None => {
                trace!("history: separate textures and a copy");
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    ..Default::default()
                };
                let make = || -> Result<(ID3D11Texture2D, ID3D11RenderTargetView, ID3D11ShaderResourceView)> {
                    let (mut texture, mut target, mut view) = (None, None, None);
                    self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
                    let texture = texture.ok_or_else(|| anyhow!("history texture"))?;
                    self.device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
                    self.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
                    Ok((texture, target.ok_or_else(|| anyhow!("history target"))?, view.ok_or_else(|| anyhow!("history view"))?))
                };
                let (a, b) = (make()?, make()?);
                History::Copy { textures: [a.0, b.0], targets: [a.1, b.1], views: [a.2, b.2], next: 0 }
            }
        };
        trace!("overlay: {width}x{height}, zero-copy history {}", matches!(history, History::SwapChain(_)));
        self.targets = Some(Targets { back_buffer, back_target, history, width, height });
        Ok(())
    }

    /// Debug: writes the frame about to be presented to a PNG.
    unsafe fn save_back_buffer(&self, path: &Path) -> Result<()> {
        let Some(targets) = self.targets.as_ref() else { return Err(anyhow!("no render target")) };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: targets.width,
            Height: targets.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut staging = None;
        self.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.ok_or_else(|| anyhow!("staging texture"))?;
        self.context.CopyResource(&staging, &targets.back_buffer);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let (w, h) = (targets.width as usize, targets.height as usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            let row = std::slice::from_raw_parts((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), w * 4);
            for px in row.as_chunks::<4>().0 {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
        self.context.Unmap(&staging, 0);
        write_png(path, targets.width, targets.height, 3, &rgb)?;
        trace!("dump: wrote {}", path.display());
        Ok(())
    }
}

impl Drop for BlurOverlay {
    fn drop(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            self.context.ClearState();
            self.targets = None;
            let _ = self.visual.SetContent(None);
            let _ = self.composition.Commit();
            self.swap_chain = None;
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    let mut errors = None;
    let result = D3DCompile(
        SHADER.as_ptr() as *const _,
        SHADER.len(),
        PCSTR::null(),
        None,
        None,
        entry,
        target,
        D3DCOMPILE_OPTIMIZATION_LEVEL3,
        0,
        &mut code,
        Some(&mut errors),
    );
    if let Err(e) = result {
        let detail = errors.as_ref().map(|b| String::from_utf8_lossy(blob_bytes(b)).into_owned()).unwrap_or_default();
        return Err(anyhow!("shader compile failed: {e} {detail}"));
    }
    code.ok_or_else(|| anyhow!("shader compile produced nothing"))
}

unsafe fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
}
