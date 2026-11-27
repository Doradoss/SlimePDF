//! Pantalla «PDF a Word / Excel / PowerPoint / HTML / Markdown»: a la izquierda, el archivo
//! que se va a convertir (con un botón para elegir otro); a la derecha, las opciones y el
//! botón «Convertir». Las opciones:
//! - Sin OCR / OCR: con OCR, las páginas escaneadas (sin texto) se leen con el reconocimiento
//!   de texto de Windows antes de convertirlas.
//! - Diseño (solo Excel): todas las páginas en una hoja o una hoja por página.

use crate::app::{App, Cmd};
use crate::convert::Target;
use crate::engine::{self, Doc};
use crate::i18n::tr;
use crate::icons as ic;
use crate::theme;
use crate::widgets as w;
use egui::{pos2, vec2, Align2, Color32, Rect, Sense, Stroke, StrokeKind, TextureHandle};
use std::path::PathBuf;

pub struct ConvState {
    pub target: Target,
    pub name: String,
    pub bytes: Vec<u8>,
    pub password: Option<String>,
    /// Carpeta donde se propone guardar el resultado.
    pub dir: Option<PathBuf>,
    pub pages: usize,
    /// Primera página en miniatura y su proporción (ancho / alto).
    thumb: Option<(TextureHandle, f32)>,
    pub ocr: bool,
    pub one_sheet: bool,
    /// Pestaña que estaba abierta, para volver a ella al terminar.
    pub back: Option<usize>,
}

impl ConvState {
    pub fn options(&self) -> crate::xlsx::Options {
        crate::xlsx::Options { one_sheet: self.one_sheet, ocr: self.ocr }
    }
}

fn icon_of(t: Target) -> &'static str {
    match t {
        Target::Word => ic::FILE_DOC,
        Target::Excel => ic::FILE_XLS,
        Target::PowerPoint => ic::FILE_PPT,
        Target::Html => ic::FILE_HTML,
        Target::Markdown => ic::FILE_MD,
    }
}

/// Título de la pantalla y de su pestaña: «PDF a Excel».
pub fn title(t: Target) -> String {
    format!("{} {}", tr("PDF a", "PDF to"), t.name())
}

fn pages_text(n: usize) -> String {
    if n == 1 {
        tr("1 página", "1 page").to_string()
    } else {
        format!("{n} {}", tr("páginas", "pages"))
    }
}

/// Tarjeta de opción con un círculo de selección, un título y una explicación.
fn option_card(ui: &mut egui::Ui, p: &theme::Palette, on: bool, title: &str, desc: &str) -> bool {
    let width = ui.available_width();
    let inner = egui::Frame::new()
        .fill(if on { p.card } else { Color32::TRANSPARENT })
        .stroke(Stroke::new(if on { 1.5 } else { 1.0 }, if on { p.text.gamma_multiply(0.75) } else { p.border }))
        .corner_radius(8)
        .inner_margin(egui::Margin { left: 50, right: 14, top: 12, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(width - 64.0);
            ui.label(egui::RichText::new(title).font(theme::semi(16.0)));
            ui.add_space(2.0);
            ui.add(egui::Label::new(egui::RichText::new(desc).font(theme::reg(13.5)).color(p.muted)).wrap());
        });
    let r = inner.response.rect;
    let resp = ui.interact(r, ui.scope_id().with(title), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let c = pos2(r.min.x + 26.0, r.min.y + 23.0);
    let painter = ui.painter();
    if resp.hovered() && !on {
        painter.rect_stroke(r, 8.0, Stroke::new(1.0, p.accent.gamma_multiply(0.6)), StrokeKind::Inside);
    }
    painter.circle_stroke(c, 9.0, Stroke::new(1.5, if on { p.text } else { p.muted }));
    if on {
        painter.circle_filled(c, 5.0, p.text);
    }
    resp.clicked()
}

/// Botón de dos posiciones («Una hoja» / «Varias hojas»).
fn choice(ui: &mut egui::Ui, p: &theme::Palette, on: bool, label: &str, width: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 46.0), Sense::click());
    let painter = ui.painter();
    let bg = if on {
        p.hover
    } else if resp.hovered() {
        p.hover.gamma_multiply(0.5)
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(r, 6.0, bg);
    painter.rect_stroke(r, 6.0, Stroke::new(if on { 1.5 } else { 1.0 }, if on { p.text.gamma_multiply(0.75) } else { p.border }), StrokeKind::Inside);
    painter.text(r.center(), Align2::CENTER_CENTER, label, if on { theme::semi(15.0) } else { theme::reg(15.0) }, p.text);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl App {
    /// Abre la pantalla de conversión con el documento abierto o, si no hay, con uno que se elige.
    pub fn conv_open(&mut self, ctx: &egui::Context, target: Target) {
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let back = if self.conv_active { self.conv.as_ref().and_then(|c| c.back) } else { self.active };
        let st = match self.cur() {
            Some(dv) if !self.conv_active => {
                let thumb = dv.doc.render(0, 360).map(|img| {
                    let aspect = img.size[0] as f32 / img.size[1].max(1) as f32;
                    (ctx.load_texture("conv_thumb", img, egui::TextureOptions::LINEAR), aspect)
                });
                ConvState {
                    target,
                    name: dv.doc.name.clone(),
                    bytes: dv.doc.bytes.clone(),
                    password: dv.doc.password.clone(),
                    dir: dv.doc.path.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf())),
                    pages: dv.doc.page_count(),
                    thumb,
                    ocr: false,
                    one_sheet: true,
                    back,
                }
            }
            _ => match self.conv.take() {
                // la pantalla ya estaba abierta: solo cambia el formato
                Some(mut st) => {
                    st.target = target;
                    st
                }
                None => {
                    let Some(path) = self.file_dialog().add_filter("PDF", &["pdf"]).pick_file() else { return };
                    match self.conv_load(ctx, pdfium, path, target) {
                        Ok(mut st) => {
                            st.back = back;
                            st
                        }
                        Err(e) => return self.fail(ctx, e),
                    }
                }
            },
        };
        self.conv = Some(st);
        self.conv_active = true;
        self.merge_active = false;
        self.active = None;
    }

    fn conv_load(&mut self, ctx: &egui::Context, pdfium: &'static pdfium_render::prelude::Pdfium, path: PathBuf, target: Target) -> Result<ConvState, String> {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let name = engine::file_name(&path);
        let doc = Doc::from_bytes(pdfium, bytes.clone(), Some(path.clone()), name.clone(), None).map_err(|e| format!("{name}: {}", engine::err(e)))?;
        let thumb = doc.render(0, 360).map(|img| {
            let aspect = img.size[0] as f32 / img.size[1].max(1) as f32;
            (ctx.load_texture("conv_thumb", img, egui::TextureOptions::LINEAR), aspect)
        });
        Ok(ConvState { target, name, bytes, password: None, dir: path.parent().map(|d| d.to_path_buf()), pages: doc.page_count(), thumb, ocr: false, one_sheet: true, back: None })
    }

    /// Cambia el PDF de la pantalla de conversión por otro.
    pub fn conv_pick(&mut self, ctx: &egui::Context) {
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let Some(old) = self.conv.as_ref() else { return };
        let (target, ocr, one_sheet, back) = (old.target, old.ocr, old.one_sheet, old.back);
        let mut dialog = self.file_dialog().add_filter("PDF", &["pdf"]);
        if let Some(d) = &old.dir {
            dialog = dialog.set_directory(d);
        }
        let Some(path) = dialog.pick_file() else { return };
        match self.conv_load(ctx, pdfium, path, target) {
            Ok(st) => self.conv = Some(ConvState { ocr, one_sheet, back, ..st }),
            Err(e) => self.fail(ctx, e),
        }
    }

    /// Cierra la pantalla y vuelve a la pestaña de antes.
    pub fn conv_close(&mut self) {
        let back = self.conv.take().and_then(|c| c.back);
        self.conv_active = false;
        if let Some(i) = back.filter(|i| *i < self.docs.len()) {
            self.active = Some(i);
        }
    }

    /// Pide dónde guardar y convierte en segundo plano.
    pub fn conv_run(&mut self, ctx: &egui::Context) {
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let Some(st) = self.conv.as_ref() else { return };
        let target = st.target;
        let stem = st.name.trim_end_matches(".pdf").trim_end_matches(".PDF").to_string();
        let mut dialog = self.file_dialog().add_filter(target.name(), &[target.ext()]).set_file_name(format!("{stem}.{}", target.ext()));
        if let Some(d) = &st.dir {
            dialog = dialog.set_directory(d);
        }
        let Some(out) = dialog.save_file() else { return };
        let (bytes, password, opts) = (st.bytes.clone(), st.password.clone(), st.options());
        self.conv_close();
        self.convert_pdf(ctx, pdfium, bytes, password, target, opts, out);
    }

    pub fn conv_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(mut st) = self.conv.take() else { return };
        let mut cmds: Vec<Cmd> = Vec::new();
        let target = st.target;
        let fmt = match target {
            Target::Html => "HTML".to_string(),
            t => t.name().to_string(),
        };

        // ----- panel derecho: opciones -----
        egui::Panel::right("conv_side")
            .exact_size(460.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 26 }))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(title(target)).font(theme::semi(24.0)));
                });
                ui.add_space(16.0);
                let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment([sep.left_center(), sep.right_center()], Stroke::new(1.0, p.border));
                ui.add_space(18.0);
                if target == Target::PowerPoint {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(tr(
                                "Cada página será una diapositiva con la página como imagen: se ve igual que el PDF.",
                                "Each page becomes a slide with the page as a picture: it looks just like the PDF.",
                            ))
                            .font(theme::reg(14.0))
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                } else {
                    if option_card(
                        ui,
                        &p,
                        !st.ocr,
                        tr("Sin OCR", "No OCR"),
                        &format!("{} {fmt} {}", tr("Convierte archivos PDF con texto seleccionable en archivos", "Converts PDF files with selectable text into editable"), tr("editables.", "files.")),
                    ) {
                        st.ocr = false;
                    }
                    ui.add_space(12.0);
                    if option_card(
                        ui,
                        &p,
                        st.ocr,
                        "OCR",
                        &format!(
                            "{} {fmt} {}",
                            tr("Convierte archivos PDF escaneados, con texto no seleccionable, en archivos", "Converts scanned PDF files, with non-selectable text, into editable"),
                            tr("editables.", "files.")
                        ),
                    ) {
                        st.ocr = true;
                    }
                }
                if target == Target::Excel {
                    ui.add_space(22.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(tr("Diseño:", "Layout:")).font(theme::semi(16.0)));
                        ui.label(egui::RichText::new(ic::QUESTION).font(theme::icon(17.0)).color(p.muted)).on_hover_text(tr(
                            "Una hoja: todas las páginas seguidas en la misma hoja, sin repetir el título, la cabecera de la tabla ni el pie de página.\nVarias hojas: cada página en su propia hoja.",
                            "One sheet: all pages in a row on the same sheet, without repeating the title, the table header or the footer.\nSeveral sheets: each page on its own sheet.",
                        ));
                    });
                    ui.add_space(8.0);
                    let half = (ui.available_width() - 10.0) / 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if choice(ui, &p, st.one_sheet, tr("Una hoja", "One sheet"), half).clicked() {
                            st.one_sheet = true;
                        }
                        if choice(ui, &p, !st.one_sheet, tr("Varias hojas", "Several sheets"), half).clicked() {
                            st.one_sheet = false;
                        }
                    });
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    if ui.link(tr("Cancelar", "Cancel")).clicked() {
                        cmds.push(Cmd::ConvClose);
                    }
                    ui.add_space(8.0);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
                    ui.painter().rect_filled(r, 10.0, if resp.hovered() { p.accent_fill_hover } else { p.accent_fill });
                    let label = format!("{} {}", tr("Convertir a", "Convert to"), fmt.to_uppercase());
                    let tw = w::text_width(ui, &label, theme::semi(22.0));
                    let x = r.center().x - (tw + 34.0) / 2.0;
                    ui.painter().text(pos2(x, r.center().y), Align2::LEFT_CENTER, &label, theme::semi(22.0), p.on_accent);
                    ui.painter().text(pos2(x + tw + 22.0, r.center().y), Align2::CENTER_CENTER, ic::ARROW_CIRCLE_RIGHT, theme::icon(24.0), p.on_accent);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        cmds.push(Cmd::ConvRun);
                    }
                });
            });

        // ----- el archivo -----
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.surface)).show(ui, |ui| {
            let area = ui.max_rect();
            let card = Rect::from_min_size(pos2(area.center().x - 118.0, area.min.y + 90.0), vec2(236.0, 300.0));
            let painter = ui.painter();
            let hov = ui.rect_contains_pointer(card);
            if hov {
                painter.rect_filled(card.translate(vec2(0.0, 3.0)), 10.0, p.shadow.gamma_multiply(0.35));
            }
            painter.rect_filled(card, 10.0, p.card);
            painter.rect_stroke(card, 10.0, Stroke::new(1.0, if hov { p.accent.gamma_multiply(0.7) } else { p.border }), StrokeKind::Inside);
            let room = Rect::from_min_max(card.min + vec2(20.0, 38.0), pos2(card.max.x - 20.0, card.max.y - 52.0));
            if let Some((t, aspect)) = &st.thumb {
                let (mut w0, mut h0) = (room.width(), room.width() / aspect);
                if h0 > room.height() {
                    h0 = room.height();
                    w0 = h0 * aspect;
                }
                let pr = Rect::from_center_size(room.center(), vec2(w0, h0));
                painter.rect_filled(pr.translate(vec2(0.0, 1.5)), 1.0, Color32::from_black_alpha(35));
                painter.image(t.id(), pr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            } else {
                painter.text(room.center(), Align2::CENTER_CENTER, ic::FILE_PDF, theme::icon(48.0), p.accent);
            }
            let name = w::elide(ui, &st.name, theme::reg(13.5), card.width() - 24.0);
            painter.text(pos2(card.center().x, card.max.y - 24.0), Align2::CENTER_CENTER, name, theme::reg(13.5), p.text);
            if hov {
                painter.text(pos2(card.center().x, card.min.y + 19.0), Align2::CENTER_CENTER, pages_text(st.pages), theme::reg(12.5), p.muted);
            }
            // flecha hacia el formato de destino
            let arrow_y = card.max.y + 46.0;
            painter.text(pos2(card.center().x - 34.0, arrow_y), Align2::CENTER_CENTER, ic::FILE_PDF, theme::icon(30.0), p.accent);
            painter.text(pos2(card.center().x, arrow_y), Align2::CENTER_CENTER, ic::ARROW_CIRCLE_RIGHT, theme::icon(22.0), p.muted);
            painter.text(pos2(card.center().x + 34.0, arrow_y), Align2::CENTER_CENTER, icon_of(target), theme::icon(30.0), p.accent);

            // botón para elegir otro PDF
            let c = pos2(area.max.x - 56.0, area.min.y + 56.0);
            let br = Rect::from_center_size(c, vec2(52.0, 52.0));
            let resp = ui.interact(br, ui.scope_id().with("conv_pick"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr("Elegir otro PDF", "Choose another PDF"));
            let painter = ui.painter();
            painter.circle_filled(c + vec2(0.0, 2.0), 26.0, p.shadow.gamma_multiply(0.4));
            painter.circle_filled(c, 26.0, if resp.hovered() { p.accent_fill_hover } else { p.accent_fill });
            painter.text(c, Align2::CENTER_CENTER, ic::PLUS, theme::icon(26.0), p.on_accent);
            let badge = c + vec2(-20.0, -20.0);
            painter.circle_filled(badge, 11.0, p.text);
            painter.text(badge, Align2::CENTER_CENTER, "1", theme::semi(12.0), p.chrome);
            if resp.clicked() {
                cmds.push(Cmd::ConvPick);
            }
        });

        if self.conv.is_none() {
            self.conv = Some(st);
        }
        self.cmds.extend(cmds);
    }
}
