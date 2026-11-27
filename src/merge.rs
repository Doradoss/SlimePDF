//! Pantalla «Unir PDF»: los archivos elegidos aparecen como tarjetas que se ordenan
//! arrastrándolas. Al pasar el ratón se ven su peso y sus páginas, y se pueden ampliar, girar
//! o quitar. Al pulsar «Unir PDF» se crea el documento combinado en una pestaña normal.

use crate::app::{App, Cmd};
use crate::engine::{self, Doc, Res};
use crate::i18n::tr;
use crate::icons as ic;
use crate::theme;
use crate::widgets as w;
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle};
use pdfium_render::prelude::Pdfium;
use std::path::PathBuf;

pub struct MergeItem {
    pub path: PathBuf,
    pub name: String,
    pub pages: usize,
    pub size: u64,
    /// Primera página en miniatura y su proporción (ancho / alto).
    thumb: Option<(TextureHandle, f32)>,
    /// Giro que se aplicará a todas sus páginas, en cuartos de vuelta a la derecha.
    pub rot: i32,
}

#[derive(Default)]
pub struct MergeState {
    pub items: Vec<MergeItem>,
    /// Tarjeta que se está arrastrando y punto por el que se agarró (respecto a su esquina).
    drag: Option<(usize, egui::Vec2)>,
    /// Vista ampliada de un archivo: (índice, página, imagen).
    zoom: Option<(usize, usize, Option<TextureHandle>)>,
}

/// Bytes PDF de un archivo (las imágenes se convierten a PDF).
fn pdf_bytes(pdfium: &'static Pdfium, p: &PathBuf) -> Res<Vec<u8>> {
    if engine::is_image(p) {
        engine::images_to_pdf(pdfium, std::slice::from_ref(p))
    } else {
        std::fs::read(p).map_err(|e| format!("{}: {e}", engine::file_name(p)))
    }
}

fn open(pdfium: &'static Pdfium, p: &PathBuf) -> Res<Doc> {
    let bytes = pdf_bytes(pdfium, p)?;
    Doc::from_bytes(pdfium, bytes, Some(p.clone()), engine::file_name(p), None).map_err(|e| format!("{}: {}", engine::file_name(p), engine::err(e)))
}

impl MergeState {
    /// Abre la vista ampliada de un archivo (para las pruebas).
    pub fn open_zoom(&mut self, i: usize) {
        self.zoom = Some((i, 0, None));
    }

    /// Añade archivos al final. Devuelve los que no se pudieron abrir.
    pub fn add(&mut self, ctx: &egui::Context, pdfium: &'static Pdfium, paths: Vec<PathBuf>) -> Vec<String> {
        let mut bad = Vec::new();
        for p in paths {
            match open(pdfium, &p) {
                Ok(d) => {
                    let thumb = d.render(0, 360).map(|img| {
                        let aspect = img.size[0] as f32 / img.size[1].max(1) as f32;
                        (ctx.load_texture(format!("merge_{}", p.display()), img, egui::TextureOptions::LINEAR), aspect)
                    });
                    self.items.push(MergeItem {
                        size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
                        name: engine::file_name(&p),
                        pages: d.page_count(),
                        path: p,
                        thumb,
                        rot: 0,
                    });
                }
                Err(e) => bad.push(e),
            }
        }
        bad
    }
}

/// Une los archivos en ese orden, girando las páginas de cada uno lo que se pidió.
pub fn combine(pdfium: &'static Pdfium, items: &[(PathBuf, i32)]) -> Res<Vec<u8>> {
    let mut doc = pdfium.create_new_pdf().map_err(engine::err)?;
    for (p, rot) in items {
        let bytes = pdf_bytes(pdfium, p)?;
        let other = pdfium.load_pdf_from_byte_slice(&bytes, None).map_err(|e| format!("{}: {}", engine::file_name(p), engine::err(e)))?;
        let start = doc.pages().len() as usize;
        doc.pages_mut().append(&other).map_err(engine::err)?;
        let end = doc.pages().len() as usize;
        if rot.rem_euclid(4) != 0 {
            let pages: Vec<usize> = (start..end).collect();
            engine::rotate_pages(&mut doc, &pages, *rot)?;
        }
    }
    doc.save_to_bytes().map_err(engine::err)
}

fn fmt_size(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 {
        format!("{:.2} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

fn pages_text(n: usize) -> String {
    if n == 1 {
        tr("1 página", "1 page").to_string()
    } else {
        format!("{n} {}", tr("páginas", "pages"))
    }
}

/// Dibuja una imagen girada `rot` cuartos de vuelta a la derecha dentro de `r`.
fn draw_rotated(painter: &egui::Painter, tex: &TextureHandle, r: Rect, rot: i32, tint: Color32) {
    let uv = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let k = rot.rem_euclid(4) as usize;
    let mut mesh = egui::Mesh::with_texture(tex.id());
    for i in 0..4 {
        // la esquina de la pantalla i muestra la de la imagen que le queda tras girar
        mesh.vertices.push(egui::epaint::Vertex { pos: corners[i], uv: uv[(i + 4 - k) % 4], color: tint });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

/// Rectángulo discontinuo (hueco donde caerá la tarjeta que se arrastra).
fn dashed(painter: &egui::Painter, r: Rect, color: Color32) {
    let s = Stroke::new(1.2, color);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for k in 0..4 {
        painter.extend(egui::Shape::dashed_line(&[pts[k], pts[k + 1]], s, 5.0, 4.0));
    }
}

impl App {
    pub fn merge_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(mut st) = self.merge.take() else { return };
        let mut cmds: Vec<Cmd> = Vec::new();
        let total_pages: usize = st.items.iter().map(|i| i.pages).sum();
        let total_size: u64 = st.items.iter().map(|i| i.size).sum();

        // ----- panel derecho -----
        egui::Panel::right("merge_side")
            .exact_size(380.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 26 }))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(tr("Unir PDF", "Merge PDF")).font(theme::semi(24.0)));
                });
                ui.add_space(16.0);
                let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment([sep.left_center(), sep.right_center()], Stroke::new(1.0, p.border));
                ui.add_space(18.0);
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(74, 143, 227, if p.dark { 40 } else { 28 }))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(74, 143, 227)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.label(egui::RichText::new(ic::INFO).font(theme::icon(18.0)).color(Color32::from_rgb(74, 143, 227)));
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(tr(
                                        "Para cambiar el orden de tus archivos, arrástralos y suéltalos donde quieras.",
                                        "To change the order of your files, drag and drop them wherever you like.",
                                    ))
                                    .font(theme::reg(14.0)),
                                )
                                .wrap(),
                            );
                        });
                    });
                ui.add_space(18.0);
                for (k, v) in [
                    (tr("Archivos", "Files"), st.items.len().to_string()),
                    (tr("Páginas en total", "Total pages"), total_pages.to_string()),
                    (tr("Peso de los archivos", "Files size"), fmt_size(total_size)),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(k).font(theme::reg(13.5)).color(p.muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(v).font(theme::semi(13.5)));
                        });
                    });
                    ui.add_space(2.0);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    if ui.link(tr("Cancelar", "Cancel")).clicked() {
                        cmds.push(Cmd::MergeClose);
                    }
                    ui.add_space(8.0);
                    let ready = st.items.len() >= 2;
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), if ready { Sense::click() } else { Sense::hover() });
                    let bg = if !ready {
                        p.accent_fill.gamma_multiply(0.45)
                    } else if resp.hovered() {
                        p.accent_fill_hover
                    } else {
                        p.accent_fill
                    };
                    ui.painter().rect_filled(r, 10.0, bg);
                    let label = tr("Unir PDF", "Merge PDF");
                    let tw = w::text_width(ui, label, theme::semi(22.0));
                    let x = r.center().x - (tw + 34.0) / 2.0;
                    ui.painter().text(pos2(x, r.center().y), Align2::LEFT_CENTER, label, theme::semi(22.0), p.on_accent);
                    ui.painter().text(pos2(x + tw + 22.0, r.center().y), Align2::CENTER_CENTER, ic::ARROW_CIRCLE_RIGHT, theme::icon(24.0), p.on_accent);
                    let resp = resp.on_hover_cursor(if ready { egui::CursorIcon::PointingHand } else { egui::CursorIcon::NotAllowed });
                    if !ready {
                        resp.on_hover_text(tr("Añade al menos dos archivos", "Add at least two files"));
                    } else if resp.clicked() {
                        cmds.push(Cmd::MergeRun);
                    }
                });
            });

        // ----- tarjetas -----
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.surface)).show(ui, |ui| {
            let area = ui.max_rect();
            let (cw, chh, gap) = (236.0, 300.0, 14.0);
            // botones flotantes: añadir más archivos y ordenar por nombre
            let add_c = pos2(area.max.x - 46.0, area.min.y + 50.0);
            let cols = (((area.width() - 120.0 + gap) / (cw + gap)).floor() as usize).max(1);
            let used = cols as f32 * (cw + gap) - gap;
            let left = area.min.x + ((area.width() - 100.0 - used) / 2.0).max(24.0);
            // margen arriba para el globo de peso y páginas de la primera fila
            let top = area.min.y + 52.0;
            let slot = |i: usize| -> Rect { Rect::from_min_size(pos2(left + (i % cols) as f32 * (cw + gap), top + (i / cols) as f32 * (chh + gap)), vec2(cw, chh)) };
            let rows = st.items.len().div_ceil(cols).max(1);
            let content_h = rows as f32 * (chh + gap) + 60.0;
            let mut scroll_area = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if st.drag.is_some() {
                scroll_area = scroll_area.scroll_source(egui::scroll_area::ScrollSource::NONE);
            }
            scroll_area.show(ui, |ui| {
                let (bg, bg_resp) = ui.allocate_exact_size(vec2(ui.available_width(), content_h.max(area.height())), Sense::click_and_drag());
                let off = bg.min - area.min;
                let slot = |i: usize| slot(i).translate(off);
                let pointer = ui.input(|i| i.pointer.hover_pos());
                let painter = ui.painter().clone();

                if st.items.is_empty() {
                    painter.text(area.center(), Align2::CENTER_CENTER, tr("Añade archivos con el botón +", "Add files with the + button"), theme::reg(15.0), p.muted);
                }
                // arrastre: la tarjeta va a la posición del hueco bajo el puntero
                if let (Some((di, _)), Some(pos)) = (st.drag, pointer) {
                    if let Some(j) = (0..st.items.len()).find(|j| slot(*j).contains(pos)) {
                        if j != di {
                            let it = st.items.remove(di);
                            st.items.insert(j, it);
                            st.drag = Some((j, st.drag.unwrap().1));
                        }
                    }
                }
                let mut hovered_card: Option<usize> = None;
                for i in 0..st.items.len() {
                    let r = slot(i);
                    let dragging = st.drag.map(|d| d.0) == Some(i);
                    let id = ui.scope_id().with(("merge_card", st.items[i].path.display().to_string()));
                    let resp = ui.interact(r, id, Sense::click_and_drag());
                    if dragging {
                        dashed(&painter, r, p.accent);
                        continue;
                    }
                    let hov = resp.hovered() && st.drag.is_none();
                    if hov {
                        hovered_card = Some(i);
                    }
                    draw_card(&painter, &p, ui, r, &st.items[i], hov, 255);
                    // botones al pasar el ratón: ampliar, girar y quitar
                    if hov || resp.contains_pointer() && st.drag.is_none() {
                        let mut bx = r.max.x - 22.0;
                        for (icon, tip, k) in [(ic::X, tr("Quitar este archivo", "Remove this file"), 2), (ic::ARROW_CLOCKWISE, tr("Girar", "Rotate"), 1), (ic::MAGNIFYING_GLASS_PLUS, tr("Ampliar", "Zoom"), 0)] {
                            let br = Rect::from_center_size(pos2(bx, r.min.y + 22.0), vec2(28.0, 28.0));
                            let b = ui.interact(br, id.with(k), Sense::click());
                            let red = b.hovered();
                            painter.circle_filled(br.center(), 14.0, if red { Color32::from_rgb(229, 50, 45) } else { p.card });
                            painter.circle_stroke(br.center(), 14.0, Stroke::new(1.0, p.border));
                            painter.text(br.center(), Align2::CENTER_CENTER, icon, theme::icon(15.0), if red { Color32::WHITE } else { p.icon });
                            if b.on_hover_text(tip).clicked() {
                                match k {
                                    0 => cmds.push(Cmd::MergeZoom(i)),
                                    1 => st.items[i].rot = (st.items[i].rot + 1) % 4,
                                    _ => cmds.push(Cmd::MergeRemove(i)),
                                }
                            }
                            bx -= 34.0;
                        }
                    }
                    if resp.drag_started() {
                        let grab = pointer.map(|q| q - r.min).unwrap_or_default();
                        st.drag = Some((i, grab));
                    }
                }
                // globo con el peso y las páginas sobre la tarjeta
                if let Some(i) = hovered_card {
                    let r = slot(i);
                    let text = format!("{} - {}", fmt_size(st.items[i].size), pages_text(st.items[i].pages));
                    // en una capa por encima de todo (pestañas incluidas), para que nada lo tape
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("merge_tip")));
                    let galley = painter.layout_no_wrap(text, theme::semi(13.5), Color32::WHITE);
                    let tip = Rect::from_min_size(pos2(r.min.x + 30.0, r.min.y - 40.0), galley.size() + vec2(20.0, 12.0));
                    painter.rect_filled(tip, 5.0, Color32::from_rgb(55, 55, 60));
                    painter.add(egui::Shape::convex_polygon(
                        vec![pos2(tip.center().x - 6.0, tip.max.y), pos2(tip.center().x + 6.0, tip.max.y), pos2(tip.center().x, tip.max.y + 6.0)],
                        Color32::from_rgb(55, 55, 60),
                        Stroke::NONE,
                    ));
                    painter.galley(tip.min + vec2(10.0, 6.0), galley, Color32::WHITE);
                }
                // tarjeta que se arrastra, siguiendo al ratón
                if let (Some((di, grab)), Some(pos)) = (st.drag, pointer) {
                    if let Some(it) = st.items.get(di) {
                        let ghost = Rect::from_min_size(pos - grab, vec2(cw, chh));
                        let top_layer = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("merge_ghost")));
                        draw_card(&top_layer, &p, ui, ghost, it, true, 225);
                        dashed(&top_layer, ghost, p.accent);
                    }
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if ui.input(|i| !i.pointer.primary_down()) {
                    st.drag = None;
                }
                let _ = bg_resp;
            });

            // botón «+» con el número de archivos, y ordenar A-Z
            let add_r = Rect::from_center_size(add_c, vec2(52.0, 52.0));
            let add = ui.interact(add_r, ui.scope_id().with("merge_add"), Sense::click());
            let painter = ui.painter();
            painter.circle_filled(add_c + vec2(0.0, 2.0), 27.0, p.shadow.gamma_multiply(0.4));
            painter.circle_filled(add_c, 26.0, if add.hovered() { p.accent_fill_hover } else { p.accent_fill });
            painter.text(add_c, Align2::CENTER_CENTER, ic::PLUS, theme::icon(24.0), p.on_accent);
            let badge = add_c + vec2(-20.0, -20.0);
            painter.circle_filled(badge, 12.0, Color32::from_gray(25));
            painter.circle_stroke(badge, 12.0, Stroke::new(2.0, Color32::WHITE));
            painter.text(badge, Align2::CENTER_CENTER, st.items.len().to_string(), theme::semi(11.5), Color32::WHITE);
            if add.on_hover_text(tr("Añadir más archivos", "Add more files")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                cmds.push(Cmd::MergeAdd);
            }
            let sort_c = add_c + vec2(0.0, 62.0);
            let sort_r = Rect::from_center_size(sort_c, vec2(40.0, 40.0));
            let sort = ui.interact(sort_r, ui.scope_id().with("merge_sort"), Sense::click());
            let painter = ui.painter();
            painter.circle_filled(sort_c, 20.0, if sort.hovered() { p.hover } else { p.card });
            painter.circle_stroke(sort_c, 20.0, Stroke::new(1.0, p.border));
            painter.text(sort_c, Align2::CENTER_CENTER, ic::SORT_ASCENDING, theme::icon(19.0), p.icon);
            if sort.on_hover_text(tr("Ordenar por nombre", "Sort by name")).clicked() {
                st.items.sort_by_key(|i| i.name.to_lowercase());
            }
        });

        // ----- vista ampliada -----
        if let Some((i, page, tex)) = st.zoom.take() {
            let mut keep = true;
            let mut page = page;
            let mut tex = tex;
            if let Some(it) = st.items.get(i) {
                if tex.is_none() {
                    if let Ok(pdfium) = &self.pdfium {
                        if let Ok(d) = open(pdfium, &it.path) {
                            tex = d.render(page, 1000).map(|img| ui.ctx().load_texture("merge_zoom", img, egui::TextureOptions::LINEAR));
                        }
                    }
                }
                let screen = ui.ctx().content_rect();
                egui::Area::new(ui.scope_id().with("merge_zoom")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ui.ctx(), |ui| {
                    let (full, bg) = ui.allocate_exact_size(screen.size(), Sense::click());
                    // el fondo se oscurece; la página y los botones se dibujan encima, nítidos
                    ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha(185));
                    let room = full.shrink2(vec2(120.0, 70.0));
                    if let Some(t) = &tex {
                        let mut s = t.size_vec2();
                        if it.rot % 2 == 1 {
                            s = vec2(s.y, s.x);
                        }
                        let k = (room.width() / s.x).min(room.height() / s.y);
                        let r = Rect::from_center_size(room.center(), s * k);
                        ui.painter().rect_filled(r.expand(1.0), 2.0, Color32::WHITE);
                        draw_rotated(ui.painter(), t, r, it.rot, Color32::WHITE);
                    }
                    ui.painter().text(pos2(full.center().x, full.min.y + 34.0), Align2::CENTER_CENTER, format!("{}  ·  {} / {}", it.name, page + 1, it.pages), theme::semi(15.0), Color32::WHITE);
                    // flechas de página y cerrar
                    let nav = |c: Pos2, icon: &str, id: &str, on: bool| -> bool {
                        let r = Rect::from_center_size(c, vec2(48.0, 48.0));
                        let b = ui.interact(r, ui.scope_id().with(id), if on { Sense::click() } else { Sense::hover() });
                        ui.painter().circle_filled(c, 24.0, Color32::from_white_alpha(if b.hovered() && on { 60 } else { 30 }));
                        ui.painter().text(c, Align2::CENTER_CENTER, icon, theme::icon(22.0), Color32::from_white_alpha(if on { 255 } else { 80 }));
                        on && b.clicked()
                    };
                    if nav(pos2(full.min.x + 60.0, full.center().y), ic::CARET_LEFT, "zl", page > 0) {
                        page -= 1;
                        tex = None;
                    }
                    if nav(pos2(full.max.x - 60.0, full.center().y), ic::CARET_RIGHT, "zr", page + 1 < it.pages) {
                        page += 1;
                        tex = None;
                    }
                    if nav(pos2(full.max.x - 46.0, full.min.y + 36.0), ic::X, "zx", true) || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        keep = false;
                    }
                    let _ = bg;
                });
            } else {
                keep = false;
            }
            if keep {
                st.zoom = Some((i, page, tex));
            }
        }

        // órdenes que necesitan el estado
        let mut rest = Vec::new();
        for c in cmds {
            match c {
                Cmd::MergeZoom(i) => st.zoom = Some((i, 0, None)),
                Cmd::MergeRemove(i) => {
                    if i < st.items.len() {
                        st.items.remove(i);
                    }
                }
                other => rest.push(other),
            }
        }
        self.merge = Some(st);
        self.cmds.extend(rest);
    }
}

fn draw_card(painter: &egui::Painter, p: &theme::Palette, ui: &egui::Ui, r: Rect, it: &MergeItem, hov: bool, alpha: u8) {
    let a = |c: Color32| if alpha == 255 { c } else { c.gamma_multiply(alpha as f32 / 255.0) };
    if hov {
        painter.rect_filled(r.translate(vec2(0.0, 3.0)), 10.0, p.shadow.gamma_multiply(0.35));
    }
    painter.rect_filled(r, 10.0, a(p.card));
    painter.rect_stroke(r, 10.0, Stroke::new(1.0, if hov { p.accent.gamma_multiply(0.7) } else { p.border }), StrokeKind::Inside);
    let room = Rect::from_min_max(r.min + vec2(20.0, 38.0), pos2(r.max.x - 20.0, r.max.y - 52.0));
    if let Some((t, aspect)) = &it.thumb {
        let aspect = if it.rot % 2 == 1 { 1.0 / aspect } else { *aspect };
        let (mut w0, mut h0) = (room.width(), room.width() / aspect);
        if h0 > room.height() {
            h0 = room.height();
            w0 = h0 * aspect;
        }
        let pr = Rect::from_center_size(room.center(), vec2(w0, h0));
        painter.rect_filled(pr.translate(vec2(0.0, 1.5)), 1.0, Color32::from_black_alpha(35));
        painter.rect_filled(pr, 0.0, Color32::WHITE);
        draw_rotated(painter, t, pr, it.rot, a(Color32::WHITE));
    } else {
        painter.text(room.center(), Align2::CENTER_CENTER, ic::FILE_PDF, theme::icon(48.0), p.accent);
    }
    let name = w::elide(ui, &it.name, theme::reg(13.5), r.width() - 24.0);
    painter.text(pos2(r.center().x, r.max.y - 24.0), Align2::CENTER_CENTER, name, theme::reg(13.5), a(p.text));
}
