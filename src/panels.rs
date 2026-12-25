//! Contenido de los diálogos de Preferencias y de Propiedades del documento.

use crate::app::{App, PropsState};
use crate::i18n::{self, tr, Lang};
use crate::icons as ic;
use crate::settings::{ThemeMode, ZoomPref};
use crate::theme::{self, Palette};
use crate::widgets as w;
use egui::{pos2, vec2, Align, Align2, Layout, Sense};
use pdfium_render::prelude::PdfDocumentMetadataTagType as Tag;

/// Lista de categorías a la izquierda de un diálogo.
fn side_tabs(ui: &mut egui::Ui, p: &Palette, tab: &mut usize, labels: &[&str]) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for (i, label) in labels.iter().enumerate() {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
        // para los guiones de prueba (`press RÓTULO`)
        w::seen(label, rect);
        let sel = *tab == i;
        if sel {
            ui.painter().rect_filled(rect, 8.0, p.accent_soft);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 8.0, p.hover);
        }
        ui.painter().text(
            pos2(rect.min.x + 12.0, rect.center().y - 0.5),
            Align2::LEFT_CENTER,
            *label,
            if sel { theme::semi(13.5) } else { theme::reg(13.5) },
            if sel { p.accent } else { p.text },
        );
        if resp.clicked() {
            *tab = i;
        }
    }
}

fn heading(ui: &mut egui::Ui, p: &Palette, title: &str, desc: &str) {
    ui.label(egui::RichText::new(title).font(theme::semi(13.5)));
    if !desc.is_empty() {
        ui.label(egui::RichText::new(desc).font(theme::reg(12.5)).color(p.muted));
    }
    ui.add_space(2.0);
}

fn coming(ui: &mut egui::Ui, p: &Palette, icon: &str, what: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 220.0), Sense::hover());
    let c = pos2(rect.center().x, rect.min.y + 84.0);
    ui.painter().circle_filled(c, 32.0, p.accent_soft);
    ui.painter().text(c, Align2::CENTER_CENTER, icon, theme::icon(28.0), p.accent);
    ui.painter().text(pos2(c.x, c.y + 54.0), Align2::CENTER_CENTER, what, theme::semi(14.0), p.text);
    ui.painter().text(
        pos2(c.x, c.y + 76.0),
        Align2::CENTER_CENTER,
        tr("Estas opciones llegarán junto con la función.", "These options will arrive with the feature."),
        theme::reg(12.5),
        p.muted,
    );
}

/// Fila «etiqueta ........ valor» de la ficha de propiedades.
fn kv(ui: &mut egui::Ui, p: &Palette, key: &str, value: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, key, theme::reg(13.0), p.muted);
    let shown = if value.is_empty() { "—".to_string() } else { w::elide(ui, value, theme::reg(13.0), rect.width() - 170.0) };
    ui.painter().text(pos2(rect.max.x, rect.center().y), Align2::RIGHT_CENTER, shown, theme::reg(13.0), p.text);
}

/// Lee un intervalo como «1-3, 5» y devuelve índices de página (desde 0), sin repetir.
pub fn parse_pages(text: &str, count: usize) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for part in text.split([',', ';', ' ']).filter(|s| !s.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim().parse::<usize>().ok(), b.trim().parse::<usize>().ok()),
            None => (part.trim().parse::<usize>().ok(), part.trim().parse::<usize>().ok()),
        };
        if let (Some(a), Some(b)) = (a, b) {
            for n in a.min(b)..=a.max(b) {
                if n >= 1 && n <= count && !out.contains(&(n - 1)) {
                    out.push(n - 1);
                }
            }
        }
    }
    out
}

impl App {
    /// Diálogo de recorte. Devuelve Some(true) para aplicar y Some(false) para cancelar.
    pub fn crop_ui(&mut self, ui: &mut egui::Ui, st: &mut crate::app::CropState) -> Option<bool> {
        let p = self.pal;
        let mut out = None;
        let Some(dv) = self.cur() else { return Some(false) };
        let Some(info) = dv.doc.pages.get(st.page).copied() else { return Some(false) };
        let count = dv.doc.page_count();
        if st.tex.is_none() {
            let px = (info.w * 460.0 / info.h.max(1.0)).clamp(80.0, 900.0) as u32 * 2;
            st.tex = dv.doc.render(st.page, px).map(|img| ui.ctx().load_texture("crop_preview", img, egui::TextureOptions::LINEAR));
        }
        const CM: f32 = 2.54 / 72.0;
        ui.set_width(820.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(270.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                heading(ui, &p, tr("Márgenes de recorte", "Crop Margin"), tr("Cuánto se quita de cada lado.", "How much is removed from each side."));
                let labels = [tr("Arriba", "Top"), tr("Abajo", "Bottom"), tr("Izquierda", "Left"), tr("Derecha", "Right")];
                let icons = [ic::ARROW_LINE_UP, ic::ARROW_LINE_DOWN, ic::ARROW_LINE_LEFT, ic::ARROW_LINE_RIGHT];
                egui::Grid::new("crop_margins").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                    for i in 0..4 {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(icons[i]).font(theme::icon(17.0)).color(p.icon));
                            ui.label(egui::RichText::new(labels[i]).font(theme::reg(13.0)));
                        });
                        let limit = if i < 2 { info.h } else { info.w } - st.margins[i ^ 1] - 8.0;
                        let mut cm = st.margins[i] * CM;
                        if ui.add(egui::DragValue::new(&mut cm).range(0.0..=(limit * CM).max(0.0)).speed(0.02).max_decimals(2).suffix(" cm")).changed() {
                            st.margins[i] = (cm / CM).clamp(0.0, limit.max(0.0));
                        }
                        ui.end_row();
                    }
                });
                if ui.link(tr("Quitar el recorte", "Reset")).clicked() {
                    st.margins = [0.0; 4];
                }
                ui.add_space(14.0);
                heading(ui, &p, tr("Páginas", "Page Range"), "");
                let custom = !st.all && !st.custom.is_empty();
                if ui.radio(!st.all && !custom, format!("{} ({})", tr("Solo la página actual", "Current page only"), st.page + 1)).clicked() {
                    st.all = false;
                    st.custom.clear();
                }
                if ui.radio(st.all, tr("Todas las páginas", "All pages")).clicked() {
                    st.all = true;
                }
                ui.horizontal(|ui| {
                    if ui.radio(custom, tr("Personalizado", "Custom")).clicked() {
                        st.all = false;
                        if st.custom.is_empty() {
                            st.custom = format!("{}", st.page + 1);
                        }
                    }
                    let r = ui.add(egui::TextEdit::singleline(&mut st.custom).hint_text("1-3, 5").desired_width(90.0));
                    if r.changed() && !st.custom.is_empty() {
                        st.all = false;
                    }
                    ui.label(egui::RichText::new(format!("/ {count}")).font(theme::reg(12.5)).color(p.muted));
                });
                let names = [tr("Pares e impares", "Odd and even"), tr("Solo impares", "Odd pages only"), tr("Solo pares", "Even pages only")];
                egui::ComboBox::from_id_salt("crop_parity").width(200.0).selected_text(names[st.parity.min(2) as usize]).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut st.parity, i as u8, *n);
                    }
                });
            });
            ui.add_space(18.0);
            ui.vertical(|ui| {
                ui.set_width(520.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(tr("Ajusta la zona de recorte", "Adjust cropping area")).font(theme::reg(13.0)).color(p.muted));
                    ui.add_space(4.0);
                    // vista previa: la página con la zona que se conserva y tiradores para ajustarla
                    let k = (440.0 / info.h).min(500.0 / info.w);
                    let (rect, _) = ui.allocate_exact_size(vec2(info.w * k, info.h * k), Sense::hover());
                    ui.painter().rect_filled(rect, 0.0, egui::Color32::WHITE);
                    if let Some(t) = &st.tex {
                        ui.painter().image(t.id(), rect, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
                    }
                    let keep = egui::Rect::from_min_max(
                        rect.min + vec2(st.margins[2] * k, st.margins[0] * k),
                        rect.max - vec2(st.margins[3] * k, st.margins[1] * k),
                    );
                    let dim = egui::Color32::from_black_alpha(120);
                    let pt = ui.painter();
                    pt.rect_filled(egui::Rect::from_min_max(rect.min, pos2(rect.max.x, keep.min.y)), 0.0, dim);
                    pt.rect_filled(egui::Rect::from_min_max(pos2(rect.min.x, keep.max.y), rect.max), 0.0, dim);
                    pt.rect_filled(egui::Rect::from_min_max(pos2(rect.min.x, keep.min.y), pos2(keep.min.x, keep.max.y)), 0.0, dim);
                    pt.rect_filled(egui::Rect::from_min_max(pos2(keep.max.x, keep.min.y), pos2(rect.max.x, keep.max.y)), 0.0, dim);
                    let blue = egui::Color32::from_rgb(70, 130, 255);
                    pt.rect_stroke(keep, 0.0, egui::Stroke::new(1.5, blue), egui::StrokeKind::Inside);
                    for (h, c) in crate::viewer::handle_points(keep).into_iter().enumerate() {
                        let resp = ui.interact(egui::Rect::from_center_size(c, vec2(18.0, 18.0)), ui.scope_id().with(("crop_handle", h)), Sense::drag());
                        ui.painter().circle_filled(c, 5.0, egui::Color32::WHITE);
                        ui.painter().circle_stroke(c, 5.0, egui::Stroke::new(1.5, blue));
                        if resp.dragged() {
                            let d = resp.drag_delta() / k;
                            // lados que mueve cada tirador: (izquierda, derecha, arriba, abajo)
                            let (l, r, t, b) = match h {
                                0 => (true, false, true, false),
                                1 => (false, true, true, false),
                                2 => (true, false, false, true),
                                3 => (false, true, false, true),
                                4 => (false, false, true, false),
                                5 => (false, false, false, true),
                                6 => (true, false, false, false),
                                _ => (false, true, false, false),
                            };
                            let m = &mut st.margins;
                            if t {
                                m[0] = (m[0] + d.y).clamp(0.0, (info.h - m[1] - 8.0).max(0.0));
                            }
                            if b {
                                m[1] = (m[1] - d.y).clamp(0.0, (info.h - m[0] - 8.0).max(0.0));
                            }
                            if l {
                                m[2] = (m[2] + d.x).clamp(0.0, (info.w - m[3] - 8.0).max(0.0));
                            }
                            if r {
                                m[3] = (m[3] - d.x).clamp(0.0, (info.w - m[2] - 8.0).max(0.0));
                            }
                        }
                    }
                    ui.add_space(6.0);
                    let (cw, ch) = ((info.w - st.margins[2] - st.margins[3]) * CM, (info.h - st.margins[0] - st.margins[1]) * CM);
                    ui.label(egui::RichText::new(format!("{}: {cw:.2} × {ch:.2} cm", tr("Tamaño de la página recortada", "Cropped page size"))).font(theme::reg(13.0)));
                });
            });
        });
        ui.add_space(14.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if w::dialog_btn(ui, &p, tr("Cancelar", "Cancel"), false).clicked() {
                out = Some(false);
            }
            if w::dialog_btn(ui, &p, tr("Aplicar", "Apply"), true).clicked() {
                out = Some(true);
            }
        });
        out
    }

    pub fn apply_crop(&mut self, ctx: &egui::Context, st: &crate::app::CropState) {
        let Some(dv) = self.cur_mut() else { return };
        let count = dv.doc.page_count();
        let mut pages: Vec<usize> = if st.all {
            (0..count).collect()
        } else if !st.custom.trim().is_empty() {
            parse_pages(&st.custom, count)
        } else {
            vec![st.page]
        };
        match st.parity {
            1 => pages.retain(|p| p % 2 == 0),
            2 => pages.retain(|p| p % 2 == 1),
            _ => {}
        }
        if pages.is_empty() {
            self.fail(ctx, tr("Ese intervalo no contiene ninguna página", "That range contains no pages"));
            return;
        }
        let res = dv.doc.crop_pages(&pages, st.margins);
        dv.after_change();
        dv.sel_area = None;
        match res {
            Ok(()) => self.say(ctx, format!("{} {}", pages.len(), tr("página(s) recortada(s)", "page(s) cropped"))),
            Err(e) if e == "small" => self.fail(ctx, tr("El recorte dejaría la página demasiado pequeña", "The crop would leave the page too small")),
            Err(e) => self.fail(ctx, crate::app::edit_error(&e)),
        }
    }

    /// Devuelve true cuando hay que cerrar el diálogo.
    pub fn prefs_ui(&mut self, ui: &mut egui::Ui, tab: &mut usize) -> bool {
        let p = self.pal;
        let mut close = false;
        ui.set_width(680.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(176.0);
                side_tabs(
                    ui,
                    &p,
                    tab,
                    &[
                        tr("General", "General"),
                        tr("Idioma", "Language"),
                        tr("Atajos de teclado", "Shortcuts"),
                        tr("Comentarios", "Comment"),
                        "OCR",
                        tr("Unidades y cuadrícula", "Units & Grid"),
                        tr("Firma", "Signature"),
                    ],
                );
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.set_width(460.0);
                ui.set_min_height(372.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                match *tab {
                    0 => self.prefs_general(ui),
                    1 => {
                        heading(ui, &p, tr("Idioma", "Language"), tr("Idioma de los menús y botones.", "Language of menus and buttons."));
                        let mut lang = self.settings.lang;
                        if w::segmented(ui, &p, &mut lang, &[(Lang::Es, "Español"), (Lang::En, "English")]) {
                            self.settings.lang = lang;
                            i18n::set(lang);
                            self.settings.save();
                            self.recent_meta_at = -100.0;
                        }
                    }
                    2 => {
                        heading(ui, &p, tr("Atajos de teclado", "Keyboard shortcuts"), "");
                        let rows: [(&str, &str); 18] = [
                            (tr("Abrir", "Open"), "Ctrl+O"),
                            (tr("Nuevo PDF en blanco", "New blank PDF"), "Ctrl+N"),
                            (tr("Guardar", "Save"), "Ctrl+S"),
                            (tr("Guardar como", "Save As"), "Ctrl+Shift+S"),
                            (tr("Cerrar pestaña", "Close tab"), "Ctrl+W"),
                            (tr("Pestaña siguiente", "Next tab"), "Ctrl+Tab"),
                            (tr("Deshacer / Rehacer", "Undo / Redo"), "Ctrl+Z / Ctrl+Y"),
                            (tr("Buscar", "Search"), "Ctrl+F"),
                            (tr("Acercar / Alejar", "Zoom in / out"), "Ctrl + / Ctrl -"),
                            (tr("Zoom con la rueda", "Zoom with the wheel"), tr("Ctrl + rueda", "Ctrl + wheel")),
                            (tr("Tamaño real", "Actual size"), "Ctrl+0"),
                            (tr("Página anterior / siguiente", "Previous / next page"), tr("Re Pág / Av Pág", "PgUp / PgDn")),
                            (tr("Copiar / Cortar / Pegar páginas", "Copy / Cut / Paste pages"), "Ctrl+C / X / V"),
                            (tr("Eliminar páginas", "Delete pages"), tr("Supr", "Del")),
                            (tr("Propiedades", "Properties"), "Ctrl+D"),
                            (tr("Preferencias", "Preferences"), "Ctrl+K"),
                            (tr("Imprimir", "Print"), "Ctrl+P"),
                            (tr("Pantalla completa", "Full screen"), "F11"),
                        ];
                        egui::ScrollArea::vertical().max_height(330.0).auto_shrink(false).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (k, v) in rows {
                                kv(ui, &p, k, v);
                            }
                        });
                    }
                    3 => {
                        heading(
                            ui,
                            &p,
                            tr("Autor", "Author"),
                            tr(
                                "Nombre que queda guardado en cada comentario, marca y forma que añades al PDF. Quien reciba el archivo lo verá.",
                                "Name saved in every comment, mark and shape you add to the PDF. Whoever receives the file will see it.",
                            ),
                        );
                        let hint = format!("{} ({})", tr("Tu usuario de Windows", "Your Windows user name"), crate::notes::system_author());
                        let r = ui.add(egui::TextEdit::singleline(&mut self.settings.author).hint_text(hint).desired_width(320.0));
                        if r.changed() {
                            crate::notes::set_author(&self.settings.author);
                        }
                        if r.lost_focus() {
                            self.settings.save();
                        }
                    }
                    4 => coming(ui, &p, ic::SCAN, tr("Preferencias de OCR", "OCR preferences")),
                    5 => coming(ui, &p, ic::RULER, tr("Unidades y cuadrícula", "Units & grid")),
                    _ => coming(ui, &p, ic::SIGNATURE, tr("Preferencias de firma", "Signature preferences")),
                }
            });
        });
        ui.add_space(14.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if w::dialog_btn(ui, &p, tr("Listo", "Done"), true).clicked() {
                close = true;
            }
        });
        close
    }

    fn prefs_general(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        heading(
            ui,
            &p,
            tr("Versión", "Version"),
            tr("SlimePDF avisa cuando se publica una versión nueva.", "SlimePDF lets you know when a new version is released."),
        );
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("SlimePDF {}", crate::update::VERSION)).font(theme::semi(14.0)));
            ui.add_space(10.0);
            if ui.button(tr("Buscar actualizaciones", "Check for updates")).clicked() {
                self.cmds.push(crate::app::Cmd::CheckUpdates);
            }
        });
        if ui.checkbox(&mut self.settings.check_updates, tr("Buscar versiones nuevas al iniciar", "Check for new versions at startup")).changed() {
            self.settings.save();
        }
        ui.add_space(12.0);
        heading(
            ui,
            &p,
            tr("Tema", "Theme"),
            tr("«Sistema» sigue el modo claro u oscuro de Windows.", "\"System\" follows the Windows light or dark mode."),
        );
        let mut th = self.settings.theme;
        if w::segmented(
            ui,
            &p,
            &mut th,
            &[
                (ThemeMode::System, tr("Sistema", "System")),
                (ThemeMode::Light, tr("Claro", "Light")),
                (ThemeMode::Dark, tr("Oscuro", "Dark")),
            ],
        ) {
            self.settings.theme = th;
            self.settings.save();
        }
        ui.add_space(12.0);

        heading(ui, &p, tr("Zoom al abrir un documento", "Default zoom"), "");
        let mut z = self.settings.default_zoom;
        if w::segmented(
            ui,
            &p,
            &mut z,
            &[
                (ZoomPref::Auto, tr("Automático", "Automatic")),
                (ZoomPref::FitWidth, tr("Ancho", "Fit width")),
                (ZoomPref::FitPage, tr("Página", "Fit page")),
                (ZoomPref::Actual, "100 %"),
            ],
        ) {
            self.settings.default_zoom = z;
            self.settings.save();
        }
        ui.add_space(12.0);

        heading(ui, &p, tr("Herramienta al abrir un documento", "Default selection mode"), "");
        let mut hand = self.settings.default_hand;
        if w::segmented(ui, &p, &mut hand, &[(false, tr("Selección", "Selection")), (true, tr("Mano", "Hand"))]) {
            self.settings.default_hand = hand;
            self.settings.save();
        }
        ui.add_space(12.0);

        heading(ui, &p, tr("Lista de archivos recientes", "Recent files list"), "");
        ui.horizontal(|ui| {
            let mut n = self.settings.recent_limit;
            if ui.add(egui::DragValue::new(&mut n).range(5..=50).speed(0.2)).changed() {
                self.settings.recent_limit = n;
                self.settings.trim_recents();
                self.settings.save();
                self.recent_meta_at = -100.0;
            }
            ui.label(egui::RichText::new(tr("archivos (los destacados no cuentan)", "files (starred ones don't count)")).font(theme::reg(12.5)).color(p.muted));
        });
        ui.add_space(12.0);

        let mut thumbs = self.settings.open_thumbs;
        if ui
            .checkbox(&mut thumbs, tr("Mostrar las miniaturas al abrir un documento", "Show thumbnails when a document opens"))
            .changed()
        {
            self.settings.open_thumbs = thumbs;
            self.settings.save();
        }
    }

    /// Devuelve true cuando hay que cerrar el diálogo.
    pub fn props_ui(&mut self, ui: &mut egui::Ui, st: &mut PropsState) -> bool {
        let p = self.pal;
        let mut close = false;
        ui.set_width(680.0);
        let Some(dv) = self.cur() else { return true };
        let doc = &dv.doc;
        let cur = dv.current.min(doc.page_count().saturating_sub(1));
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(176.0);
                side_tabs(
                    ui,
                    &p,
                    &mut st.tab,
                    &[
                        tr("Descripción", "Description"),
                        tr("Vista inicial", "Initial View"),
                        tr("Seguridad", "Security"),
                        tr("Fuentes", "Fonts"),
                    ],
                );
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.set_width(460.0);
                ui.set_min_height(400.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                match st.tab {
                    0 => {
                        ui.label(egui::RichText::new(&doc.name).font(theme::semi(16.0)));
                        let path = doc
                            .path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| tr("Documento sin guardar", "Unsaved document").to_string());
                        ui.add(egui::Label::new(egui::RichText::new(path).font(theme::reg(12.5)).color(p.accent)).truncate());
                        ui.add_space(10.0);
                        kv(ui, &p, tr("Tamaño del archivo", "File size"), &format!("{:.1} KB", doc.bytes.len() as f64 / 1024.0));
                        if let Some(i) = doc.pages.get(cur) {
                            kv(ui, &p, tr("Tamaño de página", "Page size"), &format!("{:.2} × {:.2} cm", i.w * 2.54 / 72.0, i.h * 2.54 / 72.0));
                        }
                        kv(ui, &p, tr("Número de páginas", "Number of pages"), &doc.page_count().to_string());
                        // recuento de palabras bajo demanda
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                        ui.painter().text(pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, tr("Palabras", "Words"), theme::reg(13.0), p.muted);
                        match st.words {
                            Some(n) => {
                                ui.painter().text(pos2(rect.max.x, rect.center().y), Align2::RIGHT_CENTER, n.to_string(), theme::reg(13.0), p.text);
                            }
                            None => {
                                let label = tr("Contar", "Count");
                                let bw = w::text_width(ui, label, theme::semi(12.5)) + 24.0;
                                let br = egui::Rect::from_min_max(pos2(rect.max.x - bw, rect.min.y + 2.0), pos2(rect.max.x, rect.max.y - 2.0));
                                let resp = ui.interact(br, ui.scope_id().with("count_words"), Sense::click());
                                ui.painter().rect_filled(br, 7.0, if resp.hovered() { p.hover } else { p.surface });
                                ui.painter().rect_stroke(br, 7.0, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                                ui.painter().text(br.center(), Align2::CENTER_CENTER, label, theme::semi(12.5), p.text);
                                if resp.clicked() {
                                    st.words = Some(doc.word_count());
                                }
                            }
                        }
                        ui.add_space(8.0);
                        kv(ui, &p, tr("Título", "Title"), &doc.meta(Tag::Title));
                        kv(ui, &p, tr("Asunto", "Subject"), &doc.meta(Tag::Subject));
                        kv(ui, &p, tr("Palabras clave", "Keywords"), &doc.meta(Tag::Keywords));
                        kv(ui, &p, tr("Autor", "Author"), &doc.meta(Tag::Author));
                        kv(ui, &p, tr("Creado", "Created"), &doc.meta(Tag::CreationDate));
                        kv(ui, &p, tr("Última modificación", "Last modified"), &doc.meta(Tag::ModificationDate));
                        ui.add_space(8.0);
                        kv(ui, &p, tr("Productor del PDF", "PDF producer"), &doc.meta(Tag::Producer));
                        kv(ui, &p, tr("Versión de PDF", "PDF version"), &doc.pdf_version());
                        kv(ui, &p, tr("Aplicación", "Application"), &doc.meta(Tag::Creator));
                    }
                    1 => coming(ui, &p, ic::FRAME_CORNERS, tr("Vista inicial del documento", "Document initial view")),
                    2 => {
                        let (protected, perms) = doc.security();
                        kv(
                            ui,
                            &p,
                            tr("Método de seguridad", "Security method"),
                            if protected { tr("Protegido con contraseña", "Password protected") } else { tr("Sin seguridad", "No security") },
                        );
                        ui.add_space(8.0);
                        for (es, en, ok) in perms {
                            kv(ui, &p, tr(es, en), if ok { tr("Permitido", "Allowed") } else { tr("No permitido", "Not allowed") });
                        }
                    }
                    _ => {
                        if st.fonts.is_none() {
                            st.fonts = Some(doc.font_names());
                        }
                        let fonts = st.fonts.as_deref().unwrap_or(&[]);
                        if fonts.is_empty() {
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new(tr("Este documento no usa fuentes.", "This document uses no fonts.")).font(theme::reg(13.0)).color(p.muted));
                        }
                        egui::ScrollArea::vertical().max_height(390.0).auto_shrink(false).show(ui, |ui| {
                            for (name, embedded) in fonts {
                                kv(ui, &p, name, if *embedded { tr("Incrustada", "Embedded") } else { tr("No incrustada", "Not embedded") });
                            }
                        });
                    }
                }
            });
        });
        ui.add_space(14.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if w::dialog_btn(ui, &p, tr("Cerrar", "Close"), true).clicked() {
                close = true;
            }
        });
        close
    }
}
