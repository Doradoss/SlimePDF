//! Diálogos (preferencias, acerca de, confirmaciones, contraseña) y avisos.

use crate::app::{App, Cmd, Dialog};
use crate::i18n::tr;
use crate::icons as ic;
use crate::theme;
use crate::widgets as w;
use egui::{vec2, Align, Align2, Color32, Layout, Stroke, Vec2};

enum Out {
    Keep,
    Close,
    SaveClose(usize),
    DiscardClose(usize),
    Exit,
    Open(std::path::PathBuf, String),
    /// Aplicar el recorte configurado en el diálogo.
    Crop,
    /// Mandar a la impresora lo elegido en el diálogo.
    Print,
    /// Aplicar una herramienta del documento.
    Tool,
    /// Empezar el reconocimiento de texto.
    Ocr,
    /// Cancelar el reconocimiento en marcha.
    OcrCancel,
}

impl App {
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.dialog.take() else { return };
        let p = self.pal;
        let mut out = Out::Keep;
        let frame = egui::Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(16)
            .inner_margin(egui::Margin::same(24))
            .shadow(egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: p.shadow });
        let title = |ui: &mut egui::Ui, text: &str| {
            ui.label(egui::RichText::new(text).font(theme::semi(18.0)));
            ui.add_space(10.0);
        };
        let resp = egui::Modal::new(egui::Id::unique("slime_dialog"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(if p.dark { 150 } else { 90 }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                match &mut dlg {
                    Dialog::Prefs(tab) => {
                        title(ui, tr("Preferencias", "Preferences"));
                        if self.prefs_ui(ui, tab) {
                            out = Out::Close;
                        }
                    }
                    Dialog::Tool(t) => {
                        title(ui, t.title());
                        match self.tool_ui(ui, t) {
                            Some(true) => out = Out::Tool,
                            Some(false) => out = Out::Close,
                            None => {}
                        }
                    }
                    Dialog::Crop(st) => {
                        title(ui, tr("Recortar página", "Set Crop Box"));
                        match self.crop_ui(ui, st) {
                            Some(true) => out = Out::Crop,
                            Some(false) => out = Out::Close,
                            None => {}
                        }
                    }
                    Dialog::Ocr(st) => {
                        title(ui, tr("Reconocer texto (OCR)", "OCR PDF"));
                        match self.ocr_ui(ui, st) {
                            Some(true) => out = Out::Ocr,
                            Some(false) => out = Out::Close,
                            None => {}
                        }
                    }
                    Dialog::OcrProgress => {
                        let turning = self.ocr.as_ref().is_some_and(|o| o.mode == crate::ocr::STRAIGHTEN);
                        title(ui, if turning { tr("Enderezando", "Straightening") } else { tr("Reconociendo texto", "Recognizing text") });
                        if self.ocr_progress_ui(ui) {
                            out = Out::OcrCancel;
                        }
                    }
                    Dialog::Print(st) => {
                        title(ui, tr("Imprimir", "Print"));
                        let result = self.print_ui(ui, st);
                        // la impresora elegida se recuerda para la próxima vez
                        if let Some(name) = st.chosen.take() {
                            if name != self.settings.last_printer {
                                self.settings.last_printer = name;
                                self.settings.save();
                            }
                        }
                        match result {
                            Some(true) => out = Out::Print,
                            Some(false) => out = Out::Close,
                            None => {}
                        }
                    }
                    Dialog::Props(st) => {
                        title(ui, tr("Propiedades", "Properties"));
                        if self.props_ui(ui, st) {
                            out = Out::Close;
                        }
                    }
                    Dialog::About => {
                        ui.set_width(360.0);
                        ui.vertical_centered(|ui| {
                            if let Some(t) = &self.logo {
                                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(84.0)));
                            }
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("SlimePDF").font(theme::semi(22.0)));
                            ui.label(
                                egui::RichText::new(format!("{} {}", tr("Versión", "Version"), env!("CARGO_PKG_VERSION")))
                                    .font(theme::reg(13.0))
                                    .color(p.muted),
                            );
                            ui.add_space(10.0);
                            ui.label(
                                egui::RichText::new(tr(
                                    "Lector y editor de PDF ligero, hecho en Rust.",
                                    "A lightweight PDF reader and editor, made in Rust.",
                                ))
                                .font(theme::reg(13.5)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(tr(
                                    "Motor PDF: PDFium · Iconos: Phosphor · Interfaz: egui",
                                    "PDF engine: PDFium · Icons: Phosphor · UI: egui",
                                ))
                                .font(theme::reg(12.0))
                                .color(p.muted),
                            );
                            ui.add_space(14.0);
                            if ui.link(tr("Buscar actualizaciones", "Check for updates")).clicked() {
                                self.cmds.push(Cmd::CheckUpdates);
                            }
                            ui.add_space(10.0);
                            if w::dialog_btn(ui, &p, tr("Cerrar", "Close"), true).clicked() {
                                out = Out::Close;
                            }
                        });
                    }
                    Dialog::WebUrl(url) => {
                        ui.set_width(480.0);
                        title(ui, tr("Página web a PDF", "Web page to PDF"));
                        ui.label(egui::RichText::new(tr("Escribe o pega la dirección de la página:", "Type or paste the page address:")).font(theme::reg(13.5)).color(p.muted));
                        ui.add_space(6.0);
                        let field = ui.add(egui::TextEdit::singleline(url).hint_text("https://…").desired_width(f32::INFINITY));
                        field.request_focus();
                        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(6.0);
                        if ui.link(tr("O elige un archivo HTML guardado…", "Or choose a saved HTML file…")).clicked() {
                            if let Some(f) = self.file_dialog().add_filter("HTML", crate::convert::Source::Web.exts()).pick_file() {
                                self.cmds.push(Cmd::ConvertWeb(f.display().to_string()));
                                out = Out::Close;
                            }
                        }
                        ui.add_space(16.0);
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
                            if (w::dialog_btn(ui, &p, tr("Convertir", "Convert"), true).clicked() || enter) && !url.trim().is_empty() {
                                self.cmds.push(Cmd::ConvertWeb(url.clone()));
                                out = Out::Close;
                            }
                            if w::dialog_btn(ui, &p, tr("Cancelar", "Cancel"), false).clicked() {
                                out = Out::Close;
                            }
                        });
                    }
                    Dialog::Update(r) => {
                        ui.set_width(460.0);
                        title(ui, tr("Hay una versión nueva de SlimePDF", "A new version of SlimePDF is available"));
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {}  ·  {} {}",
                                tr("Tu versión:", "Your version:"),
                                crate::update::VERSION,
                                tr("Nueva versión:", "New version:"),
                                r.version
                            ))
                            .font(theme::semi(13.5)),
                        );
                        if !r.notes.is_empty() {
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new(tr("Novedades", "What's new")).font(theme::semi(13.0)).color(p.muted));
                            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(&r.notes).font(theme::reg(13.0))).wrap());
                            });
                        }
                        ui.add_space(18.0);
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
                            if w::dialog_btn(ui, &p, tr("Descargar", "Download"), true).clicked() {
                                crate::update::open_url(&r.url);
                                out = Out::Close;
                            }
                            if w::dialog_btn(ui, &p, tr("Más tarde", "Later"), false).clicked() {
                                out = Out::Close;
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                if ui.link(tr("Omitir esta versión", "Skip this version")).clicked() {
                                    self.settings.skip_version = r.version.clone();
                                    self.settings.save();
                                    out = Out::Close;
                                }
                            });
                        });
                    }
                    Dialog::ConfirmClose(i) => {
                        ui.set_width(420.0);
                        let name = self.docs.get(*i).map(|d| d.doc.name.clone()).unwrap_or_default();
                        title(ui, tr("¿Guardar los cambios?", "Save changes?"));
                        ui.label(
                            egui::RichText::new(format!(
                                "«{name}» {}",
                                tr("tiene cambios sin guardar. Si no los guardas, se perderán.", "has unsaved changes. They will be lost if you don't save them.")
                            ))
                            .font(theme::reg(13.5))
                            .color(p.muted),
                        );
                        ui.add_space(20.0);
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
                            if w::dialog_btn(ui, &p, tr("Guardar", "Save"), true).clicked() {
                                out = Out::SaveClose(*i);
                            }
                            if w::dialog_btn(ui, &p, tr("No guardar", "Don't save"), false).clicked() {
                                out = Out::DiscardClose(*i);
                            }
                            if w::dialog_btn(ui, &p, tr("Cancelar", "Cancel"), false).clicked() {
                                out = Out::Close;
                            }
                        });
                    }
                    Dialog::ConfirmExit => {
                        ui.set_width(420.0);
                        title(ui, tr("Hay cambios sin guardar", "There are unsaved changes"));
                        let names: Vec<String> = self.docs.iter().filter(|d| d.doc.dirty).map(|d| d.doc.name.clone()).collect();
                        ui.label(
                            egui::RichText::new(format!(
                                "{}\n{}",
                                tr("Si sales ahora se perderán los cambios de:", "If you exit now you will lose the changes in:"),
                                names.join(", ")
                            ))
                            .font(theme::reg(13.5))
                            .color(p.muted),
                        );
                        ui.add_space(20.0);
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
                            if w::dialog_btn(ui, &p, tr("Volver", "Go back"), true).clicked() {
                                out = Out::Close;
                            }
                            if w::dialog_btn(ui, &p, tr("Salir sin guardar", "Exit without saving"), false).clicked() {
                                out = Out::Exit;
                            }
                        });
                    }
                    Dialog::Password { path, input, wrong } => {
                        ui.set_width(400.0);
                        title(ui, tr("PDF protegido", "Protected PDF"));
                        ui.label(
                            egui::RichText::new(format!(
                                "«{}» {}",
                                crate::engine::file_name(path),
                                tr("necesita una contraseña para abrirse.", "needs a password to open.")
                            ))
                            .font(theme::reg(13.5))
                            .color(p.muted),
                        );
                        ui.add_space(8.0);
                        let r = ui.add(
                            egui::TextEdit::singleline(input)
                                .password(true)
                                .hint_text(tr("Contraseña", "Password"))
                                .desired_width(f32::INFINITY),
                        );
                        r.request_focus();
                        if *wrong {
                            ui.label(
                                egui::RichText::new(tr("Contraseña incorrecta. Inténtalo de nuevo.", "Wrong password. Try again."))
                                    .font(theme::reg(12.5))
                                    .color(p.danger),
                            );
                        }
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(16.0);
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
                            if (w::dialog_btn(ui, &p, tr("Abrir", "Open"), true).clicked() || enter) && !input.is_empty() {
                                out = Out::Open(path.clone(), input.clone());
                            }
                            if w::dialog_btn(ui, &p, tr("Cancelar", "Cancel"), false).clicked() {
                                out = Out::Close;
                            }
                        });
                    }
                }
            });
        // el avance del OCR solo se cierra al terminar o con su botón Cancelar
        if resp.should_close() && matches!(out, Out::Keep) && !matches!(dlg, Dialog::OcrProgress) {
            out = Out::Close;
        }
        match out {
            Out::Keep => self.dialog = Some(dlg),
            Out::Close => {}
            Out::SaveClose(i) => self.save_and_close(ctx, i),
            Out::DiscardClose(i) => self.cmds.push(Cmd::CloseTabForce(i)),
            Out::Exit => self.exit_now(ctx),
            Out::Open(path, pw) => self.open_with_password(ctx, path, pw),
            Out::Ocr => {
                if let Dialog::Ocr(st) = dlg {
                    self.start_ocr(ctx, &st);
                }
            }
            Out::OcrCancel => {
                if let Some(run) = &self.ocr {
                    run.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.dialog = Some(dlg);
            }
            Out::Tool => {
                if let Dialog::Tool(t) = dlg {
                    if let Some(t) = self.tool_apply(ctx, *t) {
                        self.dialog = Some(Dialog::Tool(Box::new(t)));
                    }
                }
            }
            Out::Print => {
                if let Dialog::Print(st) = dlg {
                    self.start_print(ctx, &st);
                }
            }
            Out::Crop => {
                if let Dialog::Crop(st) = dlg {
                    self.apply_crop(ctx, &st);
                }
            }
        }
    }

    pub fn toast_ui(&mut self, ctx: &egui::Context) {
        let p = self.pal;
        let now = ctx.input(|i| i.time);
        let Some(t) = &self.toast else { return };
        if now > t.until {
            self.toast = None;
            return;
        }
        let (bg, fg, icon, icol) = if t.error {
            (if p.dark { Color32::from_rgb(0x4a, 0x1f, 0x1f) } else { Color32::from_rgb(0xfd, 0xe7, 0xe5) }, p.text, ic::WARNING_CIRCLE, p.danger)
        } else {
            (if p.dark { Color32::from_rgb(0x3a, 0x30, 0x35) } else { Color32::from_rgb(0x2b, 0x1f, 0x25) }, Color32::from_rgb(0xf7, 0xf0, 0xf3), ic::CHECK_CIRCLE, Color32::from_rgb(0xf0, 0xa9, 0xc4))
        };
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Tooltip)
            // los clics lo atraviesan: tapaba la parte de abajo de la página al dibujar
            .interactable(false)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -56.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(bg)
                    .corner_radius(12)
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .shadow(egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: p.shadow })
                    .show(ui, |ui| {
                        ui.set_max_width(560.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(icon).font(theme::icon_fill(18.0)).color(icol));
                            ui.add(egui::Label::new(egui::RichText::new(&t.text).font(theme::reg(13.5)).color(fg)).wrap());
                        });
                    });
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
}
