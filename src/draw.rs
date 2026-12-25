//! Herramientas de dibujo del visor: formas, lápiz, borrador, cuadros de texto, sellos, firma,
//! enlaces y zonas que se van a censurar.
//!
//! `layer` se llama desde el visor antes que el resto de herramientas y devuelve `true` si se
//! queda con el clic o el arrastre. Lo que cambia el documento se pide con un `DrawCmd`, que
//! `App::draw_cmd` ejecuta al final del fotograma. La geometría y el PDF están en `shapes.rs`.

use crate::app::{App, Cmd, DocView, Drag, Tool};
use crate::i18n::tr;
use crate::icons as ic;
use crate::shapes::{self, Grab, Item, Kind, Shape, Spec, Style, P};
use crate::theme::{self, Palette};
use crate::widgets as w;
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind};
use std::rc::Rc;

const BLUE: Color32 = Color32::from_rgb(70, 130, 255);
/// Distancia (px) del asa de giro al borde del marco.
const TURN: f32 = 24.0;
/// Radio del borrador en pantalla (px).
const RUB: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawTool {
    Shape(Kind),
    /// Borra trozos de los dibujos a mano.
    Eraser,
    /// Pone el sello, la firma o la imagen que haya en `DocView::place`.
    Place,
    /// Arrastrar una zona para convertirla en enlace.
    Link,
    /// Arrastrar zonas que se van a censurar.
    Redact,
    /// Arrastrar una zona para poner un campo de formulario.
    Field(crate::forms::FieldKind),
}

#[derive(Clone, Debug)]
pub enum DrawCmd {
    /// Activar una herramienta (o apagarla si ya lo estaba).
    Tool(DrawTool),
    Add(usize, Box<Shape>),
    Set(usize, usize, Box<Shape>),
    /// Aspecto de la forma seleccionada (y de las próximas). `false` = solo vista previa.
    Style(Style, bool),
    Delete,
    Copy,
    Duplicate,
    /// Abrir el comentario de la forma seleccionada.
    Comment,
    Rub(usize, Vec<P>, f32),
    /// Terminar de escribir en el cuadro de texto abierto.
    BoxDone,
    /// Volver a escribir en un cuadro de texto que ya existe.
    BoxOpen(usize, usize),
    /// Poner lo elegido con el centro en ese punto.
    PlaceAt(usize, P),
    StampText(usize),
    StampImage,
    AddImage,
    /// Quitar las zonas marcadas para censurar.
    RedactClear,
}

/// Dibujo que se está haciendo.
#[derive(Clone, Debug)]
pub struct Draft {
    pub page: usize,
    pub kind: DrawTool,
    pub strokes: Vec<Vec<P>>,
    /// Momento del último trazo: los del lápiz se guardan juntos tras una pausa.
    pub at: f64,
    /// Se está arrastrando ahora mismo.
    pub down: bool,
}

/// Cuadro de texto en el que se está escribiendo.
#[derive(Clone, Debug)]
pub struct BoxEdit {
    pub page: usize,
    pub index: Option<usize>,
    pub shape: Shape,
    pub focus: bool,
}

/// Lo que se va a poner con el próximo clic.
#[derive(Clone)]
pub struct Place {
    pub spec: Rc<Spec>,
    pub size: (f32, f32),
    pub tex: Option<egui::TextureHandle>,
    /// Va al contenido de la página (imagen) en lugar de ser una anotación (sello).
    pub content: bool,
}

/// Sellos predefinidos: español, inglés, color y si llevan fecha y autor.
pub const STAMPS: [(&str, &str, [u8; 3], bool); 14] = [
    ("APROBADO", "APPROVED", [34, 139, 64], false),
    ("RECHAZADO", "REJECTED", [205, 40, 40], false),
    ("BORRADOR", "DRAFT", [90, 100, 120], false),
    ("CONFIDENCIAL", "CONFIDENTIAL", [205, 40, 40], false),
    ("FINAL", "FINAL", [30, 90, 190], false),
    ("COPIA", "COPY", [90, 100, 120], false),
    ("URGENTE", "URGENT", [225, 110, 20], false),
    ("PAGADO", "PAID", [34, 139, 64], false),
    ("ANULADO", "VOID", [205, 40, 40], false),
    ("FIRMAR AQUÍ", "SIGN HERE", [150, 45, 90], false),
    ("APROBADO", "APPROVED", [34, 139, 64], true),
    ("REVISADO", "REVIEWED", [30, 90, 190], true),
    ("RECIBIDO", "RECEIVED", [150, 45, 90], true),
    ("RECHAZADO", "REJECTED", [205, 40, 40], true),
];

impl DocView {
    /// Formas de todo el documento (se recalculan solo cuando el documento cambia).
    pub fn shapes(&mut self) -> Rc<Vec<Vec<Item>>> {
        if let Some((rev, v)) = &self.shapes_cache {
            if *rev == self.doc.revision {
                return v.clone();
            }
        }
        let v = Rc::new(self.doc.shapes().unwrap_or_default());
        self.shapes_cache = Some((self.doc.revision, v.clone()));
        v
    }

    pub fn shape_at(&mut self, page: usize, index: usize) -> Option<Item> {
        self.shapes().get(page)?.iter().find(|i| i.index == index).cloned()
    }

    pub fn selected_shape(&mut self) -> Option<Item> {
        let (p, i) = self.sel_shape?;
        self.shape_at(p, i)
    }

    /// Suelta cualquier herramienta de dibujo y lo que hubiera seleccionado con ella.
    pub fn drop_draw(&mut self) {
        self.draw_tool = None;
        self.sel_shape = None;
        self.shape_live = None;
        self.place = None;
        if !matches!(self.draft, Some(Draft { kind: DrawTool::Shape(Kind::Ink), .. })) {
            self.draft = None;
        }
    }
}

fn col(c: [u8; 3], opacity: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (opacity * 255.0) as u8)
}

/// Segmento recortado a la zona visible (el rasterizador descarta lo que mide demasiado).
fn line(painter: &egui::Painter, clip: Rect, a: Pos2, b: Pos2, st: Stroke) {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    let d = b - a;
    if d.length_sq() < 0.01 {
        return;
    }
    for (p, q) in [(-d.x, a.x - clip.min.x), (d.x, clip.max.x - a.x), (-d.y, a.y - clip.min.y), (d.y, clip.max.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    if t0 <= t1 {
        painter.line_segment([a + d * t0, a + d * t1], st);
    }
}

/// Trazo grueso y transparente: se pinta de una vez para que no se oscurezca donde se pisa.
fn brush(painter: &egui::Painter, clip: Rect, pts: &[Pos2], rad: f32, color: Color32, opacity: f32) {
    let mut area = Rect::NOTHING;
    for p in pts {
        area.extend_with(*p);
    }
    let area = area.expand(rad + 1.0).intersect(clip);
    if area.width() < 1.0 || area.height() < 1.0 {
        return;
    }
    let (o, w, h) = (area.min.floor(), area.width().ceil() as usize + 1, area.height().ceil() as usize + 1);
    if w * h > 8_000_000 {
        return;
    }
    let mut cover = vec![0u8; w * h];
    let one = [pts[0], pts[0]];
    for q in if pts.len() > 1 { pts } else { &one }.windows(2) {
        let (a, b) = (q[0] - o, q[1] - o);
        let d = b - a;
        let len = d.length_sq().max(1e-6);
        let span = |lo: f32, hi: f32, n: usize| ((lo - rad - 1.0).max(0.0) as usize, ((hi + rad + 2.0).max(0.0) as usize).min(n));
        let ((x0, x1), (y0, y1)) = (span(a.x.min(b.x), a.x.max(b.x), w), span(a.y.min(b.y), a.y.max(b.y), h));
        for y in y0..y1 {
            for x in x0..x1 {
                let p = vec2(x as f32 + 0.5, y as f32 + 0.5);
                let t = ((p - a).dot(d) / len).clamp(0.0, 1.0);
                let v = ((rad + 0.5 - (p - a - d * t).length()).clamp(0.0, 1.0) * 255.0) as u8;
                let c = &mut cover[y * w + x];
                *c = (*c).max(v);
            }
        }
    }
    let px = cover.iter().map(|c| color.gamma_multiply(*c as f32 / 255.0 * opacity)).collect();
    let tex = painter.ctx().load_texture("brush", egui::ColorImage::new([w, h], px), egui::TextureOptions::NEAREST);
    painter.image(tex.id(), Rect::from_min_size(o, vec2(w as f32, h as f32)), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
}

/// Dibuja una forma en pantalla (vista previa mientras se crea o se mueve).
fn paint(painter: &egui::Painter, clip: Rect, pr: Rect, scale: f32, s: &Shape) {
    let clip = clip.expand(60.0);
    let sc = |p: P| pr.min + vec2(p[0], p[1]) * scale;
    let o = s.style.opacity;
    for path in s.paths() {
        for l in shapes::flatten(&path.segs) {
            let pts: Vec<Pos2> = l.iter().map(|p| sc(*p)).collect();
            if let (true, Some(f)) = (path.fill, s.style.fill) {
                // solo se rellenan bien las formas convexas; el resto se ve al soltar
                if matches!(s.kind, Kind::Rect | Kind::Oval | Kind::Triangle | Kind::TextBox | Kind::Callout) && pts.iter().all(|p| clip.expand(2000.0).contains(*p)) {
                    painter.add(egui::Shape::convex_polygon(pts.clone(), col(f, o), Stroke::NONE));
                }
            }
            if let Some(c) = s.style.stroke {
                let st = Stroke::new((s.style.width * scale).max(1.0), col(c, o));
                if st.width < 2.5 {
                    for q in pts.windows(2) {
                        line(painter, clip, q[0], q[1], st);
                    }
                } else if o > 0.99 {
                    // puntas y uniones redondas, como queda en el PDF
                    for q in pts.windows(2) {
                        line(painter, clip, q[0], q[1], st);
                    }
                    for q in pts.iter().filter(|q| clip.expand(st.width).contains(**q)) {
                        painter.circle_filled(*q, st.width / 2.0, st.color);
                    }
                } else {
                    brush(painter, clip, &pts, st.width / 2.0, col(c, 1.0), o);
                }
            }
        }
    }
    if s.kind == Kind::Measure {
        if let Some(v) = s.strokes.first().filter(|v| v.len() == 2) {
            let m = sc([(v[0][0] + v[1][0]) / 2.0, (v[0][1] + v[1][1]) / 2.0]);
            let g = painter.layout_no_wrap(s.measure_label(), theme::semi(12.0), Color32::WHITE);
            let r = Rect::from_center_size(m - vec2(0.0, 16.0), g.size() + vec2(10.0, 4.0));
            painter.rect_filled(r, 4.0, Color32::from_rgb(40, 60, 110));
            painter.galley(r.min + vec2(5.0, 2.0), g, Color32::WHITE);
        }
    }
}

fn dot(painter: &egui::Painter, p: Pos2) {
    painter.circle_filled(p, 4.5, Color32::WHITE);
    painter.circle_stroke(p, 4.5, Stroke::new(1.5, BLUE));
}

/// Marco de selección: contorno, tiradores y asa de giro.
fn paint_frame(painter: &egui::Painter, clip: Rect, pr: Rect, scale: f32, s: &Shape) {
    let clip = clip.expand(20.0);
    let sc = |p: P| pr.min + vec2(p[0], p[1]) * scale;
    if !s.kind.by_vertex() {
        let f = s.frame();
        let c = f.corners().map(sc);
        for i in 0..4 {
            line(painter, clip, c[i], c[(i + 1) % 4], Stroke::new(1.2, BLUE));
        }
        if !s.external {
            let (top, h) = (sc(f.at(0.5, 0.0)), sc(f.turn_handle(TURN / scale)));
            line(painter, clip, top, h, Stroke::new(1.0, BLUE));
            dot(painter, h);
        }
        for h in f.handles() {
            dot(painter, sc(h));
        }
    }
    for v in s.vertices() {
        dot(painter, sc(v));
    }
}

/// Qué parte de la forma hay bajo un punto de la pantalla (tiradores primero).
fn grab_at(pr: Rect, scale: f32, s: &Shape, pos: Pos2) -> Option<Grab> {
    let sc = |p: P| pr.min + vec2(p[0], p[1]) * scale;
    let near = |p: P| sc(p).distance(pos) < 8.0;
    if let Some(i) = s.vertices().iter().position(|v| near(*v)) {
        return Some(Grab::Vertex(i as u16));
    }
    if !s.kind.by_vertex() {
        let f = s.frame();
        if !s.external && near(f.turn_handle(TURN / scale)) {
            return Some(Grab::Turn);
        }
        if let Some(i) = f.handles().iter().position(|h| near(*h)) {
            return Some(Grab::Handle(i as u8));
        }
    }
    let p = [(pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale];
    s.hit(p, 5.0 / scale).then_some(Grab::Move)
}

#[allow(clippy::too_many_arguments)]
pub fn layer(ctx: &egui::Context, ui: &egui::Ui, p: &Palette, dv: &mut DocView, base: &Style, shown: &[(usize, Rect)], scale: f32, view: Rect, resp: &egui::Response, cmds: &mut Vec<Cmd>, hand: bool) -> bool {
    let painter = ui.painter().with_clip_rect(view);
    let now = ctx.input(|i| i.time);
    let shift = ctx.input(|i| i.modifiers.shift);
    let page_rect = |k: usize| shown.iter().find(|(pk, _)| *pk == k).map(|(_, r)| *r);
    let at = |pr: Rect, pos: Pos2| -> P { [(pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale] };
    let locate = |pos: Pos2| shown.iter().find(|(_, r)| r.contains(pos)).map(|(k, r)| (*k, *r, at(*r, pos)));
    let mut push = |c: DrawCmd| cmds.push(Cmd::Draw(c));
    let hover = resp.hover_pos();
    let origin = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
    let primary = egui::PointerButton::Primary;
    let all = if dv.doc.show_annots { dv.shapes() } else { Rc::new(Vec::new()) };
    let mut consumed = false;

    // ---------------- cuadro de texto abierto: pulsar fuera lo termina
    if let Some(mut be) = dv.box_edit.take() {
        let mut done = resp.clicked() || resp.drag_started();
        if let Some(pr) = page_rect(be.page) {
            let f = be.shape.frame();
            let (a, b) = (f.center(), [f.b[2] - f.b[0], f.b[3] - f.b[1]]);
            let r = Rect::from_center_size(pr.min + vec2(a[0], a[1]) * scale, vec2(b[0], b[1]) * scale);
            paint(&painter, view, pr, scale, &be.shape);
            let st = be.shape.style.clone();
            let ink = col(st.text_color, 1.0);
            egui::Area::new(egui::Id::unique("text_box")).order(egui::Order::Foreground).fixed_pos(r.min).constrain(false).show(ctx, |ui| {
                ui.set_clip_rect(view);
                ui.visuals_mut().override_text_color = Some(ink);
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(0xb9, 0xd3, 0xff);
                ui.visuals_mut().text_cursor.stroke = Stroke::new(1.5, ink);
                let pad = (shapes::TEXT_PAD * scale) as i8;
                let bg = st.fill.map(|c| col(c, 1.0)).unwrap_or(Color32::from_rgba_unmultiplied(255, 255, 255, 235));
                // ¿tenía el foco antes de esta tecla? (con Esc, egui lo suelta al procesarla)
                let edit_id = ui.make_persistent_id("text_box_edit");
                let had_focus = ui.memory(|m| m.has_focus(edit_id));
                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                let e = ui.add(
                    egui::TextEdit::multiline(&mut be.shape.text)
                        .id(edit_id)
                        .font(theme::reg((st.text_size * scale * 0.96).clamp(6.0, 160.0)))
                        .desired_width(r.width() - 2.0 * pad as f32)
                        .min_size(r.size())
                        .hint_text(tr("Escribe aquí…", "Type here…"))
                        .frame(egui::Frame::new().fill(bg).stroke(Stroke::new(1.2, BLUE)).inner_margin(egui::Margin::same(pad))),
                );
                if std::mem::take(&mut be.focus) {
                    e.request_focus();
                }
                // Esc termina el cuadro
                if esc && (had_focus || e.has_focus()) {
                    done = true;
                }
            });
        }
        dv.box_edit = Some(be);
        if done {
            push(DrawCmd::BoxDone);
        }
        return true;
    }

    // ---------------- zonas marcadas para censurar
    for (k, r) in &dv.redact {
        if let Some(pr) = page_rect(*k) {
            let rr = Rect::from_min_max(pr.min + vec2(r[0], r[1]) * scale, pr.min + vec2(r[2], r[3]) * scale).intersect(view.expand(4.0));
            if rr.is_positive() {
                painter.rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(200, 30, 30, 50));
                painter.rect_stroke(rr, 0.0, Stroke::new(1.5, Color32::from_rgb(200, 30, 30)), StrokeKind::Inside);
            }
        }
    }

    // el lápiz: los trazos seguidos se guardan juntos, tras una pausa
    if let Some(d) = &dv.draft {
        if let Some(pr) = page_rect(d.page) {
            match d.kind {
                DrawTool::Shape(Kind::Ink) => {
                    let mut strokes = d.strokes.clone();
                    if let Some(l) = strokes.last_mut().filter(|_| d.down) {
                        // tal como quedará al soltar
                        *l = shapes::simplify(l, 0.35 / scale.max(0.5));
                    }
                    let s = Shape { kind: Kind::Ink, strokes, rot: 0.0, style: base.clone(), text: String::new(), external: false };
                    paint(&painter, view, pr, scale, &s);
                }
                DrawTool::Eraser => {}
                _ => {}
            }
        }
        if d.kind == DrawTool::Shape(Kind::Ink) && !d.down {
            if now - d.at > 0.8 || dv.draw_tool != Some(DrawTool::Shape(Kind::Ink)) {
                if let Some(d) = dv.draft.take() {
                    push(DrawCmd::Add(d.page, Box::new(Shape { kind: Kind::Ink, strokes: d.strokes, rot: 0.0, style: base.clone(), text: String::new(), external: false })));
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
        }
    }
    if hand {
        return false;
    }

    // ---------------- forma seleccionada
    let sel = dv.sel_shape.and_then(|(k, i)| all.get(k).and_then(|v| v.iter().find(|x| x.index == i)).map(|x| (k, x.clone())));
    if sel.is_none() {
        dv.sel_shape = None;
        dv.shape_live = None;
    }
    let sel_grab = |pos: Pos2| -> Option<(usize, usize, Grab)> {
        let (k, x) = sel.as_ref()?;
        Some((*k, x.index, grab_at(page_rect(*k)?, scale, &x.shape, pos)?))
    };
    // forma bajo el punto: la de más arriba
    let shape_under = |pos: Pos2| -> Option<(usize, usize)> {
        let (k, _, pt) = locate(pos)?;
        all.get(k)?.iter().rev().find(|x| x.shape.hit(pt, 4.0 / scale)).map(|x| (k, x.index))
    };

    // arrastre en curso de una forma
    if let Some(Drag::Shape { page, index, grab, from, .. }) = dv.drag {
        consumed = true;
        let item = all.get(page).and_then(|v| v.iter().find(|x| x.index == index));
        if let (Some(pr), Some(pos)) = (page_rect(page), resp.interact_pointer_pos()) {
            dv.drag = Some(Drag::Shape { page, index, grab, from, to: at(pr, pos) });
        }
        if let (Some(Drag::Shape { to, .. }), Some(x), Some(pr)) = (dv.drag, item, page_rect(page)) {
            let s = x.shape.dragged(grab, from, to, shift);
            if s.kind == Kind::Stamp || s.external {
                let c = s.frame().corners().map(|c| pr.min + vec2(c[0], c[1]) * scale);
                painter.add(egui::Shape::convex_polygon(c.to_vec(), Color32::from_rgba_unmultiplied(60, 120, 255, 40), Stroke::NONE));
            }
            paint(&painter, view, pr, scale, &s);
            paint_frame(&painter, view, pr, scale, &s);
            match grab {
                Grab::Move => {
                    // guías a lo ancho y alto de la página
                    let g = Stroke::new(1.0, Color32::from_rgb(110, 185, 255));
                    let c = s.frame().corners();
                    let xs = c.iter().map(|p| p[0]);
                    let ys = c.iter().map(|p| p[1]);
                    for v in [xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max)] {
                        let sx = pr.min.x + v * scale;
                        line(&painter, view, pos2(sx, pr.min.y), pos2(sx, pr.max.y), g);
                    }
                    for v in [ys.clone().fold(f32::MAX, f32::min), ys.fold(f32::MIN, f32::max)] {
                        let sy = pr.min.y + v * scale;
                        line(&painter, view, pos2(pr.min.x, sy), pos2(pr.max.x, sy), g);
                    }
                    ctx.set_cursor_icon(egui::CursorIcon::Move);
                }
                Grab::Turn => {
                    let mut a = s.rot.to_degrees().round() as i32 % 360;
                    if a > 180 {
                        a -= 360;
                    }
                    if let Some(pos) = resp.interact_pointer_pos() {
                        crate::viewer::rotate_cursor(ctx, Some(pos));
                        let g = painter.layout_no_wrap(format!("{a}°"), theme::semi(12.0), Color32::WHITE);
                        let r = Rect::from_min_size(pos + vec2(16.0, -14.0), g.size() + vec2(10.0, 4.0));
                        painter.rect_filled(r, 4.0, Color32::from_rgb(40, 60, 110));
                        painter.galley(r.min + vec2(5.0, 2.0), g, Color32::WHITE);
                    }
                }
                _ => ctx.set_cursor_icon(egui::CursorIcon::Crosshair),
            }
            if resp.drag_stopped() {
                dv.drag = None;
                if s != x.shape {
                    push(DrawCmd::Set(page, index, Box::new(s)));
                }
            }
        } else if resp.drag_stopped() {
            dv.drag = None;
        }
        return consumed;
    }

    // ---------------- herramienta activa
    if let Some(tool) = dv.draw_tool {
        // los tiradores de la forma recién hecha siguen funcionando
        let on_sel = hover.and_then(&sel_grab).filter(|g| g.2 != Grab::Move);
        if resp.drag_started_by(primary) {
            if let Some((page, index, grab)) = origin.and_then(&sel_grab) {
                if grab != Grab::Move || !matches!(tool, DrawTool::Shape(Kind::Ink) | DrawTool::Eraser) {
                    if let (Some(pr), Some(o)) = (page_rect(page), origin) {
                        dv.drag = Some(Drag::Shape { page, index, grab, from: at(pr, o), to: at(pr, o) });
                        paint_frame(&painter, view, pr, scale, &sel.as_ref().unwrap().1.shape);
                        return true;
                    }
                }
            }
        }
        if let (Some((k, x)), true) = (&sel, dv.draft.is_none()) {
            if let Some(pr) = page_rect(*k) {
                if let Some(st) = &dv.shape_live {
                    let mut s = x.shape.clone();
                    s.style = st.clone();
                    paint(&painter, view, pr, scale, &s);
                }
                paint_frame(&painter, view, pr, scale, &x.shape);
            }
        }
        if on_sel.is_some() {
            set_cursor(ctx, on_sel.map(|g| g.2), hover, sel.as_ref().map(|s| s.1.shape.rot).unwrap_or(0.0));
        } else if tool != DrawTool::Place && hover.and_then(locate).is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        match tool {
            DrawTool::Place => {
                if let (Some(pl), Some((_, _, _)), Some(pos)) = (&dv.place, hover.and_then(locate), hover) {
                    let r = Rect::from_center_size(pos, vec2(pl.size.0, pl.size.1) * scale);
                    if let Some(t) = &pl.tex {
                        let mut m = egui::Mesh::with_texture(t.id());
                        m.add_rect_with_uv(r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(170));
                        painter.add(egui::Shape::mesh(m));
                    } else if let Spec::Text { label, color, .. } = &*pl.spec {
                        painter.text(r.center(), Align2::CENTER_CENTER, label, theme::semi((20.0 * scale).clamp(6.0, 120.0)), col(*color, 0.7));
                    } else if let Spec::Ink { strokes, color, .. } = &*pl.spec {
                        let all: Vec<P> = strokes.iter().flatten().copied().collect();
                        let lo = all.iter().fold([f32::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
                        let hi = all.iter().fold([f32::MIN; 2], |a, p| [a[0].max(p[0]), a[1].max(p[1])]);
                        let k = r.width() / (hi[0] - lo[0]).max(1.0);
                        for s in strokes {
                            for q in s.windows(2) {
                                let f = |p: P| r.min + vec2(p[0] - lo[0], p[1] - lo[1]) * k;
                                line(&painter, view, f(q[0]), f(q[1]), Stroke::new(1.6, col(*color, 0.7)));
                            }
                        }
                    }
                    painter.rect_stroke(r, 2.0, Stroke::new(1.0, BLUE), StrokeKind::Outside);
                    ctx.set_cursor_icon(egui::CursorIcon::Cell);
                }
                if resp.clicked() {
                    if let Some((k, _, pt)) = resp.interact_pointer_pos().and_then(locate) {
                        push(DrawCmd::PlaceAt(k, pt));
                    }
                }
                return true;
            }
            DrawTool::Eraser => {
                if let Some(pos) = hover.or(resp.interact_pointer_pos()) {
                    painter.circle_filled(pos, RUB, Color32::from_rgba_unmultiplied(255, 255, 255, 120));
                    painter.circle_stroke(pos, RUB, Stroke::new(1.2, Color32::from_gray(90)));
                }
            }
            _ => {}
        }

        // --- por vértices: un clic por punto; doble clic, Intro o clic derecho terminan
        if let DrawTool::Shape(kind) = tool {
            if kind.by_points() {
                let closed = kind != Kind::PolyLine;
                let min = if closed { 3 } else { 2 };
                let mut finish = false;
                if resp.clicked() {
                    if let Some((k, pr, pt)) = resp.interact_pointer_pos().and_then(locate) {
                        match &mut dv.draft {
                            Some(d) if d.page == k => {
                                let v = &mut d.strokes[0];
                                let px = |a: P| ((a[0] - pt[0]).powi(2) + (a[1] - pt[1]).powi(2)).sqrt() * scale;
                                if closed && v.len() >= 3 && px(v[0]) < 9.0 {
                                    finish = true;
                                } else if v.last().map(|l| px(*l) > 3.0).unwrap_or(true) {
                                    v.push(pt);
                                }
                            }
                            Some(_) => {}
                            None if dv.sel_shape.is_some() && shape_under(pr.min + vec2(pt[0], pt[1]) * scale).is_none() && !shift => {
                                dv.sel_shape = None;
                                dv.draft = Some(Draft { page: k, kind: tool, strokes: vec![vec![pt]], at: now, down: false });
                            }
                            None => dv.draft = Some(Draft { page: k, kind: tool, strokes: vec![vec![pt]], at: now, down: false }),
                        }
                    }
                }
                if resp.double_clicked() || resp.secondary_clicked() || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                    finish = true;
                }
                let cur = dv.draft.clone().filter(|d| !d.down);
                if let Some(d) = cur {
                    if finish && d.strokes[0].len() >= min {
                        dv.draft = None;
                        push(DrawCmd::Add(d.page, Box::new(Shape { kind, strokes: d.strokes, rot: 0.0, style: base.clone(), text: String::new(), external: false })));
                    } else if let Some(pr) = page_rect(d.page) {
                        let mut v = d.strokes[0].clone();
                        if let Some(h) = hover {
                            v.push(at(pr, h));
                        }
                        let kind = if v.len() < 3 { Kind::PolyLine } else { kind };
                        let mut st = base.clone();
                        (st.start, st.end) = (0, 0);
                        paint(&painter, view, pr, scale, &Shape { kind, strokes: vec![v], rot: 0.0, style: st, text: String::new(), external: false });
                        for q in &d.strokes[0] {
                            dot(&painter, pr.min + vec2(q[0], q[1]) * scale);
                        }
                    }
                    if !resp.drag_started_by(primary) {
                        return true;
                    }
                }
            }
        }

        // --- arrastrando
        if resp.drag_started_by(primary) {
            if let Some((k, _, pt)) = origin.and_then(locate) {
                dv.sel_shape = None;
                dv.shape_live = None;
                match &mut dv.draft {
                    Some(d) if d.kind == DrawTool::Shape(Kind::Ink) && d.page == k && tool == d.kind => {
                        d.strokes.push(vec![pt]);
                        d.down = true;
                    }
                    Some(d) if d.kind == DrawTool::Shape(Kind::Ink) => {
                        // cambió de página: lo anterior se guarda ya
                        let old = d.clone();
                        push(DrawCmd::Add(old.page, Box::new(Shape { kind: Kind::Ink, strokes: old.strokes, rot: 0.0, style: base.clone(), text: String::new(), external: false })));
                        dv.draft = Some(Draft { page: k, kind: tool, strokes: vec![vec![pt]], at: now, down: true });
                    }
                    _ => dv.draft = Some(Draft { page: k, kind: tool, strokes: vec![vec![pt]], at: now, down: true }),
                }
            }
        }
        let free = matches!(tool, DrawTool::Shape(Kind::Ink) | DrawTool::Eraser);
        if let Some(d) = dv.draft.as_mut().filter(|d| d.down) {
            if let Some(pr) = page_rect(d.page) {
                let clamp = |q: P| [q[0].clamp(0.0, pr.width() / scale), q[1].clamp(0.0, pr.height() / scale)];
                if free {
                    // todos los movimientos del fotograma, no solo el último: el trazo sale más fiel
                    let moves: Vec<Pos2> = ctx.input(|i| i.events.iter().filter_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None }).collect());
                    if let Some(v) = d.strokes.last_mut() {
                        for m in moves {
                            let q = clamp(at(pr, m));
                            if v.last().map(|l| ((l[0] - q[0]).abs() + (l[1] - q[1]).abs()) * scale > 1.0).unwrap_or(true) {
                                v.push(q);
                            }
                        }
                    }
                } else if let Some(pos) = resp.interact_pointer_pos() {
                    let q = clamp(at(pr, pos));
                    d.strokes[0].truncate(1);
                    d.strokes[0].push(q);
                }
                if !free && d.strokes[0].len() == 2 {
                    let (a, b) = (d.strokes[0][0], d.strokes[0][1]);
                    let mut shape = match tool {
                        DrawTool::Shape(Kind::Callout) => shapes::callout(a, b, base),
                        DrawTool::Shape(kind) => shapes::from_drag(kind, a, b, shift, base),
                        _ => shapes::from_drag(Kind::Rect, a, b, false, &Style { stroke: Some([70, 130, 255]), fill: None, width: 1.2 / scale, opacity: 1.0, dash: 0, ..base.clone() }),
                    };
                    if shape.kind == Kind::Polygon || shape.kind == Kind::Cloud || shape.kind == Kind::PolyLine {
                        shape.rot = 0.0;
                        if shape.kind == Kind::PolyLine {
                            shape.strokes[0] = vec![a, b];
                        }
                    }
                    paint(&painter, view, pr, scale, &shape);
                    if resp.drag_stopped() {
                        let page = d.page;
                        dv.draft = None;
                        let r = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
                        match tool {
                            DrawTool::Shape(_) => push(DrawCmd::Add(page, Box::new(shape))),
                            DrawTool::Link => cmds.push(Cmd::LinkNew(page, r)),
                            DrawTool::Field(kind) => cmds.push(Cmd::FieldAdd(page, r, kind)),
                            DrawTool::Redact => dv.redact.push((page, r)),
                            _ => {}
                        }
                        return true;
                    }
                }
            }
            if free && resp.drag_stopped() {
                if let Some(d) = dv.draft.as_mut() {
                    d.down = false;
                    d.at = now;
                    if tool == DrawTool::Eraser {
                        let (page, path) = (d.page, d.strokes.concat());
                        dv.draft = None;
                        push(DrawCmd::Rub(page, path, RUB / scale));
                    } else if let Some(s) = d.strokes.last_mut() {
                        *s = shapes::simplify(s, 0.35 / scale.max(0.5));
                    }
                }
            }
            ctx.request_repaint();
            return true;
        }

        // --- clic sin arrastrar
        if resp.clicked() {
            if let Some((k, _, pt)) = resp.interact_pointer_pos().and_then(locate) {
                match tool {
                    DrawTool::Shape(Kind::Ink) => {
                        let d = dv.draft.get_or_insert(Draft { page: k, kind: tool, strokes: Vec::new(), at: now, down: false });
                        if d.page == k {
                            d.strokes.push(vec![pt]);
                            d.at = now;
                        }
                    }
                    DrawTool::Eraser => push(DrawCmd::Rub(k, vec![pt], RUB / scale)),
                    // con algo seleccionado, un clic fuera solo lo suelta
                    _ if dv.sel_shape.is_some() => {
                        dv.sel_shape = shape_under(resp.interact_pointer_pos().unwrap_or(Pos2::ZERO));
                        dv.shape_live = None;
                    }
                    DrawTool::Shape(Kind::Callout) => push(DrawCmd::Add(k, Box::new(shapes::callout(pt, [pt[0] + 60.0, pt[1] - 50.0], base)))),
                    DrawTool::Shape(kind) if !kind.is_line() && !kind.by_points() => {
                        // tamaño habitual, para quien solo hace clic
                        let (w, h) = match kind {
                            Kind::TextBox => (170.0, 1.2 * base.text_size * 1.2 + 2.0 * shapes::TEXT_PAD),
                            Kind::Check | Kind::Cross | Kind::Plus => (24.0, 24.0),
                            _ => (100.0, 70.0),
                        };
                        push(DrawCmd::Add(k, Box::new(shapes::from_drag(kind, pt, [pt[0] + w, pt[1] + h], false, base))));
                    }
                    DrawTool::Field(kind) => {
                        let (w, h) = kind.default_size();
                        cmds.push(Cmd::FieldAdd(k, [pt[0], pt[1], pt[0] + w, pt[1] + h], kind));
                    }
                    _ => {}
                }
            }
        }
        return true;
    }

    // ---------------- sin herramienta: seleccionar, mover y abrir
    if resp.drag_started_by(primary) {
        if let Some(o) = origin {
            let g = sel_grab(o).or_else(|| shape_under(o).map(|(k, i)| (k, i, Grab::Move)));
            if let Some((page, index, grab)) = g {
                if let Some(pr) = page_rect(page) {
                    select(dv, page, index);
                    dv.drag = Some(Drag::Shape { page, index, grab, from: at(pr, o), to: at(pr, o) });
                    return true;
                }
            }
        }
    }
    if resp.clicked() || resp.secondary_clicked() {
        match resp.interact_pointer_pos().and_then(shape_under) {
            Some((k, i)) => {
                select(dv, k, i);
                consumed = resp.clicked();
            }
            None => {
                dv.sel_shape = None;
                dv.shape_live = None;
            }
        }
    }
    if resp.double_clicked() {
        if let Some((k, i)) = resp.interact_pointer_pos().and_then(shape_under) {
            consumed = true;
            match all.get(k).and_then(|v| v.iter().find(|x| x.index == i)) {
                Some(x) if x.shape.kind.has_text() && !x.shape.external => push(DrawCmd::BoxOpen(k, i)),
                _ => push(DrawCmd::Comment),
            }
        }
    }
    if let Some(pos) = hover {
        if let Some((_, _, g)) = sel_grab(pos) {
            set_cursor(ctx, Some(g), hover, sel.as_ref().map(|s| s.1.shape.rot).unwrap_or(0.0));
            // con el ratón encima, el texto de debajo no se selecciona por accidente
        } else if shape_under(pos).is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    if let Some((k, x)) = &sel {
        if let Some(pr) = page_rect(*k) {
            if let Some(st) = &dv.shape_live {
                let mut s = x.shape.clone();
                s.style = st.clone();
                paint(&painter, view, pr, scale, &s);
            }
            paint_frame(&painter, view, pr, scale, &x.shape);
            // barra de acciones bajo la forma
            let c = x.shape.frame().corners().map(|c| pr.min + vec2(c[0], c[1]) * scale);
            let b = Rect::from_points(&c);
            if b.expand(40.0).intersects(view) && !egui::Popup::is_any_open(ctx) {
                let at = pos2((b.center().x - 74.0).clamp(view.min.x + 4.0, (view.max.x - 156.0).max(view.min.x + 4.0)), (b.max.y + 12.0).clamp(view.min.y + 4.0, view.max.y - 46.0));
                egui::Area::new(egui::Id::unique("shape_bar")).order(egui::Order::Middle).fixed_pos(at).show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(3)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (icon, tip, c) in [
                                (ic::CHAT_TEXT, tr("Comentario (doble clic)", "Comment (double-click)"), DrawCmd::Comment),
                                (ic::COPY, tr("Copiar (Ctrl+C)", "Copy (Ctrl+C)"), DrawCmd::Copy),
                                (ic::COPY_SIMPLE, tr("Duplicar", "Duplicate"), DrawCmd::Duplicate),
                                (ic::TRASH, tr("Eliminar (Supr)", "Delete (Del)"), DrawCmd::Delete),
                            ] {
                                if w::icon_btn(ui, p, icon, 32.0, 17.0, false, true).on_hover_text(tip).clicked() {
                                    push(c);
                                }
                            }
                        });
                    });
                });
            }
        }
    }
    consumed
}

fn select(dv: &mut DocView, page: usize, index: usize) {
    if dv.sel_shape != Some((page, index)) {
        dv.shape_live = None;
    }
    dv.sel_shape = Some((page, index));
    dv.sel_text = None;
    dv.sel_area = None;
    dv.sel_mark = None;
    dv.sel_note = None;
    dv.sel_image = None;
}

fn set_cursor(ctx: &egui::Context, g: Option<Grab>, pos: Option<Pos2>, turned: f32) {
    use egui::CursorIcon as C;
    match g {
        Some(Grab::Turn) => crate::viewer::rotate_cursor(ctx, pos),
        Some(Grab::Vertex(_)) => ctx.set_cursor_icon(C::Crosshair),
        Some(Grab::Handle(h)) => {
            // la dirección del tirador, girada con la forma
            let a = [135.0, 45.0, 45.0, 135.0, 90.0, 90.0, 0.0, 0.0][h.min(7) as usize] - turned.to_degrees();
            let i = ((a / 45.0).round() as i32).rem_euclid(4);
            ctx.set_cursor_icon([C::ResizeHorizontal, C::ResizeNeSw, C::ResizeVertical, C::ResizeNwSe][i as usize]);
        }
        Some(Grab::Move) => ctx.set_cursor_icon(C::Move),
        None => {}
    }
}

// ---------------------------------------------------------------- propiedades

fn end_icon(ui: &egui::Ui, p: &Palette, rect: Rect, end: usize, at_start: bool) {
    let st = Style { stroke: Some([p.text.r(), p.text.g(), p.text.b()]), width: 1.3, start: if at_start { end } else { 0 }, end: if at_start { 0 } else { end }, ..Default::default() };
    let y = rect.center().y;
    let s = Shape { kind: Kind::Line, strokes: vec![vec![[rect.min.x + 14.0, y], [rect.max.x - 14.0, y]]], rot: 0.0, style: st, text: String::new(), external: false };
    let painter = ui.painter().with_clip_rect(rect);
    paint(&painter, rect, Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)), 1.0, &s);
}

/// Controles de aspecto de una forma. Devuelve (algo cambió, hay que aplicarlo ya).
pub fn style_ui(ui: &mut egui::Ui, p: &Palette, kind: Kind, st: &mut Style) -> (bool, bool) {
    let before = st.clone();
    let mut hold = false;
    let label = |ui: &mut egui::Ui, t: &str| {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(t).font(theme::reg(12.0)).color(p.muted));
    };
    let swatches = |ui: &mut egui::Ui, cur: &mut Option<[u8; 3]>, none: bool| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
            if none {
                let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                let q = r.shrink(5.0);
                ui.painter().rect_filled(q, 4.0, Color32::WHITE);
                ui.painter().line_segment([q.left_bottom(), q.right_top()], Stroke::new(1.6, Color32::from_rgb(220, 50, 50)));
                ui.painter().rect_stroke(q, 4.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
                if cur.is_none() {
                    ui.painter().rect_stroke(r, 7.0, Stroke::new(2.0, p.accent), StrokeKind::Inside);
                }
                if resp.on_hover_text(tr("Ninguno", "None")).clicked() {
                    *cur = None;
                }
            }
            for c in crate::side::MARK_COLORS.into_iter().chain([Color32::BLACK, Color32::WHITE]) {
                let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                let v = [c.r(), c.g(), c.b()];
                if *cur == Some(v) {
                    ui.painter().rect_stroke(r, 7.0, Stroke::new(2.0, p.accent), StrokeKind::Inside);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, 7.0, p.hover);
                }
                ui.painter().rect_filled(r.shrink(5.0), 4.0, c);
                ui.painter().rect_stroke(r.shrink(5.0), 4.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
                if resp.clicked() {
                    *cur = Some(v);
                }
            }
            // sin sub-contenedor: dentro de uno no salta de línea y ensancharía el panel
            let v = cur.unwrap_or([255, 255, 255]);
            let mut c = Color32::from_rgb(v[0], v[1], v[2]);
            let r = ui.color_edit_button_srgba(&mut c).on_hover_text(tr("Otro color", "Custom color"));
            if r.changed() {
                *cur = Some([c.r(), c.g(), c.b()]);
            }
        });
    };
    if kind != Kind::Stamp {
        label(ui, if kind.has_text() { tr("Borde", "Border") } else { tr("Color de línea", "Line color") });
        swatches(ui, &mut st.stroke, kind.has_fill() && !kind.is_line());
        if kind.has_fill() {
            label(ui, tr("Relleno", "Fill"));
            swatches(ui, &mut st.fill, true);
        }
        if kind.has_text() {
            label(ui, tr("Texto", "Text"));
            let mut c = Some(st.text_color);
            swatches(ui, &mut c, false);
            st.text_color = c.unwrap_or(st.text_color);
            ui.horizontal(|ui| {
                ui.label(tr("Tamaño", "Size"));
                let r = ui.add(egui::DragValue::new(&mut st.text_size).range(5.0..=96.0).speed(0.2).max_decimals(1).suffix(" pt"));
                hold |= r.dragged();
            });
        }
    }
    label(ui, tr("Opacidad", "Opacity"));
    ui.spacing_mut().slider_width = 150.0;
    // en enteros: el deslizador redondea y con decimales daría «cambiado» en cada fotograma
    let shown = (st.opacity * 100.0).round();
    let mut pct = shown;
    let r = ui.add(egui::Slider::new(&mut pct, 5.0..=100.0).suffix(" %").max_decimals(0));
    hold |= r.dragged();
    if (pct - shown).abs() >= 0.5 {
        st.opacity = pct / 100.0;
    }
    if kind != Kind::Stamp {
        label(ui, tr("Grosor", "Thickness"));
        let r = ui.add(egui::Slider::new(&mut st.width, 0.25..=20.0).suffix(" pt").step_by(0.25).max_decimals(2));
        hold |= r.dragged();
        if kind != Kind::Ink {
            label(ui, tr("Tipo de línea", "Line style"));
            let sample = |ui: &egui::Ui, r: Rect, i: usize| {
                let (a, b) = (r.min.x + 10.0, r.max.x - 10.0);
                let y = r.center().y;
                let d = shapes::DASHES[i];
                let c = Stroke::new(1.8, p.text);
                if d.is_empty() {
                    ui.painter().line_segment([pos2(a, y), pos2(b, y)], c);
                } else {
                    let (mut x, mut k) = (a, 0);
                    while x < b {
                        let l = d[k % d.len()] * 2.2;
                        if k % 2 == 0 {
                            ui.painter().line_segment([pos2(x, y), pos2((x + l).min(b), y)], c);
                        }
                        x += l;
                        k += 1;
                    }
                }
            };
            pick(ui, p, "dash", 200.0, st.dash, shapes::DASHES.len(), &sample, &mut st.dash);
        }
        if matches!(kind, Kind::Line | Kind::Arrow | Kind::PolyLine) {
            label(ui, tr("Comienzo y final de la línea", "Line start and end"));
            let draw = |start: bool| move |ui: &egui::Ui, r: Rect, i: usize| {
                end_icon(ui, p, r, i, start);
            };
            pick(ui, p, "start", 200.0, st.start, shapes::ENDS.len(), &draw(true), &mut st.start);
            pick(ui, p, "end", 200.0, st.end, shapes::ENDS.len(), &draw(false), &mut st.end);
        }
    }
    // mientras se arrastra un selector de color o un deslizador solo se previsualiza
    let down = ui.input(|i| i.pointer.any_down());
    (*st != before, !hold && !down)
}

/// Desplegable cuyas opciones son dibujos.
#[allow(clippy::too_many_arguments)]
fn pick(ui: &mut egui::Ui, p: &Palette, id: &str, wd: f32, cur: usize, n: usize, draw: &dyn Fn(&egui::Ui, Rect, usize), out: &mut usize) {
    ui.push_id(id, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(wd, 28.0), Sense::click());
        ui.painter().rect_filled(r, 7.0, if resp.hovered() { p.hover } else { p.card });
        ui.painter().rect_stroke(r, 7.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
        draw(ui, Rect::from_min_max(r.min, r.max - vec2(22.0, 0.0)), cur);
        ui.painter().text(pos2(r.max.x - 13.0, r.center().y), Align2::CENTER_CENTER, ic::CARET_DOWN, theme::icon(12.0), p.muted);
        egui::Popup::menu(&resp).show(|ui| {
            for i in 0..n {
                let (r, resp) = ui.allocate_exact_size(vec2(wd - 10.0, 26.0), Sense::click());
                if i == cur || resp.hovered() {
                    ui.painter().rect_filled(r, 6.0, if i == cur { p.accent_soft } else { p.hover });
                }
                draw(ui, r, i);
                if resp.clicked() {
                    *out = i;
                    ui.close();
                }
            }
        });
    });
}

// ---------------------------------------------------------------- órdenes

impl App {
    /// Guarda lo que se esté dibujando con el lápiz o escribiendo en un cuadro de texto.
    pub fn flush_draw(&mut self, ctx: &egui::Context) {
        if self.cur().map(|d| d.box_edit.is_some()).unwrap_or(false) {
            self.draw_cmd(ctx, DrawCmd::BoxDone);
        }
        let style = self.shape_style.clone();
        let Some(dv) = self.cur_mut() else { return };
        let ink = matches!(&dv.draft, Some(d) if d.kind == DrawTool::Shape(Kind::Ink) && !d.strokes.is_empty());
        if ink {
            if let Some(d) = dv.draft.take() {
                self.put_shape(ctx, d.page, None, &Shape { kind: Kind::Ink, strokes: d.strokes, rot: 0.0, style, text: String::new(), external: false });
            }
        } else {
            dv.draft = None;
        }
    }

    fn put_shape(&mut self, ctx: &egui::Context, page: usize, index: Option<usize>, s: &Shape) -> Option<usize> {
        let dv = self.cur_mut()?;
        let info = dv.doc.pages.get(page).copied()?;
        match dv.doc.edit(|ed, std| shapes::put(ed, page, index, s, &info, std)) {
            Ok(i) => Some(i),
            Err(e) => {
                self.fail(ctx, crate::app::edit_error(&e));
                None
            }
        }
    }

    pub fn draw_cmd(&mut self, ctx: &egui::Context, cmd: DrawCmd) {
        match cmd {
            DrawCmd::Tool(t) => {
                self.flush_draw(ctx);
                let Some(dv) = self.cur_mut() else { return };
                let on = dv.draw_tool != Some(t);
                dv.drop_draw();
                if !on {
                    return;
                }
                dv.draw_tool = Some(t);
                dv.edit_all = false;
                dv.add_text = false;
                dv.mark_tool = None;
                dv.note_tool = false;
                dv.editing = None;
                dv.sel_text = None;
                dv.sel_area = None;
                dv.sel_mark = None;
                dv.sel_note = None;
                dv.sel_image = None;
                dv.tool = Tool::Select;
                if matches!(t, DrawTool::Shape(_)) {
                    dv.show_props = true;
                }
                if !dv.doc.show_annots {
                    self.run(ctx, Cmd::ToggleAnnots);
                }
                let text = match t {
                    DrawTool::Shape(Kind::Ink) => tr("Dibuja con el botón pulsado. Esc para terminar.", "Draw with the button held. Esc to finish."),
                    DrawTool::Shape(k) if k.by_points() => tr("Haz clic en cada vértice; doble clic o Intro para terminar.", "Click each vertex; double-click or Enter to finish."),
                    DrawTool::Shape(Kind::Callout) => tr("Arrastra desde lo que quieres señalar hasta donde irá el texto.", "Drag from what you want to point at to where the text goes."),
                    DrawTool::Shape(_) => tr("Arrastra para dibujar. Mayús la hace regular. Esc para terminar.", "Drag to draw. Shift keeps it regular. Esc to finish."),
                    DrawTool::Eraser => tr("Pasa el borrador por encima de los dibujos hechos a mano.", "Rub over freehand drawings to erase them."),
                    DrawTool::Link => tr("Arrastra sobre la zona que será el enlace.", "Drag over the area that will be the link."),
                    DrawTool::Redact => tr("Marca las zonas que quieres ocultar para siempre y pulsa «Aplicar censura».", "Mark the areas to hide forever, then press “Apply Redaction”."),
                    DrawTool::Field(_) => tr("Arrastra donde quieras poner el campo.", "Drag where you want the field."),
                    DrawTool::Place => return,
                };
                self.say(ctx, text);
                self.tool_hint = Some(text.to_string());
            }
            DrawCmd::Add(page, s) => {
                // el dibujo se hizo con el estilo del panel
                let kind = s.kind;
                if s.kind.has_text() {
                    if let Some(dv) = self.cur_mut() {
                        let mut s = *s;
                        // sin borde ni relleno también se puede: el cuadro se ve mientras se escribe
                        s.text = String::new();
                        dv.box_edit = Some(BoxEdit { page, index: None, shape: s, focus: true });
                    }
                    return;
                }
                let mut s = *s;
                if kind == Kind::Ink {
                    s.strokes.retain(|v| !v.is_empty());
                    (s.style.start, s.style.end, s.style.dash, s.style.fill) = (0, 0, 0, None);
                }
                if s.style.stroke.is_none() && (s.style.fill.is_none() || !kind.has_fill()) {
                    // no se vería nada
                    s.style.stroke = Style::default().stroke;
                }
                if let Some(i) = self.put_shape(ctx, page, None, &s) {
                    if let Some(dv) = self.cur_mut() {
                        // el lápiz sigue dibujando; las demás quedan seleccionadas
                        dv.sel_shape = (kind != Kind::Ink).then_some((page, i));
                    }
                }
            }
            DrawCmd::Set(page, index, s) => {
                let mut s = *s;
                if s.kind.has_text() && !s.external {
                    // al estrechar el cuadro, crece lo necesario para que el texto quepa
                    self.grow_box(&mut s);
                }
                if self.put_shape(ctx, page, Some(index), &s).is_some() {
                    if let Some(dv) = self.cur_mut() {
                        dv.sel_shape = Some((page, index));
                    }
                }
            }
            DrawCmd::Style(st, commit) => {
                self.shape_style = Style { start: 0, end: 0, ..st.clone() };
                let Some(dv) = self.cur_mut() else { return };
                let Some(x) = dv.selected_shape() else { return };
                if !commit {
                    dv.shape_live = Some(st);
                    return;
                }
                dv.shape_live = None;
                if x.shape.style != st {
                    let Some((page, index)) = dv.sel_shape else { return };
                    self.draw_cmd(ctx, DrawCmd::Set(page, index, Box::new(Shape { style: st, ..x.shape })));
                }
            }
            DrawCmd::Delete => {
                let Some(dv) = self.cur_mut() else { return };
                let Some((page, index)) = dv.sel_shape.take() else { return };
                dv.shape_live = None;
                dv.note_pop = None;
                if let Err(e) = dv.doc.edit(|ed, _| crate::notes::delete(ed, page, index)) {
                    self.fail(ctx, e);
                }
            }
            DrawCmd::Copy => {
                let Some(dv) = self.cur_mut() else { return };
                let Some(x) = dv.selected_shape() else { return };
                if x.shape.external || x.shape.kind == Kind::Stamp {
                    self.say(ctx, tr("Los sellos no se copian: vuelve a ponerlo desde el menú «Sello»", "Stamps can't be copied: place it again from the “Stamp” menu"));
                    return;
                }
                self.shape_clip = Some(x.shape);
                self.clip = None;
                ctx.copy_text("SlimePDF".into());
                self.say(ctx, tr("Forma copiada. Ctrl+V la pega.", "Shape copied. Ctrl+V pastes it."));
            }
            DrawCmd::Duplicate => {
                let Some(dv) = self.cur_mut() else { return };
                let (Some(x), Some((page, _))) = (dv.selected_shape(), dv.sel_shape) else { return };
                if x.shape.external || x.shape.kind == Kind::Stamp {
                    return self.draw_cmd(ctx, DrawCmd::Copy);
                }
                let mut s = x.shape;
                s.translate([14.0, 14.0]);
                if let (Some(i), Some(dv)) = (self.put_shape(ctx, page, None, &s), self.cur_mut()) {
                    dv.sel_shape = Some((page, i));
                }
            }
            DrawCmd::Comment => {
                let Some((page, index)) = self.cur().and_then(|d| d.sel_shape) else { return };
                self.run(ctx, Cmd::NoteOpen(page, index));
            }
            DrawCmd::Rub(page, path, r) => {
                self.flush_draw(ctx);
                let Some(dv) = self.cur_mut() else { return };
                let Some(info) = dv.doc.pages.get(page).copied() else { return };
                let mut set: Vec<(usize, Shape)> = Vec::new();
                let mut gone: Vec<usize> = Vec::new();
                for x in dv.shapes().get(page).into_iter().flatten().filter(|x| x.shape.kind == Kind::Ink) {
                    if let Some(rest) = shapes::rub_out(&x.shape.strokes, &path, r + x.shape.style.width / 2.0) {
                        if rest.is_empty() {
                            gone.push(x.index);
                        } else {
                            set.push((x.index, Shape { strokes: rest, ..x.shape.clone() }));
                        }
                    }
                }
                if set.is_empty() && gone.is_empty() {
                    return;
                }
                let res = dv.doc.edit(|ed, std| {
                    for (i, s) in &set {
                        shapes::put(ed, page, Some(*i), s, &info, std)?;
                    }
                    // de atrás adelante: al borrar una, las siguientes cambian de sitio
                    gone.sort();
                    for i in gone.iter().rev() {
                        crate::notes::delete(ed, page, *i)?;
                    }
                    Ok(())
                });
                if let Err(e) = res {
                    self.fail(ctx, e);
                }
            }
            DrawCmd::BoxOpen(page, index) => {
                let Some(dv) = self.cur_mut() else { return };
                if let Some(x) = dv.shape_at(page, index) {
                    dv.box_edit = Some(BoxEdit { page, index: Some(index), shape: x.shape, focus: true });
                    dv.sel_shape = Some((page, index));
                }
            }
            DrawCmd::BoxDone => {
                let Some(be) = self.cur_mut().and_then(|d| d.box_edit.take()) else { return };
                let mut s = be.shape;
                s.text = s.text.trim_end().to_string();
                if s.text.is_empty() {
                    // un cuadro vacío no se deja; si ya existía, se queda como estaba
                    return;
                }
                if s.text.chars().any(|c| c != '\n' && crate::pdfedit::winansi_byte(c).is_none()) {
                    self.say(ctx, tr("Algún carácter no se puede escribir en el cuadro y saldrá como «?»", "Some characters can't be written in the box and will show as “?”"));
                }
                self.grow_box(&mut s);
                if let (Some(i), Some(dv)) = (self.put_shape(ctx, be.page, be.index, &s), self.cur_mut()) {
                    dv.sel_shape = Some((be.page, i));
                }
            }
            DrawCmd::StampText(i) => {
                let (es, en, color, dated) = STAMPS[i.min(STAMPS.len() - 1)];
                let sub = if dated { format!("{} · {}", crate::notes::author(), chrono::Local::now().format("%d/%m/%Y %H:%M")) } else { String::new() };
                self.arm(ctx, Spec::Text { label: tr(es, en).into(), sub, color }, false);
            }
            DrawCmd::StampImage | DrawCmd::AddImage => {
                let content = matches!(cmd, DrawCmd::AddImage);
                let Some(path) = self.file_dialog().add_filter(tr("Imágenes", "Images"), crate::engine::IMAGE_EXTS).pick_file() else { return };
                match crate::engine::load_image(&path) {
                    Ok(img) => self.arm(ctx, Spec::Image(img), content),
                    Err(e) => self.fail(ctx, format!("{}: {e}", tr("No se pudo leer la imagen", "Could not read the image"))),
                }
            }
            DrawCmd::PlaceAt(page, at) => {
                let Some(dv) = self.cur_mut() else { return };
                let (Some(pl), Some(info)) = (dv.place.clone(), dv.doc.pages.get(page).copied()) else { return };
                if pl.content {
                    let Spec::Image(img) = &*pl.spec else { return };
                    // dentro de la página, y sin ocupar más que ella
                    let k = (info.w * 0.9 / pl.size.0).min(info.h * 0.9 / pl.size.1).min(1.0);
                    let (wd, ht) = (pl.size.0 * k, pl.size.1 * k);
                    let x = (at[0] - wd / 2.0).clamp(0.0, (info.w - wd).max(0.0));
                    let y = (at[1] - ht / 2.0).clamp(0.0, (info.h - ht).max(0.0));
                    let r = [x, y, x + wd, y + ht];
                    match dv.doc.edit(|ed, _| crate::pagedecor::add_image(ed, page, r, img, &info)) {
                        Ok(()) => {
                            dv.drop_draw();
                            let pdf = info.rect_to_pdf(r);
                            dv.sel_image = Some(crate::objects::ImgSel { page, op: usize::MAX, pdf, disp: r });
                            self.run(ctx, Cmd::ImageEdit);
                        }
                        Err(e) => self.fail(ctx, crate::app::edit_error(&e)),
                    }
                    return;
                }
                match dv.doc.edit(|ed, std| shapes::stamp(ed, page, at, &pl.spec, &info, std)) {
                    Ok(i) => {
                        dv.drop_draw();
                        dv.sel_shape = Some((page, i));
                    }
                    Err(e) => self.fail(ctx, crate::app::edit_error(&e)),
                }
            }
            DrawCmd::RedactClear => {
                if let Some(dv) = self.cur_mut() {
                    dv.redact.clear();
                }
            }
        }
    }

    /// Deja preparado un sello, una firma o una imagen para ponerla con un clic.
    pub fn arm(&mut self, ctx: &egui::Context, spec: Spec, content: bool) {
        self.flush_draw(ctx);
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let size = spec.size(&|b: &str| crate::engine::std_widths(pdfium, b));
        let tex = if let Spec::Image(i) = &spec {
            let t = i.thumbnail(700, 700).to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([t.width() as usize, t.height() as usize], t.as_raw());
            Some(ctx.load_texture("place", ci, egui::TextureOptions::LINEAR))
        } else {
            None
        };
        if self.cur().map(|d| d.draw_tool.is_some()).unwrap_or(false) {
            if let Some(dv) = self.cur_mut() {
                dv.drop_draw();
            }
        }
        self.draw_cmd(ctx, DrawCmd::Tool(DrawTool::Place));
        if let Some(dv) = self.cur_mut() {
            dv.place = Some(Place { spec: Rc::new(spec), size, tex, content });
            self.say(ctx, tr("Haz clic donde quieras ponerlo. Esc para cancelar.", "Click where you want to place it. Esc to cancel."));
        }
    }

    /// Alarga un cuadro de texto por abajo hasta que quepa lo escrito.
    fn grow_box(&self, s: &mut Shape) {
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let Some(widths) = crate::engine::std_widths(pdfium, "Helvetica") else { return };
        let f = s.frame();
        let (w, h) = (f.b[2] - f.b[0], f.b[3] - f.b[1]);
        let need = shapes::text_height(&s.text, &widths, s.style.text_size, w);
        if need > h + 0.1 {
            let (a, b) = (f.at(0.0, 1.0), f.at(0.0, need / h.max(0.1)));
            *s = s.dragged(Grab::Handle(5), a, b, false);
        }
    }

    /// Pega la forma copiada en la página que se está viendo.
    pub fn paste_shape(&mut self, ctx: &egui::Context) -> bool {
        let Some(mut s) = self.shape_clip.clone() else { return false };
        let Some(dv) = self.cur() else { return false };
        let page = dv.current.min(dv.doc.page_count().saturating_sub(1));
        s.translate([14.0, 14.0]);
        self.shape_clip = Some(s.clone());
        if let (Some(i), Some(dv)) = (self.put_shape(ctx, page, None, &s), self.cur_mut()) {
            dv.sel_shape = Some((page, i));
        }
        true
    }
}
