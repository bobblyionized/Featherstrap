//! The screen-effect post-process chain: colour grading, bloom and a soft haze applied to
//! the composed frame (the raw capture, or the motion-blurred result) before it is
//! presented. Driven by an [`EffectProfile`]; when the profile is identity this is never
//! built or run, so a plain "Classic" look costs exactly what it did before.
//!
//! One grading pixel-shader pass does exposure, contrast, saturation, a white-balance style
//! temperature + tint, a cheap unsharp (sharpen) and its opposite (a soft haze for
//! `softness`), a vignette and animated grain. Bloom, only when `bloom > 0`, is a bright
//! pass and a two-pass separable Gaussian at quarter resolution (cheap for an Iris Xe),
//! added back in the grading pass. See `docs/overlay.md` for the measured cost.

use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::dump::trace;
use crate::profile::EffectProfile;

const SHADER: &str = r#"
Texture2D tex0 : register(t0);
Texture2D tex1 : register(t1);
SamplerState samp : register(s0);

cbuffer Grade : register(b0) {
    float2 texel;            // 1 / scene size
    float2 _pg;
    float4 wb;               // rgb = white-balance multiply, a = exposure multiply
    float4 tintGrain;        // rgb = tint push, a = grain amount
    float4 misc;             // x = contrast (1+c), y = saturation (1+s), z = vignette, w = time
    float4 sharpSoftBloom;   // x = sharpen, y = softness, z = bloom strength, w = has bloom
};
cbuffer Bright : register(b1) {
    float2 bTexel;
    float  bThreshold;
    float  _pb;
};
cbuffer Blur : register(b2) {
    float2 qTexel;           // 1 / bloom-target size
    float2 dir;              // tap offset (one texel along x or y)
};

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

float4 VS(uint id : SV_VertexID) : SV_Position {
    return float4(id == 2 ? 3.0 : -1.0, id == 1 ? 3.0 : -1.0, 0.0, 1.0);
}

float3 scene(float2 uv) { return tex0.SampleLevel(samp, uv, 0).rgb; }

float4 PSGrade(float4 pix : SV_Position) : SV_Target {
    float2 uv = pix.xy * texel;
    float3 c = scene(uv);
    // Four-neighbour average, shared by sharpen (add the difference) and softness (mix toward it).
    float3 n = (scene(uv + float2(texel.x, 0)) + scene(uv - float2(texel.x, 0))
             +  scene(uv + float2(0, texel.y)) + scene(uv - float2(0, texel.y))) * 0.25;
    c = c + (c - n) * sharpSoftBloom.x;
    c = lerp(c, n, sharpSoftBloom.y);
    // Bloom add (tex1 holds the blurred bright pass; w is 0 when there is no bloom).
    c += tex1.SampleLevel(samp, uv, 0).rgb * sharpSoftBloom.z * sharpSoftBloom.w;
    // Exposure, white balance + tint.
    c *= wb.a;
    c = c * wb.rgb + tintGrain.rgb;
    // Contrast about mid-grey, then saturation about luma.
    c = (c - 0.5) * misc.x + 0.5;
    float l = dot(max(c, 0.0), LUMA);
    c = lerp(float3(l, l, l), c, misc.y);
    // Vignette (corners to 1 - vignette), then animated grain.
    float2 d = uv - 0.5;
    c *= 1.0 - misc.z * saturate(dot(d, d) * 2.0);
    float g = frac(sin(dot(pix.xy, float2(12.9898, 78.233)) + misc.w) * 43758.5453);
    c += (g - 0.5) * tintGrain.a;
    return float4(saturate(c), 1.0);
}

float4 PSBright(float4 pix : SV_Position) : SV_Target {
    float2 uv = pix.xy * bTexel;
    float3 c = tex0.SampleLevel(samp, uv, 0).rgb;
    float l = dot(c, LUMA);
    float k = max(l - bThreshold, 0.0) / max(1.0 - bThreshold, 1e-3);
    return float4(c * k, 1.0);
}

float4 PSBlur(float4 pix : SV_Position) : SV_Target {
    float2 uv = pix.xy * qTexel;
    // Five-tap Gaussian (weights sum to ~1).
    float3 c = tex0.SampleLevel(samp, uv, 0).rgb * 0.227027;
    c += tex0.SampleLevel(samp, uv + dir, 0).rgb * 0.316216;
    c += tex0.SampleLevel(samp, uv - dir, 0).rgb * 0.316216;
    c += tex0.SampleLevel(samp, uv + dir * 2.0, 0).rgb * 0.070270;
    c += tex0.SampleLevel(samp, uv - dir * 2.0, 0).rgb * 0.070270;
    return float4(c, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct GradeParams {
    texel: [f32; 2],
    _pg: [f32; 2],
    wb: [f32; 4],
    tint_grain: [f32; 4],
    misc: [f32; 4],
    sharp_soft_bloom: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BrightParams {
    texel: [f32; 2],
    threshold: f32,
    _pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BlurParams {
    q_texel: [f32; 2],
    dir: [f32; 2],
}

/// One render target plus its views.
struct Target {
    _texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
}

/// Quarter-resolution ping-pong targets for bloom. `a` ends up holding the final blurred
/// bright pass that the grading shader adds back.
struct Bloom {
    w: u32,
    h: u32,
    a: Target,
    b: Target,
}

pub(crate) struct EffectChain {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    grade_ps: ID3D11PixelShader,
    bright_ps: ID3D11PixelShader,
    blur_ps: ID3D11PixelShader,
    grade_cb: ID3D11Buffer,
    bright_cb: ID3D11Buffer,
    blur_cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,
    bloom: Option<Bloom>,
    started: Instant,
}

impl EffectChain {
    pub(crate) fn new(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Result<Self> {
        unsafe {
            let vs_code = compile(s!("VS"), s!("vs_4_0"))?;
            let mut vs = None;
            device.CreateVertexShader(blob_bytes(&vs_code), None, Some(&mut vs))?;

            let ps = |entry| -> Result<ID3D11PixelShader> {
                let code = compile(entry, s!("ps_4_0"))?;
                let mut shader = None;
                device.CreatePixelShader(blob_bytes(&code), None, Some(&mut shader))?;
                shader.ok_or_else(|| anyhow!("pixel shader"))
            };
            let grade_ps = ps(s!("PSGrade"))?;
            let bright_ps = ps(s!("PSBright"))?;
            let blur_ps = ps(s!("PSBlur"))?;

            let cb = |bytes: u32| -> Result<ID3D11Buffer> {
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: bytes,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                };
                let mut buffer = None;
                device.CreateBuffer(&desc, None, Some(&mut buffer))?;
                buffer.ok_or_else(|| anyhow!("constant buffer"))
            };
            let grade_cb = cb(std::mem::size_of::<GradeParams>() as u32)?;
            let bright_cb = cb(16)?;
            let blur_cb = cb(16)?;

            let sampler_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut sampler = None;
            device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;

            let raster_desc = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ..Default::default() };
            let mut rasterizer = None;
            device.CreateRasterizerState(&raster_desc, Some(&mut rasterizer))?;

            Ok(Self {
                device: device.clone(),
                context: context.clone(),
                vs: vs.ok_or_else(|| anyhow!("vertex shader"))?,
                grade_ps,
                bright_ps,
                blur_ps,
                grade_cb,
                bright_cb,
                blur_cb,
                sampler: sampler.ok_or_else(|| anyhow!("sampler"))?,
                rasterizer: rasterizer.ok_or_else(|| anyhow!("rasterizer"))?,
                bloom: None,
                started: Instant::now(),
            })
        }
    }

    /// Grades `scene_srv` (the composed frame, WxH) into `target` (the swap-chain back
    /// buffer, same size), running the bloom passes first when the profile needs them.
    pub(crate) fn apply(
        &mut self,
        scene_srv: &ID3D11ShaderResourceView,
        target: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        profile: &EffectProfile,
    ) -> Result<()> {
        unsafe { self.apply_inner(scene_srv, target, width, height, profile) }
    }

    unsafe fn apply_inner(
        &mut self,
        scene_srv: &ID3D11ShaderResourceView,
        target: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        profile: &EffectProfile,
    ) -> Result<()> {
        let context = self.context.clone();
        context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.IASetInputLayout(None);
        context.VSSetShader(&self.vs, None);
        context.RSSetState(&self.rasterizer);
        context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));

        // ---- Bloom (bright pass + separable Gaussian at quarter resolution) ----
        let mut bloom_srv: Option<ID3D11ShaderResourceView> = None;
        if profile.has_bloom() {
            let (qw, qh) = ((width / 4).max(1), (height / 4).max(1));
            if self.bloom.as_ref().is_none_or(|b| b.w != qw || b.h != qh) {
                self.bloom = Some(self.make_bloom(qw, qh)?);
            }
            let bloom = self.bloom.as_ref().ok_or_else(|| anyhow!("bloom targets"))?;
            let q_texel = [1.0 / qw as f32, 1.0 / qh as f32];
            let quarter_view = D3D11_VIEWPORT { Width: qw as f32, Height: qh as f32, MaxDepth: 1.0, ..Default::default() };
            context.RSSetViewports(Some(&[quarter_view]));

            // Bright pass: scene -> a
            let bright = BrightParams { texel: q_texel, threshold: profile.bloom_threshold.clamp(0.0, 0.99), _pad: 0.0 };
            context.UpdateSubresource(&self.bright_cb, 0, None, &bright as *const _ as *const _, 0, 0);
            context.PSSetShader(&self.bright_ps, None);
            context.PSSetConstantBuffers(1, Some(&[Some(self.bright_cb.clone())]));
            self.pass(scene_srv, &bloom.a.rtv);

            // Horizontal blur: a -> b. Vertical blur: b -> a.
            context.PSSetShader(&self.blur_ps, None);
            for (src, dst, dir) in [(&bloom.a, &bloom.b, [q_texel[0], 0.0]), (&bloom.b, &bloom.a, [0.0, q_texel[1]])] {
                let blur = BlurParams { q_texel, dir };
                context.UpdateSubresource(&self.blur_cb, 0, None, &blur as *const _ as *const _, 0, 0);
                context.PSSetConstantBuffers(2, Some(&[Some(self.blur_cb.clone())]));
                self.pass(&src.srv, &dst.rtv);
            }
            bloom_srv = Some(bloom.a.srv.clone());
        }

        // ---- Grading pass: scene (+ bloom) -> back buffer ----
        let params = grade_params(profile, width, height, self.started.elapsed().as_secs_f32());
        context.UpdateSubresource(&self.grade_cb, 0, None, &params as *const _ as *const _, 0, 0);
        let full = D3D11_VIEWPORT { Width: width as f32, Height: height as f32, MaxDepth: 1.0, ..Default::default() };
        context.RSSetViewports(Some(&[full]));
        context.PSSetShader(&self.grade_ps, None);
        context.PSSetConstantBuffers(0, Some(&[Some(self.grade_cb.clone())]));
        context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
        context.PSSetShaderResources(0, Some(&[Some(scene_srv.clone()), bloom_srv]));
        context.Draw(3, 0);
        context.PSSetShaderResources(0, Some(&[None, None]));
        context.OMSetRenderTargets(None, None);
        Ok(())
    }

    /// One full-screen draw of the current pixel shader from `src` into `dst`.
    unsafe fn pass(&self, src: &ID3D11ShaderResourceView, dst: &ID3D11RenderTargetView) {
        let context = &self.context;
        context.OMSetRenderTargets(Some(&[Some(dst.clone())]), None);
        context.PSSetShaderResources(0, Some(&[Some(src.clone())]));
        context.Draw(3, 0);
        context.PSSetShaderResources(0, Some(&[None]));
        context.OMSetRenderTargets(None, None);
    }

    unsafe fn make_bloom(&self, w: u32, h: u32) -> Result<Bloom> {
        trace!("effect: bloom targets {w}x{h}");
        Ok(Bloom { w, h, a: self.make_target(w, h)?, b: self.make_target(w, h)? })
    }

    unsafe fn make_target(&self, w: u32, h: u32) -> Result<Target> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut texture, mut rtv, mut srv) = (None, None, None);
        self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.ok_or_else(|| anyhow!("effect texture"))?;
        self.device.CreateRenderTargetView(&texture, None, Some(&mut rtv))?;
        self.device.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
        Ok(Target {
            _texture: texture,
            rtv: rtv.ok_or_else(|| anyhow!("effect rtv"))?,
            srv: srv.ok_or_else(|| anyhow!("effect srv"))?,
        })
    }
}

/// Turns an [`EffectProfile`] into the grading shader's constant buffer.
fn grade_params(p: &EffectProfile, width: u32, height: u32, time: f32) -> GradeParams {
    let exposure_mul = 2f32.powf(p.exposure.clamp(-4.0, 4.0));
    let t = p.temperature.clamp(-1.0, 1.0);
    // Temperature is an amber <-> blue axis: warm lifts red and drops blue, green stays.
    let wb = [1.0 + 0.3 * t, 1.0, 1.0 - 0.3 * t];
    GradeParams {
        texel: [1.0 / width.max(1) as f32, 1.0 / height.max(1) as f32],
        _pg: [0.0, 0.0],
        wb: [wb[0], wb[1], wb[2], exposure_mul],
        tint_grain: [p.tint[0], p.tint[1], p.tint[2], p.grain.clamp(0.0, 1.0)],
        misc: [1.0 + p.contrast, (1.0 + p.saturation).max(0.0), p.vignette.clamp(0.0, 1.0), time],
        sharp_soft_bloom: [
            p.sharpen.clamp(0.0, 1.0) * 1.2,
            p.softness.clamp(0.0, 1.0),
            p.bloom.clamp(0.0, 2.0),
            if p.has_bloom() { 1.0 } else { 0.0 },
        ],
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
        return Err(anyhow!("effect shader compile failed: {e} {detail}")).context("effect");
    }
    code.ok_or_else(|| anyhow!("effect shader produced nothing"))
}

unsafe fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
}
