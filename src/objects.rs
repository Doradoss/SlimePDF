//! Objetos sobre la página que no son texto: notas (y comentarios de marcas) e imágenes.
//!
//! `layer` se llama desde el visor antes que las herramientas de texto. Se ocupa de pasar el
//! ratón por encima (globo con la nota), seleccionar, mover y cambiar de tamaño, y dibuja la
//! ventana de la nota abierta y la barra de la imagen seleccionada. Devuelve `true` cuando se
//! queda con el clic o el arrastre, para que el resto del visor no lo use.

use crate::app::{Cmd, DocView, Drag};
use crate::engine::PageInfo;
use crate::i18n::tr;
use crate::icons as ic;
use crate::notes::{Kind, Note};
use crate::theme::{self, Palette};
use crate::widgets as w;
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind};
use std::rc::Rc;

/// Color de las notas nuevas.
pub const NOTE_YELLOW: [u8; 3] = [255, 226, 0];

#[derive(Clone, Debug, PartialEq)]
pub struct ImgBox {
    /// Operador que la pinta (ver `Editor::images`).
    pub op: usize,
    /// Caja PDF [izq, abajo, der, arriba].
    pub pdf: [f32; 4],
    /// Caja en la página [izq, arriba, der, abajo] (puntos, origen arriba a la izquierda).
    pub disp: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImgSel {
    pub page: usize,
    pub op: usize,
    pub pdf: [f32; 4],
    pub disp: [f32; 4],
}

/// Ventana abierta de una nota o del comentario de una marca.
#[derive(Clone, Debug)]
pub struct NotePop {
    pub page: usize,
    pub index: usize,
    pub kind: Kind,
    /// Lo que hay escrito ahora en el cuadro de texto.
    pub text: String,
    /// Lo que hay guardado en el PDF.
    pub saved: String,
    pub reply: String,
    /// Poner el cursor en el cuadro de texto en el próximo fotograma.
    pub focus: bool,
}

impl NotePop {
    pub fn new(page: usize, index: usize, kind: Kind, text: String) -> Self {
        // una nota recién creada (sin texto) se abre lista para escribir
        let focus = text.is_empty();
        NotePop { page, index, kind, saved: text.clone(), text, reply: String::new(), focus }
    }
}

fn disp_rect(info: &PageInfo, r: [f32; 4]) -> [f32; 4] {
    let (a, b) = (info.to_disp(r[0], r[1]), info.to_disp(r[2], r[3]));
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

impl DocView {
    /// Notas de todo el documento (se recalculan solo cuando el documento cambia).
    pub fn notes(&mut self) -> Rc<Vec<Vec<Note>>> {
        if let Some((rev, n)) = &self.notes_cache {
            if *rev == self.doc.revision {
                return n.clone();
            }
        }
        let n = Rc::new(self.doc.notes().unwrap_or_default());
        self.notes_cache = Some((self.doc.revision, n.clone()));
        n
    }

    /// Imágenes de una página (se recalculan solo cuando el documento cambia).
    pub fn page_images(&mut self, page: usize) -> Rc<Vec<ImgBox>> {
        if let Some((rev, v)) = self.img_cache.get(&page) {
            if *rev == self.doc.revision {
                return v.clone();
            }
        }
        let info = self.doc.pages.get(page).copied();
        let list: Vec<ImgBox> = match (info, self.doc.images(page)) {
            (Some(info), Ok(v)) => v
                .into_iter()
                .map(|(op, r)| {
                    let pdf = [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32];
                    ImgBox { op, pdf, disp: disp_rect(&info, pdf) }
                })
                // las que apenas ocupan sitio (puntos, líneas) no se pueden seleccionar bien
                .filter(|b| b.disp[2] - b.disp[0] > 2.0 && b.disp[3] - b.disp[1] > 2.0)
                .collect(),
            _ => Vec::new(),
        };
        let v = Rc::new(list);
        self.img_cache.insert(page, (self.doc.revision, v.clone()));
        v
    }
}

/// Puntos de los ocho tiradores: esquinas (0 arriba-izq, 1 arriba-der, 2 abajo-izq, 3 abajo-der)
/// y lados (4 arriba, 5 abajo, 6 izquierda, 7 derecha).
fn handles(r: Rect) -> [Pos2; 8] {
    [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom(), r.center_top(), r.center_bottom(), r.left_center(), r.right_center()]
}

/// Caja de la imagen tras arrastrar un tirador `d` puntos. Las esquinas conservan la
/// proporción; los lados estiran en un solo sentido; 8 = mover.
fn resized(r: [f32; 4], handle: u8, d: (f32, f32)) -> [f32; 4] {
    let min = 4.0;
    let (w, h) = ((r[2] - r[0]).max(0.01), (r[3] - r[1]).max(0.01));
    match handle {
        8 => [r[0] + d.0, r[1] + d.1, r[2] + d.0, r[3] + d.1],
        4 => [r[0], (r[1] + d.1).min(r[3] - min), r[2], r[3]],
        5 => [r[0], r[1], r[2], (r[3] + d.1).max(r[1] + min)],
        6 => [(r[0] + d.0).min(r[2] - min), r[1], r[2], r[3]],
        7 => [r[0], r[1], (r[2] + d.0).max(r[0] + min), r[3]],
        _ => {
            // esquina: la contraria queda fija
            let (sx, sy) = match handle {
                0 => (-1.0, -1.0),
                1 => (1.0, -1.0),
                2 => (-1.0, 1.0),
                _ => (1.0, 1.0),
            };
            let s = ((w + sx * d.0) / w).max((h + sy * d.1) / h).max(min / w.min(h));
            let (nw, nh) = (w * s, h * s);
            let x0 = if sx < 0.0 { r[2] - nw } else { r[0] };
            let y0 = if sy < 0.0 { r[3] - nh } else { r[1] };
            [x0, y0, x0 + nw, y0 + nh]
        }
    }
}

/// Icono pequeño de comentario (sobre las marcas que tienen texto).
fn badge(painter: &egui::Painter, at: Pos2, color: Color32) {
    let r = Rect::from_min_size(at, vec2(11.0, 9.0));
    painter.rect_filled(r, 2.0, color);
    painter.rect_stroke(r, 2.0, Stroke::new(0.8, Color32::from_gray(60)), StrokeKind::Inside);
    for k in 0..2 {
        let y = r.min.y + 3.0 + k as f32 * 2.6;
        painter.line_segment([pos2(r.min.x + 2.5, y), pos2(r.max.x - 2.5, y)], Stroke::new(0.8, Color32::from_gray(60)));
    }
}

#[allow(clippy::too_many_arguments)]
pub fn layer(
    ctx: &egui::Context,
    ui: &egui::Ui,
    p: &Palette,
    dv: &mut DocView,
    shown: &[(usize, Rect)],
    scale: f32,
    view: Rect,
    resp: &egui::Response,
    cmds: &mut Vec<Cmd>,
    hand: bool,
) -> bool {
    let mut consumed = false;
    let painter = ui.painter().with_clip_rect(view);
    let locate = |pos: Pos2| shown.iter().find(|(_, r)| r.contains(pos)).map(|(k, r)| (*k, ((pos.x - r.min.x) / scale, (pos.y - r.min.y) / scale)));
    let page_rect = |k: usize| shown.iter().find(|(pk, _)| *pk == k).map(|(_, r)| *r);
    let to_screen = |pr: Rect, r: [f32; 4]| Rect::from_min_max(pr.min + vec2(r[0], r[1]) * scale, pr.min + vec2(r[2], r[3]) * scale);
    let edit = dv.edit_all;
    let hover = resp.hover_pos();
    let origin = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());

    // ---------------- notas y marcas comentadas en pantalla
    struct Hit {
        page: usize,
        note: Note,
        rect: Rect,
    }
    // con los comentarios ocultos no hay notas ni marcas con las que interactuar
    let all = if dv.doc.show_annots { dv.notes() } else { Rc::new(Vec::new()) };
    let mut hits: Vec<Hit> = Vec::new();
    for (k, pr) in shown {
        let Some(info) = dv.doc.pages.get(*k).copied() else { continue };
        for n in all.get(*k).into_iter().flatten() {
            hits.push(Hit { page: *k, note: n.clone(), rect: to_screen(*pr, disp_rect(&info, n.rect)) });
        }
    }
    let note_at = |pos: Pos2| hits.iter().rev().find(|h| h.note.kind == Kind::Note && h.rect.expand(2.0).contains(pos));
    let mark_at = |pos: Pos2| hits.iter().rev().find(|h| h.note.kind == Kind::Mark && h.rect.contains(pos));

    // las marcas con comentario llevan un icono pequeño al principio
    for h in hits.iter().filter(|h| h.note.kind != Kind::Note && (!h.note.text.is_empty() || !h.note.replies.is_empty())) {
        let c = h.note.color;
        badge(&painter, h.rect.left_top() + vec2(-4.0, -8.0), Color32::from_rgb(c[0], c[1], c[2]));
    }

    // ---------------- herramienta «Nota»
    if dv.note_tool && !hand {
        if hover.and_then(locate).is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Cell);
        }
        if resp.clicked() {
            if let Some((k, pt)) = resp.interact_pointer_pos().and_then(locate) {
                cmds.push(Cmd::AddNote(k, pt));
            }
            return true;
        }
    }

    // ---------------- arrastres en curso (notas e imágenes)
    if resp.dragged_by(egui::PointerButton::Primary) {
        if let (Some(drag), Some(pos)) = (dv.drag, resp.interact_pointer_pos()) {
            match drag {
                Drag::Note { page, index, from, .. } => {
                    if let Some(pr) = page_rect(page) {
                        dv.drag = Some(Drag::Note { page, index, from, to: ((pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale) });
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    consumed = true;
                }
                Drag::Image { page, handle, from, .. } => {
                    if let Some(pr) = page_rect(page) {
                        dv.drag = Some(Drag::Image { page, handle, from, to: ((pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale) });
                    }
                    consumed = true;
                }
                _ => {}
            }
        }
    }
    if resp.drag_stopped() {
        match dv.drag {
            Some(Drag::Note { page, index, from, to }) => {
                dv.drag = None;
                if (to.0 - from.0).abs() + (to.1 - from.1).abs() > 1.0 {
                    if let (Some(n), Some(info)) = (all.get(page).and_then(|v| v.iter().find(|n| n.index == index)), dv.doc.pages.get(page).copied()) {
                        let r = disp_rect(&info, n.rect);
                        cmds.push(Cmd::NoteMove(page, index, (r[0] + to.0 - from.0, r[1] + to.1 - from.1)));
                    }
                }
                consumed = true;
            }
            Some(Drag::Image { handle, from, to, .. }) => {
                dv.drag = None;
                if let Some(s) = dv.sel_image.clone() {
                    let new = resized(s.disp, handle, (to.0 - from.0, to.1 - from.1));
                    if new.iter().zip(s.disp.iter()).any(|(a, b)| (a - b).abs() > 0.5) {
                        cmds.push(Cmd::ImageSet(s.disp, new));
                    }
                }
                consumed = true;
            }
            _ => {}
        }
    }

    // ---------------- la imagen seleccionada sigue existiendo (tras un cambio cambia su operador)
    if let Some(s) = dv.sel_image.clone() {
        let imgs = dv.page_images(s.page);
        let near = |b: &ImgBox| b.pdf.iter().zip(s.pdf.iter()).all(|(a, c)| (a - c).abs() < 1.0);
        dv.sel_image = imgs.iter().find(|b| b.op == s.op && near(b)).or_else(|| imgs.iter().find(|b| near(b))).map(|b| ImgSel { page: s.page, op: b.op, pdf: b.pdf, disp: b.disp });
    }

    // ¿hay texto bajo el punto? (entonces el clic es para el texto y no para una imagen)
    let text_at = |dv: &mut DocView, k: usize, pt: (f32, f32)| -> bool {
        if edit {
            match dv.session.as_ref().filter(|s| s.page == k) {
                Some(s) => s.geom.hit(pt).is_some(),
                None => matches!(dv.edit_geo.get(&k).map(|g| &**g), Some(Ok(g)) if g.hit(pt).is_some()),
            }
        } else {
            dv.page_chars(k).iter().any(|c| pt.0 >= c.r[0] - 1.0 && pt.0 <= c.r[2] + 1.0 && pt.1 >= c.r[1] - 1.0 && pt.1 <= c.r[3] + 1.0)
        }
    };
    let image_at = |dv: &mut DocView, k: usize, pt: (f32, f32)| -> Option<ImgSel> {
        let imgs = dv.page_images(k);
        // la más pequeña de las que hay debajo (la de encima suele ser la de delante)
        imgs.iter()
            .filter(|b| pt.0 >= b.disp[0] && pt.0 <= b.disp[2] && pt.1 >= b.disp[1] && pt.1 <= b.disp[3])
            .min_by(|a, b| ((a.disp[2] - a.disp[0]) * (a.disp[3] - a.disp[1])).total_cmp(&((b.disp[2] - b.disp[0]) * (b.disp[3] - b.disp[1]))))
            .map(|b| ImgSel { page: k, op: b.op, pdf: b.pdf, disp: b.disp })
    };
    let sel_handle = |dv: &DocView, pos: Pos2| -> Option<u8> {
        let s = dv.sel_image.as_ref()?;
        let r = to_screen(page_rect(s.page)?, s.disp);
        if let Some(h) = handles(r).iter().position(|h| h.distance(pos) < 7.0) {
            return Some(h as u8);
        }
        r.contains(pos).then_some(8)
    };

    if !hand && !consumed {
        // cursor
        if let Some(pos) = hover {
            if note_at(pos).is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            } else if edit {
                match sel_handle(dv, pos) {
                    Some(0 | 3) => ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe),
                    Some(1 | 2) => ctx.set_cursor_icon(egui::CursorIcon::ResizeNeSw),
                    Some(4 | 5) => ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical),
                    Some(6 | 7) => ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
                    Some(_) => ctx.set_cursor_icon(egui::CursorIcon::Move),
                    None => {}
                }
            }
        }
        // empezar a arrastrar: una nota, o (en «Editar todo») una imagen
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(pos) = origin {
                if let Some(h) = note_at(pos) {
                    if let Some((_, pt)) = locate(pos) {
                        dv.drag = Some(Drag::Note { page: h.page, index: h.note.index, from: pt, to: pt });
                        dv.sel_note = Some((h.page, h.note.index));
                        consumed = true;
                    }
                } else if edit {
                    if let Some((k, pt)) = locate(pos) {
                        let handle = match sel_handle(dv, pos) {
                            Some(h) if dv.sel_image.as_ref().map(|s| s.page) == Some(k) => Some(h),
                            _ if !text_at(dv, k, pt) => image_at(dv, k, pt).map(|s| {
                                dv.sel_image = Some(s);
                                8
                            }),
                            _ => None,
                        };
                        if let Some(handle) = handle {
                            if dv.session.is_some() {
                                cmds.push(Cmd::CommitEdit);
                            }
                            dv.drag = Some(Drag::Image { page: k, handle, from: pt, to: pt });
                            consumed = true;
                        }
                    }
                }
            }
        }
        // clic: seleccionar una nota o una imagen
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some(h) = note_at(pos) {
                    dv.sel_note = Some((h.page, h.note.index));
                    dv.sel_text = None;
                    dv.sel_area = None;
                    dv.sel_mark = None;
                    dv.sel_image = None;
                    consumed = true;
                } else {
                    dv.sel_note = None;
                    let on_handle = edit && sel_handle(dv, pos).is_some();
                    match locate(pos) {
                        _ if on_handle => consumed = true,
                        Some((k, pt)) if mark_at(pos).is_none() && !text_at(dv, k, pt) => match image_at(dv, k, pt) {
                            Some(s) => {
                                dv.sel_image = Some(s);
                                dv.sel_text = None;
                                dv.sel_area = None;
                                dv.sel_mark = None;
                                if dv.session.is_some() {
                                    cmds.push(Cmd::CommitEdit);
                                }
                                consumed = true;
                            }
                            None => dv.sel_image = None,
                        },
                        _ => dv.sel_image = None,
                    }
                }
            }
        }
        // doble clic: abrir la nota, o el comentario de una marca
        if resp.double_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some(h) = note_at(pos) {
                    cmds.push(Cmd::NoteOpen(h.page, h.note.index));
                    consumed = true;
                } else if let (Some(h), false) = (mark_at(pos), edit) {
                    cmds.push(Cmd::NoteOpen(h.page, h.note.index));
                    consumed = true;
                }
            }
        }
    }

    // ---------------- dibujo: nota seleccionada o arrastrándose
    let guide = Stroke::new(1.0, Color32::from_rgb(110, 185, 255));
    for h in &hits {
        let selected = dv.sel_note == Some((h.page, h.note.index));
        let opened = dv.note_pop.as_ref().map(|p| (p.page, p.index)) == Some((h.page, h.note.index));
        if h.note.kind == Kind::Note && (selected || opened) {
            painter.rect_stroke(h.rect.expand(2.0), 3.0, Stroke::new(1.5, p.accent), StrokeKind::Outside);
        }
        if let Some(Drag::Note { page, index, from, to }) = dv.drag {
            if page == h.page && index == h.note.index {
                let r = h.rect.translate(vec2(to.0 - from.0, to.1 - from.1) * scale);
                let c = h.note.color;
                painter.rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(c[0], c[1], c[2], 150));
                painter.rect_stroke(r, 2.0, Stroke::new(1.5, Color32::from_rgb(70, 130, 255)), StrokeKind::Outside);
                if let Some(pr) = page_rect(page) {
                    for x in [r.min.x, r.max.x] {
                        painter.line_segment([pos2(x, pr.min.y), pos2(x, pr.max.y)], guide);
                    }
                    for y in [r.min.y, r.max.y] {
                        painter.line_segment([pos2(pr.min.x, y), pos2(pr.max.x, y)], guide);
                    }
                }
            }
        }
    }

    // ---------------- dibujo: imágenes
    if edit {
        // en «Editar todo» se ve el contorno de todas las imágenes, como el de los párrafos
        for (k, pr) in shown {
            for b in dv.page_images(*k).iter() {
                let r = to_screen(*pr, b.disp);
                if r.intersects(view) {
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(0x8a, 0x8f, 0x9c)), StrokeKind::Outside);
                }
            }
        }
    }
    let mut bar: Option<Rect> = None;
    if let Some(s) = dv.sel_image.clone() {
        if let Some(pr) = page_rect(s.page) {
            let mut r = to_screen(pr, s.disp);
            if let Some(Drag::Image { handle, from, to, .. }) = dv.drag {
                r = to_screen(pr, resized(s.disp, handle, (to.0 - from.0, to.1 - from.1)));
                painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(60, 120, 255, 30));
            }
            painter.rect_stroke(r, 0.0, Stroke::new(1.5, Color32::from_rgb(70, 130, 255)), StrokeKind::Outside);
            if edit {
                for h in handles(r) {
                    let hr = Rect::from_center_size(h, vec2(8.0, 8.0));
                    painter.rect_filled(hr, 1.5, Color32::WHITE);
                    painter.rect_stroke(hr, 1.5, Stroke::new(1.5, Color32::from_rgb(70, 130, 255)), StrokeKind::Inside);
                }
            }
            if dv.drag.is_none() {
                bar = Some(r);
            }
        }
    }

    // ---------------- barra de la imagen seleccionada (vertical, a su derecha)
    if let Some(r) = bar {
        let n = if edit { 7.0 } else { 6.0 };
        let x = (r.max.x + 10.0).min(view.max.x - 52.0).max(view.min.x + 4.0);
        let y = r.min.y.clamp(view.min.y + 6.0, (view.max.y - n * 38.0 - 12.0).max(view.min.y + 6.0));
        egui::Area::new(egui::Id::unique("image_bar")).order(egui::Order::Foreground).fixed_pos(pos2(x, y)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut btn = |ui: &mut egui::Ui, icon: &str, tip: &str, cmd: Cmd| {
                    if w::icon_btn(ui, p, icon, 34.0, 19.0, false, true).on_hover_text(tip).clicked() {
                        cmds.push(cmd);
                    }
                };
                btn(ui, ic::COPY, tr("Copiar imagen (Ctrl+C)", "Copy image (Ctrl+C)"), Cmd::ImageCopy);
                btn(ui, ic::FLOPPY_DISK, tr("Guardar imagen como…", "Save image as…"), Cmd::ImageSave);
                if !edit {
                    btn(ui, ic::PENCIL_SIMPLE_LINE, tr("Editar la imagen (mover, cambiar el tamaño, eliminar)", "Edit image (move, resize, delete)"), Cmd::ImageEdit);
                }
                btn(ui, ic::CROP, tr("Recortar la imagen", "Crop image"), Cmd::Tool(crate::toolsui::ToolCmd::CropImage));
                btn(ui, ic::SWAP, tr("Reemplazar la imagen", "Replace image"), Cmd::Tool(crate::toolsui::ToolCmd::ReplaceImage));
                btn(ui, ic::SCAN, tr("Reconocer el texto de la imagen (OCR)", "Recognise the image text (OCR)"), Cmd::Tool(crate::toolsui::ToolCmd::OcrArea));
                if edit {
                    btn(ui, ic::TRASH, tr("Eliminar la imagen (Supr)", "Delete image (Del)"), Cmd::ImageDelete);
                }
            });
        });
    }

    // ---------------- globo al pasar por encima de una nota o una marca comentada
    let open = dv.note_pop.as_ref().map(|p| (p.page, p.index));
    if let (Some(pos), true) = (hover, dv.drag.is_none()) {
        let h = note_at(pos).or_else(|| mark_at(pos).filter(|h| !h.note.text.is_empty() || !h.note.replies.is_empty()));
        if let Some(h) = h.filter(|h| open != Some((h.page, h.note.index))) {
            egui::Area::new(egui::Id::unique("note_tip")).order(egui::Order::Tooltip).fixed_pos(pos + vec2(14.0, 18.0)).interactable(false).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(9, 6)).show(ui, |ui| {
                    ui.set_max_width(260.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let who = if h.note.author.is_empty() { tr("Sin autor", "No author").to_string() } else { h.note.author.clone() };
                    ui.label(egui::RichText::new(who).font(theme::semi(12.5)));
                    let text = if h.note.text.is_empty() { tr("(sin texto)", "(no text)").to_string() } else { h.note.text.clone() };
                    ui.add(egui::Label::new(egui::RichText::new(text).font(theme::reg(12.5))).wrap());
                    if !h.note.replies.is_empty() {
                        let n = h.note.replies.len();
                        let s = if n == 1 { tr("1 respuesta", "1 reply").to_string() } else { format!("{n} {}", tr("respuestas", "replies")) };
                        ui.label(egui::RichText::new(s).font(theme::reg(11.5)).color(p.muted));
                    }
                });
            });
        }
    }

    // ---------------- ventana de la nota abierta
    if let Some(mut pop) = dv.note_pop.take() {
        let found = hits.iter().find(|h| h.page == pop.page && h.note.index == pop.index);
        let note = found.map(|h| h.note.clone()).or_else(|| all.get(pop.page).and_then(|v| v.iter().find(|n| n.index == pop.index).cloned()));
        let mut keep = note.is_some();
        if let (Some(h), Some(n)) = (found, note) {
            let (wd, ht) = (320.0, 300.0);
            // a la derecha del icono; si no cabe, a su izquierda; si tampoco, debajo
            let x = if h.rect.max.x + 10.0 + wd <= view.max.x - 4.0 {
                h.rect.max.x + 10.0
            } else if h.rect.min.x - 10.0 - wd >= view.min.x + 4.0 {
                h.rect.min.x - 10.0 - wd
            } else {
                h.rect.min.x
            };
            let y = if x == h.rect.min.x { h.rect.max.y + 8.0 } else { h.rect.min.y };
            let at = pos2(x.min(view.max.x - wd - 8.0).max(view.min.x + 4.0), y.clamp(view.min.y + 4.0, (view.max.y - ht).max(view.min.y + 4.0)));
            let c = n.color;
            // fondo: el color de la nota muy aclarado, como un papel adhesivo
            let pale = |v: u8| (v as f32 * 0.22 + 255.0 * 0.78) as u8;
            let paper = Color32::from_rgb(pale(c[0]), pale(c[1]), pale(c[2]));
            let ink = Color32::from_gray(35);
            egui::Area::new(egui::Id::unique("note_pop")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
                ui.visuals_mut().override_text_color = Some(ink);
                ui.visuals_mut().extreme_bg_color = Color32::from_rgba_unmultiplied(255, 255, 255, 190);
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_gray(190));
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(0xb9, 0xd3, 0xff);
                ui.visuals_mut().text_cursor.stroke = Stroke::new(1.5, ink);
                egui::Frame::new()
                    .fill(paper)
                    .stroke(Stroke::new(1.0, Color32::from_rgb(c[0] / 2 + 60, c[1] / 2 + 60, c[2] / 2 + 60)))
                    .corner_radius(6)
                    .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(60) })
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(wd - 24.0);
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.horizontal(|ui| {
                            let who = if n.author.is_empty() { tr("Sin autor", "No author").to_string() } else { n.author.clone() };
                            let head = if n.date.is_empty() { who } else { format!("{who},  {}", n.date) };
                            ui.label(egui::RichText::new(head).font(theme::semi(12.5)));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let x = ui.add(egui::Button::new(egui::RichText::new(ic::X).font(theme::icon(14.0)).color(ink)).frame(false));
                                if x.on_hover_text(tr("Cerrar", "Close")).clicked() {
                                    cmds.push(Cmd::NoteClose);
                                }
                                let more = ui.add(egui::Button::new(egui::RichText::new(ic::DOTS_THREE).font(theme::icon(16.0)).color(ink)).frame(false));
                                egui::Popup::menu(&more).show(|ui| {
                                    if w::menu_item(ui, p, ic::TRASH, tr("Eliminar", "Delete"), "", true) {
                                        cmds.push(Cmd::NoteDelete(pop.page, pop.index));
                                    }
                                });
                            });
                        });
                        let body = ui.add(
                            egui::TextEdit::multiline(&mut pop.text)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text(egui::RichText::new(tr("Escribe la nota…", "Write the note…")).color(Color32::from_gray(120)))
                                .font(theme::reg(13.5))
                                .frame(egui::Frame::NONE),
                        );
                        if std::mem::take(&mut pop.focus) {
                            body.request_focus();
                        }
                        if body.lost_focus() {
                            cmds.push(Cmd::NoteSave);
                        }
                        // respuestas
                        egui::ScrollArea::vertical().max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
                            for r in &n.replies {
                                let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                                ui.painter().line_segment([sep.left_center(), sep.right_center()], Stroke::new(1.0, Color32::from_black_alpha(30)));
                                let who = if r.author.is_empty() { tr("Sin autor", "No author").to_string() } else { r.author.clone() };
                                ui.label(egui::RichText::new(format!("{who},  {}", r.date)).font(theme::semi(12.0)));
                                ui.add(egui::Label::new(egui::RichText::new(&r.text).font(theme::reg(13.0))).wrap());
                            }
                        });
                        let reply = ui.add(
                            egui::TextEdit::singleline(&mut pop.reply)
                                .desired_width(f32::INFINITY)
                                .hint_text(egui::RichText::new(tr("Añadir una respuesta (Intro)", "Add a reply (Enter)")).color(Color32::from_gray(120)))
                                .font(theme::reg(13.0)),
                        );
                        if reply.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            cmds.push(Cmd::NoteReply);
                        }
                        if pop.kind == Kind::Note {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for col in crate::side::MARK_COLORS {
                                    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                                    ui.painter().rect_filled(r.shrink(2.0), 3.0, col);
                                    let on = [col.r(), col.g(), col.b()] == c;
                                    if on || resp.hovered() {
                                        ui.painter().rect_stroke(r, 4.0, Stroke::new(1.5, ink), StrokeKind::Inside);
                                    }
                                    if resp.clicked() && !on {
                                        cmds.push(Cmd::NoteColor([col.r(), col.g(), col.b()]));
                                    }
                                }
                            });
                        }
                    });
            });
        } else if !keep {
            // la nota ya no existe (se deshizo, por ejemplo)
            keep = false;
        }
        if keep {
            dv.note_pop = Some(pop);
        }
    }
    let _ = Align2::CENTER_CENTER;
    consumed
}
