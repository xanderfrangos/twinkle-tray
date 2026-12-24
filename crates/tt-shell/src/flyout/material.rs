//! The card's material (plan section 7.3, "Material"): the Acrylic recipe
//! fitted to Quick Settings in experiment 4 (`experiments/flyout-exp4`),
//! Mica from the blurred wallpaper, or a solid colour.
//!
//! Each material is two layers: a base, then a colour layer on top shown at
//! the layer's opacity. Keep the fitted values here, in one place: a
//! Windows update may change Quick Settings.

use std::cell::RefCell;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource};
use windows::UI::Color;
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, CompositionStretch,
    CompositionSurfaceBrush, Compositor,
};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG, HMODULE, POINT};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1ArithmeticComposite, CLSID_D2D1Blend, CLSID_D2D1Border, CLSID_D2D1Flood,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::core::{GUID, HSTRING, IInspectable, Interface, PCWSTR, Result};
use windows_core::implement;

/// What the card is filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Material {
    /// The host backdrop (what is behind the window, blurred), recoloured
    /// as Quick Settings does. The default.
    #[default]
    Acrylic,
    /// The blurred desktop wallpaper.
    Mica,
    /// One opaque colour: for when transparency effects, energy saver or
    /// high contrast say so, and on Windows 10.
    Solid,
}

/// One colour layer.
pub(crate) struct Layers {
    pub base: CompositionBrush,
    /// Drawn over the base at the given opacity.
    pub top: Option<(CompositionBrush, f32)>,
}

const fn grey(a: u8, v: u8) -> Color {
    Color {
        A: a,
        R: v,
        G: v,
        B: v,
    }
}

/// Acrylic, fitted in experiment 4: the Color blend's flood (its alpha sets
/// how much of the backdrop's brightness is kept), the colour layer's
/// opacity, and the grain's strength.
const ACRYLIC_DARK: (Color, f32, f32) = (grey(222, 0x2A), 0.60, 0.040);
const ACRYLIC_LIGHT: (Color, f32, f32) = (grey(225, 0xF1), 0.45, 0.111);
/// Mica: the colour and tint opacity of the system's Mica (`MicaController`
/// defaults), over the blurred wallpaper. No grain.
const MICA_DARK: (Color, f32) = (grey(255, 0x20), 0.80);
const MICA_LIGHT: (Color, f32) = (grey(255, 0xF3), 0.50);
/// Solid: the flyout fallback colours.
const SOLID_DARK: Color = grey(255, 0x2C);
const SOLID_LIGHT: Color = grey(255, 0xF9);
/// The grain's mean, subtracted so it neither brightens nor darkens.
const GRAIN_MEAN: f32 = 0.5;

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id: GUID,
    properties: Vec<IPropertyValue>,
    sources: Vec<IGraphicsEffectSource>,
    name: RefCell<HSTRING>,
}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl windows::Graphics::Effects::IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(
        &self,
        _: &PCWSTR,
        _: *mut u32,
        _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.properties.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        self.properties
            .get(index as usize)
            .cloned()
            .ok_or_else(|| E_BOUNDS.into())
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources
            .get(index as usize)
            .cloned()
            .ok_or_else(|| E_BOUNDS.into())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}

fn effect(
    id: GUID,
    properties: Vec<IPropertyValue>,
    sources: Vec<IGraphicsEffectSource>,
) -> IGraphicsEffect {
    Effect {
        id,
        properties,
        sources,
        name: RefCell::new(HSTRING::new()),
    }
    .into()
}

fn value(v: Result<IInspectable>) -> Result<IPropertyValue> {
    v?.cast()
}

/// Flood: property 0 is the colour as four floats, not premultiplied.
fn flood(c: Color) -> Result<IGraphicsEffect> {
    let v = [
        f32::from(c.R) / 255.0,
        f32::from(c.G) / 255.0,
        f32::from(c.B) / 255.0,
        f32::from(c.A) / 255.0,
    ];
    Ok(effect(
        CLSID_D2D1Flood,
        vec![value(PropertyValue::CreateSingleArray(&v))?],
        vec![],
    ))
}

/// Blend in Color mode. Tested: in composition it takes hue and saturation
/// from source 0 and brightness from source 1.
const BLEND_COLOR: u32 = 22;
/// Border: edge modes for x and y; 1 is wrap.
const BORDER_WRAP: u32 = 1;

fn colour_blend(backdrop: &IGraphicsEffectSource, luminosity: Color) -> Result<IGraphicsEffect> {
    Ok(effect(
        CLSID_D2D1Blend,
        vec![value(PropertyValue::CreateUInt32(BLEND_COLOR))?],
        vec![backdrop.clone(), flood(luminosity)?.cast()?],
    ))
}

thread_local! {
    /// The grain's tile, drawn once per compositor.
    static NOISE: RefCell<Option<(Compositor, CompositionSurfaceBrush)>> = const { RefCell::new(None) };
}

/// The grain: a 256x256 tile of grey pixels in a bell curve around
/// mid-grey (128 ± 32), drawn once into a composition drawing surface.
fn noise_tile(compositor: &Compositor) -> Result<CompositionSurfaceBrush> {
    if let Some(tile) = NOISE.with_borrow(|n| {
        n.as_ref()
            .filter(|(c, _)| c == compositor)
            .map(|(_, t)| t.clone())
    }) {
        return Ok(tile);
    }
    use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
        D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1CreateFactory, ID2D1DeviceContext,
        ID2D1Factory1,
    };
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::System::WinRT::Composition::{
        ICompositionDrawingSurfaceInterop, ICompositorInterop,
    };
    const N: u32 = 256;

    // xorshift with a fixed seed (the same texture every run), Box-Muller
    // for the bell curve
    let mut x: u32 = 0x9E37_79B9;
    let mut uniform = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x as f32 + 1.0) / (u32::MAX as f32 + 2.0)
    };
    let mut pixels = vec![0u8; (N * N * 4) as usize];
    for p in pixels.as_chunks_mut::<4>().0 {
        let (u1, u2) = (uniform(), uniform());
        let g = (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos();
        let v = (128.0 + 32.0 * g).round().clamp(0.0, 255.0) as u8;
        p.copy_from_slice(&[v, v, v, 255]);
    }

    // SAFETY: plain Direct3D and Direct2D calls with valid arguments; the
    // pixel buffer outlives CreateBitmap, which copies it.
    let tile = unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let dxgi: IDXGIDevice = device
            .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?
            .cast()?;
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let d2d = factory.CreateDevice(&dxgi)?;
        let graphics = compositor
            .cast::<ICompositorInterop>()?
            .CreateGraphicsDevice(&d2d)?;
        let surface = graphics.CreateDrawingSurface(
            windows::Foundation::Size {
                Width: N as f32,
                Height: N as f32,
            },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut offset = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: core::mem::ManuallyDrop::new(None),
        };
        let bitmap = dc.CreateBitmap(
            D2D_SIZE_U {
                width: N,
                height: N,
            },
            Some(pixels.as_ptr().cast()),
            N * 4,
            &properties,
        )?;
        dc.SetDpi(96.0, 96.0);
        let dest = D2D_RECT_F {
            left: offset.x as f32,
            top: offset.y as f32,
            right: offset.x as f32 + N as f32,
            bottom: offset.y as f32 + N as f32,
        };
        dc.DrawBitmap(
            &bitmap,
            Some(&dest),
            1.0,
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            None,
            None,
        );
        interop.EndDraw()?;
        let tile = compositor.CreateSurfaceBrushWithSurface(&surface)?;
        tile.SetStretch(CompositionStretch::None)?;
        tile.SetHorizontalAlignmentRatio(0.0)?;
        tile.SetVerticalAlignmentRatio(0.0)?;
        tile
    };
    NOISE.set(Some((compositor.clone(), tile.clone())));
    Ok(tile)
}

/// The colour layer with the grain: the opaque colour plus
/// `k × (noise − mean)`, shown through the layer's opacity. On this layer
/// the grain is the same on every colour and does not move the average.
fn grained(compositor: &Compositor, colour: Color, k: f32) -> Result<CompositionBrush> {
    let opaque = Color { A: 255, ..colour };
    let noise: IGraphicsEffectSource =
        CompositionEffectSourceParameter::Create(&HSTRING::from("noise"))?.cast()?;
    let wrap = effect(
        CLSID_D2D1Border,
        vec![
            value(PropertyValue::CreateUInt32(BORDER_WRAP))?,
            value(PropertyValue::CreateUInt32(BORDER_WRAP))?,
        ],
        vec![noise],
    );
    // ArithmeticComposite: C1·A·B + C2·A + C3·B + C4, A = source 0
    let coefficients = [0.0f32, 1.0, k, -k * GRAIN_MEAN];
    let graph = effect(
        CLSID_D2D1ArithmeticComposite,
        vec![
            value(PropertyValue::CreateSingleArray(&coefficients))?,
            value(PropertyValue::CreateBoolean(true))?,
        ],
        vec![flood(opaque)?.cast()?, wrap.cast()?],
    );
    let brush = compositor.CreateEffectFactory(&graph)?.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("noise"), &noise_tile(compositor)?)?;
    brush.cast()
}

fn colour(compositor: &Compositor, c: Color) -> Result<CompositionBrush> {
    compositor.CreateColorBrushWithColor(c)?.cast()
}

fn solid(compositor: &Compositor, dark: bool) -> Result<Layers> {
    Ok(Layers {
        base: colour(compositor, if dark { SOLID_DARK } else { SOLID_LIGHT })?,
        top: None,
    })
}

fn acrylic(compositor: &Compositor, dark: bool) -> Result<Layers> {
    let (luminosity, opacity, grain) = if dark { ACRYLIC_DARK } else { ACRYLIC_LIGHT };
    let backdrop: IGraphicsEffectSource =
        CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))?.cast()?;
    let base = compositor
        .CreateEffectFactory(&colour_blend(&backdrop, luminosity)?)?
        .CreateBrush()?;
    base.SetSourceParameter(
        &HSTRING::from("backdrop"),
        &compositor.CreateHostBackdropBrush()?,
    )?;
    Ok(Layers {
        base: base.cast()?,
        top: Some((grained(compositor, luminosity, grain)?, opacity)),
    })
}

fn mica(compositor: &Compositor, dark: bool) -> Result<Layers> {
    let (tint, opacity) = if dark { MICA_DARK } else { MICA_LIGHT };
    let wallpaper = compositor.TryCreateBlurredWallpaperBackdropBrush()?;
    let backdrop: IGraphicsEffectSource =
        CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))?.cast()?;
    let base = compositor
        .CreateEffectFactory(&colour_blend(&backdrop, tint)?)?
        .CreateBrush()?;
    base.SetSourceParameter(&HSTRING::from("backdrop"), &wallpaper)?;
    Ok(Layers {
        base: base.cast()?,
        top: Some((colour(compositor, tint)?, opacity)),
    })
}

/// The layers for a material. Acrylic and Mica need Windows 11 (the host
/// backdrop of a Win32 window and the blurred wallpaper are not there on
/// Windows 10); without it, or when building them fails, the card is solid.
pub(crate) fn layers(
    compositor: &Compositor,
    material: Material,
    dark: bool,
    windows11: bool,
) -> Result<Layers> {
    let built = match material {
        Material::Acrylic if windows11 => acrylic(compositor, dark),
        Material::Mica if windows11 => mica(compositor, dark),
        _ => return solid(compositor, dark),
    };
    built.or_else(|e| {
        log::warn!(
            "tt-shell: the flyout's {material:?} material failed ({e}); using a solid colour"
        );
        solid(compositor, dark)
    })
}
