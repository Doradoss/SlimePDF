//! Tira de pestañas de documentos, cinta de herramientas y barra de estado.

use crate::app::{App, Cmd, Fit, PageMode, RibbonTab, Side, Tool};
use crate::draw::{DrawCmd, DrawTool};
use crate::forms::FieldKind;
use crate::pagedecor::DecorKind;
use crate::shapes::Kind;
use crate::toolsui::ToolCmd;
use crate::i18n::tr;
use crate::icons as ic;
use crate::theme::{self, Palette};
use crate::widgets::{self as w, menu_item, menu_sep};
use egui::{pos2, vec2, Align, Align2, Color32, CornerRadius, Layout, Rect, Sense, Stroke, Vec2};

enum Item {
    Btn { icon: &'static str, label: &'static str, cmd: Cmd, on: bool },
    Menu { icon: &'static str, label: &'static str, on: bool, entries: Vec<(&'static str, &'static str, Cmd)> },
    Icon { icon: &'static str, tip: &'static str, cmd: Cmd, on: bool },
    /// Rotulador (resaltar, subrayar…): al pulsarlo se elige color y opacidad.
    Mark { icon: &'static str, label: Option<&'static str>, tip: &'static str, kind: crate::engine::Markup, on: bool },
    /// Botón con acción propia y flecha de menú aparte.
    Split { icon: &'static str, label: &'static str, tip: &'static str, on: bool, cmd: Cmd, entries: Vec<(&'static str, &'static str, Cmd)> },
    Sep,
}

fn b(icon: &'static str, es: &'static str, en: &'static str, cmd: Cmd) -> Item {
    Item::Btn { icon, label: tr(es, en), cmd, on: false }
}

/// Botón preparado para una función que llegará en otra versión.
fn soon(icon: &'static str, es: &'static str, en: &'static str) -> Item {
    Item::Btn { icon, label: tr(es, en), cmd: Cmd::Soon(es, en), on: false }
}

fn e(icon: &'static str, es: &'static str, en: &'static str, cmd: Cmd) -> (&'static str, &'static str, Cmd) {
    (icon, tr(es, en), cmd)
}

fn es(icon: &'static str, es: &'static str, en: &'static str) -> (&'static str, &'static str, Cmd) {
    (icon, tr(es, en), Cmd::Soon(es, en))
}

/// Menú Archivo. `recents` y `folders` alimentan los submenús de recientes.
fn file_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    cmds: &mut Vec<Cmd>,
    has_doc: bool,
    recents: &[std::path::PathBuf],
    folders: &[std::path::PathBuf],
) {
    ui.set_min_width(262.0);
    // Dentro de un submenú: añade la orden y cierra todo el menú.
    fn sub(ui: &mut egui::Ui, p: &Palette, cmds: &mut Vec<Cmd>, icon: &str, label: &str, cmd: Cmd) {
        if menu_item(ui, p, icon, label, "", true) {
            cmds.push(cmd);
            ui.close();
        }
    }
    if menu_item(ui, p, ic::FOLDER_OPEN, tr("Abrir…", "Open…"), "Ctrl+O", true) {
        cmds.push(Cmd::OpenDialog);
    }
    w::submenu_item(ui, p, ic::CLOCK, tr("Abrir reciente", "Open Recent"), !recents.is_empty(), |ui| {
        for path in recents.iter().take(12) {
            let name = crate::engine::file_name(path);
            let name = w::elide(ui, &name, theme::reg(13.5), 300.0);
            let icon = if crate::engine::is_image(path) { ic::IMAGE } else { ic::FILE_PDF };
            sub(ui, p, cmds, icon, &name, Cmd::OpenPaths(vec![path.clone()]));
        }
    });
    w::submenu_item(ui, p, ic::FILE_PLUS, tr("Crear", "Create"), true, |ui| {
        sub(ui, p, cmds, ic::FILE_ARROW_UP, tr("Desde archivo…", "From file…"), Cmd::OpenDialog);
        sub(ui, p, cmds, ic::IMAGE, tr("Desde imágenes…", "From images…"), Cmd::CreateFromImages);
        sub(ui, p, cmds, ic::STACK, tr("Combinando archivos…", "By combining files…"), Cmd::Combine);
        sub(ui, p, cmds, ic::CLIPBOARD, tr("Desde el portapapeles", "From clipboard"), Cmd::Soon("Crear desde el portapapeles", "Create from clipboard"));
        sub(ui, p, cmds, ic::SCAN, tr("Desde escáner", "From scanner"), Cmd::Soon("Crear desde escáner", "Create from scanner"));
        sub(ui, p, cmds, ic::FILE, tr("PDF en blanco", "Blank PDF"), Cmd::CreateBlank);
    });
    menu_sep(ui, p);
    if menu_item(ui, p, ic::FLOPPY_DISK, tr("Guardar", "Save"), "Ctrl+S", has_doc) {
        cmds.push(Cmd::Save);
    }
    if menu_item(ui, p, ic::FLOPPY_DISK_BACK, tr("Guardar como…", "Save As…"), "Ctrl+Shift+S", has_doc) {
        cmds.push(Cmd::SaveAs);
    }
    w::submenu_item(ui, p, ic::FLOPPY_DISK, tr("Guardar como otro", "Save As Other"), has_doc, |ui| {
        sub(ui, p, cmds, ic::ARROWS_IN, tr("PDF de tamaño reducido", "Reduced-size PDF"), Cmd::Tool(ToolCmd::Compress));
        sub(ui, p, cmds, ic::STACK_SIMPLE, tr("PDF aplanado", "Flattened PDF"), Cmd::Tool(ToolCmd::Flatten));
        sub(ui, p, cmds, ic::ARCHIVE, tr("PDF/A (archivo)", "PDF/A (archival)"), Cmd::Soon("PDF/A", "PDF/A"));
    });
    w::submenu_item(ui, p, ic::FOLDER, tr("Guardar en carpeta reciente", "Save in Recent Folder"), has_doc && !folders.is_empty(), |ui| {
        for dir in folders.iter().take(10) {
            let name = w::elide(ui, &dir.display().to_string(), theme::reg(13.5), 340.0);
            sub(ui, p, cmds, ic::FOLDER, &name, Cmd::SaveIn(dir.clone()));
        }
    });
    menu_sep(ui, p);
    w::submenu_item(ui, p, ic::EXPORT, tr("Exportar a", "Export To"), has_doc, |ui| {
        sub(ui, p, cmds, ic::FILE_DOC, "Word", Cmd::ConvertTo(crate::convert::Target::Word));
        sub(ui, p, cmds, ic::FILE_XLS, "Excel", Cmd::ConvertTo(crate::convert::Target::Excel));
        sub(ui, p, cmds, ic::FILE_PPT, "PowerPoint", Cmd::ConvertTo(crate::convert::Target::PowerPoint));
        sub(ui, p, cmds, ic::FILE_IMAGE, tr("Imagen", "Image"), Cmd::ExportImages);
        sub(ui, p, cmds, ic::FILE_TXT, tr("Texto", "Text"), Cmd::ExportText);
        sub(ui, p, cmds, ic::BOOK_OPEN, "Epub", Cmd::Soon("Exportar a Epub", "Export to Epub"));
        sub(ui, p, cmds, ic::FILE_HTML, "HTML", Cmd::ConvertTo(crate::convert::Target::Html));
        sub(ui, p, cmds, ic::MARKDOWN_LOGO, "Markdown", Cmd::ConvertTo(crate::convert::Target::Markdown));
        sub(ui, p, cmds, ic::FILE_TEXT, "RTF", Cmd::Soon("Exportar a RTF", "Export to RTF"));
        sub(ui, p, cmds, ic::ARCHIVE, "PDF/A", Cmd::Soon("Exportar a PDF/A", "Export to PDF/A"));
        sub(ui, p, cmds, ic::FILE_IMAGE, tr("PDF basado en imagen", "Image-based PDF"), Cmd::Tool(ToolCmd::ImagePdf));
    });
    if menu_item(ui, p, ic::PRINTER, tr("Imprimir…", "Print…"), "Ctrl+P", has_doc) {
        cmds.push(Cmd::Print);
    }
    if menu_item(ui, p, ic::INFO, tr("Propiedades", "Properties"), "Ctrl+D", has_doc) {
        cmds.push(Cmd::Props);
    }
    if menu_item(ui, p, ic::SLIDERS_HORIZONTAL, tr("Preferencias", "Preferences"), "Ctrl+K", true) {
        cmds.push(Cmd::Prefs);
    }
    menu_sep(ui, p);
    if menu_item(ui, p, ic::SIGN_OUT, tr("Salir", "Exit"), "Alt+F4", true) {
        cmds.push(Cmd::Exit);
    }
}

impl App {
    // ---------------- pestañas de documentos ----------------

    pub fn tab_strip(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let dark = self.is_dark(ui.ctx());
        let mut cmds: Vec<Cmd> = Vec::new();
        let top_round = CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 };
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        egui::Panel::top("tab_strip")
            .exact_size(42.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.base).inner_margin(egui::Margin { left: 8, right: 0, top: 6, bottom: 0 }))
            .show(ui, |ui| {
                // Toda la tira hace de barra de título: se arrastra para mover la ventana y
                // con doble clic se maximiza. Los botones de encima tienen prioridad.
                let bar = ui.max_rect().expand2(vec2(8.0, 6.0));
                let drag = ui.interact(bar, ui.scope_id().with("titlebar"), Sense::click_and_drag());
                if drag.double_clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                } else if drag.drag_started_by(egui::PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // inicio
                    let on_home = self.active.is_none() && !self.merge_active && !self.conv_active;
                    let (rect, resp) = ui.allocate_exact_size(vec2(46.0, 36.0), Sense::click());
                    if on_home {
                        ui.painter().rect_filled(rect, top_round, p.chrome);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect.shrink2(vec2(0.0, 3.0)), 8.0, p.hover);
                    }
                    if let Some(t) = &self.symbol {
                        let r = Rect::from_center_size(rect.center(), Vec2::splat(26.0));
                        ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    if resp.on_hover_text(tr("Inicio", "Home")).clicked() {
                        cmds.push(Cmd::Home);
                    }

                    let n = self.docs.len();
                    let avail = (ui.available_width() - 290.0).max(120.0);
                    let tab_w = if n == 0 { 0.0 } else { (avail / n as f32).clamp(96.0, 220.0) };
                    egui::ScrollArea::horizontal()
                        .max_width(avail)
                        .id_salt("doc_tabs")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (i, dv) in self.docs.iter().enumerate() {
                                    let sel = self.active == Some(i) && !self.merge_active && !self.conv_active;
                                    let (rect, resp) = ui.allocate_exact_size(vec2(tab_w, 36.0), Sense::click());
                                    let close_rect = Rect::from_center_size(pos2(rect.max.x - 18.0, rect.center().y), Vec2::splat(22.0));
                                    let close = ui.interact(close_rect, ui.scope_id().with(("close", dv.id)), Sense::click());
                                    let hovered = resp.hovered() || close.hovered();
                                    let painter = ui.painter();
                                    if sel {
                                        painter.rect_filled(rect, top_round, p.chrome);
                                    } else if hovered {
                                        painter.rect_filled(rect.shrink2(vec2(0.0, 3.0)), 8.0, p.hover);
                                    } else if i + 1 < n && self.active != Some(i + 1) {
                                        painter.line_segment(
                                            [pos2(rect.max.x + 1.0, rect.min.y + 10.0), pos2(rect.max.x + 1.0, rect.max.y - 10.0)],
                                            Stroke::new(1.0, p.border),
                                        );
                                    }
                                    painter.text(
                                        pos2(rect.min.x + 20.0, rect.center().y),
                                        Align2::CENTER_CENTER,
                                        ic::FILE_PDF,
                                        theme::icon(16.0),
                                        if sel { p.accent } else { p.muted },
                                    );
                                    let name = w::elide(ui, &dv.doc.name, theme::reg(13.5), tab_w - 68.0);
                                    let painter = ui.painter();
                                    painter.text(
                                        pos2(rect.min.x + 34.0, rect.center().y - 0.5),
                                        Align2::LEFT_CENTER,
                                        name,
                                        theme::reg(13.5),
                                        if sel { p.text } else { p.muted },
                                    );
                                    if close.hovered() {
                                        painter.rect_filled(close_rect, 6.0, p.press);
                                    }
                                    if dv.doc.dirty && !hovered {
                                        painter.circle_filled(close_rect.center(), 3.5, p.accent);
                                    } else if sel || hovered {
                                        painter.text(close_rect.center(), Align2::CENTER_CENTER, ic::X, theme::icon(12.0), p.icon);
                                    }
                                    let tip = dv
                                        .doc
                                        .path
                                        .as_ref()
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_else(|| tr("Documento nuevo (sin guardar)", "New document (unsaved)").to_string());
                                    if close.clicked() || resp.middle_clicked() {
                                        cmds.push(Cmd::CloseTab(i));
                                    } else if resp.on_hover_text(tip).clicked() {
                                        cmds.push(Cmd::Activate(i));
                                    }
                                }
                            });
                        });
                    // pestaña de la pantalla «Unir PDF», mientras está abierta
                    if self.merge.is_some() {
                        let sel = self.merge_active;
                        let (rect, resp) = ui.allocate_exact_size(vec2(150.0, 36.0), Sense::click());
                        let close_rect = Rect::from_center_size(pos2(rect.max.x - 18.0, rect.center().y), Vec2::splat(22.0));
                        let close = ui.interact(close_rect, ui.scope_id().with("merge_close"), Sense::click());
                        let painter = ui.painter();
                        if sel {
                            painter.rect_filled(rect, top_round, p.chrome);
                        } else if resp.hovered() || close.hovered() {
                            painter.rect_filled(rect.shrink2(vec2(0.0, 3.0)), 8.0, p.hover);
                        }
                        painter.text(pos2(rect.min.x + 20.0, rect.center().y), Align2::CENTER_CENTER, ic::ARROWS_MERGE, theme::icon(16.0), if sel { p.accent } else { p.muted });
                        painter.text(pos2(rect.min.x + 34.0, rect.center().y - 0.5), Align2::LEFT_CENTER, tr("Unir PDF", "Merge PDF"), theme::reg(13.5), if sel { p.text } else { p.muted });
                        if close.hovered() {
                            painter.rect_filled(close_rect, 6.0, p.press);
                        }
                        painter.text(close_rect.center(), Align2::CENTER_CENTER, ic::X, theme::icon(12.0), p.icon);
                        if close.clicked() {
                            cmds.push(Cmd::MergeClose);
                        } else if resp.clicked() {
                            cmds.push(Cmd::MergeShow);
                        }
                    }
                    // pestaña de la pantalla «PDF a…», mientras está abierta
                    if let Some(conv) = &self.conv {
                        let sel = self.conv_active;
                        let label = crate::convscreen::title(conv.target);
                        let tw = crate::widgets::text_width(ui, &label, theme::reg(13.5));
                        let (rect, resp) = ui.allocate_exact_size(vec2(tw + 76.0, 36.0), Sense::click());
                        let close_rect = Rect::from_center_size(pos2(rect.max.x - 18.0, rect.center().y), Vec2::splat(22.0));
                        let close = ui.interact(close_rect, ui.scope_id().with("conv_close"), Sense::click());
                        let painter = ui.painter();
                        if sel {
                            painter.rect_filled(rect, top_round, p.chrome);
                        } else if resp.hovered() || close.hovered() {
                            painter.rect_filled(rect.shrink2(vec2(0.0, 3.0)), 8.0, p.hover);
                        }
                        painter.text(pos2(rect.min.x + 20.0, rect.center().y), Align2::CENTER_CENTER, ic::SWAP, theme::icon(16.0), if sel { p.accent } else { p.muted });
                        painter.text(pos2(rect.min.x + 34.0, rect.center().y - 0.5), Align2::LEFT_CENTER, label, theme::reg(13.5), if sel { p.text } else { p.muted });
                        if close.hovered() {
                            painter.rect_filled(close_rect, 6.0, p.press);
                        }
                        painter.text(close_rect.center(), Align2::CENTER_CENTER, ic::X, theme::icon(12.0), p.icon);
                        if close.clicked() {
                            cmds.push(Cmd::ConvClose);
                        } else if resp.clicked() {
                            cmds.push(Cmd::ConvShow);
                        }
                    }
                    ui.add_space(4.0);
                    if w::icon_btn(ui, &p, ic::PLUS, 30.0, 16.0, false, true)
                        .on_hover_text(tr("Abrir archivo (Ctrl+O)", "Open file (Ctrl+O)"))
                        .clicked()
                    {
                        cmds.push(Cmd::OpenDialog);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // botones de la ventana: cerrar, maximizar/restaurar, minimizar
                        for kind in 0..3 {
                            let (rect, resp) = ui.allocate_exact_size(vec2(46.0, 36.0), Sense::click());
                            let full = Rect::from_min_max(pos2(rect.min.x, rect.min.y - 6.0), rect.max);
                            let painter = ui.painter();
                            let mut col = p.icon;
                            if resp.hovered() {
                                if kind == 0 {
                                    painter.rect_filled(full, 0.0, Color32::from_rgb(0xe0, 0x35, 0x3a));
                                    col = Color32::WHITE;
                                } else {
                                    painter.rect_filled(full, 0.0, p.hover);
                                }
                            }
                            let c = full.center();
                            let s = Stroke::new(1.2, col);
                            match kind {
                                0 => {
                                    painter.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], s);
                                    painter.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], s);
                                }
                                1 if maximized => {
                                    let a = Rect::from_min_size(c + vec2(-5.0, -3.0), vec2(8.0, 8.0));
                                    let b = a.translate(vec2(2.5, -2.5));
                                    painter.line_segment([b.left_top(), b.right_top()], s);
                                    painter.line_segment([b.right_top(), b.right_bottom()], s);
                                    painter.rect_stroke(a, 1.0, s, egui::StrokeKind::Middle);
                                }
                                1 => {
                                    painter.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 1.0, s, egui::StrokeKind::Middle);
                                }
                                _ => {
                                    painter.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], s);
                                }
                            }
                            let tip = match kind {
                                0 => tr("Cerrar", "Close"),
                                1 if maximized => tr("Restaurar", "Restore"),
                                1 => tr("Maximizar", "Maximize"),
                                _ => tr("Minimizar", "Minimize"),
                            };
                            if resp.on_hover_text(tip).clicked() {
                                match kind {
                                    0 => cmds.push(Cmd::Exit),
                                    1 => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)),
                                    _ => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                                }
                            }
                        }
                        ui.add_space(6.0);
                        w::vsep(ui, &p, 18.0);
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if w::icon_btn(ui, &p, ic::GEAR, 30.0, 17.0, false, true)
                            .on_hover_text(tr("Preferencias", "Preferences"))
                            .clicked()
                        {
                            cmds.push(Cmd::Prefs);
                        }
                        if w::icon_btn(ui, &p, if dark { ic::SUN } else { ic::MOON }, 30.0, 17.0, false, true)
                            .on_hover_text(if dark { tr("Tema claro", "Light theme") } else { tr("Tema oscuro", "Dark theme") })
                            .clicked()
                        {
                            cmds.push(Cmd::ToggleTheme);
                        }
                    });
                });
            });
        self.cmds.extend(cmds);
    }

    // ---------------- cinta ----------------

    fn ribbon_items(&self) -> Vec<Item> {
        let Some(dv) = self.cur() else { return Vec::new() };
        let draw = |t: DrawTool| Cmd::Draw(DrawCmd::Tool(t));
        let shapes = || -> Vec<(&'static str, &'static str, Cmd)> {
            [
                (ic::RECTANGLE, Kind::Rect),
                (ic::ARROW_UP_RIGHT, Kind::Arrow),
                (ic::LINE_SEGMENT, Kind::Line),
                (ic::CIRCLE, Kind::Oval),
                (ic::LINE_SEGMENTS, Kind::PolyLine),
                (ic::CLOUD, Kind::Cloud),
                (ic::POLYGON, Kind::Polygon),
                (ic::CHECK, Kind::Check),
                (ic::X, Kind::Cross),
                (ic::TRIANGLE, Kind::Triangle),
                (ic::PLUS, Kind::Plus),
                (ic::ARROW_ELBOW_RIGHT_UP, Kind::BentArrow),
                (ic::CHAT, Kind::Bubble),
            ]
            .into_iter()
            .map(|(i, k)| (i, k.label(), draw(DrawTool::Shape(k))))
            .collect()
        };
        // el botón enseña la forma que se está usando
        let shape_on = match dv.draw_tool {
            Some(DrawTool::Shape(k)) if !matches!(k, Kind::Ink | Kind::TextBox | Kind::Callout | Kind::Measure) => true,
            _ => false,
        };
        let tool = |icon: &'static str, es: &'static str, en: &'static str, t: DrawTool| Item::Btn { icon, label: tr(es, en), cmd: Cmd::Draw(DrawCmd::Tool(t)), on: dv.draw_tool == Some(t) };
        let doc_tool = |icon: &'static str, es: &'static str, en: &'static str, c: ToolCmd| Item::Btn { icon, label: tr(es, en), cmd: Cmd::Tool(c), on: false };
        // el mismo sello con autor y fecha debajo
        let dated = |s: &str| match s {
            "APROBADO" => tr("APROBADO, con fecha", "APPROVED, dated"),
            "REVISADO" => tr("REVISADO, con fecha", "REVIEWED, dated"),
            "RECIBIDO" => tr("RECIBIDO, con fecha", "RECEIVED, dated"),
            _ => tr("RECHAZADO, con fecha", "REJECTED, dated"),
        };
        let stamps = || -> Vec<(&'static str, &'static str, Cmd)> {
            let mut v: Vec<(&'static str, &'static str, Cmd)> = crate::draw::STAMPS
                .iter()
                .enumerate()
                .map(|(i, s)| if s.3 { (ic::CALENDAR_BLANK, dated(s.0), Cmd::Draw(DrawCmd::StampText(i))) } else { (ic::STAMP, tr(s.0, s.1), Cmd::Draw(DrawCmd::StampText(i))) })
                .collect();
            v.push((ic::IMAGE, tr("Desde una imagen…", "From an image…"), Cmd::Draw(DrawCmd::StampImage)));
            v
        };
        // El botón entra directamente en el modo edición; la flecha abre las variantes.
        let edit_all = || Item::Split {
            icon: ic::PENCIL_SIMPLE_LINE,
            label: tr("Editar todo", "Edit All"),
            tip: tr("Editar el texto del documento (Ctrl+E). Vuelve a pulsar para salir.", "Edit the document text (Ctrl+E). Click again to leave."),
            on: dv.edit_all,
            cmd: Cmd::ToggleEditAll,
            entries: vec![
                e(ic::PENCIL_SIMPLE_LINE, "Todo", "All", Cmd::ToggleEditAll),
                e(ic::TEXT_T, "Texto", "Text", Cmd::ToggleEditAll),
            ],
        };
        let add_text = || Item::Btn { icon: ic::TEXT_T, label: tr("Añadir texto", "Add Text"), cmd: Cmd::ToggleAddText, on: dv.add_text };
        let mark = |icon: &'static str, es: &'static str, en: &'static str, kind: crate::engine::Markup| Item::Mark {
            icon,
            label: Some(tr(es, en)),
            tip: tr("Elige color y opacidad, y arrastra sobre el texto", "Pick a color and opacity, then drag over text"),
            kind,
            on: dv.mark_tool == Some(kind),
        };
        let insert = || Item::Menu {
            icon: ic::FILE_PLUS,
            label: tr("Insertar", "Insert"),
            on: false,
            entries: vec![
                e(ic::FILE, "Página en blanco", "Blank page", Cmd::InsertBlank),
                e(ic::FILE_PDF, "Desde archivo (PDF o imagen)…", "From file (PDF or image)…", Cmd::InsertFromFile),
                e(ic::CLIPBOARD, "Pegar páginas copiadas", "Paste copied pages", Cmd::PastePages),
            ],
        };
        match self.ribbon {
            RibbonTab::Home => vec![
                Item::Icon { icon: ic::MAGNIFYING_GLASS_MINUS, tip: tr("Alejar (Ctrl -)", "Zoom out (Ctrl -)"), cmd: Cmd::ZoomOut, on: false },
                Item::Icon { icon: ic::MAGNIFYING_GLASS_PLUS, tip: tr("Acercar (Ctrl +)", "Zoom in (Ctrl +)"), cmd: Cmd::ZoomIn, on: false },
                Item::Sep,
                Item::Mark {
                    icon: ic::HIGHLIGHTER,
                    label: None,
                    tip: tr("Resaltar: elige color y opacidad, y arrastra sobre el texto", "Highlight: pick a color and opacity, then drag over text"),
                    kind: crate::engine::Markup::Highlight,
                    on: dv.mark_tool == Some(crate::engine::Markup::Highlight),
                },
                Item::Menu { icon: ic::SHAPES, label: tr("Formas", "Shapes"), on: shape_on, entries: shapes() },
                Item::Sep,
                edit_all(),
                add_text(),
                b(ic::SCAN, "OCR", "OCR", Cmd::Ocr),
                b(ic::CROP, "Recortar", "Crop", Cmd::Crop),
                b(ic::MAGNIFYING_GLASS, "Buscar", "Search", Cmd::ToggleSide(Side::Search)),
                tool(ic::SCRIBBLE, "Dibujar", "Draw", DrawTool::Shape(Kind::Ink)),
                doc_tool(ic::ANGLE, "Enderezar", "Straighten", ToolCmd::Straighten),
                // ocultar los comentarios para leer el documento limpio (y volver a verlos)
                if dv.doc.show_annots {
                    Item::Btn { icon: ic::CHAT_SLASH, label: tr("Ocultar comentarios", "Hide comments"), cmd: Cmd::ToggleAnnots, on: false }
                } else {
                    Item::Btn { icon: ic::CHAT_TEXT, label: tr("Mostrar comentarios", "Show comments"), cmd: Cmd::ToggleAnnots, on: true }
                },
            ],
            RibbonTab::Edit => vec![
                edit_all(),
                add_text(),
                b(ic::IMAGE, "Añadir imagen", "Add Image", Cmd::Draw(DrawCmd::AddImage)),
                tool(ic::LINK, "Enlace", "Link", DrawTool::Link),
                Item::Sep,
                doc_tool(ic::DROP, "Marca de agua", "Watermark", ToolCmd::Decor(DecorKind::Watermark)),
                doc_tool(ic::SELECTION_BACKGROUND, "Fondo", "Background", ToolCmd::Decor(DecorKind::Background)),
                doc_tool(ic::ROWS, "Encabezado y pie", "Header & Footer", ToolCmd::Decor(DecorKind::Header)),
                doc_tool(ic::HASH, "Numeración Bates", "Bates Number", ToolCmd::Numbers(true)),
                Item::Sep,
                b(ic::CROP, "Recortar", "Crop", Cmd::Crop),
            ],
            RibbonTab::Comment => vec![
                mark(ic::HIGHLIGHTER, "Resaltar", "Highlight", crate::engine::Markup::Highlight),
                mark(ic::TEXT_UNDERLINE, "Subrayar", "Underline", crate::engine::Markup::Underline),
                mark(ic::TEXT_STRIKETHROUGH, "Tachar", "Strikethrough", crate::engine::Markup::Strikeout),
                mark(ic::WAVE_SINE, "Ondulado", "Squiggly", crate::engine::Markup::Squiggly),
                Item::Sep,
                tool(ic::PENCIL_SIMPLE, "Lápiz", "Pencil", DrawTool::Shape(Kind::Ink)),
                tool(ic::ERASER, "Borrador", "Eraser", DrawTool::Eraser),
                Item::Menu { icon: ic::SHAPES, label: tr("Formas", "Shapes"), on: shape_on, entries: shapes() },
                Item::Sep,
                tool(ic::TEXTBOX, "Cuadro de texto", "Text Box", DrawTool::Shape(Kind::TextBox)),
                tool(ic::CHAT_TEARDROP_TEXT, "Llamada", "Callout", DrawTool::Shape(Kind::Callout)),
                Item::Btn { icon: ic::NOTE, label: tr("Nota", "Note"), cmd: Cmd::ToggleNoteTool, on: dv.note_tool },
                Item::Menu { icon: ic::STAMP, label: tr("Sello", "Stamp"), on: false, entries: stamps() },
                doc_tool(ic::SIGNATURE, "Firma", "Signature", ToolCmd::Sign),
                tool(ic::RULER, "Medir", "Measure", DrawTool::Shape(Kind::Measure)),
                b(ic::CHAT_TEXT, "Comentarios", "Comments", Cmd::ToggleSide(Side::Comments)),
            ],
            RibbonTab::Convert => vec![
                b(ic::FILE_DOC, "A Word", "To Word", Cmd::ConvertTo(crate::convert::Target::Word)),
                b(ic::FILE_XLS, "A Excel", "To Excel", Cmd::ConvertTo(crate::convert::Target::Excel)),
                b(ic::FILE_PPT, "A PowerPoint", "To PowerPoint", Cmd::ConvertTo(crate::convert::Target::PowerPoint)),
                b(ic::FILE_IMAGE, "A imagen", "To Image", Cmd::ExportImages),
                b(ic::FILE_TXT, "A texto", "To Text", Cmd::ExportText),
                b(ic::FILE_HTML, "A HTML", "To HTML", Cmd::ConvertTo(crate::convert::Target::Html)),
                b(ic::MARKDOWN_LOGO, "A Markdown", "To Markdown", Cmd::ConvertTo(crate::convert::Target::Markdown)),
                Item::Sep,
                Item::Menu {
                    icon: ic::FILE_PDF,
                    label: tr("Crear PDF desde", "Create PDF from"),
                    on: false,
                    entries: vec![
                        e(ic::FILE_DOC, "Word…", "Word…", Cmd::ConvertFrom(crate::convert::Source::Word)),
                        e(ic::FILE_XLS, "Excel…", "Excel…", Cmd::ConvertFrom(crate::convert::Source::Excel)),
                        e(ic::FILE_PPT, "PowerPoint…", "PowerPoint…", Cmd::ConvertFrom(crate::convert::Source::PowerPoint)),
                        e(ic::GLOBE, "Página web…", "Web page…", Cmd::ConvertFrom(crate::convert::Source::Web)),
                        e(ic::IMAGE, "Imágenes…", "Images…", Cmd::CreateFromImages),
                    ],
                },
                Item::Sep,
                soon(ic::ARCHIVE, "A PDF/A", "To PDF/A"),
                soon(ic::FILES, "Convertir por lotes", "Batch Convert"),
            ],
            RibbonTab::View => vec![
                Item::Icon { icon: ic::MAGNIFYING_GLASS_MINUS, tip: tr("Alejar", "Zoom out"), cmd: Cmd::ZoomOut, on: false },
                Item::Icon { icon: ic::MAGNIFYING_GLASS_PLUS, tip: tr("Acercar", "Zoom in"), cmd: Cmd::ZoomIn, on: false },
                Item::Sep,
                Item::Btn { icon: ic::FRAME_CORNERS, label: tr("Tamaño real", "Actual Size"), cmd: Cmd::SetFit(Fit::None), on: false },
                Item::Btn { icon: ic::ARROWS_OUT_LINE_HORIZONTAL, label: tr("Ajustar al ancho", "Fit Width"), cmd: Cmd::SetFit(Fit::Width), on: dv.fit == Fit::Width },
                Item::Btn { icon: ic::ARROWS_OUT_LINE_VERTICAL, label: tr("Ajustar a la página", "Fit Page"), cmd: Cmd::SetFit(Fit::Page), on: dv.fit == Fit::Page },
                Item::Sep,
                Item::Btn { icon: ic::FILE, label: tr("Una página", "Single Page"), cmd: Cmd::SetPageMode(PageMode::Single), on: dv.page_mode == PageMode::Single },
                Item::Btn { icon: ic::ROWS, label: tr("Continuo", "Continuous"), cmd: Cmd::SetPageMode(PageMode::Flow), on: dv.page_mode == PageMode::Flow },
                Item::Btn { icon: ic::COLUMNS, label: tr("Dos páginas", "Two Pages"), cmd: Cmd::SetPageMode(PageMode::Double), on: dv.page_mode == PageMode::Double },
                Item::Sep,
                Item::Btn { icon: ic::SQUARES_FOUR, label: tr("Miniaturas", "Thumbnails"), cmd: Cmd::ToggleSide(Side::Thumbs), on: dv.side == Some(Side::Thumbs) },
                b(ic::ARROWS_OUT, "Pantalla completa", "Full Screen", Cmd::ToggleFullscreen),
            ],
            RibbonTab::Organize => vec![
                insert(),
                b(ic::TRASH, "Eliminar", "Delete", Cmd::DeletePages),
                b(ic::EXPORT, "Extraer", "Extract", Cmd::ExtractPages),
                b(ic::SWAP, "Reemplazar", "Replace", Cmd::ReplacePages),
                doc_tool(ic::SPLIT_HORIZONTAL, "Dividir", "Split", ToolCmd::Split),
                Item::Sep,
                b(ic::ARROW_COUNTER_CLOCKWISE, "Girar a la izquierda", "Rotate Left", Cmd::RotatePages(-1)),
                b(ic::ARROW_CLOCKWISE, "Girar a la derecha", "Rotate Right", Cmd::RotatePages(1)),
                Item::Sep,
                b(ic::COPY, "Copiar", "Copy", Cmd::CopyPages),
                b(ic::CLIPBOARD, "Pegar", "Paste", Cmd::PastePages),
                Item::Sep,
                b(ic::CROP, "Recortar", "Crop", Cmd::Crop),
                doc_tool(ic::RESIZE, "Tamaño de página", "Page Size", ToolCmd::PageSize),
                doc_tool(ic::LIST_NUMBERS, "Etiquetas", "Page Labels", ToolCmd::Labels),
            ],
            RibbonTab::Tools => vec![
                b(ic::SCAN, "OCR", "OCR", Cmd::Ocr),
                doc_tool(ic::ANGLE, "Enderezar", "Straighten", ToolCmd::Straighten),
                doc_tool(ic::ARROWS_IN, "Comprimir", "Compress", ToolCmd::Compress),
                b(ic::STACK, "Combinar", "Combine", Cmd::Combine),
                soon(ic::GIT_DIFF, "Comparar", "Compare"),
                Item::Sep,
                doc_tool(ic::STACK_SIMPLE, "Aplanar", "Flatten", ToolCmd::Flatten),
                soon(ic::CAMERA, "Capturar", "Capture"),
                tool(ic::RULER, "Medir", "Measure", DrawTool::Shape(Kind::Measure)),
                Item::Sep,
                soon(ic::FILES, "Por lotes", "Batch"),
                b(ic::PRINTER, "Imprimir", "Print", Cmd::Print),
            ],
            RibbonTab::Form => vec![
                soon(ic::MAGIC_WAND, "Reconocer formulario", "Recognize Form"),
                Item::Sep,
                tool(ic::TEXTBOX, "Campo de texto", "Text Field", DrawTool::Field(FieldKind::Text)),
                tool(ic::CHECK_SQUARE, "Casilla", "Check Box", DrawTool::Field(FieldKind::Check)),
                tool(ic::RADIO_BUTTON, "Opción", "Radio Button", DrawTool::Field(FieldKind::Radio)),
                tool(ic::CARET_CIRCLE_DOWN, "Desplegable", "Dropdown", DrawTool::Field(FieldKind::Combo)),
                tool(ic::LIST_BULLETS, "Lista", "List Box", DrawTool::Field(FieldKind::List)),
                soon(ic::CURSOR_CLICK, "Botón", "Button"),
                tool(ic::SIGNATURE, "Firma", "Signature Field", DrawTool::Field(FieldKind::Sign)),
                tool(ic::CALENDAR_BLANK, "Fecha", "Date", DrawTool::Field(FieldKind::Date)),
                Item::Sep,
                Item::Menu {
                    icon: ic::DOTS_THREE_CIRCLE,
                    label: tr("Más", "More"),
                    on: false,
                    entries: vec![
                        es(ic::DOWNLOAD_SIMPLE, "Importar datos", "Import data"),
                        es(ic::UPLOAD_SIMPLE, "Exportar datos", "Export data"),
                        e(ic::ERASER, "Vaciar el formulario", "Clear form", Cmd::Tool(ToolCmd::FormClear)),
                    ],
                },
            ],
            RibbonTab::Protect => vec![
                doc_tool(ic::LOCK_KEY, "Contraseña", "Set Password", ToolCmd::Protect),
                doc_tool(ic::LOCK_OPEN, "Quitar contraseña", "Remove Password", ToolCmd::Unlock),
                Item::Sep,
                tool(ic::MARKER_CIRCLE, "Marcar para censurar", "Mark for Redaction", DrawTool::Redact),
                doc_tool(ic::EYE_SLASH, "Aplicar censura", "Apply Redaction", ToolCmd::Redact),
                b(ic::X_CIRCLE, "Quitar las zonas", "Clear Areas", Cmd::Draw(DrawCmd::RedactClear)),
                Item::Sep,
                doc_tool(ic::SIGNATURE, "Firmar documento", "Sign Document", ToolCmd::Sign),
                soon(ic::CERTIFICATE, "Firma digital", "Digital Signature"),
                soon(ic::SEAL_CHECK, "Validar firmas", "Validate Signatures"),
                Item::Sep,
                doc_tool(ic::SHIELD_CHECK, "Quitar datos ocultos", "Remove Hidden Data", ToolCmd::Clean),
            ],
        }
    }

    pub fn ribbon_ui(&mut self, ui: &mut egui::Ui) {
        if self.fullscreen {
            return;
        }
        let p = self.pal;
        let mut cmds: Vec<Cmd> = Vec::new();
        let (can_undo, can_redo, dirty) = self
            .cur()
            .map(|d| (d.doc.can_undo(), d.doc.can_redo(), d.doc.dirty))
            .unwrap_or((false, false, false));
        let items = self.ribbon_items();
        let (mark_colors, mark_opacity) = (self.fmt.mark_colors, self.fmt.mark_opacity);
        let mut open_mark = std::mem::take(&mut self.test_mark);
        let recents: Vec<std::path::PathBuf> = self.settings.recents.iter().map(|r| r.path.clone()).collect();
        let mut folders: Vec<std::path::PathBuf> = Vec::new();
        for r in &recents {
            if let Some(d) = r.parent() {
                if !folders.iter().any(|f| f == d) {
                    folders.push(d.to_path_buf());
                }
            }
        }
        let mut new_tab = None;
        egui::Panel::top("ribbon")
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin { left: 10, right: 10, top: 2, bottom: 5 }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                let full = ui.max_rect();
                // --- fila 1: Archivo, acciones rápidas y pestañas ---
                ui.horizontal(|ui| {
                    ui.set_height(38.0);
                    let label = tr("Archivo", "File");
                    let wd = w::text_width(ui, label, theme::semi(14.0)) + 22.0;
                    let (rect, resp) = ui.allocate_exact_size(vec2(wd, 30.0), Sense::click());
                    w::seen(label, rect);
                    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
                    if resp.hovered() || open {
                        ui.painter().rect_filled(rect, 7.0, p.hover);
                    }
                    ui.painter().text(rect.center() - vec2(0.0, 0.5), Align2::CENTER_CENTER, label, theme::semi(14.0), p.text);
                    if std::mem::take(&mut self.test_menu) {
                        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
                    }
                    egui::Popup::menu(&resp).show(|ui| file_menu(ui, &p, &mut cmds, true, &recents, &folders));
                    w::vsep(ui, &p, 18.0);
                    if w::icon_btn(ui, &p, ic::FLOPPY_DISK, 30.0, 18.0, false, dirty)
                        .on_hover_text(tr("Guardar (Ctrl+S)", "Save (Ctrl+S)"))
                        .clicked()
                    {
                        cmds.push(Cmd::Save);
                    }
                    if w::icon_btn(ui, &p, ic::PRINTER, 30.0, 18.0, false, true)
                        .on_hover_text(tr("Imprimir (Ctrl+P)", "Print (Ctrl+P)"))
                        .clicked()
                    {
                        cmds.push(Cmd::Print);
                    }
                    if w::icon_btn(ui, &p, ic::ARROW_U_UP_LEFT, 30.0, 18.0, false, can_undo)
                        .on_hover_text(tr("Deshacer (Ctrl+Z)", "Undo (Ctrl+Z)"))
                        .clicked()
                    {
                        cmds.push(Cmd::Undo);
                    }
                    if w::icon_btn(ui, &p, ic::ARROW_U_UP_RIGHT, 30.0, 18.0, false, can_redo)
                        .on_hover_text(tr("Rehacer (Ctrl+Y)", "Redo (Ctrl+Y)"))
                        .clicked()
                    {
                        cmds.push(Cmd::Redo);
                    }

                    let tabs = [
                        (RibbonTab::Home, tr("Inicio", "Home")),
                        (RibbonTab::Edit, tr("Editar", "Edit")),
                        (RibbonTab::Comment, tr("Comentar", "Comment")),
                        (RibbonTab::Convert, tr("Convertir", "Convert")),
                        (RibbonTab::View, tr("Ver", "View")),
                        (RibbonTab::Organize, tr("Organizar", "Organize")),
                        (RibbonTab::Tools, tr("Herramientas", "Tools")),
                        (RibbonTab::Form, tr("Formulario", "Form")),
                        (RibbonTab::Protect, tr("Proteger", "Protect")),
                    ];
                    let total: f32 = tabs.iter().map(|(_, l)| w::ribbon_tab_width(ui, l) + 2.0).sum();
                    let x = ui.cursor().min.x;
                    let want = (full.center().x - total / 2.0).max(x + 18.0);
                    ui.add_space(want - x);
                    for (t, label) in tabs {
                        if w::ribbon_tab(ui, &p, label, self.ribbon == t).clicked() {
                            new_tab = Some(t);
                        }
                    }
                });
                // --- fila 2: herramientas de la pestaña ---
                let total: f32 = items
                    .iter()
                    .map(|it| match it {
                        Item::Btn { label, .. } => w::tool_btn_width(ui, label, false) + 2.0,
                        Item::Menu { label, .. } => w::tool_btn_width(ui, label, true) + 2.0,
                        Item::Icon { .. } => 36.0,
                        Item::Mark { label: None, .. } => 36.0,
                        Item::Mark { label: Some(l), .. } => w::tool_btn_width(ui, l, true) + 2.0,
                        Item::Split { label, .. } => w::tool_btn_width(ui, label, false) + 18.0,
                        Item::Sep => 11.0,
                    })
                    .sum();
                let avail = ui.available_width();
                egui::ScrollArea::horizontal()
                    .id_salt("ribbon_tools")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(40.0);
                            if total < avail {
                                ui.add_space(((avail - total) / 2.0).floor());
                            }
                            for it in &items {
                                match it {
                                    Item::Btn { icon, label, cmd, on } => {
                                        if w::tool_btn(ui, &p, icon, label, false, *on).clicked() {
                                            cmds.push(cmd.clone());
                                        }
                                    }
                                    Item::Menu { icon, label, on, entries } => {
                                        let r = w::tool_btn(ui, &p, icon, label, true, *on);
                                        egui::Popup::menu(&r).show(|ui| {
                                            ui.set_min_width(210.0);
                                            for (icon, label, cmd) in entries {
                                                if menu_item(ui, &p, icon, label, "", true) {
                                                    cmds.push(cmd.clone());
                                                }
                                            }
                                        });
                                    }
                                    Item::Icon { icon, tip, cmd, on } => {
                                        if w::icon_btn(ui, &p, icon, 34.0, 20.0, *on, true).on_hover_text(*tip).clicked() {
                                            cmds.push(cmd.clone());
                                        }
                                    }
                                    Item::Mark { icon, label, tip, kind, on } => {
                                        let r = match label {
                                            Some(l) => w::tool_btn(ui, &p, icon, l, true, *on),
                                            None => w::icon_btn(ui, &p, icon, 34.0, 20.0, *on, true),
                                        }
                                        .on_hover_text(*tip);
                                        let idx = crate::app::mark_index(*kind);
                                        if std::mem::take(&mut open_mark) {
                                            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r));
                                        }
                                        // al pulsar se eligen color y opacidad, y con eso se activa
                                        egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                                            ui.set_min_width(214.0);
                                            ui.label(egui::RichText::new(tr("Color", "Color")).font(theme::reg(12.0)).color(p.muted));
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for c in crate::side::MARK_COLORS {
                                                    let (sr, sresp) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
                                                    if mark_colors[idx] == c {
                                                        ui.painter().rect_stroke(sr, 7.0, egui::Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
                                                    } else if sresp.hovered() {
                                                        ui.painter().rect_filled(sr, 7.0, p.hover);
                                                    }
                                                    ui.painter().rect_filled(sr.shrink(5.0), 4.0, c);
                                                    ui.painter().rect_stroke(sr.shrink(5.0), 4.0, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                                                    if sresp.clicked() {
                                                        cmds.push(Cmd::MarkColor(*kind, c));
                                                        cmds.push(Cmd::MarkOn(*kind));
                                                        ui.close();
                                                    }
                                                }
                                            });
                                            ui.horizontal(|ui| {
                                                let mut c = mark_colors[idx];
                                                if ui.color_edit_button_srgba(&mut c).changed() {
                                                    cmds.push(Cmd::MarkColor(*kind, c));
                                                }
                                                ui.label(egui::RichText::new(tr("Otro color", "Custom color")).font(theme::reg(12.5)));
                                            });
                                            ui.add_space(4.0);
                                            ui.label(egui::RichText::new(tr("Opacidad", "Opacity")).font(theme::reg(12.0)).color(p.muted));
                                            let mut pct = mark_opacity * 100.0;
                                            ui.spacing_mut().slider_width = 130.0;
                                            if ui.add(egui::Slider::new(&mut pct, 10.0..=100.0).suffix(" %").max_decimals(0)).changed() {
                                                cmds.push(Cmd::MarkOpacity(pct / 100.0));
                                            }
                                            ui.add_space(6.0);
                                            ui.horizontal(|ui| {
                                                if w::dialog_btn(ui, &p, if *on { tr("Aplicar", "Apply") } else { tr("Usar", "Use") }, true).clicked() {
                                                    cmds.push(Cmd::MarkOn(*kind));
                                                    ui.close();
                                                }
                                                if *on && w::dialog_btn(ui, &p, tr("Dejar de marcar", "Stop marking"), false).clicked() {
                                                    cmds.push(Cmd::MarkTool(*kind));
                                                    ui.close();
                                                }
                                            });
                                        });
                                    }
                                    Item::Split { icon, label, tip, on, cmd, entries } => {
                                        let (main, caret) = w::split_btn(ui, &p, icon, label, *on);
                                        if main.on_hover_text(*tip).clicked() {
                                            cmds.push(cmd.clone());
                                        }
                                        egui::Popup::menu(&caret).show(|ui| {
                                            ui.set_min_width(170.0);
                                            for (icon, label, cmd) in entries {
                                                if menu_item(ui, &p, icon, label, "", true) {
                                                    cmds.push(cmd.clone());
                                                }
                                            }
                                        });
                                    }
                                    Item::Sep => w::vsep(ui, &p, 22.0),
                                }
                            }
                        });
                    });
            });
        if let Some(t) = new_tab {
            self.ribbon = t;
            if t == RibbonTab::Organize {
                if let Some(dv) = self.cur_mut() {
                    dv.side = Some(Side::Thumbs);
                }
            }
        }
        self.cmds.extend(cmds);
    }

    // ---------------- barra de estado ----------------

    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let fullscreen = self.fullscreen;
        let mut cmds: Vec<Cmd> = Vec::new();
        let Some(dv) = self.cur_mut() else { return };
        let n = dv.doc.page_count();
        let cur = dv.current.min(n.saturating_sub(1));
        let info = dv.doc.pages.get(cur).copied();
        egui::Panel::bottom("status")
            .exact_size(36.0)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin::symmetric(12, 0)))
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if let Some(i) = info {
                        ui.label(
                            egui::RichText::new(format!("{:.2} × {:.2} cm", i.w * 2.54 / 72.0, i.h * 2.54 / 72.0))
                                .font(theme::reg(12.5))
                                .color(p.muted),
                        );
                    }
                    // grupo central
                    let group_w = 416.0;
                    let x = ui.cursor().min.x;
                    let want = (full.center().x - group_w / 2.0).max(x + 12.0);
                    ui.add_space(want - x);
                    if w::icon_btn(ui, &p, ic::HAND, 28.0, 17.0, dv.tool == Tool::Hand, true)
                        .on_hover_text(tr("Mano: arrastra para mover la página", "Hand: drag to pan the page"))
                        .clicked()
                    {
                        cmds.push(Cmd::SetTool(Tool::Hand));
                    }
                    if w::icon_btn(ui, &p, ic::CURSOR, 28.0, 17.0, dv.tool == Tool::Select, true)
                        .on_hover_text(tr("Seleccionar", "Select"))
                        .clicked()
                    {
                        cmds.push(Cmd::SetTool(Tool::Select));
                    }
                    w::vsep(ui, &p, 16.0);
                    if w::icon_btn(ui, &p, ic::CARET_LINE_LEFT, 28.0, 15.0, false, cur > 0)
                        .on_hover_text(tr("Primera página", "First page"))
                        .clicked()
                    {
                        cmds.push(Cmd::GoToPage(0));
                    }
                    if w::icon_btn(ui, &p, ic::CARET_LEFT, 28.0, 15.0, false, cur > 0)
                        .on_hover_text(tr("Página anterior", "Previous page"))
                        .clicked()
                    {
                        cmds.push(Cmd::GoToPage(cur.saturating_sub(1)));
                    }
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(p.surface)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(6, 1))
                        .show(ui, |ui| {
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut dv.page_input)
                                    .frame(egui::Frame::NONE)
                                    .font(theme::reg(13.0))
                                    .desired_width(34.0)
                                    .align(Align2::CENTER_CENTER),
                            );
                            if r.lost_focus() {
                                if let Ok(v) = dv.page_input.trim().parse::<usize>() {
                                    if v >= 1 && v <= n && v - 1 != cur {
                                        cmds.push(Cmd::GoToPage(v - 1));
                                    }
                                }
                                dv.page_input = format!("{}", cur + 1);
                            } else if !r.has_focus() {
                                dv.page_input = format!("{}", cur + 1);
                            }
                            ui.label(egui::RichText::new(format!("/ {n}")).font(theme::reg(13.0)).color(p.muted));
                        });
                    ui.add_space(4.0);
                    if w::icon_btn(ui, &p, ic::CARET_RIGHT, 28.0, 15.0, false, cur + 1 < n)
                        .on_hover_text(tr("Página siguiente", "Next page"))
                        .clicked()
                    {
                        cmds.push(Cmd::GoToPage(cur + 1));
                    }
                    if w::icon_btn(ui, &p, ic::CARET_LINE_RIGHT, 28.0, 15.0, false, cur + 1 < n)
                        .on_hover_text(tr("Última página", "Last page"))
                        .clicked()
                    {
                        cmds.push(Cmd::GoToPage(n.saturating_sub(1)));
                    }
                    w::vsep(ui, &p, 16.0);
                    if w::icon_btn(ui, &p, ic::ARROWS_OUT_LINE_VERTICAL, 28.0, 17.0, dv.fit == Fit::Page, true)
                        .on_hover_text(tr("Ajustar a la página", "Fit page"))
                        .clicked()
                    {
                        cmds.push(Cmd::SetFit(if dv.fit == Fit::Page { Fit::None } else { Fit::Page }));
                    }
                    if w::icon_btn(ui, &p, ic::ARROWS_OUT_LINE_HORIZONTAL, 28.0, 17.0, dv.fit == Fit::Width, true)
                        .on_hover_text(tr("Ajustar al ancho", "Fit width"))
                        .clicked()
                    {
                        cmds.push(Cmd::SetFit(if dv.fit == Fit::Width { Fit::None } else { Fit::Width }));
                    }

                    // grupo derecho
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if w::icon_btn(ui, &p, if fullscreen { ic::ARROWS_IN } else { ic::ARROWS_OUT }, 28.0, 17.0, false, true)
                            .on_hover_text(tr("Pantalla completa (F11)", "Full screen (F11)"))
                            .clicked()
                        {
                            cmds.push(Cmd::ToggleFullscreen);
                        }
                        let label = format!("{:.0}%", dv.zoom * 100.0);
                        let (rect, resp) = ui.allocate_exact_size(vec2(70.0, 26.0), Sense::click());
                        ui.painter().rect_filled(rect, 7.0, if resp.hovered() { p.hover } else { p.surface });
                        ui.painter().rect_stroke(rect, 7.0, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                        ui.painter().text(pos2(rect.min.x + 10.0, rect.center().y - 0.5), Align2::LEFT_CENTER, label, theme::reg(12.5), p.text);
                        ui.painter().text(pos2(rect.max.x - 11.0, rect.center().y), Align2::CENTER_CENTER, ic::CARET_DOWN, theme::icon(10.0), p.muted);
                        egui::Popup::menu(&resp).show(|ui| {
                            ui.set_min_width(190.0);
                            for z in [50, 75, 100, 125, 150, 200, 400, 800, 1600, 3200, 6400] {
                                if menu_item(ui, &p, "", &format!("{z}%"), "", true) {
                                    cmds.push(Cmd::ZoomTo(z as f32 / 100.0));
                                }
                            }
                            menu_sep(ui, &p);
                            if menu_item(ui, &p, ic::ARROWS_OUT_LINE_HORIZONTAL, tr("Ajustar al ancho", "Fit width"), "", true) {
                                cmds.push(Cmd::SetFit(Fit::Width));
                            }
                            if menu_item(ui, &p, ic::ARROWS_OUT_LINE_VERTICAL, tr("Ajustar a la página", "Fit page"), "", true) {
                                cmds.push(Cmd::SetFit(Fit::Page));
                            }
                        });
                        ui.add_space(4.0);
                        if w::icon_btn(ui, &p, ic::PLUS_CIRCLE, 28.0, 17.0, false, true).on_hover_text(tr("Acercar", "Zoom in")).clicked() {
                            cmds.push(Cmd::ZoomIn);
                        }
                        let mut z = dv.zoom;
                        ui.spacing_mut().slider_width = 110.0;
                        if ui.add(egui::Slider::new(&mut z, 0.1..=crate::app::MAX_ZOOM).logarithmic(true).show_value(false)).changed() {
                            cmds.push(Cmd::ZoomTo(z));
                        }
                        if w::icon_btn(ui, &p, ic::MINUS_CIRCLE, 28.0, 17.0, false, true).on_hover_text(tr("Alejar", "Zoom out")).clicked() {
                            cmds.push(Cmd::ZoomOut);
                        }
                    });
                });
            });
        self.cmds.extend(cmds);
    }
}
