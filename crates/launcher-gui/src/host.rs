//! winit event loop, wgpu surface and egui frame driver (spec 11.2).

use std::sync::Arc;
use std::time::{Duration, Instant};

use launcher_core::error::{Error, Result};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{CursorIcon, Window, WindowId};

use crate::input::InputState;
use crate::painter::{clear_color, PaintTarget, Painter};
use crate::UiApp;

/// While background work runs the window repaints at least this often.
const BUSY_REPAINT: Duration = Duration::from_millis(250);

/// The wgpu backends of this platform (DX12 on Windows, Vulkan and GL elsewhere).
pub fn backends() -> wgpu::Backends {
    if cfg!(windows) {
        wgpu::Backends::DX12
    } else {
        wgpu::Backends::VULKAN | wgpu::Backends::GL
    }
}

fn window_error(what: &str, err: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("{what}: {err}"))
}

#[derive(Debug)]
enum UserEvent {
    Repaint(Duration),
}

/// Open the window and run `app` until it wants to close.
pub fn run(app: Box<dyn UiApp>) -> Result<()> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|e| window_error("window system", e))?;
    let mut host = Host::new(app, event_loop.create_proxy());
    event_loop
        .run_app(&mut host)
        .map_err(|e| window_error("window system", e))?;
    match host.failure {
        Some(message) => {
            show_startup_error(&host.app.title(), &message);
            Err(Error::Unsupported(message))
        }
        None => Ok(()),
    }
}

fn show_startup_error(title: &str, message: &str) {
    let text = format!("The launcher window could not start.\n\n{message}\n\nUse the command-line launcher instead: d2r-mod-launcher-cli (or d2r-mod-launcher --cli).");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    painter: Painter,
}

impl Gfx {
    fn new(event_loop: &ActiveEventLoop, window: Arc<Window>) -> std::result::Result<Self, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
            event_loop.owned_display_handle(),
        ));
        descriptor.backends = backends();
        let instance = wgpu::Instance::new(descriptor);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("window surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("graphics adapter: {e}"))?;
        let info = adapter.get_info();
        launcher_core::machine::set_launcher_graphics(&info.name, format!("{} {}", info.driver, info.driver_info).trim());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("launcher"),
            ..Default::default()
        }))
        .map_err(|e| format!("graphics device: {e}"))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("the window surface does not support this graphics adapter")?;
        // egui blends in gamma space, so a surface without an sRGB encode is preferred.
        if let Some(format) = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(|f| !f.is_srgb())
        {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);
        let painter = Painter::new(&device, config.format);
        Ok(Self {
            window,
            surface,
            device,
            queue,
            config,
            painter,
        })
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
    }
}

struct Host {
    app: Box<dyn UiApp>,
    ctx: egui::Context,
    gfx: Option<Gfx>,
    input: InputState,
    repaint_at: Option<Instant>,
    last_frame: Instant,
    title: String,
    failure: Option<String>,
}

impl Host {
    fn new(app: Box<dyn UiApp>, proxy: EventLoopProxy<UserEvent>) -> Self {
        let ctx = egui::Context::default();
        ctx.set_request_repaint_callback(move |info| {
            let _ = proxy.send_event(UserEvent::Repaint(info.delay));
        });
        let title = app.title();
        Self {
            app,
            ctx,
            gfx: None,
            input: InputState::new(1.0, [0, 0]),
            repaint_at: None,
            last_frame: Instant::now(),
            title,
            failure: None,
        }
    }

    fn schedule(&mut self, delay: Duration) {
        self.repaint_at = merge_deadline(self.repaint_at, Instant::now(), delay);
    }

    fn create_gfx(&mut self, event_loop: &ActiveEventLoop) -> std::result::Result<(), String> {
        let (width, height) = self.app.initial_size();
        let mut attributes = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(LogicalSize::new(width, height))
            .with_min_inner_size(min_window_size((width, height)))
            .with_resizable(true);
        if let Some((rgba, w, h)) = self.app.window_icon() {
            attributes =
                attributes.with_window_icon(winit::window::Icon::from_rgba(rgba, w, h).ok());
        }
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("window: {e}"))?,
        );
        window.set_ime_allowed(true);
        let gfx = Gfx::new(event_loop, window)?;
        let size = gfx.window.inner_size();
        self.input = InputState::new(gfx.window.scale_factor() as f32, [size.width, size.height]);
        gfx.window.request_redraw();
        self.gfx = Some(gfx);
        Ok(())
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        self.repaint_at = None;
        self.last_frame = Instant::now();
        let Some(gfx) = self.gfx.as_mut() else { return };
        let size = gfx.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        if gfx.config.width != size.width || gfx.config.height != size.height {
            gfx.resize(size);
        }
        let raw = self.input.take_raw_input();
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(raw, |ui| app.update(ui.ctx()));

        for command in output.platform_output.commands {
            match command {
                egui::OutputCommand::CopyText(text) => self.input.clipboard = text,
                egui::OutputCommand::OpenUrl(open) => open_url(&open.url),
                egui::OutputCommand::CopyImage(_) => {}
            }
        }
        match winit_cursor(output.platform_output.cursor_icon) {
            Some(icon) => {
                gfx.window.set_cursor_visible(true);
                gfx.window.set_cursor(icon);
            }
            None => gfx.window.set_cursor_visible(false),
        }
        if let Some(ime) = output.platform_output.ime {
            let ppp = output.pixels_per_point;
            let rect = ime.cursor_rect;
            gfx.window.set_ime_cursor_area(
                PhysicalPosition::new(f64::from(rect.min.x * ppp), f64::from(rect.min.y * ppp)),
                PhysicalSize::new(
                    f64::from(rect.width() * ppp),
                    f64::from(rect.height() * ppp),
                ),
            );
        }
        let mut close_requested = false;
        if let Some(root) = output.viewport_output.get(&egui::ViewportId::ROOT) {
            for command in &root.commands {
                match command {
                    egui::ViewportCommand::Close => close_requested = true,
                    egui::ViewportCommand::Title(title) => self.title.clone_from(title),
                    _ => {}
                }
            }
            if let Some(at) = Instant::now().checked_add(root.repaint_delay) {
                self.repaint_at = Some(at);
            }
        }

        gfx.painter
            .set_textures(&gfx.device, &gfx.queue, &mut output.textures_delta);
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    gfx.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("launcher frame"),
                        });
                let clear = clear_color(
                    self.ctx.global_style().visuals.panel_fill,
                    gfx.config.format,
                );
                let target = PaintTarget {
                    view: &view,
                    size_px: [gfx.config.width, gfx.config.height],
                    pixels_per_point: output.pixels_per_point,
                    clear,
                };
                gfx.painter
                    .paint(&gfx.device, &gfx.queue, &mut encoder, &target, &primitives);
                gfx.queue.submit([encoder.finish()]);
                gfx.window.pre_present_notify();
                gfx.queue.present(frame);
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {}
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gfx.surface.configure(&gfx.device, &gfx.config);
                gfx.window.request_redraw();
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                self.failure = Some("the window surface reported a validation error".into());
            }
        }
        gfx.painter.free_textures(&mut output.textures_delta);
        let window = Arc::clone(&gfx.window);

        if self.title != gfx.window.title() {
            gfx.window.set_title(&self.title);
        }
        if self.app.run_pending_pick(Some(&*window)) {
            window.request_redraw();
            self.schedule(Duration::ZERO);
        }
        if self.failure.is_some() || self.app.wants_close() {
            event_loop.exit();
        } else if close_requested {
            if handle_close_request(self.app.as_mut()) {
                event_loop.exit();
            } else {
                window.request_redraw();
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        if let Err(message) = self.create_gfx(event_loop) {
            self.failure = Some(message);
            event_loop.exit();
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        let UserEvent::Repaint(delay) = event;
        self.schedule(delay);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::CloseRequested => {
                if handle_close_request(self.app.as_mut()) {
                    event_loop.exit();
                } else if let Some(gfx) = self.gfx.as_ref() {
                    gfx.window.request_redraw();
                }
                return;
            }
            WindowEvent::Resized(size) => {
                if let Some(gfx) = self.gfx.as_mut() {
                    gfx.resize(*size);
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw(event_loop);
                return;
            }
            _ => {}
        }
        if self.input.on_window_event(&event) {
            self.schedule(Duration::ZERO);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.app.poll();
        if self.app.wants_close() {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        match wake_deadline(self.repaint_at, self.app.is_busy(), self.last_frame) {
            Some(at) if at <= now => {
                let minimized = self.gfx.as_ref().is_none_or(|gfx| {
                    let size = gfx.window.inner_size();
                    size.width == 0 || size.height == 0
                });
                if minimized {
                    self.repaint_at = None;
                    self.last_frame = now;
                    if self.app.is_busy() {
                        event_loop.set_control_flow(ControlFlow::WaitUntil(now + BUSY_REPAINT));
                    } else {
                        event_loop.set_control_flow(ControlFlow::Wait);
                    }
                } else {
                    event_loop.set_control_flow(if self.app.is_busy() {
                        ControlFlow::WaitUntil(now + BUSY_REPAINT)
                    } else {
                        ControlFlow::Wait
                    });
                    if let Some(gfx) = &self.gfx {
                        gfx.window.request_redraw();
                    }
                }
            }
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

/// Whether a close request allows the event loop to exit immediately.
fn handle_close_request(app: &mut dyn UiApp) -> bool {
    app.on_close_requested() || app.wants_close()
}

/// Minimum inner size derived from the app's initial size so smaller apps are not stretched.
fn min_window_size((width, height): (u32, u32)) -> LogicalSize<u32> {
    LogicalSize::new(width.min(960), height.min(640))
}

/// The earlier of a pending repaint and `now + delay`; an unreachable delay (egui's "never") keeps `current`.
fn merge_deadline(current: Option<Instant>, now: Instant, delay: Duration) -> Option<Instant> {
    match (current, now.checked_add(delay)) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (None, b) => b,
        (a, None) => a,
    }
}

/// When the loop must wake next: the pending repaint, or `BUSY_REPAINT` after the last frame while busy.
fn wake_deadline(repaint_at: Option<Instant>, busy: bool, last_frame: Instant) -> Option<Instant> {
    let busy_at = busy.then(|| last_frame + BUSY_REPAINT);
    [repaint_at, busy_at].into_iter().flatten().min()
}

fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        eprintln!("not opening {url}: only http and https links are opened");
        return;
    }
    #[cfg(windows)]
    let result = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(err) = result {
        eprintln!("could not open {url}: {err}");
    }
}

/// `None` hides the cursor.
fn winit_cursor(icon: egui::CursorIcon) -> Option<CursorIcon> {
    use egui::CursorIcon as E;
    Some(match icon {
        E::None => return None,
        E::Default => CursorIcon::Default,
        E::ContextMenu => CursorIcon::ContextMenu,
        E::Help => CursorIcon::Help,
        E::PointingHand => CursorIcon::Pointer,
        E::Progress => CursorIcon::Progress,
        E::Wait => CursorIcon::Wait,
        E::Cell => CursorIcon::Cell,
        E::Crosshair => CursorIcon::Crosshair,
        E::Text => CursorIcon::Text,
        E::VerticalText => CursorIcon::VerticalText,
        E::Alias => CursorIcon::Alias,
        E::Copy => CursorIcon::Copy,
        E::Move => CursorIcon::Move,
        E::NoDrop => CursorIcon::NoDrop,
        E::NotAllowed => CursorIcon::NotAllowed,
        E::Grab => CursorIcon::Grab,
        E::Grabbing => CursorIcon::Grabbing,
        E::AllScroll => CursorIcon::AllScroll,
        E::ResizeHorizontal => CursorIcon::EwResize,
        E::ResizeNeSw => CursorIcon::NeswResize,
        E::ResizeNwSe => CursorIcon::NwseResize,
        E::ResizeVertical => CursorIcon::NsResize,
        E::ResizeEast => CursorIcon::EResize,
        E::ResizeSouthEast => CursorIcon::SeResize,
        E::ResizeSouth => CursorIcon::SResize,
        E::ResizeSouthWest => CursorIcon::SwResize,
        E::ResizeWest => CursorIcon::WResize,
        E::ResizeNorthWest => CursorIcon::NwResize,
        E::ResizeNorth => CursorIcon::NResize,
        E::ResizeNorthEast => CursorIcon::NeResize,
        E::ResizeColumn => CursorIcon::ColResize,
        E::ResizeRow => CursorIcon::RowResize,
        E::ZoomIn => CursorIcon::ZoomIn,
        E::ZoomOut => CursorIcon::ZoomOut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_earliest_repaint_wins() {
        let now = Instant::now();
        let soon = merge_deadline(None, now, Duration::from_millis(20));
        assert_eq!(soon, Some(now + Duration::from_millis(20)));
        assert_eq!(merge_deadline(soon, now, Duration::from_secs(5)), soon);
        assert_eq!(merge_deadline(soon, now, Duration::ZERO), Some(now));
    }

    #[test]
    fn a_never_delay_keeps_the_pending_repaint() {
        let now = Instant::now();
        assert_eq!(merge_deadline(None, now, Duration::MAX), None);
        let pending = Some(now + Duration::from_secs(1));
        assert_eq!(merge_deadline(pending, now, Duration::MAX), pending);
    }

    #[test]
    fn busy_apps_wake_every_250_ms_after_the_last_frame() {
        let last = Instant::now();
        assert_eq!(wake_deadline(None, false, last), None);
        assert_eq!(wake_deadline(None, true, last), Some(last + BUSY_REPAINT));
        let sooner = last + Duration::from_millis(40);
        assert_eq!(wake_deadline(Some(sooner), true, last), Some(sooner));
        let later = last + Duration::from_secs(9);
        assert_eq!(
            wake_deadline(Some(later), true, last),
            Some(last + BUSY_REPAINT)
        );
        assert_eq!(wake_deadline(Some(later), false, last), Some(later));
    }

    #[test]
    fn the_cursor_maps_and_none_hides_it() {
        assert_eq!(winit_cursor(egui::CursorIcon::None), None);
        assert_eq!(
            winit_cursor(egui::CursorIcon::PointingHand),
            Some(CursorIcon::Pointer)
        );
        assert_eq!(winit_cursor(egui::CursorIcon::Text), Some(CursorIcon::Text));
        assert_eq!(
            winit_cursor(egui::CursorIcon::ResizeHorizontal),
            Some(CursorIcon::EwResize)
        );
    }

    #[test]
    fn backends_match_the_platform() {
        if cfg!(windows) {
            assert_eq!(backends(), wgpu::Backends::DX12);
        } else {
            assert_eq!(backends(), wgpu::Backends::VULKAN | wgpu::Backends::GL);
        }
    }

    struct DefaultCloseApp;

    impl UiApp for DefaultCloseApp {
        fn title(&self) -> String {
            "default".into()
        }

        fn update(&mut self, _ctx: &egui::Context) {}

        fn is_busy(&self) -> bool {
            false
        }

        fn wants_close(&self) -> bool {
            false
        }
    }

    struct DeferredCloseApp {
        close_requests: usize,
        draining: bool,
        ready_to_close: bool,
    }

    impl UiApp for DeferredCloseApp {
        fn title(&self) -> String {
            "deferred".into()
        }

        fn update(&mut self, _ctx: &egui::Context) {}

        fn is_busy(&self) -> bool {
            self.draining
        }

        fn wants_close(&self) -> bool {
            self.ready_to_close
        }

        fn on_close_requested(&mut self) -> bool {
            self.close_requests += 1;
            self.draining = true;
            false
        }

        fn poll(&mut self) {
            if !self.draining && self.close_requests > 0 {
                self.ready_to_close = true;
            }
        }
    }

    #[test]
    fn min_window_size_respects_smaller_initial_sizes() {
        assert_eq!(min_window_size((960, 640)), LogicalSize::new(960, 640));
        assert_eq!(min_window_size((860, 680)), LogicalSize::new(860, 640));
        assert_eq!(min_window_size((1280, 800)), LogicalSize::new(960, 640));
    }

    #[test]
    fn close_requests_default_to_immediate_and_can_defer_until_wants_close() {
        let mut default_app = DefaultCloseApp;
        default_app.poll();
        assert!(default_app.on_close_requested());
        assert!(handle_close_request(&mut default_app));

        let mut deferred = DeferredCloseApp {
            close_requests: 0,
            draining: false,
            ready_to_close: false,
        };
        assert!(!handle_close_request(&mut deferred));
        assert_eq!(deferred.close_requests, 1);
        assert!(deferred.is_busy());
        assert!(!deferred.wants_close());

        deferred.poll();
        assert!(!deferred.wants_close());

        deferred.draining = false;
        deferred.poll();
        assert!(deferred.wants_close());
        assert!(handle_close_request(&mut deferred));
        assert_eq!(deferred.close_requests, 2);
    }
}
