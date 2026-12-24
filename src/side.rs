//! Barras laterales: iconos de paneles, miniaturas, búsqueda y propiedades.

use crate::app::{App, Cmd, DocView, Side, Tex};
use crate::i18n::tr;
use crate::icons as ic;
use crate::theme::{self, Palette};
use crate::widgets::{self as w, menu_item, menu_sep};
use egui::{pos2, vec2, Align, Align2, Color32, Layout, Rect, Sense, Stroke, StrokeKind};

/// Colores predefinidos para resaltar y marcar.
pub const MARK_COLORS: [Color32; 6] = [
    Color32::from_rgb(255, 226, 0),
    Color32::from_rgb(66, 133, 244),
    Color32::from_rgb(72, 199, 116),
    Color32::from_rgb(234, 67, 53),
    Color32::from_rgb(251, 146, 36),
    Color32::from_rgb(171, 71, 188),
];

fn side_title(s: Side) -> &'static str {
    match s {
        Side::Thumbs => tr("Miniaturas", "Thumbnails"),
        Side::Bookmarks => tr("Marcadores", "Bookmarks"),
        Side::Comments => tr("Comentarios", "Comments"),
        Side::Fields => tr("Campos", "Fields"),
        Side::Attachments => tr("Adjuntos", "Attachments"),
        Side::Search => tr("Buscar", "Search"),
        Side::Layers => tr("Capas", "Layers"),
        Side::Signatures => tr("Firmas", "Signatures"),
    }
}

/// Menú de páginas (el mismo para el botón de la barra y el clic derecho).
fn page_menu(ui: &mut egui::Ui, p: &Palette, cmds: &mut Vec<Cmd>, has_clip: bool, can_delete: bool) {
    ui.set_min_width(236.0);
    let mut item = |ui: &mut egui::Ui, icon: &str, label: &str, sc: &str, enabled: bool, cmd: Cmd| {
        if menu_item(ui, p, icon, label, sc, enabled) {
            cmds.push(cmd);
            ui.close();
        }
    };
    item(ui, ic::COPY, tr("Copiar", "Copy"), "Ctrl+C", true, Cmd::CopyPages);
    item(ui, ic::SCISSORS, tr("Cortar", "Cut"), "Ctrl+X", can_delete, Cmd::CutPages);
    item(ui, ic::CLIPBOARD, tr("Pegar", "Paste"), "Ctrl+V", has_clip, Cmd::PastePages);
    item(ui, ic::TRASH, tr("Eliminar", "Delete"), tr("Supr", "Del"), can_delete, Cmd::DeletePages);
    menu_sep(ui, p);
    item(ui, ic::FILE, tr("Insertar página en blanco", "Insert blank page"), "", true, Cmd::InsertBlank);
    item(ui, ic::FILE_PLUS, tr("Insertar desde archivo…", "Insert from file…"), "", true, Cmd::InsertFromFile);
    item(ui, ic::SWAP, tr("Reemplazar páginas…", "Replace pages…"), "", true, Cmd::ReplacePages);
    item(ui, ic::EXPORT, tr("Extraer páginas", "Extract pages"), "", true, Cmd::ExtractPages);
    item(ui, ic::ARROW_COUNTER_CLOCKWISE, tr("Girar a la izquierda", "Rotate left"), "", true, Cmd::RotatePages(-1));
    item(ui, ic::ARROW_CLOCKWISE, tr("Girar a la derecha", "Rotate right"), "", true, Cmd::RotatePages(1));
    menu_sep(ui, p);
    item(ui, ic::SCAN, tr("OCR de páginas", "OCR pages"), "", true, Cmd::Ocr);
    item(ui, ic::RESIZE, tr("Tamaño de página", "Page size"), "", true, Cmd::Tool(crate::toolsui::ToolCmd::PageSize));
    item(ui, ic::BOUNDING_BOX, tr("Cajas de página", "Page boxes"), "", true, Cmd::Soon("Cajas de página", "Page boxes"));
    item(ui, ic::LIST_NUMBERS, tr("Etiquetas de página", "Page labels"), "", true, Cmd::Tool(crate::toolsui::ToolCmd::Labels));
    item(ui, ic::PRINTER, tr("Imprimir páginas", "Print pages"), "", true, Cmd::Print);
    item(ui, ic::FILE_IMAGE, tr("Extraer página como imagen…", "Extract page as image…"), "", true, Cmd::ExtractImage);
}

fn placeholder(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str, sub: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 190.0), Sense::hover());
    let painter = ui.painter();
    let c = pos2(rect.center().x, rect.min.y + 70.0);
    painter.circle_filled(c, 30.0, p.accent_soft);
    painter.text(c, Align2::CENTER_CENTER, icon, theme::icon(26.0), p.accent);
    painter.text(pos2(c.x, c.y + 50.0), Align2::CENTER_CENTER, title, theme::semi(13.5), p.text);
    painter.text(
        pos2(c.x, c.y + 72.0),
        Align2::CENTER_CENTER,
        sub,
        theme::reg(12.0),
        p.muted,
    );
}

fn thumbs_ui(ui: &mut egui::Ui, p: &Palette, dv: &mut DocView, cmds: &mut Vec<Cmd>, has_clip: bool) {
    let n = dv.doc.page_count();
    let can_delete = dv.targets().len() < n;
    // barra de acciones
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        let r = w::icon_btn(ui, p, ic::LIST, 28.0, 17.0, false, true).on_hover_text(tr("Opciones de página", "Page options"));
        egui::Popup::menu(&r).show(|ui| page_menu(ui, p, cmds, has_clip, can_delete));
        w::vsep(ui, p, 16.0);
        if w::icon_btn(ui, p, ic::MAGNIFYING_GLASS_MINUS, 28.0, 17.0, false, dv.thumb_w > 91.0)
            .on_hover_text(tr("Miniaturas más pequeñas", "Smaller thumbnails"))
            .clicked()
        {
            cmds.push(Cmd::ThumbSize(dv.thumb_w - 30.0));
        }
        if w::icon_btn(ui, p, ic::MAGNIFYING_GLASS_PLUS, 28.0, 17.0, false, dv.thumb_w < 319.0)
            .on_hover_text(tr("Miniaturas más grandes", "Larger thumbnails"))
            .clicked()
        {
            cmds.push(Cmd::ThumbSize(dv.thumb_w + 30.0));
        }
        if w::icon_btn(ui, p, ic::ARROW_COUNTER_CLOCKWISE, 28.0, 17.0, false, true)
            .on_hover_text(tr("Girar a la izquierda", "Rotate left"))
            .clicked()
        {
            cmds.push(Cmd::RotatePages(-1));
        }
        if w::icon_btn(ui, p, ic::ARROW_CLOCKWISE, 28.0, 17.0, false, true)
            .on_hover_text(tr("Girar a la derecha", "Rotate right"))
            .clicked()
        {
            cmds.push(Cmd::RotatePages(1));
        }
        if w::icon_btn(ui, p, ic::TRASH, 28.0, 17.0, false, can_delete)
            .on_hover_text(tr("Eliminar páginas", "Delete pages"))
            .clicked()
        {
            cmds.push(Cmd::DeletePages);
        }
    });
    ui.add_space(4.0);

    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    let modifiers = ui.input(|i| i.modifiers);
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let follow = std::mem::take(&mut dv.thumbs_follow);
    let mut budget = 2;

    egui::ScrollArea::vertical()
        .id_salt(("thumbs", dv.id))
        .auto_shrink(false)
        .show_viewport(ui, |ui, vp| {
            let avail = ui.available_width();
            let tw = dv.thumb_w.min(avail - 36.0).max(40.0);
            let label_h = 24.0;
            let gap = 6.0;
            // tamaño de cada miniatura y su posición vertical
            let mut sizes = Vec::with_capacity(n);
            let mut tops = Vec::with_capacity(n);
            let mut y = 6.0;
            for info in &dv.doc.pages {
                let s = (tw / info.w).min(1.5 * tw / info.h);
                let sz = vec2((info.w * s).max(8.0), (info.h * s).max(8.0));
                tops.push(y);
                y += sz.y + 16.0 + label_h + gap;
                sizes.push(sz);
            }
            let (area, _) = ui.allocate_exact_size(vec2(avail, y + 6.0), Sense::hover());
            let cell = |k: usize| -> Rect {
                Rect::from_min_size(pos2(area.min.x, area.min.y + tops[k]), vec2(avail, sizes[k].y + 16.0 + label_h))
            };

            // destino al arrastrar páginas
            let mut insert_at = None;
            if dv.drag_from.is_some() {
                if let Some(pos) = pointer {
                    let mut best = n;
                    for k in 0..n {
                        if pos.y < cell(k).center().y {
                            best = k;
                            break;
                        }
                    }
                    insert_at = Some(best);
                }
            }

            for k in 0..n {
                let c = cell(k);
                if follow && k == dv.current {
                    ui.scroll_to_rect(c.expand(6.0), None);
                }
                if c.max.y < area.min.y + vp.min.y - 200.0 || c.min.y > area.min.y + vp.max.y + 200.0 {
                    continue;
                }
                let tr_rect = Rect::from_center_size(pos2(c.center().x, c.min.y + 8.0 + sizes[k].y / 2.0), sizes[k]);
                let hit = tr_rect.expand(8.0).union(Rect::from_center_size(pos2(c.center().x, c.max.y - label_h / 2.0), vec2(40.0, label_h)));
                let resp = ui.interact(hit, ui.scope_id().with(("thumb", dv.id, k)), Sense::click_and_drag());
                let sel = dv.sel.contains(&k);
                let painter = ui.painter();
                if sel {
                    painter.rect_filled(tr_rect.expand(6.0), 6.0, p.accent_soft);
                } else if resp.hovered() {
                    painter.rect_filled(tr_rect.expand(6.0), 6.0, p.hover);
                }
                painter.rect_filled(tr_rect.translate(vec2(0.0, 1.5)), 1.0, p.shadow.gamma_multiply(0.5));
                painter.rect_filled(tr_rect, 0.0, Color32::WHITE);

                let want = ((tr_rect.width() * ppp).round() as u32).max(16);
                let stale = dv.thumb_tex.get(&k).map(|t| (t.px_w as f32 - want as f32).abs() > want as f32 * 0.12).unwrap_or(true);
                if stale && budget > 0 {
                    budget -= 1;
                    if let Some(img) = dv.doc.render(k, want) {
                        let tex = ctx.load_texture(format!("th{}_{k}", dv.id), img, egui::TextureOptions::LINEAR);
                        dv.thumb_tex.insert(k, Tex { tex, px_w: want });
                    }
                    ctx.request_repaint();
                }
                if let Some(t) = dv.thumb_tex.get(&k) {
                    w::image_fast(ui.painter(), &t.tex, tr_rect, ppp);
                }
                let painter = ui.painter();
                if sel {
                    painter.rect_stroke(tr_rect, 0.0, Stroke::new(2.0, p.accent), StrokeKind::Outside);
                } else {
                    painter.rect_stroke(tr_rect, 0.0, Stroke::new(1.0, p.border), StrokeKind::Outside);
                }
                // recuadro con la parte de la página que se está viendo
                for (pg, frac) in &dv.visible {
                    if *pg == k && frac.width() * frac.height() < 0.985 {
                        let r = Rect::from_min_max(
                            tr_rect.min + vec2(frac.min.x * tr_rect.width(), frac.min.y * tr_rect.height()),
                            tr_rect.min + vec2(frac.max.x * tr_rect.width(), frac.max.y * tr_rect.height()),
                        );
                        let col = if p.dark { p.accent } else { p.accent_fill };
                        painter.rect_filled(r, 2.0, col.gamma_multiply(0.07));
                        painter.rect_stroke(r, 2.0, Stroke::new(1.5, col), StrokeKind::Inside);
                    }
                }
                // número de página
                let lc = pos2(c.center().x, c.max.y - label_h / 2.0 + 1.0);
                let text = match dv.doc.labels.get(k).and_then(|l| l.as_deref()) {
                    Some(l) => format!("{l} ({})", k + 1),
                    None => format!("{}", k + 1),
                };
                if k == dv.current {
                    let wd = w::text_width(ui, &text, theme::semi(12.0)) + 16.0;
                    ui.painter().rect_filled(Rect::from_center_size(lc, vec2(wd.max(24.0), 18.0)), 9.0, p.accent_fill);
                    ui.painter().text(lc - vec2(0.0, 0.5), Align2::CENTER_CENTER, text, theme::semi(12.0), p.on_accent);
                } else {
                    ui.painter().text(lc, Align2::CENTER_CENTER, text, theme::reg(12.0), p.muted);
                }

                if resp.clicked() {
                    if modifiers.command {
                        if !dv.sel.remove(&k) {
                            dv.sel.insert(k);
                        }
                        dv.anchor = k;
                    } else if modifiers.shift {
                        let (a, b) = (dv.anchor.min(k), dv.anchor.max(k));
                        dv.sel = (a..=b).collect();
                    } else {
                        dv.select_only(k);
                        dv.goto_page = Some(k);
                    }
                }
                if resp.secondary_clicked() && !dv.sel.contains(&k) {
                    dv.select_only(k);
                }
                if resp.drag_started() {
                    if !dv.sel.contains(&k) {
                        dv.select_only(k);
                    }
                    dv.drag_from = Some(k);
                }
                if resp.drag_stopped() {
                    if let Some(t) = insert_at {
                        cmds.push(Cmd::MovePages(t));
                    }
                    dv.drag_from = None;
                }
                let can_del = dv.sel.len().max(1) < n;
                resp.context_menu(|ui| {
                    page_menu(ui, p, cmds, has_clip, can_del);
                    menu_sep(ui, p);
                    if menu_item(ui, p, ic::MAGNIFYING_GLASS_PLUS, tr("Ampliar miniaturas", "Enlarge thumbnails"), "", true) {
                        cmds.push(Cmd::ThumbSize(dv.thumb_w + 30.0));
                        ui.close();
                    }
                    if menu_item(ui, p, ic::MAGNIFYING_GLASS_MINUS, tr("Reducir miniaturas", "Reduce thumbnails"), "", true) {
                        cmds.push(Cmd::ThumbSize(dv.thumb_w - 30.0));
                        ui.close();
                    }
                });
            }

            // Las miniaturas lejanas se liberan para que los documentos largos no acumulen memoria.
            if dv.thumb_tex.len() > 80 {
                let near = |k: usize| {
                    let c = cell(k);
                    c.max.y > area.min.y + vp.min.y - 4000.0 && c.min.y < area.min.y + vp.max.y + 4000.0
                };
                let keep: Vec<usize> = dv.thumb_tex.keys().copied().filter(|&k| k < n && near(k)).collect();
                dv.thumb_tex.retain(|k, _| keep.contains(k));
            }

            if let (Some(_), Some(t)) = (dv.drag_from, insert_at) {
                let yline = if t < n { cell(t).min.y - gap / 2.0 } else { cell(n - 1).max.y + gap / 2.0 };
                ui.painter().line_segment(
                    [pos2(area.min.x + 10.0, yline), pos2(area.max.x - 10.0, yline)],
                    Stroke::new(3.0, p.accent),
                );
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                // desplazamiento automático cerca de los bordes
                if let Some(pos) = pointer {
                    let view = ui.clip_rect();
                    if pos.y < view.min.y + 30.0 {
                        ui.scroll_with_delta(vec2(0.0, 14.0));
                    } else if pos.y > view.max.y - 30.0 {
                        ui.scroll_with_delta(vec2(0.0, -14.0));
                    }
                    ctx.request_repaint();
                }
            }
            if dv.drag_from.is_some() && !ui.input(|i| i.pointer.any_down()) {
                dv.drag_from = None;
            }
        });
}

/// Panel «Comentarios»: todas las notas y marcas comentadas del documento, por página.
fn comments_ui(ui: &mut egui::Ui, p: &Palette, dv: &mut DocView, cmds: &mut Vec<Cmd>) {
    use crate::notes::Kind;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if w::icon_btn(ui, p, ic::NOTE, 30.0, 17.0, dv.note_tool, true).on_hover_text(tr("Añadir una nota (y haz clic en la página)", "Add a note (then click on the page)")).clicked() {
            cmds.push(Cmd::ToggleNoteTool);
        }
        ui.label(egui::RichText::new(tr("Doble clic en una nota para abrirla", "Double-click a note to open it")).font(theme::reg(11.5)).color(p.muted));
    });
    ui.add_space(4.0);
    let all = dv.notes();
    // las marcas sin comentario ni respuestas no son comentarios
    let shown: Vec<(usize, &crate::notes::Note)> = all
        .iter()
        .enumerate()
        .flat_map(|(pg, v)| v.iter().map(move |n| (pg, n)))
        .filter(|(_, n)| n.kind == Kind::Note || !n.text.is_empty() || !n.replies.is_empty())
        .collect();
    if shown.is_empty() {
        placeholder(ui, p, ic::CHAT_TEXT, tr("Aún no hay comentarios", "No comments yet"), "");
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(tr("Clic derecho en la página → «Añadir nota», o resalta un texto y comenta.", "Right-click the page → «Add Note», or highlight text and comment.")).font(theme::reg(12.0)).color(p.muted));
        });
        return;
    }
    let open = dv.note_pop.as_ref().map(|p| (p.page, p.index));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let mut last_page = usize::MAX;
        for (pg, n) in shown {
            if pg != last_page {
                last_page = pg;
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!("{} {}", tr("Página", "Page"), pg + 1)).font(theme::semi(12.0)).color(p.muted));
            }
            let selected = open == Some((pg, n.index)) || dv.sel_note == Some((pg, n.index));
            let resp = egui::Frame::new()
                .fill(if selected { p.accent_soft } else { p.card })
                .stroke(Stroke::new(1.0, if selected { p.accent } else { p.border }))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(9, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                        let c = Color32::from_rgb(n.color[0], n.color[1], n.color[2]);
                        ui.painter().rect_filled(r, 3.0, c);
                        let icon = match n.kind {
                            Kind::Note => ic::NOTE,
                            Kind::Mark => ic::HIGHLIGHTER,
                            Kind::Shape => ic::SHAPES,
                        };
                        ui.label(egui::RichText::new(icon).font(theme::icon(14.0)).color(p.icon));
                        let who = if n.author.is_empty() { tr("Sin autor", "No author").to_string() } else { n.author.clone() };
                        ui.label(egui::RichText::new(who).font(theme::semi(12.5)));
                        ui.label(egui::RichText::new(&n.date).font(theme::reg(11.0)).color(p.muted));
                    });
                    let text = if n.text.is_empty() { tr("(sin texto)", "(no text)").to_string() } else { n.text.clone() };
                    ui.add(egui::Label::new(egui::RichText::new(text).font(theme::reg(12.5))).wrap());
                    if !n.replies.is_empty() {
                        let k = n.replies.len();
                        let s = if k == 1 { tr("1 respuesta", "1 reply").to_string() } else { format!("{k} {}", tr("respuestas", "replies")) };
                        ui.label(egui::RichText::new(s).font(theme::reg(11.5)).color(p.accent));
                    }
                })
                .response
                .interact(Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                dv.goto_page = Some(pg);
                cmds.push(Cmd::NoteOpen(pg, n.index));
            }
            ui.add_space(4.0);
        }
    });
}

fn search_ui(ui: &mut egui::Ui, p: &Palette, dv: &mut DocView) {
    let mut run = false;
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(9)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(ic::MAGNIFYING_GLASS).font(theme::icon(16.0)).color(p.muted));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut dv.search.query)
                        .hint_text(tr("Buscar en el documento", "Search in document"))
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut dv.search.focus) {
                    r.request_focus();
                }
                if r.changed() {
                    dv.search.searched = false;
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if dv.search.searched && !dv.search.results.is_empty() {
                        dv.search.idx = (dv.search.idx + 1) % dv.search.results.len();
                        dv.goto_page = Some(dv.search.results[dv.search.idx].0);
                    } else {
                        run = true;
                    }
                    r.request_focus();
                }
            });
        });
    if !dv.search.searched && dv.search.query.trim().chars().count() >= 2 {
        run = true;
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if w::icon_btn(ui, p, ic::TEXT_AA, 28.0, 17.0, dv.search.match_case, true)
            .on_hover_text(tr("Distinguir mayúsculas", "Match case"))
            .clicked()
        {
            dv.search.match_case = !dv.search.match_case;
            run = true;
        }
        let total = dv.search.results.len();
        let text = if dv.search.query.trim().is_empty() {
            String::new()
        } else if total == 0 {
            if dv.search.searched { tr("Sin resultados", "No results").to_string() } else { String::new() }
        } else {
            format!("{} / {}", dv.search.idx + 1, total)
        };
        ui.add_space(4.0);
        ui.label(egui::RichText::new(text).font(theme::reg(12.5)).color(p.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut step = 0i32;
            if w::icon_btn(ui, p, ic::CARET_DOWN, 28.0, 15.0, false, total > 0).on_hover_text(tr("Siguiente", "Next")).clicked() {
                step = 1;
            }
            if w::icon_btn(ui, p, ic::CARET_UP, 28.0, 15.0, false, total > 0).on_hover_text(tr("Anterior", "Previous")).clicked() {
                step = -1;
            }
            if step != 0 && total > 0 {
                dv.search.idx = (dv.search.idx as i32 + step).rem_euclid(total as i32) as usize;
                dv.goto_page = Some(dv.search.results[dv.search.idx].0);
            }
        });
    });
    if run {
        dv.search.results = dv.doc.search(dv.search.query.trim(), dv.search.match_case);
        dv.search.searched = true;
        dv.search.idx = dv.search.results.iter().position(|r| r.0 >= dv.current).unwrap_or(0);
    }
    ui.add_space(4.0);
    let rows = dv.search.results.len();
    let mut go = None;
    egui::ScrollArea::vertical().id_salt("results").auto_shrink(false).show_rows(ui, 30.0, rows, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for k in range {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
            let sel = k == dv.search.idx;
            if sel {
                ui.painter().rect_filled(rect.shrink2(vec2(0.0, 1.0)), 7.0, p.accent_soft);
            } else if resp.hovered() {
                ui.painter().rect_filled(rect.shrink2(vec2(0.0, 1.0)), 7.0, p.hover);
            }
            ui.painter().text(
                pos2(rect.min.x + 10.0, rect.center().y),
                Align2::LEFT_CENTER,
                format!("{} {}", tr("Página", "Page"), dv.search.results[k].0 + 1),
                theme::reg(13.0),
                if sel { p.accent } else { p.text },
            );
            ui.painter().text(
                pos2(rect.max.x - 10.0, rect.center().y),
                Align2::RIGHT_CENTER,
                format!("#{}", k + 1),
                theme::reg(12.0),
                p.muted,
            );
            if resp.clicked() {
                go = Some(k);
            }
        }
    });
    if let Some(k) = go {
        dv.search.idx = k;
        dv.goto_page = Some(dv.search.results[k].0);
    }
}

impl App {
    pub fn left_rail(&mut self, ui: &mut egui::Ui) {
        if self.fullscreen {
            return;
        }
        let p = self.pal;
        let side = self.cur().and_then(|d| d.side);
        let mut cmds = Vec::new();
        egui::Panel::left("left_rail")
            .exact_size(46.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin::symmetric(6, 8)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for (s, icon) in [
                    (Side::Thumbs, ic::SQUARES_FOUR),
                    (Side::Bookmarks, ic::BOOKMARK_SIMPLE),
                    (Side::Comments, ic::CHAT_TEXT),
                    (Side::Fields, ic::TEXTBOX),
                    (Side::Attachments, ic::PAPERCLIP),
                    (Side::Search, ic::MAGNIFYING_GLASS),
                    (Side::Layers, ic::STACK),
                    (Side::Signatures, ic::SIGNATURE),
                ] {
                    if w::icon_btn(ui, &p, icon, 34.0, 19.0, side == Some(s), true).on_hover_text(side_title(s)).clicked() {
                        cmds.push(Cmd::ToggleSide(s));
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    if w::icon_btn(ui, &p, ic::QUESTION, 34.0, 19.0, false, true)
                        .on_hover_text(tr("Acerca de SlimePDF", "About SlimePDF"))
                        .clicked()
                    {
                        cmds.push(Cmd::About);
                    }
                });
            });
        self.cmds.extend(cmds);
    }

    pub fn side_panel(&mut self, ui: &mut egui::Ui) {
        if self.fullscreen {
            return;
        }
        let p = self.pal;
        let has_clip = self.clip.is_some();
        let mut cmds = Vec::new();
        let Some(dv) = self.cur_mut() else { return };
        dv.sync_revision();
        let Some(side) = dv.side else { return };
        egui::Panel::left("side_panel")
            .resizable(true)
            .default_size(236.0)
            .size_range(180.0..=460.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 0 }))
            .show(ui, |ui| {
                // línea fina a la izquierda, separando el panel de la barra de iconos
                let full = ui.max_rect().expand2(vec2(8.0, 6.0));
                ui.painter().line_segment([full.left_top(), full.left_bottom()], Stroke::new(1.0, p.border));
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(side_title(side)).font(theme::semi(14.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if w::icon_btn(ui, &p, ic::X, 26.0, 14.0, false, true).on_hover_text(tr("Cerrar panel", "Close panel")).clicked() {
                            cmds.push(Cmd::ToggleSide(side));
                        }
                    });
                });
                ui.add_space(2.0);
                match side {
                    Side::Thumbs => thumbs_ui(ui, &p, dv, &mut cmds, has_clip),
                    Side::Search => search_ui(ui, &p, dv),
                    Side::Bookmarks => crate::toolsui::bookmarks_ui(ui, &p, dv, &mut cmds),
                    Side::Comments => comments_ui(ui, &p, dv, &mut cmds),
                    Side::Fields => crate::toolsui::fields_ui(ui, &p, dv),
                    Side::Attachments => placeholder(ui, &p, ic::PAPERCLIP, side_title(side), tr("Disponible en una próxima versión", "Coming in a future version")),
                    Side::Layers => placeholder(ui, &p, ic::STACK, side_title(side), tr("Disponible en una próxima versión", "Coming in a future version")),
                    Side::Signatures => placeholder(ui, &p, ic::SIGNATURE, side_title(side), tr("Disponible en una próxima versión", "Coming in a future version")),
                }
            });
        self.cmds.extend(cmds);
    }

    pub fn right_rail(&mut self, ui: &mut egui::Ui) {
        if self.fullscreen {
            return;
        }
        let p = self.pal;
        let on = self.cur().map(|d| d.show_props).unwrap_or(false);
        let mut cmds = Vec::new();
        egui::Panel::right("right_rail")
            .exact_size(46.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin::symmetric(6, 8)))
            .show(ui, |ui| {
                if w::icon_btn(ui, &p, ic::SLIDERS_HORIZONTAL, 34.0, 19.0, on, true)
                    .on_hover_text(tr("Propiedades", "Properties"))
                    .clicked()
                {
                    cmds.push(Cmd::ToggleProps);
                }
            });
        self.cmds.extend(cmds);
    }

    pub fn props_panel(&mut self, ui: &mut egui::Ui) {
        if self.fullscreen {
            return;
        }
        let p = self.pal;
        let mut cmds = Vec::new();
        let Some(dv) = self.cur() else { return };
        if !dv.show_props {
            return;
        }
        let cur = dv.current.min(dv.doc.page_count().saturating_sub(1));
        let info = dv.doc.pages.get(cur).copied();
        let rows: Vec<(&str, String)> = vec![
            (tr("Archivo", "File"), dv.doc.name.clone()),
            (
                tr("Ubicación", "Location"),
                dv.doc
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(|d| d.display().to_string())
                    .unwrap_or_else(|| tr("Sin guardar", "Not saved").to_string()),
            ),
            (tr("Tamaño", "Size"), format!("{:.1} KB", dv.doc.bytes.len() as f64 / 1024.0)),
            (tr("Páginas", "Pages"), dv.doc.page_count().to_string()),
            (
                tr("Tamaño de página", "Page size"),
                info.map(|i| format!("{:.2} × {:.2} cm", i.w * 2.54 / 72.0, i.h * 2.54 / 72.0)).unwrap_or_default(),
            ),
            (tr("Giro de la página", "Page rotation"), info.map(|i| format!("{}°", i.rot as u32 * 90)).unwrap_or_default()),
            (tr("Versión PDF", "PDF version"), dv.doc.pdf_version()),
            (
                tr("Cambios sin guardar", "Unsaved changes"),
                if dv.doc.dirty { tr("Sí", "Yes") } else { tr("No", "No") }.to_string(),
            ),
        ];
        // El panel cambia según lo que se esté haciendo: texto, marcas o datos del documento.
        let text_mode = dv.edit_all || dv.add_text;
        // también al escribir en un párrafo del PDF desde «Añadir texto»
        let editing_existing = dv.edit_all || dv.session.is_some();
        let mark_mode = !text_mode && (dv.mark_tool.is_some() || dv.sel_text.is_some());
        // con una marca seleccionada, el panel cambia esa marca
        let sel_mark = if text_mode { None } else { dv.sel_mark.clone() };
        // nota seleccionada (sus datos salen de la lista ya calculada por el visor)
        let sel_note = if text_mode {
            None
        } else {
            dv.sel_note.and_then(|(pg, ix)| {
                dv.notes_cache
                    .as_ref()
                    .filter(|(rev, _)| *rev == dv.doc.revision)
                    .and_then(|(_, all)| all.get(pg).and_then(|v| v.iter().find(|n| n.index == ix).cloned()))
                    .map(|n| (pg, n))
            })
        };
        let mark_kind = match dv.mark_tool.unwrap_or(crate::engine::Markup::Highlight) {
            crate::engine::Markup::Highlight => 0usize,
            crate::engine::Markup::Underline => 1,
            crate::engine::Markup::Strikeout => 2,
            crate::engine::Markup::Squiggly => 3,
        };
        // forma seleccionada, o herramienta de dibujo con la que se va a crear
        let shape_kind = match dv.draw_tool {
            Some(crate::draw::DrawTool::Shape(k)) => Some(k),
            _ => None,
        };
        let cached = |i: usize, pg: usize| dv.shapes_cache.as_ref().filter(|(r, _)| *r == dv.doc.revision).and_then(|(_, v)| v.get(pg)?.iter().find(|x| x.index == i).cloned());
        let sel_shape = dv.sel_shape.and_then(|(pg, i)| cached(i, pg)).filter(|_| !text_mode);
        let shape_live = dv.shape_live.clone();
        let sel_field = dv.sel_field.and_then(|(pg, i)| dv.fields_cache.as_ref().filter(|(r, _)| *r == dv.doc.revision).and_then(|(_, v)| v.get(pg)?.iter().find(|f| f.index == i).cloned()).map(|f| (pg, f)));
        let base_style = self.shape_style.clone();
        // texto que hay bajo el cursor de edición (para mostrar su fuente, tamaño e interlineado)
        let line = dv.session.as_ref().and_then(|s| s.geom.lines.get(s.line));
        let has_session = line.is_some();
        // nombre de la familia, como en la lista de fuentes («Times-Roman» → «Times»)
        // (las fuentes sin nombre de verdad, «CIDFont+F1», se muestran tal cual)
        let ctx_font = line
            .map(|l| {
                let fam = crate::convert::family(&l.font);
                if fam == "Arial" && !l.font.to_lowercase().contains("arial") {
                    l.font.split_once('+').map(|(_, r)| r.to_string()).unwrap_or_else(|| l.font.clone())
                } else {
                    fam
                }
            })
            .unwrap_or_default();
        let caret = dv.session.as_ref().map(|s| (s.page, s.line));
        let ctx_size = line.map(|l| l.size as f32).unwrap_or(0.0);
        let leading = line.map(|l| (l.leading as f32, l.size as f32));
        let fmt = &mut self.fmt;
        // el cursor pasó a otra línea: se muestra (y se usa al escribir) la fuente de ese texto
        if caret.is_some() && caret != fmt.caret_at {
            fmt.font.clear();
        }
        fmt.caret_at = caret;
        egui::Panel::right("props_panel")
            .resizable(false)
            .exact_size(280.0)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin { left: 14, right: 10, top: 6, bottom: 8 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tr("Propiedades", "Properties")).font(theme::semi(14.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if w::icon_btn(ui, &p, ic::X, 26.0, 14.0, false, true).clicked() {
                            cmds.push(Cmd::ToggleProps);
                        }
                    });
                });
                ui.add_space(8.0);
                let section = |ui: &mut egui::Ui, text: &str| {
                    ui.label(egui::RichText::new(text).font(theme::semi(11.0)).color(p.muted));
                    ui.add_space(4.0);
                };
                let swatch = |ui: &mut egui::Ui, c: Color32, selected: bool| -> bool {
                    let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                    if selected {
                        ui.painter().rect_stroke(r, 7.0, Stroke::new(2.0, p.accent), StrokeKind::Inside);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 7.0, p.hover);
                    }
                    ui.painter().rect_filled(r.shrink(5.0), 4.0, c);
                    ui.painter().rect_stroke(r.shrink(5.0), 4.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
                    resp.clicked()
                };
                if let Some((pg, f)) = &sel_field {
                    crate::toolsui::field_props(ui, &p, *pg, f, &mut cmds);
                } else if let (Some(kind), false) = (sel_shape.as_ref().map(|x| x.shape.kind).or(shape_kind), text_mode) {
                    section(ui, tr("TIPO", "TYPE"));
                    ui.label(egui::RichText::new(kind.label()).font(theme::reg(13.5)));
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        // la forma seleccionada manda; sin ella, el aspecto de las próximas
                        let mut st = match (&shape_live, &sel_shape) {
                            (Some(l), Some(_)) => l.clone(),
                            (_, Some(x)) => x.shape.style.clone(),
                            _ => base_style.clone(),
                        };
                        let external = sel_shape.as_ref().map(|x| x.shape.external).unwrap_or(false);
                        if external {
                            ui.add_space(8.0);
                            ui.add(egui::Label::new(egui::RichText::new(tr("La hizo otro programa: se puede mover, cambiar de tamaño y borrar, pero no cambiar su aspecto.", "Made by another program: it can be moved, resized and deleted, but its look can't be changed.")).font(theme::reg(12.0)).color(p.muted)).wrap());
                        } else {
                            let (changed, now) = crate::draw::style_ui(ui, &p, kind, &mut st);
                            // al soltar el ratón se aplica lo que se estuviera probando
                            if changed || (shape_live.is_some() && now) {
                                cmds.push(Cmd::Draw(crate::draw::DrawCmd::Style(st, now)));
                            }
                        }
                        if let Some(x) = &sel_shape {
                            ui.add_space(12.0);
                            section(ui, tr("INFORMACIÓN", "INFO"));
                            for (k, v) in [(tr("Autor", "Author"), &x.author), (tr("Modificada", "Modified"), &x.date)] {
                                if !v.is_empty() {
                                    ui.label(egui::RichText::new(format!("{k}: {v}")).font(theme::reg(12.5)));
                                }
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui.button(tr("Comentario", "Comment")).clicked() {
                                    cmds.push(Cmd::Draw(crate::draw::DrawCmd::Comment));
                                }
                                if ui.button(tr("Eliminar", "Delete")).clicked() {
                                    cmds.push(Cmd::Draw(crate::draw::DrawCmd::Delete));
                                }
                            });
                        }
                    });
                } else if text_mode {
                    use crate::app::FmtAct;
                    let mut acts: Vec<FmtAct> = Vec::new();
                    let soon = tr("Disponible en una próxima versión", "Available in a future version");
                    let head = |ui: &mut egui::Ui, text: &str| {
                        ui.add_space(6.0);
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, p.border);
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(text).font(theme::semi(12.5)));
                        ui.add_space(4.0);
                    };
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        ui.label(egui::RichText::new(tr("Tipo", "Type")).font(theme::semi(12.5)));
                        ui.label(egui::RichText::new(tr("Texto", "Text")).font(theme::reg(12.5)).color(p.muted));

                        head(ui, tr("Fuentes", "Fonts"));
                        let original = tr("Original del documento", "Document's original");
                        let shown = if !fmt.font.is_empty() {
                            fmt.font.clone()
                        } else if !editing_existing {
                            "Helvetica".to_string()
                        } else if ctx_font.is_empty() {
                            original.to_string()
                        } else {
                            ctx_font.clone()
                        };
                        egui::ComboBox::from_id_salt("fmt_font")
                            .width(246.0)
                            .height(340.0)
                            .selected_text(w::elide(ui, &shown, theme::reg(13.0), 210.0))
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show_ui(ui, |ui| {
                                ui.set_min_width(240.0);
                                ui.add(egui::TextEdit::singleline(&mut fmt.font_filter).hint_text(tr("Buscar fuente…", "Search font…")).desired_width(f32::INFINITY));
                                let filter = fmt.font_filter.to_lowercase();
                                let mut pick: Option<String> = None;
                                if editing_existing && filter.is_empty() && ui.selectable_label(fmt.font.is_empty(), original).clicked() {
                                    pick = Some(String::new());
                                }
                                for f in crate::app::STD_FAMILIES {
                                    if (filter.is_empty() || f.to_lowercase().contains(&filter)) && ui.selectable_label(fmt.font == f, f).clicked() {
                                        pick = Some(f.to_string());
                                    }
                                }
                                ui.separator();
                                let sys = crate::fonts::families();
                                if sys.is_empty() {
                                    ui.label(egui::RichText::new(tr("Leyendo las fuentes del sistema…", "Reading system fonts…")).font(theme::reg(12.0)).color(p.muted));
                                }
                                for f in sys {
                                    if (filter.is_empty() || f.to_lowercase().contains(&filter)) && ui.selectable_label(&fmt.font == f, f).clicked() {
                                        pick = Some(f.clone());
                                    }
                                }
                                if let Some(f) = pick {
                                    fmt.font = f;
                                    fmt.font_filter.clear();
                                    acts.push(FmtAct::Font);
                                    ui.close();
                                }
                            });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let auto = editing_existing && fmt.size_auto;
                            let mut size = if auto && ctx_size > 0.0 { ctx_size } else { fmt.size };
                            let before = size;
                            ui.add(egui::DragValue::new(&mut size).range(4.0..=144.0).speed(0.25).max_decimals(1).suffix(" pt")).on_hover_text(tr("Tamaño de letra", "Font size"));
                            if w::icon_btn(ui, &p, ic::TEXT_AA, 30.0, 18.0, false, true).on_hover_text(tr("Más grande", "Larger")).clicked() {
                                size = (size + 1.0).min(144.0);
                            }
                            if w::icon_btn(ui, &p, ic::TEXT_AA, 30.0, 13.0, false, true).on_hover_text(tr("Más pequeño", "Smaller")).clicked() {
                                size = (size - 1.0).max(4.0);
                            }
                            if (size - before).abs() > 0.001 {
                                fmt.size = size;
                                fmt.size_auto = false;
                                acts.push(FmtAct::Size);
                            }
                            ui.add_space(6.0);
                            if ui.color_edit_button_srgba(&mut fmt.color).on_hover_text(tr("Color del texto", "Text color")).changed() {
                                fmt.color_set = true;
                                acts.push(FmtAct::Color);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            if w::icon_btn(ui, &p, ic::TEXT_B, 34.0, 18.0, fmt.bold, true).on_hover_text(tr("Negrita", "Bold")).clicked() {
                                fmt.bold = !fmt.bold;
                                acts.push(FmtAct::Font);
                            }
                            if w::icon_btn(ui, &p, ic::TEXT_ITALIC, 34.0, 18.0, fmt.italic, true).on_hover_text(tr("Cursiva", "Italic")).clicked() {
                                fmt.italic = !fmt.italic;
                                acts.push(FmtAct::Font);
                            }
                            if w::icon_btn(ui, &p, ic::TEXT_UNDERLINE, 34.0, 18.0, fmt.underline, true).on_hover_text(tr("Subrayado", "Underline")).clicked() {
                                fmt.underline = !fmt.underline;
                                if fmt.underline {
                                    acts.push(FmtAct::Underline);
                                }
                            }
                            if w::icon_btn(ui, &p, ic::TEXT_STRIKETHROUGH, 34.0, 18.0, fmt.strike, true).on_hover_text(tr("Tachado", "Strikethrough")).clicked() {
                                fmt.strike = !fmt.strike;
                                if fmt.strike {
                                    acts.push(FmtAct::Strike);
                                }
                            }
                            if w::icon_btn(ui, &p, ic::TEXT_SUPERSCRIPT, 34.0, 18.0, fmt.script == 1, editing_existing).on_hover_text(tr("Superíndice", "Superscript")).clicked() {
                                fmt.script = if fmt.script == 1 { 0 } else { 1 };
                                if fmt.script != 0 {
                                    acts.push(FmtAct::Script);
                                }
                            }
                            if w::icon_btn(ui, &p, ic::TEXT_SUBSCRIPT, 34.0, 18.0, fmt.script == -1, editing_existing).on_hover_text(tr("Subíndice", "Subscript")).clicked() {
                                fmt.script = if fmt.script == -1 { 0 } else { -1 };
                                if fmt.script != 0 {
                                    acts.push(FmtAct::Script);
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            let hint = tr("(párrafo donde está el cursor)", "(paragraph under the cursor)");
                            for (i, (icon, es, en)) in [(ic::TEXT_ALIGN_LEFT, "Alinear a la izquierda", "Align left"), (ic::TEXT_ALIGN_CENTER, "Centrar", "Center"), (ic::TEXT_ALIGN_RIGHT, "Alinear a la derecha", "Align right")].into_iter().enumerate() {
                                if w::icon_btn(ui, &p, icon, 34.0, 18.0, false, has_session).on_hover_text(format!("{} {hint}", tr(es, en))).clicked() {
                                    acts.push(FmtAct::Align(i as u8));
                                }
                            }
                            w::icon_btn(ui, &p, ic::TEXT_ALIGN_JUSTIFY, 34.0, 18.0, false, false).on_hover_text(format!("{}: {soon}", tr("Justificar", "Justify")));
                        });

                        head(ui, tr("Espaciado", "Spacing"));
                        let row = |ui: &mut egui::Ui, icon: &str, tip: &str, body: &mut dyn FnMut(&mut egui::Ui)| {
                            ui.horizontal(|ui| {
                                let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, theme::icon(17.0), p.muted);
                                resp.on_hover_text(tip);
                                ui.label(egui::RichText::new(tip).font(theme::reg(12.5)).color(p.muted));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| body(ui));
                            });
                        };
                        row(ui, ic::ARROWS_OUT_LINE_VERTICAL, tr("Interlineado", "Line spacing"), &mut |ui| match leading {
                            Some((lead, size)) if size > 0.0 => {
                                let mut ratio = lead / size;
                                if ui.add(egui::DragValue::new(&mut ratio).range(0.7..=1.9).speed(0.01).max_decimals(2)).changed() {
                                    acts.push(FmtAct::Leading(ratio * size));
                                }
                            }
                            _ => {
                                let mut v = 1.2f32;
                                ui.add_enabled(false, egui::DragValue::new(&mut v));
                            }
                        });
                        row(ui, ic::ARROWS_OUT_LINE_HORIZONTAL, tr("Entre caracteres", "Character spacing"), &mut |ui| {
                            if ui.add(egui::DragValue::new(&mut fmt.spacing).range(-3.0..=30.0).speed(0.05).max_decimals(2).suffix(" pt")).changed() {
                                acts.push(FmtAct::Spacing);
                            }
                        });
                        row(ui, ic::PARAGRAPH, tr("Entre párrafos", "Paragraph spacing"), &mut |ui| {
                            let mut v = 0.0f32;
                            ui.add_enabled(false, egui::DragValue::new(&mut v)).on_disabled_hover_text(soon);
                        });

                        head(ui, tr("Acciones", "Actions"));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            for (icon, es, en) in [
                                (ic::ARROW_COUNTER_CLOCKWISE, "Girar a la izquierda", "Rotate left"),
                                (ic::ARROW_CLOCKWISE, "Girar a la derecha", "Rotate right"),
                                (ic::FLIP_HORIZONTAL, "Voltear en horizontal", "Flip horizontal"),
                                (ic::FLIP_VERTICAL, "Voltear en vertical", "Flip vertical"),
                                (ic::CROP, "Recortar", "Crop"),
                                (ic::IMAGE, "Reemplazar imagen", "Replace image"),
                            ] {
                                w::icon_btn(ui, &p, icon, 34.0, 18.0, false, false).on_hover_text(format!("{}: {soon}", tr(es, en)));
                            }
                        });
                        ui.add_space(8.0);
                        let note = if editing_existing {
                            tr(
                                "Con texto seleccionado, los cambios se le aplican al momento. Sin selección, valen para lo que escribas a continuación; la alineación y el espaciado son del párrafo. Para mover un bloque, arrástralo por el borde.",
                                "With text selected, changes apply to it right away. With no selection they apply to what you type next; alignment and spacing belong to the paragraph. To move a block, drag it by its border.",
                            )
                        } else {
                            tr("Se aplica al texto nuevo que añadas.", "Applies to the new text you add.")
                        };
                        ui.add(egui::Label::new(egui::RichText::new(note).font(theme::reg(11.5)).color(p.muted)).wrap());
                    });
                    if has_session {
                        cmds.extend(acts.into_iter().map(Cmd::Fmt));
                    }
                } else if let Some((pg, n)) = &sel_note {
                    section(ui, tr("TIPO", "TYPE"));
                    ui.label(egui::RichText::new(tr("Nota", "Note")).font(theme::reg(13.5)));
                    ui.add_space(10.0);
                    section(ui, tr("APARIENCIA", "APPEARANCE"));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for c in MARK_COLORS {
                            let on = [c.r(), c.g(), c.b()] == n.color;
                            if swatch(ui, c, on) && !on {
                                cmds.push(Cmd::NoteColor([c.r(), c.g(), c.b()]));
                            }
                        }
                    });
                    ui.add_space(10.0);
                    section(ui, tr("INFORMACIÓN", "INFO"));
                    for (k, v) in [
                        (tr("Autor", "Author"), if n.author.is_empty() { "—".to_string() } else { n.author.clone() }),
                        (tr("Modificada", "Modified"), if n.date.is_empty() { "—".to_string() } else { n.date.clone() }),
                        (tr("Respuestas", "Replies"), n.replies.len().to_string()),
                    ] {
                        ui.label(egui::RichText::new(k).font(theme::reg(12.0)).color(p.muted));
                        ui.label(egui::RichText::new(v).font(theme::reg(13.5)));
                        ui.add_space(2.0);
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Abrir la nota", "Open note")).clicked() {
                            cmds.push(Cmd::NoteOpen(*pg, n.index));
                        }
                        if ui.button(tr("Eliminar", "Delete")).clicked() {
                            cmds.push(Cmd::NoteDelete(*pg, n.index));
                        }
                    });
                } else if let Some(m) = &sel_mark {
                    let kind = crate::app::mark_index(m.kind);
                    section(ui, tr("TIPO", "TYPE"));
                    ui.label(egui::RichText::new([tr("Resaltado", "Highlight"), tr("Subrayado", "Underline"), tr("Tachado", "Strikethrough"), tr("Subrayado ondulado", "Squiggly")][kind]).font(theme::reg(13.5)));
                    ui.add_space(10.0);
                    section(ui, tr("APARIENCIA", "APPEARANCE"));
                    ui.label(egui::RichText::new(tr("Color", "Color")).font(theme::reg(12.0)).color(p.muted));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for c in MARK_COLORS {
                            if swatch(ui, c, m.color == c) && m.color != c {
                                cmds.push(Cmd::MarkEdit(c, m.opacity));
                            }
                        }
                        let mut c = m.color;
                        // el selector libre aplica el color al soltar, no en cada movimiento
                        let picker = ui.color_edit_button_srgba(&mut c).on_hover_text(tr("Otro color", "Custom color"));
                        let id = egui::Id::unique("mark_custom_color");
                        if picker.changed() {
                            ui.data_mut(|d| d.insert_temp(id, c));
                        }
                        let pending = ui.data(|d| d.get_temp::<Color32>(id));
                        if let (Some(c), false) = (pending, ui.input(|i| i.pointer.any_down())) {
                            ui.data_mut(|d| d.remove::<Color32>(id));
                            cmds.push(Cmd::MarkEdit(Color32::from_rgb(c.r(), c.g(), c.b()), m.opacity));
                        }
                    });
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(tr("Opacidad", "Opacity")).font(theme::reg(12.0)).color(p.muted));
                    // En enteros: el deslizador redondea, y con decimales daría «cambiado» en cada
                    // fotograma (y volvería a aplicar el color antiguo encima del recién elegido).
                    let shown = (m.opacity * 100.0).round();
                    let mut pct = shown;
                    ui.spacing_mut().slider_width = 170.0;
                    let slider = ui.add(egui::Slider::new(&mut pct, 10.0..=100.0).suffix(" %").max_decimals(0));
                    let moved = (pct - shown).abs() >= 0.5;
                    if moved {
                        cmds.push(Cmd::MarkLive(pct / 100.0));
                    }
                    // se aplica al soltar (o al escribir el número): cada cambio rehace la marca
                    if slider.drag_stopped() || (moved && !slider.dragged()) {
                        cmds.push(Cmd::MarkEdit(m.color, pct / 100.0));
                    }
                    ui.add_space(12.0);
                    section(ui, tr("COMENTARIO", "COMMENT"));
                    let mut note = m.note.clone();
                    let field = ui.add(egui::TextEdit::multiline(&mut note).desired_rows(3).desired_width(240.0).hint_text(tr("Escribe un comentario…", "Write a comment…")));
                    if m.focus_note {
                        field.request_focus();
                        cmds.push(Cmd::MarkNoteFocus(false));
                    }
                    if field.changed() {
                        cmds.push(Cmd::MarkNoteLive(note));
                    }
                    // se guarda en el PDF al salir del campo
                    if field.lost_focus() {
                        cmds.push(Cmd::MarkNote);
                    }
                    ui.add_space(12.0);
                    if ui.button(tr("Eliminar la marca", "Delete mark")).clicked() {
                        cmds.push(Cmd::MarkDelete);
                    }
                    ui.add_space(10.0);
                    ui.add(egui::Label::new(egui::RichText::new(tr("Haz clic en una marca para seleccionarla. Supr la borra.", "Click a mark to select it. Del removes it.")).font(theme::reg(12.0)).color(p.muted)).wrap());
                } else if mark_mode {
                    let title = [tr("RESALTADO", "HIGHLIGHT"), tr("SUBRAYADO", "UNDERLINE"), tr("TACHADO", "STRIKETHROUGH"), tr("ONDULADO", "SQUIGGLY")][mark_kind];
                    section(ui, title);
                    ui.label(egui::RichText::new(tr("Color", "Color")).font(theme::reg(12.0)).color(p.muted));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for c in MARK_COLORS {
                            if swatch(ui, c, fmt.mark_colors[mark_kind] == c) {
                                fmt.mark_colors[mark_kind] = c;
                            }
                        }
                        ui.color_edit_button_srgba(&mut fmt.mark_colors[mark_kind]).on_hover_text(tr("Otro color", "Custom color"));
                    });
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(tr("Opacidad", "Opacity")).font(theme::reg(12.0)).color(p.muted));
                    let mut pct = fmt.mark_opacity * 100.0;
                    ui.spacing_mut().slider_width = 170.0;
                    if ui.add(egui::Slider::new(&mut pct, 10.0..=100.0).suffix(" %").max_decimals(0)).changed() {
                        fmt.mark_opacity = pct / 100.0;
                    }
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(tr("Se aplica a las marcas que hagas a partir de ahora.", "Applies to the marks you make from now on."))
                                .font(theme::reg(12.0))
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                } else {
                    section(ui, tr("DOCUMENTO", "DOCUMENT"));
                    for (k, v) in rows {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(k).font(theme::reg(12.0)).color(p.muted));
                        ui.add(egui::Label::new(egui::RichText::new(v).font(theme::reg(13.5)).color(p.text)).wrap());
                    }
                }
            });
        self.cmds.extend(cmds);
    }
}
