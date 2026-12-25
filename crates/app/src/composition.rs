//! A drawing surface of the XAML compositor. A `SwapChainPanel` or a swap chain visual would be
//! simpler, but WinUI 3 cuts a hole down to the window's background for those, which hides the
//! blurred cover behind the lyrics.
#[allow(
    dead_code,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals,
    clippy::all
)]
mod bindings;

use std::ffi::c_void;

use bindings::*;
use windows_core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, Result};
use windows_numerics::Vector2;

/// `ICompositorInterop` of `Microsoft.UI.Composition.Interop.h`.
#[repr(transparent)]
#[derive(Clone)]
struct CompositorInterop(IUnknown);

#[repr(C)]
struct CompositorInteropVtbl {
    base: IUnknown_Vtbl,
    create_graphics_device:
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT,
}

// SAFETY: a single interface pointer with the vtable and id from the header.
unsafe impl Interface for CompositorInterop {
    type Vtable = CompositorInteropVtbl;
    const IID: GUID = GUID::from_u128(0xfab19398_6d19_4d8a_b752_8f096c396069);
}

/// `ICompositionDrawingSurfaceInterop`, up to the last method used.
#[repr(transparent)]
#[derive(Clone)]
struct SurfaceInterop(IUnknown);

#[repr(C)]
struct SurfaceInteropVtbl {
    base: IUnknown_Vtbl,
    begin_draw: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        *const GUID,
        *mut *mut c_void,
        *mut [i32; 2],
    ) -> HRESULT,
    end_draw: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    resize: unsafe extern "system" fn(*mut c_void, [i32; 2]) -> HRESULT,
}

// SAFETY: a single interface pointer with the vtable and id from the header.
unsafe impl Interface for SurfaceInterop {
    type Vtable = SurfaceInteropVtbl;
    const IID: GUID = GUID::from_u128(0x2d6355c2_ad57_4eae_92e4_4c3eff65d578);
}

pub struct Layer {
    visual: SpriteVisual,
    surface: SurfaceInterop,
}

impl Layer {
    /// `device` is the Direct2D device that will draw, `pixels` the size of the surface.
    pub fn new(compositor: &IUnknown, device: *mut c_void, pixels: (u32, u32)) -> Result<Self> {
        let interop: CompositorInterop = compositor.cast()?;
        let compositor: Compositor = compositor.cast()?;
        let mut graphics = std::ptr::null_mut();
        // SAFETY: the method takes a rendering device and returns an owned graphics device.
        let graphics = unsafe {
            (interop.vtable().create_graphics_device)(interop.as_raw(), device, &mut graphics)
                .ok()?;
            CompositionGraphicsDevice::from_raw(graphics)
        };
        let surface = graphics.CreateDrawingSurface(
            Size {
                width: pixels.0 as f32,
                height: pixels.1 as f32,
            },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let brush = compositor.CreateSurfaceBrush()?;
        brush.SetSurface(&surface.cast::<ICompositionSurface>()?)?;
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetBrush(&brush)?;
        Ok(Self {
            visual,
            surface: surface.cast()?,
        })
    }

    pub fn resize_surface(&self, pixels: (u32, u32)) -> Result<()> {
        let size = [pixels.0 as i32, pixels.1 as i32];
        // SAFETY: a `SIZE` passed by value.
        unsafe { (self.surface.vtable().resize)(self.surface.as_raw(), size).ok() }
    }

    /// The size on screen, in XAML units.
    pub fn resize(&self, width: f64, height: f64) {
        _ = self.visual.cast::<IVisual>().and_then(|visual| {
            visual.SetSize(Vector2 {
                X: width as f32,
                Y: height as f32,
            })
        });
    }

    /// Starts drawing the part `[left, top, right, bottom]` of the surface, in pixels; the
    /// rest keeps what it shows. Returns an owned drawing context with the interface
    /// `context`, and where in its target the part begins.
    pub fn begin(&self, context: &GUID, part: [i32; 4]) -> Result<(*mut c_void, [i32; 2])> {
        let mut object = std::ptr::null_mut();
        let mut offset = [0; 2];
        // SAFETY: the part is a `RECT` inside the surface; both results are written on success.
        unsafe {
            (self.surface.vtable().begin_draw)(
                self.surface.as_raw(),
                (&raw const part).cast(),
                context,
                &mut object,
                &mut offset,
            )
            .ok()?;
        }
        Ok((object, offset))
    }

    pub fn end(&self) -> Result<()> {
        // SAFETY: follows a successful `begin`.
        unsafe { (self.surface.vtable().end_draw)(self.surface.as_raw()).ok() }
    }

    /// What `request_set_child_visual` takes.
    pub fn visual(&self) -> Option<IUnknown> {
        self.visual.cast().ok()
    }
}
