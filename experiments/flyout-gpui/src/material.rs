//! The card's acrylic, copied from experiment 4 (flyout-exp4), where the values
//! were fitted to Quick Settings.
use std::cell::RefCell;

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::*;
use windows::UI::Color;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::{CLSID_D2D1Blend, CLSID_D2D1Flood};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows::core::*;
use windows_core::implement;

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect { id: GUID, props: Vec<IPropertyValue>, sources: Vec<IGraphicsEffectSource>, name: RefCell<HSTRING> }

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> { Ok(self.name.borrow().clone()) }
    fn SetName(&self, n: &HSTRING) -> Result<()> { *self.name.borrow_mut() = n.clone(); Ok(()) }
}
impl IGraphicsEffectSource_Impl for Effect_Impl {}
impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> { Ok(self.id) }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> { Err(E_INVALIDARG.into()) }
    fn GetPropertyCount(&self) -> Result<u32> { Ok(self.props.len() as u32) }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> { self.props.get(i as usize).cloned().ok_or_else(|| E_BOUNDS.into()) }
    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> { self.sources.get(i as usize).cloned().ok_or_else(|| E_BOUNDS.into()) }
    fn GetSourceCount(&self) -> Result<u32> { Ok(self.sources.len() as u32) }
}

fn effect(id: GUID, props: Vec<IPropertyValue>, sources: Vec<IGraphicsEffectSource>) -> IGraphicsEffect {
    Effect { id, props, sources, name: RefCell::new(HSTRING::new()) }.into()
}
// Flood (ColorSource): property 0 is the colour as four floats, not premultiplied
fn flood(c: Color) -> Result<IGraphicsEffect> {
    let v = [c.R as f32 / 255.0, c.G as f32 / 255.0, c.B as f32 / 255.0, c.A as f32 / 255.0];
    Ok(effect(CLSID_D2D1Flood, vec![PropertyValue::CreateSingleArray(&v)?.cast()?], vec![]))
}
// Blend. Tested: in composition, the Color mode takes hue and saturation from
// source 0 and brightness from source 1 (the reverse of the order first assumed).
const BLEND_COLOR: u32 = 22;
fn blend(mode: u32, source0: &IGraphicsEffectSource, source1: &IGraphicsEffectSource) -> Result<IGraphicsEffect> {
    Ok(effect(CLSID_D2D1Blend, vec![PropertyValue::CreateUInt32(mode)?.cast()?], vec![source0.clone(), source1.clone()]))
}

// Border (tiling): properties 0 and 1 are the edge modes for x and y; 1 = wrap
const BORDER_WRAP: u32 = 1;

// The grain: a 256x256 tile of grey pixels (a bell curve around mid-grey, 128 +/- 32),
// drawn once into a composition drawing surface and repeated with a wrapping Border
// effect. See tint_brush for how it is applied.
fn noise_tile(compositor: &Compositor) -> Result<CompositionSurfaceBrush> {
    use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorInterop};
    const N: u32 = 256;
    unsafe {
        let mut dev = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
        let dxgi: IDXGIDevice = dev.unwrap().cast()?;
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let d2d = factory.CreateDevice(&dxgi)?;
        let gdev = compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
        let surface = gdev.CreateDrawingSurface(windows::Foundation::Size { Width: N as f32, Height: N as f32 },
            DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
        // xorshift with a fixed seed (every run draws the same texture), Box-Muller for the bell curve
        let mut x: u32 = 0x9E37_79B9;
        let mut uniform = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; (x as f32 + 1.0) / (u32::MAX as f32 + 2.0) };
        let mut px = vec![0u8; (N * N * 4) as usize];
        for p in px.chunks_exact_mut(4) {
            let (u1, u2) = (uniform(), uniform());
            let g = (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos();
            let v = (128.0 + 32.0 * g).round().clamp(0.0, 255.0) as u8;
            p.copy_from_slice(&[v, v, v, 255]);
        }
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut off = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut off)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: core::mem::ManuallyDrop::new(None),
        };
        let bmp = dc.CreateBitmap(D2D_SIZE_U { width: N, height: N }, Some(px.as_ptr() as _), N * 4, &props)?;
        dc.SetDpi(96.0, 96.0);
        let dest = D2D_RECT_F { left: off.x as f32, top: off.y as f32, right: off.x as f32 + N as f32, bottom: off.y as f32 + N as f32 };
        dc.DrawBitmap(&bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
        interop.EndDraw()?;
        let tile = compositor.CreateSurfaceBrushWithSurface(&surface)?;
        tile.SetStretch(CompositionStretch::None)?;
        tile.SetHorizontalAlignmentRatio(0.0)?;
        tile.SetVerticalAlignmentRatio(0.0)?;
        Ok(tile)
    }
}

// The acrylic material on top of the host backdrop: keep the backdrop's colour, take
// brightness from the luminosity colour (Color blend). The tint goes on top.
pub fn acrylic_brush(compositor: &Compositor, lum: Color) -> Result<CompositionBrush> {
    let backdrop: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))?.cast()?;
    let graph = blend(BLEND_COLOR, &backdrop, &flood(lum)?.cast()?)?;
    let brush = compositor.CreateEffectFactory(&graph)?.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("backdrop"), &compositor.CreateHostBackdropBrush()?)?;
    Ok(brush.cast()?)
}

// The tint layer carries the grain: an opaque tint colour with the noise added,
//   out = tint + k * (noise - mean)
// shown through the layer's opacity. The tint colour is far from 0 and 255, so the
// grain is never cut off, and being part of a grey layer it does not shift colours.
// (Tested and rejected: adding the grain to the material under the tint, where
// saturated colours have channels near 0 and lose the darker half of the grain; and a
// separate layer reading the card through a backdrop brush, which renders the host
// backdrop black.)
pub fn tint_brush(compositor: &Compositor, tint: Color, grain_k: f32, grain_mean: f32) -> Result<CompositionBrush> {
    let opaque = Color { A: 255, ..tint };
    if grain_k <= 0.0 { return Ok(compositor.CreateColorBrushWithColor(opaque)?.cast()?); }
    let noise: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&HSTRING::from("noise"))?.cast()?;
    let wrap = effect(windows::Win32::Graphics::Direct2D::CLSID_D2D1Border,
        vec![PropertyValue::CreateUInt32(BORDER_WRAP)?.cast()?, PropertyValue::CreateUInt32(BORDER_WRAP)?.cast()?], vec![noise]);
    // ArithmeticComposite: out = C1*A*B + C2*A + C3*B + C4, with A = source 0, B = source 1
    let coeffs = [0.0f32, 1.0, grain_k, -grain_k * grain_mean];
    let graph = effect(windows::Win32::Graphics::Direct2D::CLSID_D2D1ArithmeticComposite,
        vec![PropertyValue::CreateSingleArray(&coeffs)?.cast()?, PropertyValue::CreateBoolean(true)?.cast()?],
        vec![flood(opaque)?.cast()?, wrap.cast()?]);
    let brush = compositor.CreateEffectFactory(&graph)?.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("noise"), &noise_tile(compositor)?)?;
    Ok(brush.cast()?)
}

