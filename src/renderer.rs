use super::{monitor_frame_seconds, storage::Theme, window_hwnd, window_theme, Shell};
use std::{error::Error, sync::Arc, time::{Duration, Instant}};
use windows::{core::Interface, Win32::Graphics::{
    Direct3D::{ D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
    Direct3D11::*, Dxgi::{Common::*, *},
}};
use winit::{dpi::PhysicalSize, window::Window};

pub(super) struct Renderer {
    device: ID3D11Device,
    immediate: ID3D11DeviceContext,
    chain: IDXGISwapChain,
    target: Option<ID3D11RenderTargetView>,
    pub(super) config: PhysicalSize<u32>,
    painter: egui_directx11::Renderer,
    pub(super) context: egui::Context,
    pub(super) input: egui_winit::State,
    predicted_dt: f32,
    settle_until: Option<Instant>,
}

impl Renderer {
    pub(super) fn new(window: Arc<Window>, theme: Theme) -> Result<Self, Box<dyn Error>> {
        let mut device = None;
        let mut immediate = None;
        let mut create = |driver| unsafe {
            D3D11CreateDevice(None, driver, None, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
                Some(&[D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION,
                Some(&mut device), None, Some(&mut immediate))
        };
        create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
        Self::for_window(window, theme, device.ok_or("Missing D3D11 device")?,
            immediate.ok_or("Missing D3D11 context")?, true)
    }

    pub(super) fn for_popup(&self, window: Arc<Window>, theme: Theme) -> Result<Self, Box<dyn Error>> {
        Self::for_window(window, theme, self.device.clone(), self.immediate.clone(), false)
    }

    fn for_window(window: Arc<Window>, theme: Theme, device: ID3D11Device,
        immediate: ID3D11DeviceContext, flip: bool) -> Result<Self, Box<dyn Error>> {
        let hwnd = window_hwnd(&window).ok_or("Missing window handle")?;
        let config = window.inner_size();
        let factory: IDXGIFactory = unsafe { device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()? };
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC { Width: config.width.max(1), Height: config.height.max(1),
                Format: DXGI_FORMAT_R8G8B8A8_UNORM, ..Default::default() },
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: if flip { 2 } else { 1 }, OutputWindow: hwnd,
            Windowed: true.into(), SwapEffect: if flip { DXGI_SWAP_EFFECT_FLIP_DISCARD } else { DXGI_SWAP_EFFECT_DISCARD }, Flags: 0,
        };
        let mut chain = None;
        unsafe {
            factory.CreateSwapChain(&device, &desc, &mut chain).ok()?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
        }
        let painter = egui_directx11::Renderer::new(&device)?;
        let context = egui::Context::default();
        Shell::install_style(&context, theme);
        let input = egui_winit::State::new(context.clone(), egui::ViewportId::ROOT,
            window.as_ref(), Some(window.scale_factor() as f32), Some(window_theme(theme)), Some(16384));
        Ok(Self { device, immediate, chain: chain.ok_or("Missing DXGI swap chain")?,
            config, target: None, context, input, painter, predicted_dt: monitor_frame_seconds(&window),
            settle_until: None })
    }

    pub(super) fn update_refresh_rate(&mut self, window: &Window) {
        self.predicted_dt = monitor_frame_seconds(window);
    }

    fn prepare(&mut self, size: PhysicalSize<u32>) -> windows::core::Result<()> {
        unsafe {
            if self.config != size {
                self.immediate.OMSetRenderTargets(None, None);
                self.target = None;
                self.chain.ResizeBuffers(0, size.width, size.height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                self.config = size;
                self.settle_until = Some(Instant::now() + Duration::from_millis(450));
            }
            if self.target.is_none() {
                let buffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
                let desc = D3D11_RENDER_TARGET_VIEW_DESC { Format: DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
                self.device.CreateRenderTargetView(&buffer, Some(&desc), Some(&mut self.target))?;
            }
        }
        Ok(())
    }

    pub(super) fn draw(&mut self, window: &Window, build: impl FnMut(&egui::Context)) -> Option<Instant> {
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 || window.is_minimized() == Some(true) { return None; }
        if self.prepare(size).is_err() { return Some(Instant::now() + Duration::from_millis(100)); }
        let target = self.target.as_ref()?;
        let mut input = self.input.take_egui_input(window);
        input.predicted_dt = self.predicted_dt;
        let (paint, platform, viewports) = egui_directx11::split_output(self.context.run(input, build));
        self.input.handle_platform_output(window, platform);
        unsafe { self.immediate.ClearRenderTargetView(target, &[0., 0., 0., 1.]); }
        if let Err(e) = self.painter.render(&self.immediate, target, &self.context, paint, window.scale_factor() as f32) {
            super::show_startup_error(&format!("Direct3D 11: {e}")); std::process::exit(1);
        }
        window.pre_present_notify();
        if let Err(e) = unsafe { self.chain.Present(1, DXGI_PRESENT(0)).ok() } {
            super::show_startup_error(&format!("DXGI: {e}")); std::process::exit(1);
        }
        let now = Instant::now();
        let repaint = viewports.get(&egui::ViewportId::ROOT).and_then(|v| now.checked_add(v.repaint_delay));
        if self.settle_until.is_some_and(|end| now < end) {
            let next = now + Duration::from_millis(16);
            return Some(repaint.map_or(next, |due| due.min(next)));
        }
        self.settle_until = None;
        repaint
    }
}
