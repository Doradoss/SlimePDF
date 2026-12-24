//! Ventana y bucle de eventos. La interfaz se dibuja por CPU (sin OpenGL/DirectX) para que
//! el programa no cargue los controladores de la tarjeta gráfica, que ocupan mucha memoria.

use crate::app::{App, TestOpts};
use crate::settings::Settings;
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

/// Tiempo mínimo entre dos fotogramas (no hay sincronía vertical al dibujar por CPU).
const MIN_FRAME: Duration = Duration::from_millis(4);

#[derive(Debug)]
enum UserEvent {
    Repaint(Instant),
}

struct Running {
    window: Arc<Window>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    ctx: egui::Context,
    state: egui_winit::State,
    renderer: EguiSoftwareRender,
    info: egui::ViewportInfo,
    app: App,
    first_frame: bool,
    last_hash: u64,
    /// El próximo repintado lo ha pedido la propia aplicación (no Windows).
    requested: bool,
    last_paint: Instant,
    next_repaint: Option<Instant>,
}

struct Shell {
    proxy: EventLoopProxy<UserEvent>,
    pending: Option<(Vec<PathBuf>, Settings, TestOpts)>,
    run: Option<Running>,
}

pub fn run(files: Vec<PathBuf>, settings: Settings, test: TestOpts) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().map_err(|e| e.to_string())?;
    let mut shell = Shell {
        proxy: event_loop.create_proxy(),
        pending: Some((files, settings, test)),
        run: None,
    };
    event_loop.run_app(&mut shell).map_err(|e| e.to_string())
}

/// Huella de todo lo que se va a dibujar en un fotograma.
fn frame_hash(prims: &[egui::ClippedPrimitive], size: (u32, u32)) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    size.hash(&mut h);
    for p in prims {
        let c = p.clip_rect;
        [c.min.x.to_bits(), c.min.y.to_bits(), c.max.x.to_bits(), c.max.y.to_bits()].hash(&mut h);
        if let egui::epaint::Primitive::Mesh(m) = &p.primitive {
            m.texture_id.hash(&mut h);
            m.indices.hash(&mut h);
            // Vertex es #[repr(C)] sin relleno (4 f32 + 4 u8 = 20 bytes): se puede leer como bytes.
            let bytes = unsafe {
                std::slice::from_raw_parts(m.vertices.as_ptr() as *const u8, std::mem::size_of_val(m.vertices.as_slice()))
            };
            h.write(bytes);
        }
    }
    h.finish()
}

fn window_icon() -> Option<winit::window::Icon> {
    let img = crate::svg_image(include_bytes!("../assets/icono-claro.svg"), 256)?;
    let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    winit::window::Icon::from_rgba(rgba, 256, 256).ok()
}

impl Shell {
    fn create(&mut self, el: &ActiveEventLoop) -> Result<Running, String> {
        let (files, settings, test) = self.pending.take().ok_or("sin configuración")?;
        #[allow(unused_mut)]
        let mut attrs = Window::default_attributes()
            .with_title("SlimePDF")
            .with_inner_size(winit::dpi::LogicalSize::new(1440.0, 900.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(900.0, 560.0))
            .with_decorations(false)
            // se abre como se cerró: maximizada si lo estaba
            .with_maximized(settings.maximized && !settings.volatile && test.screenshot.is_none())
            .with_window_icon(window_icon())
            .with_visible(false);
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs.with_undecorated_shadow(true).with_drag_and_drop(true);
        }
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let sb = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&sb, window.clone()).map_err(|e| e.to_string())?;

        let ctx = egui::Context::default();
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(8192),
        );
        let proxy = self.proxy.clone();
        ctx.set_request_repaint_callback(move |info| {
            let _ = proxy.send_event(UserEvent::Repaint(Instant::now() + info.delay));
        });

        use raw_window_handle::HasWindowHandle;
        let handle = window.window_handle().ok().map(|h| h.as_raw());
        let app = App::new(&ctx, handle, files, settings, test);
        Ok(Running {
            window,
            surface,
            ctx,
            state,
            renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(false),
            info: egui::ViewportInfo::default(),
            app,
            first_frame: true,
            last_hash: 0,
            requested: false,
            last_paint: Instant::now() - Duration::from_secs(1),
            next_repaint: None,
        })
    }
}

impl Running {
    /// Pide un fotograma para el instante indicado, respetando el intervalo mínimo.
    fn schedule(&mut self, when: Instant) {
        let when = when.max(self.last_paint + MIN_FRAME);
        self.next_repaint = Some(match self.next_repaint {
            Some(t) => t.min(when),
            None => when,
        });
    }

    fn paint(&mut self, el: &ActiveEventLoop) {
        let size = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if self.surface.resize(w, h).is_err() {
            return;
        }
        // Si el repintado lo pide Windows (ventana restaurada, destapada…) hay que dibujar siempre.
        let os_asked = !std::mem::take(&mut self.requested);
        self.last_paint = Instant::now();

        let mut raw = self.state.take_egui_input(&self.window);
        egui_winit::update_viewport_info(&mut self.info, &self.ctx, &self.window, self.first_frame);
        raw.viewports.insert(egui::ViewportId::ROOT, self.info.clone());

        if let Ok(path) = std::env::var("SLIMEPDF_DEBUG") {
            use std::io::Write;
            let causes: Vec<String> = self.ctx.repaint_causes().iter().map(|c| c.to_string()).collect();
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{} eventos={} causas={:?}", self.last_paint.elapsed().as_millis(), raw.events.len(), causes);
            }
        }
        let scripted = self.app.script_input(&self.ctx, &mut raw);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        let t_ui = self.last_paint.elapsed().as_secs_f32() * 1000.0;
        if scripted {
            self.schedule(Instant::now());
        }
        if scripted {
            // las pruebas no tocan el portapapeles ni abren el navegador del usuario
            out.platform_output.commands.clear();
        }
        self.state.handle_platform_output(&self.window, out.platform_output);

        let mut actions = Vec::new();
        for (_, mut vo) in out.viewport_output {
            if scripted {
                // mover o redimensionar la ventana dejaría el guion esperando al ratón de verdad
                vo.commands.retain(|c| !matches!(c, egui::ViewportCommand::StartDrag | egui::ViewportCommand::BeginResize(_)));
            }
            egui_winit::process_viewport_commands(&self.ctx, &mut self.info, vo.commands, &self.window, &mut actions);
        }

        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let t_tess = self.last_paint.elapsed().as_secs_f32() * 1000.0;

        // Si el fotograma es idéntico al anterior (p. ej. el ratón se movió sin cambiar nada)
        // no hace falta volver a dibujar ni a presentar: ahorra casi todo el trabajo de CPU.
        let hash = frame_hash(&prims, (w.get(), h.get()));
        let unchanged = hash == self.last_hash
            && out.textures_delta.set.is_empty()
            && out.textures_delta.free.is_empty()
            && !self.first_frame
            && !os_asked
            && !self.app.wants_screenshot();
        if unchanged {
            self.app.frame_parts = [t_ui, t_tess - t_ui, 0.0];
            self.app.frame_ms = self.last_paint.elapsed().as_secs_f32() * 1000.0;
            if self.app.exit {
                self.window.set_visible(false);
                el.exit();
            }
            return;
        }
        self.last_hash = hash;
        let Ok(mut buffer) = self.surface.buffer_mut() else { return };
        buffer.fill(0);
        {
            let mut target = BufferMutRef::new(bytemuck::cast_slice_mut(&mut buffer), w.get() as usize, h.get() as usize);
            self.renderer.render(&mut target, &prims, &out.textures_delta, out.pixels_per_point);
        }
        // ya están aplicadas (egui comprueba en desarrollo que no se pierda ninguna)
        out.textures_delta.clear();
        let t_render = self.last_paint.elapsed().as_secs_f32() * 1000.0;
        self.app.frame_parts = [t_ui, t_tess - t_ui, t_render - t_tess];
        if let Some(path) = self.app.script.as_mut().and_then(|s| s.shot.take()) {
            let px: &[[u8; 4]] = bytemuck::cast_slice(&buffer);
            let rgba: Vec<u8> = px.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            if let Some(img) = image::RgbaImage::from_raw(w.get(), h.get(), rgba) {
                let _ = img.save(path);
            }
        }
        if let Some(path) = self.app.take_screenshot_request() {
            let px: &[[u8; 4]] = bytemuck::cast_slice(&buffer);
            let rgba: Vec<u8> = px.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            if let Some(img) = image::RgbaImage::from_raw(w.get(), h.get(), rgba) {
                let _ = img.save(path);
            }
            self.app.exit = std::env::var("SLIME_TEST_HOLD").is_err();
        }
        let _ = buffer.present();
        self.app.frame_ms = self.last_paint.elapsed().as_secs_f32() * 1000.0;

        if self.first_frame {
            self.first_frame = false;
            // los guiones de prueba trabajan con la ventana oculta
            self.window.set_visible(!scripted);
        }
        if self.app.exit {
            self.window.set_visible(false);
            el.exit();
        }
    }
}

impl ApplicationHandler<UserEvent> for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_none() {
            match self.create(el) {
                Ok(mut r) => {
                    // La ventana nace oculta y Windows no pinta ventanas ocultas: el primer
                    // fotograma se dibuja a mano y después se muestra (así no parpadea en blanco).
                    r.paint(el);
                    r.schedule(Instant::now());
                    self.run = Some(r);
                }
                Err(e) => {
                    eprintln!("SlimePDF: {e}");
                    el.exit();
                }
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, event: UserEvent) {
        if let Some(r) = &mut self.run {
            match event {
                UserEvent::Repaint(when) => r.schedule(when),
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(r) = &mut self.run else { return };
        match event {
            WindowEvent::RedrawRequested => r.paint(el),
            WindowEvent::CloseRequested => {
                if r.app.close_requested() {
                    r.window.set_visible(false);
                    el.exit();
                } else {
                    r.schedule(Instant::now());
                }
            }
            other => {
                let resp = r.state.on_window_event(&r.window, &other);
                if resp.repaint || matches!(other, WindowEvent::Resized(_)) {
                    r.schedule(Instant::now());
                }
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(r) = &mut self.run else { return };
        match r.next_repaint {
            Some(t) if t <= Instant::now() => {
                r.next_repaint = None;
                r.requested = true;
                // Se pinta aquí mismo y no con `request_redraw`: Windows entrega WM_PAINT solo
                // cuando no queda nada más en la cola, y con el ratón en movimiento eso retrasa
                // el fotograma (se nota al seleccionar texto o arrastrar).
                r.paint(el);
                el.set_control_flow(match r.next_repaint {
                    Some(t) => ControlFlow::WaitUntil(t),
                    None => ControlFlow::Wait,
                });
            }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}
