//! Área central: páginas del PDF en vista continua, con zoom, selección y edición.

use crate::app::{PageMode, App, Cmd, DocView, Drag, EditBox, Fit, Patch, Tex, TextSel, Tool, MAX_ZOOM};
use crate::engine::{CharBox, Markup};
use crate::i18n::tr;
use crate::icons as ic;
use crate::theme::{self, Palette};
use crate::toolsui::ToolCmd;
use crate::widgets::{self as w, menu_item, menu_sep};
use egui::{pos2, vec2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

/// Puntos de pantalla por punto PDF al 100 % (96 ppp).
const BASE: f32 = 96.0 / 72.0;
const GAP: f32 = 14.0;
/// Distancia (px) del asa de giro al borde superior del párrafo.
const ROT_HANDLE: f32 = 24.0;
/// Hasta este tamaño la página se dibuja entera a resolución real.
const FULL_PIXELS: f32 = 4_000_000.0;
/// Resolución de la imagen base cuando la página no cabe entera.
const BASE_PIXELS: f32 = 2_000_000.0;
/// Tamaño máximo del recorte nítido de la zona visible (incluido su margen).
const PATCH_PIXELS: f32 = 6_000_000.0;

/// Los ocho tiradores de un rectángulo: esquinas (arriba-izq, arriba-der, abajo-izq,
/// abajo-der) y centros de los lados (arriba, abajo, izquierda, derecha).
pub fn handle_points(r: Rect) -> [Pos2; 8] {
    [
        r.left_top(),
        r.right_top(),
        r.left_bottom(),
        r.right_bottom(),
        pos2(r.center().x, r.min.y),
        pos2(r.center().x, r.max.y),
        pos2(r.min.x, r.center().y),
        pos2(r.max.x, r.center().y),
    ]
}

/// Carácter bajo el punto (con una pequeña tolerancia).
fn hit_char(chars: &[CharBox], pt: (f32, f32), tol: f32) -> Option<usize> {
    chars.iter().position(|c| {
        c.r[2] - c.r[0] > 0.01 && pt.0 >= c.r[0] - tol && pt.0 <= c.r[2] + tol && pt.1 >= c.r[1] - tol && pt.1 <= c.r[3] + tol
    })
}

/// Carácter más cercano al punto, dando prioridad a la línea en la que cae.
fn nearest_char(chars: &[CharBox], pt: (f32, f32)) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, c) in chars.iter().enumerate() {
        if c.r[2] - c.r[0] <= 0.01 || c.r[3] - c.r[1] <= 0.01 {
            continue;
        }
        let dy = if pt.1 < c.r[1] {
            c.r[1] - pt.1
        } else if pt.1 > c.r[3] {
            pt.1 - c.r[3]
        } else {
            0.0
        };
        let dx = if pt.0 < c.r[0] {
            c.r[0] - pt.0
        } else if pt.0 > c.r[2] {
            pt.0 - c.r[2]
        } else {
            0.0
        };
        let d = dy * 8.0 + dx;
        if best.map(|b| d < b.1).unwrap_or(true) {
            best = Some((i, d));
        }
    }
    best.map(|b| b.0)
}

/// Menú de clic derecho sobre el documento.
fn page_context_menu(ui: &mut egui::Ui, p: &Palette, cmds: &mut Vec<Cmd>, dv: &DocView) {
    ui.set_min_width(232.0);
    let mut item = |ui: &mut egui::Ui, icon: &str, label: &str, sc: &str, on: bool, cmd: Cmd| {
        if menu_item(ui, p, icon, label, sc, on) {
            cmds.push(cmd);
            ui.close();
        }
    };
    if dv.sel_shape.is_some() {
        use crate::draw::DrawCmd;
        item(ui, ic::CHAT_TEXT, tr("Comentario", "Comment"), "", true, Cmd::Draw(DrawCmd::Comment));
        item(ui, ic::COPY, tr("Copiar", "Copy"), "Ctrl+C", true, Cmd::Draw(DrawCmd::Copy));
        item(ui, ic::COPY_SIMPLE, tr("Duplicar", "Duplicate"), "", true, Cmd::Draw(DrawCmd::Duplicate));
        item(ui, ic::SLIDERS_HORIZONTAL, tr("Propiedades", "Properties"), "", !dv.show_props, Cmd::ToggleProps);
        menu_sep(ui, p);
        item(ui, ic::TRASH, tr("Eliminar", "Delete"), "", true, Cmd::Draw(DrawCmd::Delete));
    } else if let Some((pg, l)) = dv.ctx_link.clone() {
        item(ui, ic::ARROW_SQUARE_OUT, tr("Abrir el enlace", "Open link"), "", true, Cmd::Tool(ToolCmd::LinkOpen(l.target.clone())));
        item(ui, ic::PENCIL_SIMPLE, tr("Cambiar el enlace", "Edit link"), "", true, Cmd::Tool(ToolCmd::LinkEdit(pg, l.index)));
        item(ui, ic::TRASH, tr("Eliminar el enlace", "Delete link"), "", true, Cmd::NoteDelete(pg, l.index));
    } else if dv.sel_text.is_some() {
        item(ui, ic::COPY, tr("Copiar texto", "Copy Text"), "Ctrl+C", true, Cmd::CopyText);
        item(ui, ic::PENCIL_SIMPLE_LINE, tr("Editar", "Edit"), "Ctrl+E", true, Cmd::ToggleEditAll);
        menu_sep(ui, p);
        item(ui, ic::SELECTION_ALL, tr("Seleccionar todo", "Select All"), "Ctrl+A", true, Cmd::SelectAllText);
        item(ui, ic::SELECTION_SLASH, tr("Deseleccionar todo", "Deselect All"), "Esc", true, Cmd::Deselect);
        menu_sep(ui, p);
        item(ui, ic::HIGHLIGHTER, tr("Resaltar", "Highlight"), "", true, Cmd::Markup(Markup::Highlight));
        item(ui, ic::TEXT_UNDERLINE, tr("Subrayar", "Underline"), "", true, Cmd::Markup(Markup::Underline));
        item(ui, ic::TEXT_STRIKETHROUGH, tr("Tachar", "Strikethrough"), "", true, Cmd::Markup(Markup::Strikeout));
        item(ui, ic::WAVE_SINE, tr("Subrayado ondulado", "Squiggly"), "", true, Cmd::Markup(Markup::Squiggly));
        menu_sep(ui, p);
        item(ui, ic::NOTE, tr("Añadir nota al texto", "Add notes to text"), "", true, Cmd::NoteOnSelection);
        item(ui, ic::BOOKMARK_SIMPLE, tr("Añadir marcador", "Add Bookmark"), "", true, Cmd::Tool(ToolCmd::AddBookmark));
        menu_sep(ui, p);
        item(ui, ic::LINK, tr("Crear enlace", "Create Link"), "", true, Cmd::Tool(ToolCmd::LinkText));
    } else if dv.sel_area.is_some() {
        item(ui, ic::ERASER, tr("Borrar el contenido", "Erase content"), "", true, Cmd::EraseArea);
        item(ui, ic::IMAGE, tr("Guardar como imagen…", "Save as image…"), "", true, Cmd::SaveAreaImage);
        item(ui, ic::SCAN, tr("OCR de la zona", "OCR area"), "", true, Cmd::Tool(ToolCmd::OcrArea));
        menu_sep(ui, p);
        item(ui, ic::SELECTION_SLASH, tr("Deseleccionar", "Deselect"), "Esc", true, Cmd::Deselect);
    } else {
        item(ui, ic::CLIPBOARD, tr("Pegar", "Paste"), "Ctrl+V", true, Cmd::PastePages);
        item(ui, ic::SELECTION_ALL, tr("Seleccionar todo", "Select All"), "Ctrl+A", true, Cmd::SelectAllText);
        item(ui, ic::PENCIL_SIMPLE_LINE, tr("Editar", "Edit"), "Ctrl+E", true, Cmd::ToggleEditAll);
        menu_sep(ui, p);
        item(ui, ic::ARROW_CLOCKWISE, tr("Girar a la derecha", "Rotate Right"), "", true, Cmd::RotatePages(1));
        item(ui, ic::ARROW_COUNTER_CLOCKWISE, tr("Girar a la izquierda", "Rotate Left"), "", true, Cmd::RotatePages(-1));
        menu_sep(ui, p);
        match dv.ctx_point {
            Some((k, pt)) => item(ui, ic::NOTE, tr("Añadir nota", "Add Note"), "", true, Cmd::AddNote(k, pt)),
            None => item(ui, ic::NOTE, tr("Añadir nota", "Add Note"), "", false, Cmd::ToggleNoteTool),
        }
        item(ui, ic::BOOKMARK_SIMPLE, tr("Añadir marcador", "Add Bookmark"), "", true, Cmd::Tool(ToolCmd::AddBookmark));
        menu_sep(ui, p);
        item(ui, ic::PRINTER, tr("Imprimir", "Print"), "Ctrl+P", true, Cmd::Print);
        w::submenu_item(ui, p, ic::EXPORT, tr("Exportar a", "Export To"), true, |ui| {
            for (icon, label, cmd) in [
                (ic::FILE_IMAGE, tr("Imagen", "Image"), Cmd::ExportImages),
                (ic::FILE_TXT, tr("Texto", "Text"), Cmd::ExportText),
                (ic::FILE_DOC, "Word", Cmd::ConvertTo(crate::convert::Target::Word)),
                (ic::FILE_XLS, "Excel", Cmd::ConvertTo(crate::convert::Target::Excel)),
                (ic::FILE_PPT, "PowerPoint", Cmd::ConvertTo(crate::convert::Target::PowerPoint)),
            ] {
                if menu_item(ui, p, icon, label, "", true) {
                    cmds.push(cmd);
                    ui.close();
                }
            }
        });
        if menu_item(ui, p, ic::INFO, tr("Propiedades del documento", "Document Properties"), "Ctrl+D", true) {
            cmds.push(Cmd::Props);
            ui.close();
        }
    }
}

impl App {
    pub fn canvas(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let mut cmds: Vec<Cmd> = Vec::new();
        let mut note: Option<String> = None;
        let mut substituted: Option<String> = None;
        let fmt = self.fmt.clone();
        let dialog_open = self.dialog.is_some();
        let shape_style = self.shape_style.clone();
        let design = self.ribbon == crate::app::RibbonTab::Form;
        let Some(dv) = self.cur_mut() else { return };
        dv.sync_revision();

        // Teclado de la edición en el sitio: cada tecla se aplica a la copia de la página.
        // Si se está escribiendo en otro campo (el buscador de fuentes del panel, por ejemplo),
        // las teclas son de ese campo y no tocan el texto del PDF.
        let typing_elsewhere = ui.ctx().memory(|m| m.focused().is_some());
        if dv.session.is_some() && !dialog_open && !typing_elsewhere {
            use crate::editing::EditKey;
            use egui::{Event, Key};
            let ctx = ui.ctx().clone();
            let now = ctx.input(|i| i.time);
            let mut keys: Vec<EditKey> = Vec::new();
            let mut finish = false;
            let mut copy = false;
            ctx.input_mut(|i| {
                if i.consume_key(egui::Modifiers::COMMAND, Key::Z) {
                    keys.push(EditKey::Undo);
                }
                if i.consume_key(egui::Modifiers::COMMAND, Key::A) {
                    keys.push(EditKey::SelectAll);
                }
                for e in &i.events {
                    match e {
                        Event::Text(t) if !t.is_empty() => keys.push(EditKey::Text(t.clone())),
                        Event::Copy => copy = true,
                        Event::Cut => {
                            copy = true;
                            keys.push(EditKey::Cut);
                        }
                        Event::Paste(t) => {
                            // cada salto de línea del texto pegado es un Intro
                            for (n, part) in t.replace('\r', "").split('\n').enumerate() {
                                if n > 0 {
                                    keys.push(EditKey::Enter);
                                }
                                let flat: String = part.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                                if !flat.is_empty() {
                                    keys.push(EditKey::Text(flat));
                                }
                            }
                        }
                        Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => {
                            let sh = modifiers.shift;
                            match key {
                                Key::Backspace => keys.push(EditKey::Backspace),
                                Key::Delete => keys.push(EditKey::Delete),
                                Key::ArrowLeft => keys.push(EditKey::Left(sh)),
                                Key::ArrowRight => keys.push(EditKey::Right(sh)),
                                Key::ArrowUp => keys.push(EditKey::Up(sh)),
                                Key::ArrowDown => keys.push(EditKey::Down(sh)),
                                Key::Home => keys.push(EditKey::Home(sh)),
                                Key::End => keys.push(EditKey::End(sh)),
                                Key::Enter => keys.push(EditKey::Enter),
                                Key::Escape => finish = true,
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
            });
            if copy {
                if let Some(t) = dv.session.as_ref().map(|s| s.selected_text()).filter(|t| !t.is_empty()) {
                    ctx.copy_text(t);
                }
            }
            // cuadro seleccionado entero: Suprimir (o Retroceso) lo borra; lo demás no escribe
            if dv.session.as_ref().map(|s| s.boxed).unwrap_or(false) {
                let delete = keys.iter().any(|k| matches!(k, EditKey::Delete | EditKey::Backspace));
                keys.clear();
                if delete {
                    if let Some(s) = dv.session.as_mut() {
                        let block = s.geom.lines.get(s.line).map(|l| l.block);
                        if let Some(b) = block {
                            if let Err(e) = s.delete_block(b) {
                                note = Some(e);
                            }
                            let page = s.page;
                            dv.forget_page_images(page);
                        }
                    }
                }
            }
            for k in keys {
                // el formato depende de la fuente del texto donde está el cursor
                let ctx_font = dv.session.as_ref().and_then(|s| s.geom.lines.get(s.line).map(|l| l.font.clone())).unwrap_or_default();
                let style = match &k {
                    EditKey::Text(_) => match fmt.typing_style(&ctx_font) {
                        Ok(s) => s,
                        Err(e) => {
                            note = Some(e);
                            break;
                        }
                    },
                    _ => None,
                };
                match dv.session_key(k, style.as_ref(), now) {
                    Ok(Some(font)) => substituted = Some(font),
                    Ok(None) => {}
                    Err(e) => {
                        note = Some(e);
                        break;
                    }
                }
            }
            // el párrafo se quedó sin texto: ya no hay dónde escribir
            if finish || dv.session.as_ref().map(|s| s.closed).unwrap_or(false) {
                cmds.push(Cmd::CommitEdit);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.canvas))
            .show(ui, |ui| {
                let ctx = ui.ctx().clone();
                let now = ui.input(|i| i.time);
                let ppp = ctx.pixels_per_point();
                let view = ui.max_rect();
                let avail = view.size();
                let n = dv.doc.page_count();
                if n == 0 || avail.x < 40.0 || avail.y < 40.0 {
                    return;
                }
                // tamaño real de la zona visible (puede ser algo menor que el panel)
                let vsz = avail;
                let max_w = dv.doc.pages.iter().map(|i| i.w).fold(1.0f32, f32::max);
                let mode = dv.page_mode;
                let double = mode == PageMode::Double && n > 1;
                // página que se ve en el modo de una sola
                let only = (mode == PageMode::Single).then(|| dv.goto_page.unwrap_or(dv.current).min(n - 1));
                let across = if double { 2.0 } else { 1.0 };
                let usable_w = ((vsz.x - (1.0 + across) * GAP) / across).max(40.0);
                if dv.first_layout {
                    dv.first_layout = false;
                    if max_w * BASE > usable_w {
                        dv.fit = Fit::Width;
                    }
                }
                let pending_before = dv.zoom_from.is_some();
                match dv.fit {
                    Fit::Width => dv.set_zoom(usable_w / (max_w * BASE), now),
                    Fit::Page => {
                        let info = dv.doc.pages[dv.current.min(n - 1)];
                        dv.set_zoom((usable_w / (info.w * BASE)).min((vsz.y - 2.0 * GAP) / (info.h * BASE)), now);
                    }
                    Fit::None => {}
                }
                // un ajuste automático conserva lo que hay arriba de la vista, no el centro
                let from_fit = dv.zoom_from.is_some() && !pending_before;

                // posición de cada página para un zoom dado
                // (de dos en dos, las de una fila comparten la altura mayor)
                let heights: Vec<f32> = (0..n)
                    .map(|k| {
                        let h = |i: usize| dv.doc.pages.get(i).map(|p| p.h).unwrap_or(0.0);
                        if double { h(k & !1).max(h(k | 1)) } else { h(k) }
                    })
                    .collect();
                let layout = |z: f32| -> (Vec<f32>, f32, f32) {
                    let sc = z * BASE;
                    let mut tops = Vec::with_capacity(heights.len());
                    let mut y = GAP;
                    if let Some(k) = only {
                        let h = heights[k] * sc + 2.0 * GAP;
                        // más baja que la vista: centrada en vertical
                        let top = GAP + ((vsz.y - h) / 2.0).max(0.0);
                        return (vec![top; heights.len()], h.max(vsz.y), (max_w * sc + 2.0 * GAP).max(vsz.x));
                    }
                    for (k, h) in heights.iter().enumerate() {
                        tops.push(y);
                        if !double || k % 2 == 1 || k + 1 == heights.len() {
                            y += h * sc + GAP;
                        }
                    }
                    (tops, y, (across * max_w * sc + (1.0 + across) * GAP).max(vsz.x))
                };
                // desplazamiento que deja bajo el punto `rel` de la vista lo mismo que había antes
                let anchored = |old: f32, new: f32, rel: Vec2, base: Vec2| -> Vec2 {
                    let (tops_o, _, cw_o) = layout(old);
                    let (tops_n, _, cw_n) = layout(new);
                    let ratio = new / old;
                    let x = if cw_n <= vsz.x + 0.5 { 0.0 } else { (base.x + rel.x - cw_o / 2.0) * ratio + cw_n / 2.0 - rel.x };
                    let yc = base.y + rel.y;
                    let k = only.unwrap_or_else(|| tops_o.iter().rposition(|t| *t <= yc).unwrap_or(0));
                    let (ho, hn) = (heights[k] * old * BASE, heights[k] * new * BASE);
                    let inside = yc - tops_o[k];
                    // dentro de la página se escala; los márgenes entre páginas no cambian de tamaño
                    let y_new = if inside <= ho { tops_n[k] + inside.max(0.0) * ratio + inside.min(0.0) } else { tops_n[k] + hn + (inside - ho) };
                    vec2(x.max(0.0), (y_new - rel.y).max(0.0))
                };

                // zoom pedido desde botones o ajustes: se ancla en el centro de la vista
                if let Some(old) = dv.zoom_from.take() {
                    if (old - dv.zoom).abs() > 1e-5 {
                        let base = dv.pending_scroll.unwrap_or(dv.scroll);
                        let rel = if from_fit { vec2(vsz.x / 2.0, 0.0) } else { vsz / 2.0 };
                        dv.pending_scroll = Some(anchored(old, dv.zoom, rel, base));
                    }
                }
                // Ctrl + rueda (o pellizco): zoom anclado en el cursor
                let zd = ui.input(|i| i.zoom_delta());
                if zd != 1.0 && ui.rect_contains_pointer(view) {
                    let old = dv.zoom;
                    let new = (old * zd).clamp(0.1, MAX_ZOOM);
                    if (new - old).abs() > 1e-5 {
                        let ptr = ui.input(|i| i.pointer.hover_pos()).unwrap_or(view.center());
                        let base = dv.pending_scroll.unwrap_or(dv.scroll);
                        dv.pending_scroll = Some(anchored(old, new, ptr - view.min, base));
                        dv.fit = Fit::None;
                        dv.zoom = new;
                        dv.zoom_changed_at = now;
                    }
                }

                let scale = dv.zoom * BASE;
                let (tops, total_h, content_w) = layout(dv.zoom);

                let mut just_went = None;
                if let Some(pg) = dv.goto_page.take() {
                    let pg = pg.min(n - 1);
                    let base = dv.pending_scroll.unwrap_or(dv.scroll);
                    dv.pending_scroll = Some(vec2(base.x, (tops[pg] - GAP).max(0.0)));
                    just_went = Some(pg);
                }

                // Desplazamiento propio (sin el componente de egui): su física de rebote tiraba de
                // la vista al crecer el contenido con el zoom. Aquí la posición es exacta.
                let max_scroll = vec2((content_w - avail.x).max(0.0), (total_h - avail.y).max(0.0));
                let mut scroll = dv.pending_scroll.take().unwrap_or(dv.scroll);
                if zd == 1.0 && ui.rect_contains_pointer(view) && !egui::Popup::is_any_open(&ctx) {
                    let d = ui.input(|i| i.smooth_scroll_delta);
                    // de una en una: al llegar al borde, la rueda pasa la página
                    if let Some(k) = only {
                        if now - dv.turned_at > 0.35 {
                            let next = if d.y < -1.0 && scroll.y >= max_scroll.y - 0.5 && k + 1 < n {
                                Some(k + 1)
                            } else if d.y > 1.0 && scroll.y <= 0.5 && k > 0 {
                                Some(k - 1)
                            } else {
                                None
                            };
                            if next.is_some() {
                                dv.goto_page = next;
                                dv.turned_at = now;
                                ctx.request_repaint();
                            }
                        }
                    }
                    scroll -= d;
                }
                scroll = scroll.clamp(Vec2::ZERO, max_scroll);
                let hand = dv.tool == Tool::Hand;
                let mut visible: Vec<(usize, Rect)> = Vec::new();
                let mut shown: Vec<(usize, Rect)> = Vec::new();
                let mut best: Option<(usize, f32)> = None;
                let mut pan = Vec2::ZERO;
                let sel_rects = dv.selection_rects();
                let sel_fill = Color32::from_rgba_unmultiplied(70, 130, 255, 70);

                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(view));
                child.set_clip_rect(view.intersect(ui.clip_rect()));
                {
                    let ui = &mut child;
                    let resp = ui.allocate_rect(view, Sense::click_and_drag());
                    let area = Rect::from_min_size(view.min - scroll, vec2(content_w, total_h));
                    let seen = view;
                    let near = seen.expand(8.0);
                    let snap = |v: f32| (v * ppp).round() / ppp;
                    let settled = now - dv.zoom_changed_at > 0.14;
                    let mut budget = 1;
                    let mut patch_budget = 1;
                    let (mut first_vis, mut last_vis) = (usize::MAX, 0usize);

                    // borde izquierdo de cada página dentro del contenido
                    let left = |k: usize, pw: f32| -> f32 {
                        if !double {
                            (content_w - pw) / 2.0
                        } else if k % 2 == 0 {
                            (content_w - GAP) / 2.0 - pw
                        } else {
                            (content_w + GAP) / 2.0
                        }
                    };
                    for k in 0..n {
                        if only.map(|o| o != k).unwrap_or(false) {
                            continue;
                        }
                        let info = dv.doc.pages[k];
                        let (pw, ph) = (info.w * scale, info.h * scale);
                        let top = area.min.y + tops[k];
                        if top + ph < seen.min.y - 300.0 {
                            continue;
                        }
                        if top > seen.max.y + 300.0 {
                            break;
                        }
                        // Tamaño de la página en píxeles reales. Si cabe en el presupuesto se dibuja
                        // entera; si no, una base a menor resolución y encima solo la zona visible
                        // a resolución real (así el zoom alto sigue nítido sin gastar memoria).
                        let (vw, vh) = ((pw * ppp).round().max(8.0), (ph * ppp).round().max(8.0));
                        let whole = vw * vh <= FULL_PIXELS;
                        let want = if whole { vw as u32 } else { (BASE_PIXELS * info.w / info.h).sqrt().min(vw).max(8.0) as u32 };
                        let rect = Rect::from_min_size(pos2(snap(area.min.x + left(k, pw)), snap(top)), vec2(vw / ppp, vh / ppp));

                        let inter = rect.intersect(seen);
                        let on_screen = inter.width() > 0.0 && inter.height() > 0.0;
                        if on_screen {
                            first_vis = first_vis.min(k);
                            last_vis = last_vis.max(k);
                            shown.push((k, rect));
                            visible.push((
                                k,
                                Rect::from_min_max(
                                    pos2((inter.min.x - rect.min.x) / rect.width(), (inter.min.y - rect.min.y) / rect.height()),
                                    pos2((inter.max.x - rect.min.x) / rect.width(), (inter.max.y - rect.min.y) / rect.height()),
                                ),
                            ));
                            if best.map(|b| inter.height() > b.1 + 1.0).unwrap_or(true) {
                                best = Some((k, inter.height()));
                            }
                        }

                        // Al dibujar por CPU cada capa cuesta: el fondo blanco solo se pinta
                        // mientras la página aún no tiene imagen, y el borde es una línea fina.
                        // (todo se recorta a la zona visible: el rasterizador descarta formas gigantes)
                        let painter = ui.painter();
                        if !dv.page_tex.contains_key(&k) {
                            painter.rect_filled(rect.intersect(near), 0.0, Color32::WHITE);
                        }
                        painter.rect_stroke(rect.intersect(near), 0.0, Stroke::new(1.0, p.shadow), StrokeKind::Outside);

                        let state = dv.page_tex.get(&k).map(|t| t.px_w);
                        let need = match state {
                            None => true,
                            Some(px) => px != want && settled,
                        };
                        if state.is_some() && state != Some(want) && !settled {
                            ctx.request_repaint_after(std::time::Duration::from_millis(60));
                        }
                        if need && budget > 0 && on_screen {
                            budget -= 1;
                            // la página en edición se dibuja desde su copia de trabajo
                            let img = match dv.session.as_ref().filter(|s| s.page == k) {
                                Some(s) => s.mini.render(0, want),
                                None => dv.doc.render(k, want),
                            };
                            if let Some(img) = img {
                                let tex = ctx.load_texture(format!("pg{}_{k}", dv.id), img, egui::TextureOptions::LINEAR);
                                dv.page_tex.insert(k, Tex { tex, px_w: want });
                            }
                            ctx.request_repaint();
                        } else if need {
                            ctx.request_repaint();
                        }
                        if let Some(t) = dv.page_tex.get(&k) {
                            if whole {
                                w::image_fast(ui.painter(), &t.tex, rect, ppp);
                            } else if on_screen {
                                // base de baja resolución: solo la parte visible
                                let uv = Rect::from_min_max(
                                    pos2((inter.min.x - rect.min.x) / rect.width(), (inter.min.y - rect.min.y) / rect.height()),
                                    pos2((inter.max.x - rect.min.x) / rect.width(), (inter.max.y - rect.min.y) / rect.height()),
                                );
                                let mut mesh = egui::Mesh::with_texture(t.tex.id());
                                mesh.add_rect_with_uv(inter, uv, Color32::WHITE);
                                mesh.indices.extend_from_slice(&[0, 0, 0]);
                                ui.painter().add(egui::Shape::mesh(mesh));
                            }
                        }

                        // zona visible a resolución real
                        if !whole && on_screen {
                            let vis = [
                                ((inter.min.x - rect.min.x) * ppp).floor().clamp(0.0, vw),
                                ((inter.min.y - rect.min.y) * ppp).floor().clamp(0.0, vh),
                                ((inter.max.x - rect.min.x) * ppp).ceil().clamp(0.0, vw),
                                ((inter.max.y - rect.min.y) * ppp).ceil().clamp(0.0, vh),
                            ];
                            let fresh = dv.patches.get(&k).map(|pt| {
                                pt.page_px == [vw as u32, vh as u32]
                                    && pt.px[0] as f32 <= vis[0]
                                    && pt.px[1] as f32 <= vis[1]
                                    && pt.px[2] as f32 >= vis[2]
                                    && pt.px[3] as f32 >= vis[3]
                            });
                            if fresh != Some(true) && settled && patch_budget > 0 {
                                patch_budget -= 1;
                                // margen alrededor para no redibujar con cada pequeño desplazamiento
                                let (qw, qh) = (vis[2] - vis[0], vis[3] - vis[1]);
                                let m = (((PATCH_PIXELS / (qw * qh).max(1.0)).sqrt() - 1.0) / 2.0).clamp(0.0, 0.3);
                                let x0 = (vis[0] - qw * m).max(0.0) as u32;
                                let y0 = (vis[1] - qh * m).max(0.0) as u32;
                                let x1 = (vis[2] + qw * m).min(vw) as u32;
                                let y1 = (vis[3] + qh * m).min(vh) as u32;
                                if x1 > x0 && y1 > y0 {
                                    let img = match dv.session.as_ref().filter(|s| s.page == k) {
                                        Some(s) => s.mini.render_region(0, vw as u32, vh as u32, x0, y0, x1 - x0, y1 - y0),
                                        None => dv.doc.render_region(k, vw as u32, vh as u32, x0, y0, x1 - x0, y1 - y0),
                                    };
                                    if let Some(img) = img {
                                        let tex = ctx.load_texture(format!("pt{}_{k}", dv.id), img, egui::TextureOptions::LINEAR);
                                        dv.patches.insert(k, Patch { tex, px: [x0, y0, x1, y1], page_px: [vw as u32, vh as u32] });
                                    }
                                }
                                ctx.request_repaint();
                            } else if fresh != Some(true) {
                                ctx.request_repaint_after(std::time::Duration::from_millis(40));
                            }
                            if let Some(pt) = dv.patches.get(&k) {
                                let (sx, sy) = (rect.width() / pt.page_px[0] as f32, rect.height() / pt.page_px[1] as f32);
                                let pr = Rect::from_min_max(
                                    rect.min + vec2(pt.px[0] as f32 * sx, pt.px[1] as f32 * sy),
                                    rect.min + vec2(pt.px[2] as f32 * sx, pt.px[3] as f32 * sy),
                                );
                                w::image_fast(ui.painter(), &pt.tex, pr, ppp);
                            }
                        }

                        let to_screen = |r: &[f32; 4]| Rect::from_min_max(rect.min + vec2(r[0] * scale, r[1] * scale), rect.min + vec2(r[2] * scale, r[3] * scale));

                        // resultados de búsqueda
                        if !dv.search.results.is_empty() {
                            for (ri, (pg, r)) in dv.search.results.iter().enumerate() {
                                if *pg != k {
                                    continue;
                                }
                                let rr = to_screen(r).expand(1.0).intersect(near);
                                if rr.width() <= 0.0 || rr.height() <= 0.0 {
                                    continue;
                                }
                                if ri == dv.search.idx {
                                    ui.painter().rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(255, 140, 0, 110));
                                    ui.painter().rect_stroke(rr, 0.0, Stroke::new(1.5, Color32::from_rgb(230, 110, 0)), StrokeKind::Outside);
                                } else {
                                    ui.painter().rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(255, 210, 0, 90));
                                }
                            }
                        }

                        // texto y zona seleccionados
                        if dv.sel_text.map(|s| s.page) == Some(k) {
                            for r in &sel_rects {
                                let rr = to_screen(r).intersect(near);
                                if rr.width() > 0.0 && rr.height() > 0.0 {
                                    ui.painter().rect_filled(rr, 0.0, sel_fill);
                                }
                            }
                        }
                        if let Some((pg, r)) = dv.sel_area {
                            if pg == k {
                                let rr = to_screen(&r).intersect(near);
                                if rr.width() > 0.0 && rr.height() > 0.0 {
                                    if rr.width() * rr.height() * ppp * ppp < 1_500_000.0 {
                                        ui.painter().rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(70, 130, 255, 45));
                                    }
                                    let blue = Color32::from_rgb(70, 130, 255);
                                    ui.painter().rect_stroke(rr, 0.0, Stroke::new(1.5, blue), StrokeKind::Outside);
                                    // tiradores para cambiar el tamaño
                                    let full = to_screen(&r);
                                    for h in handle_points(full) {
                                        if near.contains(h) {
                                            ui.painter().circle_filled(h, 4.5, Color32::WHITE);
                                            ui.painter().circle_stroke(h, 4.5, Stroke::new(1.5, blue));
                                        }
                                    }
                                }
                            }
                        }

                        // «Editar todo»: contorno de los párrafos y cursor de escritura
                        if (dv.edit_all || dv.add_text) && on_screen {
                            let geom = match dv.session.as_ref().filter(|s| s.page == k) {
                                Some(s) => Some(s.geom.clone()),
                                None => {
                                    if !dv.edit_geo.contains_key(&k) {
                                        let g = dv.doc.edit_geom(k);
                                        dv.edit_geo.insert(k, std::rc::Rc::new(g));
                                    }
                                    match &*dv.edit_geo[&k] {
                                        Ok(g) => Some(std::rc::Rc::new(g.clone())),
                                        Err(_) => None,
                                    }
                                }
                            };
                            if let Some(g) = geom {
                                let grey = Color32::from_rgb(0x8a, 0x8f, 0x9c);
                                let active = dv.session.as_ref().filter(|s| s.page == k).and_then(|s| s.geom.lines.get(s.line).map(|l| l.block));
                                // subíndices, superíndices y límites de fórmulas: un recuadro fino propio
                                for m in &g.minis {
                                    let rr = to_screen(m).intersect(near);
                                    if rr.width() > 0.0 && rr.height() > 0.0 {
                                        ui.painter().rect_stroke(rr, 0.0, Stroke::new(1.0, grey.gamma_multiply(0.75)), StrokeKind::Inside);
                                    }
                                }
                                for (bi, b) in g.blocks.iter().enumerate() {
                                    let rr = to_screen(&b.rect).intersect(near);
                                    if b.tilted {
                                        // texto inclinado: el contorno gira con él
                                        if rr.width() > 0.0 && rr.height() > 0.0 {
                                            let q = quad_screen(b, rect.min, scale);
                                            let st = if active == Some(bi) { Stroke::new(1.5, Color32::from_rgb(70, 130, 255)) } else { Stroke::new(1.0, grey) };
                                            for i in 0..4 {
                                                ui.painter().line_segment([q[i], q[(i + 1) % 4]], st);
                                            }
                                        }
                                    } else if rr.width() > 0.0 && rr.height() > 0.0 {
                                        if active == Some(bi) {
                                            ui.painter().rect_stroke(rr, 0.0, Stroke::new(1.5, Color32::from_rgb(70, 130, 255)), StrokeKind::Outside);
                                        } else {
                                            ui.painter().rect_stroke(rr, 0.0, Stroke::new(1.0, grey), StrokeKind::Outside);
                                        }
                                    }
                                }
                                // texto seleccionado
                                if let Some(s) = dv.session.as_ref().filter(|s| s.page == k) {
                                    for (l, a, b) in s.sel_spans() {
                                        if let (Some(c0), Some(c1)) = (g.lines.get(l).and_then(|x| x.carets.get(a)), g.lines.get(l).and_then(|x| x.carets.get(b))) {
                                            let xs = [c0[0], c0[2], c1[0], c1[2]];
                                            let ys = [c0[1], c0[3], c1[1], c1[3]];
                                            let lo = |v: &[f32; 4]| v.iter().copied().fold(f32::MAX, f32::min);
                                            let hi = |v: &[f32; 4]| v.iter().copied().fold(f32::MIN, f32::max);
                                            let rr = to_screen(&[lo(&xs), lo(&ys), hi(&xs), hi(&ys)]).intersect(near);
                                            let fill = Color32::from_rgba_unmultiplied(60, 120, 255, 80);
                                            let straight = (c0[0] - c0[2]).abs() < 0.01 || (c0[1] - c0[3]).abs() < 0.01;
                                            if rr.width() > 0.0 && rr.height() > 0.0 {
                                                if straight {
                                                    ui.painter().rect_filled(rr, 0.0, fill);
                                                } else {
                                                    // texto inclinado: la selección es el cuadrilátero entre los dos cursores
                                                    let pt = |x: f32, y: f32| rect.min + vec2(x * scale, y * scale);
                                                    let pts = vec![pt(c0[0], c0[1]), pt(c0[2], c0[3]), pt(c1[2], c1[3]), pt(c1[0], c1[1])];
                                                    ui.painter().add(egui::Shape::convex_polygon(pts, fill, Stroke::NONE));
                                                }
                                            }
                                        }
                                    }
                                }
                                // párrafo que se está moviendo: su contorno sigue al ratón
                                if let Some(Drag::Block { page, block, from, to }) = dv.drag {
                                    if let (true, Some(b)) = (page == k, g.blocks.get(block)) {
                                        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                                        let rr = to_screen(&[b.rect[0] + dx, b.rect[1] + dy, b.rect[2] + dx, b.rect[3] + dy]).intersect(near);
                                        if b.tilted {
                                            let q = quad_screen(b, rect.min + vec2(dx * scale, dy * scale), scale);
                                            for i in 0..4 {
                                                ui.painter().line_segment([q[i], q[(i + 1) % 4]], Stroke::new(1.5, Color32::from_rgb(70, 130, 255)));
                                            }
                                        } else if rr.width() > 0.0 && rr.height() > 0.0 {
                                            ui.painter().rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(60, 120, 255, 36));
                                            ui.painter().rect_stroke(rr, 0.0, Stroke::new(1.5, Color32::from_rgb(70, 130, 255)), StrokeKind::Outside);
                                        }
                                        // guías a lo ancho y alto de la página para ver con qué queda alineado
                                        let full = to_screen(&[b.rect[0] + dx, b.rect[1] + dy, b.rect[2] + dx, b.rect[3] + dy]);
                                        let page_vis = rect.intersect(near);
                                        let guide = Stroke::new(1.0, Color32::from_rgb(110, 185, 255));
                                        for x in [full.min.x, full.max.x] {
                                            if x >= page_vis.min.x && x <= page_vis.max.x {
                                                ui.painter().line_segment([pos2(x, page_vis.min.y), pos2(x, page_vis.max.y)], guide);
                                            }
                                        }
                                        for y in [full.min.y, full.max.y] {
                                            if y >= page_vis.min.y && y <= page_vis.max.y {
                                                ui.painter().line_segment([pos2(page_vis.min.x, y), pos2(page_vis.max.x, y)], guide);
                                            }
                                        }
                                    }
                                }
                                // asa para girar el párrafo activo: un círculo sobre su borde superior
                                if let Some((bi, b)) = active.and_then(|bi| g.blocks.get(bi).map(|b| (bi, b))) {
                                    let q = quad_screen(b, rect.min, scale);
                                    let (top, handle, c) = rot_handle_pos(&q);
                                    let blue = Color32::from_rgb(70, 130, 255);
                                    let turning = match dv.drag {
                                        Some(Drag::Rotate { page, block, angle }) if page == k && block == bi => Some(angle),
                                        _ => None,
                                    };
                                    if near.expand(40.0).contains(handle) {
                                        match turning {
                                            None => {
                                                ui.painter().line_segment([top, handle], Stroke::new(1.0, blue));
                                                ui.painter().circle_filled(handle, 5.0, Color32::WHITE);
                                                ui.painter().circle_stroke(handle, 5.0, Stroke::new(1.5, blue));
                                            }
                                            Some(a) => {
                                                // mientras se gira: el contorno ya girado y el ángulo que tendrá el texto
                                                let (sn, cs) = a.sin_cos();
                                                let turn = |p: Pos2| {
                                                    let d = p - c;
                                                    c + vec2(d.x * cs - d.y * sn, d.x * sn + d.y * cs)
                                                };
                                                let pts = q.map(turn);
                                                for i in 0..4 {
                                                    ui.painter().line_segment([pts[i], pts[(i + 1) % 4]], Stroke::new(1.5, blue));
                                                }
                                                let h2 = turn(handle);
                                                ui.painter().line_segment([turn(top), h2], Stroke::new(1.0, blue));
                                                ui.painter().circle_filled(h2, 5.0, blue);
                                                let mut total = (quad_angle(&q) + a).to_degrees();
                                                while total > 180.0 {
                                                    total -= 360.0;
                                                }
                                                while total <= -180.0 {
                                                    total += 360.0;
                                                }
                                                let label = format!("{:.0}°", if total.abs() < 0.5 { 0.0 } else { total });
                                                let at = h2 + vec2(14.0, -12.0);
                                                let galley = ui.painter().layout_no_wrap(label, theme::semi(12.0), Color32::WHITE);
                                                let bg = Rect::from_min_size(at, galley.size()).expand2(vec2(5.0, 2.0));
                                                ui.painter().rect_filled(bg, 4.0, Color32::from_rgb(40, 60, 110));
                                                ui.painter().galley(at, galley, Color32::WHITE);
                                            }
                                        }
                                    }
                                }
                                // tiradores para estirar el cuadro del párrafo activo (y su contorno mientras se estira)
                                if let Some((bi, b)) = active.and_then(|bi| g.blocks.get(bi).map(|b| (bi, b))).filter(|(_, b)| !b.tilted) {
                                    let blue = Color32::from_rgb(70, 130, 255);
                                    let r = to_screen(&b.rect);
                                    let (dl, dr) = match dv.drag {
                                        Some(Drag::Resize { page, block, right, from, to }) if page == k && block == bi => {
                                            if right {
                                                (0.0, (to - from) * scale)
                                            } else {
                                                ((to - from) * scale, 0.0)
                                            }
                                        }
                                        _ => (0.0, 0.0),
                                    };
                                    let rr = Rect::from_min_max(pos2(r.min.x + dl, r.min.y), pos2((r.max.x + dr).max(r.min.x + dl + 4.0), r.max.y));
                                    if dl != 0.0 || dr != 0.0 {
                                        let vis = rr.intersect(near);
                                        if vis.width() > 0.0 && vis.height() > 0.0 {
                                            ui.painter().rect_filled(vis, 0.0, Color32::from_rgba_unmultiplied(60, 120, 255, 24));
                                            ui.painter().rect_stroke(vis, 0.0, Stroke::new(1.5, blue), StrokeKind::Outside);
                                        }
                                    }
                                    // cuadro seleccionado entero: su contorno marcado
                                    if dv.session.as_ref().map(|s| s.page == k && s.boxed).unwrap_or(false) {
                                        let vis = rr.intersect(near);
                                        if vis.width() > 0.0 && vis.height() > 0.0 {
                                            ui.painter().rect_filled(vis, 0.0, Color32::from_rgba_unmultiplied(60, 120, 255, 22));
                                        }
                                    }
                                    ui.painter().rect_stroke(rr.intersect(near.expand(2.0)), 0.0, Stroke::new(1.0, blue), StrokeKind::Outside);
                                    // seis tiradores: las cuatro esquinas y el centro de arriba y de abajo
                                    for c in six_handles(rr) {
                                        if near.expand(10.0).contains(c) {
                                            ui.painter().circle_filled(c, 4.5, Color32::WHITE);
                                            ui.painter().circle_stroke(c, 4.5, Stroke::new(1.5, blue));
                                        }
                                    }
                                }
                                // cursor (parpadea salvo justo después de moverlo); no con el cuadro seleccionado entero
                                if let Some(s) = dv.session.as_ref().filter(|s| s.page == k && !s.boxed) {
                                    let t = now - s.moved_at;
                                    if t < 0.5 || (t * 1.8) as i64 % 2 == 0 {
                                        let seg = match &s.virt {
                                            Some(v) => g.lines.get(v.after).map(|l| {
                                                // línea vacía: un cursor igual que el de arriba, un interlineado más abajo
                                                let c = l.carets[0];
                                                let info = dv.doc.pages[k];
                                                let nrm = (-l.dir.1, l.dir.0);
                                                let p = (l.dir.0 * v.along + nrm.0 * v.base, l.dir.1 * v.along + nrm.1 * v.base);
                                                let lo = info.to_disp((p.0 - nrm.0 * 0.24 * l.size) as f32, (p.1 - nrm.1 * 0.24 * l.size) as f32);
                                                let hi = info.to_disp((p.0 + nrm.0 * 0.80 * l.size) as f32, (p.1 + nrm.1 * 0.80 * l.size) as f32);
                                                let _ = c;
                                                [lo.0, lo.1, hi.0, hi.1]
                                            }),
                                            None => g.lines.get(s.line).and_then(|l| l.carets.get(s.pos).copied()),
                                        };
                                        if let Some(c) = seg {
                                            let a = rect.min + vec2(c[0] * scale, c[1] * scale);
                                            let b = rect.min + vec2(c[2] * scale, c[3] * scale);
                                            ui.painter().line_segment([a, b], Stroke::new(1.6, Color32::from_rgb(20, 20, 20)));
                                        }
                                    }
                                    ctx.request_repaint_after(std::time::Duration::from_millis(280));
                                }
                            }
                        }
                    }

                    // liberar enseguida las imágenes de lo que ya no se ve
                    if first_vis != usize::MAX {
                        let keep = if scale > 2.0 { 0 } else { 2 };
                        let (lo, hi) = (first_vis.saturating_sub(keep), last_vis + keep);
                        dv.page_tex.retain(|k, _| *k >= lo && *k <= hi);
                        dv.patches.retain(|k, _| *k >= first_vis && *k <= last_vis);
                    }

                    // ---------------- ratón ----------------
                    // punto de página (en puntos) bajo una posición de pantalla
                    let locate = |pos: Pos2| -> Option<(usize, (f32, f32))> {
                        shown.iter().find(|(_, r)| r.contains(pos)).map(|(k, r)| (*k, ((pos.x - r.min.x) / scale, (pos.y - r.min.y) / scale)))
                    };
                    let hover = resp.hover_pos();
                    if (hand && resp.dragged_by(egui::PointerButton::Primary)) || resp.dragged_by(egui::PointerButton::Middle) {
                        pan = resp.drag_delta();
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    } else if hand && resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::Grab);
                    }

                    // notas e imágenes: se quedan con el clic o el arrastre que les toca
                    dv.page_rects.clone_from(&shown);
                    // formas y dibujo primero; después los campos, y por último notas e imágenes
                    let taken = crate::draw::layer(&ctx, ui, &p, dv, &shape_style, &shown, scale, view, &resp, &mut cmds, hand)
                        || (!hand && !dv.edit_all && !dv.add_text && crate::forms::layer(&ctx, ui, dv, &shown, scale, view, &resp, &mut cmds, design))
                        || link_layer(&ctx, dv, &locate, &resp, &mut cmds)
                        || crate::objects::layer(&ctx, ui, &p, dv, &shown, scale, view, &resp, &mut cmds, hand);
                    if taken {
                    } else if dv.editing.is_some() {
                        // con un cuadro de edición abierto, pulsar fuera lo confirma
                        if resp.clicked() || resp.drag_started() {
                            cmds.push(Cmd::CommitEdit);
                        }
                    } else if dv.edit_all || dv.add_text {
                        // qué hay bajo un punto: (texto editable, párrafo cuyo borde se puede agarrar)
                        let probe = |dv: &DocView, k: usize, pt: (f32, f32)| -> (bool, Option<usize>) {
                            let test = |g: &crate::engine::EditGeom| {
                                let (out, inn) = (5.0 / scale, 1.0 / scale);
                                let border = g.blocks.iter().position(|b| {
                                    if b.tilted {
                                        let q = b.quad.map(|p| pos2(p[0], p[1]));
                                        return quad_edge_dist(&q, pos2(pt.0, pt.1)) < out * 0.8;
                                    }
                                    let r = b.rect;
                                    let outer = pt.0 >= r[0] - out && pt.0 <= r[2] + out && pt.1 >= r[1] - out && pt.1 <= r[3] + out;
                                    let inner = pt.0 > r[0] + inn && pt.0 < r[2] - inn && pt.1 > r[1] + inn && pt.1 < r[3] - inn;
                                    outer && !inner
                                });
                                (g.hit(pt).is_some(), border)
                            };
                            match dv.session.as_ref().filter(|s| s.page == k) {
                                Some(s) => test(&s.geom),
                                None => match dv.edit_geo.get(&k).map(|g| &**g) {
                                    Some(Ok(g)) => test(g),
                                    _ => (false, None),
                                },
                            }
                        };
                        let over = hover.and_then(locate).map(|(k, pt)| {
                            let (hit, border) = probe(dv, k, pt);
                            (k, pt, hit, border)
                        });
                        match over {
                            Some((_, _, _, Some(_))) => ctx.set_cursor_icon(egui::CursorIcon::Move),
                            Some((_, _, true, _)) => ctx.set_cursor_icon(egui::CursorIcon::Text),
                            Some(_) if dv.add_text => ctx.set_cursor_icon(egui::CursorIcon::Text),
                            _ => {}
                        }
                        let shift = ctx.input(|i| i.modifiers.shift);
                        // asa de giro del párrafo activo: (página, párrafo, asa, centro) en pantalla
                        let rot_handle = |dv: &DocView| -> Option<(usize, usize, Pos2, Pos2, f32)> {
                            let s = dv.session.as_ref()?;
                            let bi = s.geom.lines.get(s.line)?.block;
                            let b = s.geom.blocks.get(bi)?;
                            let (_, pr) = shown.iter().find(|(k, _)| *k == s.page)?;
                            let q = quad_screen(b, pr.min, scale);
                            let (_, handle, center) = rot_handle_pos(&q);
                            Some((s.page, bi, handle, center, quad_angle(&q)))
                        };
                        let near_handle = |dv: &DocView, pos: Option<Pos2>| -> bool {
                            match (rot_handle(dv), pos) {
                                (Some(h), Some(p)) => p.distance(h.2) < 9.0,
                                _ => false,
                            }
                        };
                        // tirador de esquina del párrafo activo bajo un punto: (página, párrafo, lado
                        // derecho); estira el cuadro a lo ancho
                        let size_handle = |dv: &DocView, pos: Option<Pos2>| -> Option<(usize, usize, bool)> {
                            let s = dv.session.as_ref()?;
                            let bi = s.geom.lines.get(s.line)?.block;
                            let b = s.geom.blocks.get(bi).filter(|b| !b.tilted)?;
                            let (_, pr) = shown.iter().find(|(k, _)| *k == s.page)?;
                            let p = pos?;
                            let (top, bot) = (pr.min.y + b.rect[1] * scale, pr.min.y + b.rect[3] * scale);
                            [(false, b.rect[0]), (true, b.rect[2])]
                                .into_iter()
                                .find(|(_, x)| [top, bot].iter().any(|y| p.distance(pos2(pr.min.x + x * scale, *y)) < 8.0))
                                .map(|(right, _)| (s.page, bi, right))
                        };
                        // tirador del centro de arriba o de abajo: (página, párrafo); mueve el cuadro
                        let move_handle = |dv: &DocView, pos: Option<Pos2>| -> Option<(usize, usize, (f32, f32))> {
                            let s = dv.session.as_ref()?;
                            let bi = s.geom.lines.get(s.line)?.block;
                            let b = s.geom.blocks.get(bi).filter(|b| !b.tilted)?;
                            let (_, pr) = shown.iter().find(|(k, _)| *k == s.page)?;
                            let p = pos?;
                            let cx = pr.min.x + (b.rect[0] + b.rect[2]) / 2.0 * scale;
                            [b.rect[1], b.rect[3]].into_iter().find(|y| p.distance(pos2(cx, pr.min.y + y * scale)) < 8.0).map(|_| (s.page, bi, ((p.x - pr.min.x) / scale, (p.y - pr.min.y) / scale)))
                        };
                        if near_handle(dv, hover) {
                            rotate_cursor(&ctx, hover);
                        } else if size_handle(dv, hover).is_some() {
                            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        } else if move_handle(dv, hover).is_some() {
                            ctx.set_cursor_icon(egui::CursorIcon::Move);
                        }
                        let on_handle = near_handle(dv, resp.interact_pointer_pos()) || size_handle(dv, resp.interact_pointer_pos()).is_some() || move_handle(dv, resp.interact_pointer_pos()).is_some();
                        if resp.drag_started_by(egui::PointerButton::Primary) {
                            let origin = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
                            if near_handle(dv, origin) {
                                if let Some((page, block, ..)) = rot_handle(dv) {
                                    dv.drag = Some(Drag::Rotate { page, block, angle: 0.0 });
                                }
                            } else if let (Some((page, block, right)), Some(o)) = (size_handle(dv, origin), origin) {
                                if let Some((_, pr)) = shown.iter().find(|(k, _)| *k == page) {
                                    let x = (o.x - pr.min.x) / scale;
                                    dv.drag = Some(Drag::Resize { page, block, right, from: x, to: x });
                                }
                            } else if let Some((page, block, pt)) = move_handle(dv, origin) {
                                dv.drag = Some(Drag::Block { page, block, from: pt, to: pt });
                            } else if let Some((k, pt)) = origin.and_then(locate) {
                                let (hit, border) = probe(dv, k, pt);
                                if let Some(b) = border {
                                    // agarrar el borde de un párrafo: moverlo
                                    dv.drag = Some(Drag::Block { page: k, block: b, from: pt, to: pt });
                                } else if hit {
                                    // arrastrar sobre el texto: seleccionarlo
                                    if dv.session.is_none() {
                                        if let Err(e) = dv.start_session(k, pt, now) {
                                            note = Some(e);
                                        }
                                    }
                                    if dv.session.as_ref().map(|s| s.page) == Some(k) {
                                        dv.session_click(pt, shift, now);
                                        if let Some(s) = dv.session.as_mut() {
                                            if s.anchor.is_none() {
                                                s.anchor = Some((s.line, s.pos));
                                            }
                                        }
                                        dv.drag = Some(Drag::EditSel);
                                    }
                                }
                            }
                        }
                        if resp.dragged_by(egui::PointerButton::Primary) {
                            if let (Some(drag), Some(pos)) = (dv.drag, resp.interact_pointer_pos()) {
                                match drag {
                                    Drag::Block { page, block, from, .. } => {
                                        if let Some((_, pr)) = shown.iter().find(|(k, _)| *k == page) {
                                            let pt = ((pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale);
                                            let (mut dx, mut dy) = (pt.0 - from.0, pt.1 - from.1);
                                            // se pega a los bordes de los demás párrafos cuando pasa cerca
                                            let rects: Vec<[f32; 4]> = match dv.session.as_ref().filter(|s| s.page == page) {
                                                Some(s) => s.geom.blocks.iter().map(|b| b.rect).collect(),
                                                None => match dv.edit_geo.get(&page).map(|g| &**g) {
                                                    Some(Ok(g)) => g.blocks.iter().map(|b| b.rect).collect(),
                                                    _ => Vec::new(),
                                                },
                                            };
                                            if let Some(me) = rects.get(block).copied() {
                                                let tol = 4.0 / scale;
                                                let (mut sx, mut sy): (Option<f32>, Option<f32>) = (None, None);
                                                for (oi, o) in rects.iter().enumerate() {
                                                    if oi == block {
                                                        continue;
                                                    }
                                                    for (a, b) in [(0, 0), (0, 2), (2, 0), (2, 2)] {
                                                        let d = o[b] - (me[a] + dx);
                                                        if d.abs() < tol && sx.map(|v| d.abs() < v.abs()).unwrap_or(true) {
                                                            sx = Some(d);
                                                        }
                                                    }
                                                    for (a, b) in [(1, 1), (1, 3), (3, 1), (3, 3)] {
                                                        let d = o[b] - (me[a] + dy);
                                                        if d.abs() < tol && sy.map(|v| d.abs() < v.abs()).unwrap_or(true) {
                                                            sy = Some(d);
                                                        }
                                                    }
                                                }
                                                // con Alt se mueve libremente
                                                if !ctx.input(|i| i.modifiers.alt) {
                                                    dx += sx.unwrap_or(0.0);
                                                    dy += sy.unwrap_or(0.0);
                                                }
                                            }
                                            dv.drag = Some(Drag::Block { page, block, from, to: (from.0 + dx, from.1 + dy) });
                                            ctx.set_cursor_icon(egui::CursorIcon::Move);
                                        }
                                    }
                                    Drag::Resize { page, block, right, from, .. } => {
                                        if let Some((_, pr)) = shown.iter().find(|(k, _)| *k == page) {
                                            dv.drag = Some(Drag::Resize { page, block, right, from, to: (pos.x - pr.min.x) / scale });
                                            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                        }
                                    }
                                    Drag::Rotate { page, block, .. } => {
                                        if let Some((_, _, h, c, text)) = rot_handle(dv) {
                                            // giro = ángulo del ratón respecto a donde está el asa
                                            let (d, d0) = (pos - c, h - c);
                                            let mut a = d.y.atan2(d.x) - d0.y.atan2(d0.x);
                                            let pi = std::f32::consts::PI;
                                            while a > pi {
                                                a -= 2.0 * pi;
                                            }
                                            while a < -pi {
                                                a += 2.0 * pi;
                                            }
                                            // el texto se detiene en horizontal y vertical al pasar cerca
                                            let q = std::f32::consts::FRAC_PI_2;
                                            let nearest = ((text + a) / q).round() * q;
                                            if (text + a - nearest).abs() < 4f32.to_radians() {
                                                a = nearest - text;
                                            }
                                            dv.drag = Some(Drag::Rotate { page, block, angle: a });
                                            rotate_cursor(&ctx, Some(pos));
                                        }
                                    }
                                    Drag::EditSel => {
                                        let page = dv.session.as_ref().map(|s| s.page);
                                        if let Some((_, pr)) = page.and_then(|p| shown.iter().find(|(k, _)| *k == p)) {
                                            let pt = ((pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale);
                                            dv.session_click(pt, true, now);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if resp.drag_stopped() {
                            match dv.drag.take() {
                                Some(Drag::Block { page, block, from, to }) => {
                                    let by = (to.0 - from.0, to.1 - from.1);
                                    if by.0.abs() + by.1.abs() > 0.5 {
                                        cmds.push(Cmd::MoveBlock(page, block, by));
                                    }
                                }
                                Some(Drag::Rotate { page, block, angle }) => {
                                    if angle.abs() > 0.002 {
                                        cmds.push(Cmd::RotateBlock(page, block, angle));
                                    }
                                }
                                Some(Drag::Resize { page, block, right, from, to }) => {
                                    if (to - from).abs() > 1.0 {
                                        cmds.push(Cmd::ResizeBlock(page, block, right, to - from));
                                    }
                                }
                                _ => {}
                            }
                        }
                        if resp.clicked() && !on_handle {
                            match over {
                                // clic en el borde (cursor de mover): el cuadro queda seleccionado
                                Some((k, _, _, Some(block))) => {
                                    let same = dv.session.as_ref().map(|s| s.page == k && s.geom.lines.get(s.line).map(|l| l.block) == Some(block)).unwrap_or(false);
                                    if !same {
                                        if dv.session.is_some() {
                                            // se guarda lo que se estaba editando antes de cambiar de cuadro
                                            let _ = dv.end_session();
                                            dv.after_change();
                                        }
                                        if let Err(e) = dv.start_session_at_block(k, block, now) {
                                            note = Some(e);
                                        }
                                    }
                                    if let Some(s) = dv.session.as_mut() {
                                        s.boxed = true;
                                        s.anchor = None;
                                    }
                                }
                                Some((k, pt, true, _)) => {
                                    if dv.session.as_ref().map(|s| s.page) == Some(k) {
                                        dv.session_click(pt, shift, now);
                                    } else if dv.session.is_some() {
                                        // había otra página en edición: se guarda y se abre esta
                                        dv.pending_start = Some((k, pt));
                                        cmds.push(Cmd::CommitEdit);
                                    } else if let Err(e) = dv.start_session(k, pt, now) {
                                        note = Some(e);
                                    }
                                }
                                Some((k, pt, false, _)) => {
                                    if dv.session.is_some() {
                                        cmds.push(Cmd::CommitEdit);
                                    } else if dv.add_text {
                                        // «Añadir texto»: clic en un sitio libre abre un cuadro nuevo
                                        let size = fmt.size.clamp(4.0, 144.0);
                                        dv.editing = Some(EditBox {
                                            page: k,
                                            line: None,
                                            rect: [pt.0, pt.1 - size * 0.8, pt.0 + 160.0, pt.1 + size * 0.3],
                                            old: String::new(),
                                            text: String::new(),
                                            size,
                                            focus: true,
                                            boxed: false,
                                        });
                                    } else if let Some(Err(e)) = dv.edit_geo.get(&k).map(|g| (**g).clone()) {
                                        // la página no se puede editar: se explica por qué
                                        note = Some(e);
                                    }
                                }
                                None => {
                                    if dv.session.is_some() {
                                        cmds.push(Cmd::CommitEdit);
                                    }
                                }
                            }
                        }
                        if resp.double_clicked() {
                            if let Some(s) = dv.session.as_mut() {
                                s.select_word();
                            }
                        }
                    } else if !hand {
                        // herramienta de selección: texto si se empieza sobre texto, zona si no
                        if let Some((k, pt)) = hover.and_then(locate) {
                            let chars = dv.page_chars(k);
                            if hit_char(&chars, pt, 1.5).is_some() {
                                ctx.set_cursor_icon(egui::CursorIcon::Text);
                            }
                        }
                        // sobre una zona ya seleccionada: tiradores para cambiar el tamaño, o moverla
                        let area_grab = |pos: Pos2| -> Option<Drag> {
                            let (pg, r) = dv.sel_area?;
                            let (_, pr) = shown.iter().find(|(k, _)| *k == pg)?;
                            let full = Rect::from_min_max(pr.min + vec2(r[0] * scale, r[1] * scale), pr.min + vec2(r[2] * scale, r[3] * scale));
                            if let Some(h) = handle_points(full).iter().position(|h| h.distance(pos) < 8.0) {
                                return Some(Drag::AreaResize { page: pg, handle: h as u8 });
                            }
                            if full.contains(pos) {
                                let pt = ((pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale);
                                return Some(Drag::AreaMove { page: pg, grab: (pt.0 - r[0], pt.1 - r[1]) });
                            }
                            None
                        };
                        if let Some(g) = hover.and_then(&area_grab) {
                            ctx.set_cursor_icon(match g {
                                Drag::AreaResize { handle: 0 | 3, .. } => egui::CursorIcon::ResizeNwSe,
                                Drag::AreaResize { handle: 1 | 2, .. } => egui::CursorIcon::ResizeNeSw,
                                Drag::AreaResize { handle: 4 | 5, .. } => egui::CursorIcon::ResizeVertical,
                                Drag::AreaResize { .. } => egui::CursorIcon::ResizeHorizontal,
                                _ => egui::CursorIcon::Move,
                            });
                        }
                        if resp.drag_started_by(egui::PointerButton::Primary) {
                            let origin = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
                            if let Some(g) = origin.and_then(&area_grab) {
                                dv.drag = Some(g);
                            } else if let Some((k, pt)) = origin.and_then(locate) {
                                let chars = dv.page_chars(k);
                                match hit_char(&chars, pt, 2.5) {
                                    Some(i) => {
                                        dv.drag = Some(Drag::Text { page: k, anchor: i });
                                        dv.sel_text = Some(TextSel { page: k, a: i, b: i });
                                        dv.sel_area = None;
                                    }
                                    None => {
                                        dv.drag = Some(Drag::Area { page: k, start: pt });
                                        dv.sel_text = None;
                                        dv.sel_area = None;
                                    }
                                }
                            }
                        }
                        if resp.dragged_by(egui::PointerButton::Primary) {
                            if let (Some(drag), Some(pos)) = (dv.drag, resp.interact_pointer_pos()) {
                                match drag {
                                    Drag::Text { page, anchor } => {
                                        if let Some((_, pr)) = shown.iter().find(|(k, _)| *k == page) {
                                            let pt = ((pos.x - pr.min.x) / scale, (pos.y - pr.min.y) / scale);
                                            let chars = dv.page_chars(page);
                                            if let Some(i) = nearest_char(&chars, pt) {
                                                let new = Some(TextSel { page, a: anchor, b: i });
                                                if dv.sel_text != new {
                                                    dv.sel_text = new;
                                                    // La selección ya se dibujó en este fotograma con el valor
                                                    // anterior: se pide otro enseguida para que no vaya un
                                                    // movimiento de ratón por detrás del cursor.
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    Drag::Area { page, start } => {
                                        if let Some((_, pr)) = shown.iter().find(|(k, _)| *k == page) {
                                            let info = dv.doc.pages[page];
                                            let x = ((pos.x - pr.min.x) / scale).clamp(0.0, info.w);
                                            let y = ((pos.y - pr.min.y) / scale).clamp(0.0, info.h);
                                            dv.sel_area = Some((page, [start.0.min(x), start.1.min(y), start.0.max(x), start.1.max(y)]));
                                        }
                                    }
                                    Drag::AreaMove { page, grab } => {
                                        if let (Some((_, pr)), Some((_, r))) = (shown.iter().find(|(k, _)| *k == page), dv.sel_area) {
                                            let info = dv.doc.pages[page];
                                            let (w, h) = (r[2] - r[0], r[3] - r[1]);
                                            let x = ((pos.x - pr.min.x) / scale - grab.0).clamp(0.0, (info.w - w).max(0.0));
                                            let y = ((pos.y - pr.min.y) / scale - grab.1).clamp(0.0, (info.h - h).max(0.0));
                                            dv.sel_area = Some((page, [x, y, x + w, y + h]));
                                        }
                                    }
                                    Drag::AreaResize { page, handle } => {
                                        if let (Some((_, pr)), Some((_, mut r))) = (shown.iter().find(|(k, _)| *k == page), dv.sel_area) {
                                            let info = dv.doc.pages[page];
                                            let x = ((pos.x - pr.min.x) / scale).clamp(0.0, info.w);
                                            let y = ((pos.y - pr.min.y) / scale).clamp(0.0, info.h);
                                            // qué lados mueve cada tirador
                                            let (left, right, top, bottom) = match handle {
                                                0 => (true, false, true, false),
                                                1 => (false, true, true, false),
                                                2 => (true, false, false, true),
                                                3 => (false, true, false, true),
                                                4 => (false, false, true, false),
                                                5 => (false, false, false, true),
                                                6 => (true, false, false, false),
                                                _ => (false, true, false, false),
                                            };
                                            if left {
                                                r[0] = x.min(r[2] - 3.0);
                                            }
                                            if right {
                                                r[2] = x.max(r[0] + 3.0);
                                            }
                                            if top {
                                                r[1] = y.min(r[3] - 3.0);
                                            }
                                            if bottom {
                                                r[3] = y.max(r[1] + 3.0);
                                            }
                                            dv.sel_area = Some((page, r));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if resp.drag_stopped() {
                            if let Some(drag) = dv.drag.take() {
                                match drag {
                                    Drag::Text { .. } => {
                                        // con el rotulador activo se marca al soltar
                                        if let (Some(kind), true) = (dv.mark_tool, dv.sel_text.is_some()) {
                                            cmds.push(Cmd::Markup(kind));
                                        }
                                    }
                                    Drag::Area { .. } => {
                                        if dv.sel_area.map(|(_, r)| (r[2] - r[0]) < 3.0 || (r[3] - r[1]) < 3.0).unwrap_or(true) {
                                            dv.sel_area = None;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if resp.clicked() {
                            dv.sel_text = None;
                            dv.sel_area = None;
                            // un clic sobre una marca (resaltado, subrayado…) la selecciona
                            match resp.interact_pointer_pos().and_then(locate) {
                                Some((k, pt)) => {
                                    if dv.doc.show_annots {
                                        dv.select_mark_at(k, pt);
                                    }
                                }
                                None => dv.sel_mark = None,
                            }
                        }
                        if let Some(m) = &dv.sel_mark {
                            if let Some((_, pr)) = shown.iter().find(|(k, _)| *k == m.page) {
                                for q in &m.quads {
                                    let r = Rect::from_min_max(pr.min + vec2(q[0], q[1]) * scale, pr.min + vec2(q[2], q[3]) * scale);
                                    ui.painter().rect_stroke(r.expand(1.5), 2.0, Stroke::new(1.5, p.accent), StrokeKind::Outside);
                                }
                            }
                        }
                    }
                    if resp.secondary_clicked() {
                        // dónde se abrió el menú (para «Añadir nota»)
                        dv.ctx_point = resp.interact_pointer_pos().and_then(locate);
                        // la página bajo el cursor pasa a ser la actual para las órdenes del menú
                        if let Some((k, _)) = resp.interact_pointer_pos().and_then(locate) {
                            if dv.sel.len() <= 1 {
                                dv.select_only(k);
                            }
                        }
                    }
                    if dv.editing.is_none() {
                        resp.context_menu(|ui| page_context_menu(ui, &p, &mut cmds, dv));
                    }

                    // barras de desplazamiento
                    for d in 0..2 {
                        if max_scroll[d] <= 0.5 {
                            continue;
                        }
                        let len = view.size()[d];
                        let content = if d == 0 { content_w } else { total_h };
                        let thumb = (len * len / content).clamp(36.0, len);
                        let travel = (len - thumb).max(1.0);
                        let at = scroll[d] / max_scroll[d] * travel;
                        let r = if d == 1 {
                            Rect::from_min_size(pos2(view.max.x - 10.0, view.min.y + at), vec2(8.0, thumb))
                        } else {
                            Rect::from_min_size(pos2(view.min.x + at, view.max.y - 10.0), vec2(thumb, 8.0))
                        };
                        let bar = ui.interact(r.expand(3.0), ui.scope_id().with(("scrollbar", dv.id, d)), Sense::drag());
                        if bar.dragged() {
                            let mut s = scroll;
                            s[d] = (scroll[d] + bar.drag_delta()[d] * max_scroll[d] / travel).clamp(0.0, max_scroll[d]);
                            dv.pending_scroll = Some(s);
                        }
                        let alpha = if bar.dragged() { 0.75 } else if bar.hovered() { 0.6 } else { 0.38 };
                        ui.painter().rect_filled(r, 4.0, p.muted.gamma_multiply(alpha));
                    }
                }

                dv.view_size = avail;
                dv.scroll = scroll;
                // punto del documento que queda en el centro de la vista (lo usan las pruebas de zoom)
                {
                    let c = dv.scroll + dv.view_size / 2.0;
                    let k = tops.iter().rposition(|t| *t <= c.y).unwrap_or(0);
                    let (pw, ph) = (dv.doc.pages[k].w * scale, dv.doc.pages[k].h * scale);
                    dv.center_probe = (k, (c.x - (content_w - pw) / 2.0) / pw, (c.y - tops[k]) / ph);
                }
                if pan != Vec2::ZERO {
                    dv.pending_scroll = Some((dv.scroll - pan).max(Vec2::ZERO));
                }
                dv.visible = visible;

                // página actual: la que más se ve (o a la que se acaba de ir)
                if let Some(pg) = just_went {
                    dv.lock_page = Some(pg);
                    dv.lock_y = dv.scroll.y;
                } else if (dv.scroll.y - dv.lock_y).abs() > 1.0 {
                    dv.lock_page = None;
                }
                let cur = dv.lock_page.filter(|&l| l < n).or(best.map(|b| b.0));
                if let Some(c) = cur {
                    if c != dv.current {
                        dv.current = c;
                        dv.thumbs_follow = true;
                        if dv.sel.len() <= 1 && dv.drag_from.is_none() {
                            dv.select_only(c);
                        }
                    }
                }

                // ---------------- barra flotante de la selección ----------------
                let page_rect = |k: usize| shown.iter().find(|(pk, _)| *pk == k).map(|(_, r)| *r);
                if dv.drag.is_none() && dv.editing.is_none() {
                    let bar: Option<(Pos2, bool)> = if let (Some(sel), Some(first)) = (dv.sel_text, sel_rects.first()) {
                        page_rect(sel.page).map(|pr| (pr.min + vec2(first[0] * scale, first[1] * scale - 46.0), true))
                    } else if let Some((pg, r)) = dv.sel_area {
                        page_rect(pg).map(|pr| (pr.min + vec2(r[0] * scale, r[3] * scale + 8.0), false))
                    } else {
                        None
                    };
                    if let Some((pos, is_text)) = bar {
                        let pos = pos2(pos.x.clamp(view.min.x + 6.0, (view.max.x - 300.0).max(view.min.x + 6.0)), pos.y.clamp(view.min.y + 6.0, view.max.y - 50.0));
                        egui::Area::new(egui::Id::unique("selection_bar")).order(egui::Order::Foreground).fixed_pos(pos).show(&ctx, |ui| {
                            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    let mut btn = |ui: &mut egui::Ui, icon: &str, tip: &str, cmd: Cmd| {
                                        if w::icon_btn(ui, &p, icon, 32.0, 18.0, false, true).on_hover_text(tip).clicked() {
                                            cmds.push(cmd);
                                        }
                                    };
                                    if is_text {
                                        btn(ui, ic::HIGHLIGHTER, tr("Resaltar", "Highlight"), Cmd::Markup(Markup::Highlight));
                                        btn(ui, ic::TEXT_UNDERLINE, tr("Subrayar", "Underline"), Cmd::Markup(Markup::Underline));
                                        btn(ui, ic::TEXT_STRIKETHROUGH, tr("Tachar", "Strikethrough"), Cmd::Markup(Markup::Strikeout));
                                        btn(ui, ic::WAVE_SINE, tr("Subrayado ondulado", "Squiggly"), Cmd::Markup(Markup::Squiggly));
                                        w::vsep(ui, &p, 18.0);
                                        btn(ui, ic::COPY, tr("Copiar texto (Ctrl+C)", "Copy text (Ctrl+C)"), Cmd::CopyText);
                                        btn(ui, ic::PENCIL_SIMPLE_LINE, tr("Editar (Ctrl+E)", "Edit (Ctrl+E)"), Cmd::ToggleEditAll);
                                        btn(ui, ic::NOTE, tr("Añadir nota", "Add note"), Cmd::NoteOnSelection);
                                    } else {
                                        btn(ui, ic::ERASER, tr("Borrador de contenido", "Content Eraser"), Cmd::EraseArea);
                                        btn(ui, ic::IMAGE, tr("Guardar como imagen", "Save as image"), Cmd::SaveAreaImage);
                                        btn(ui, ic::SCAN, tr("OCR de la zona", "OCR area"), Cmd::Tool(ToolCmd::OcrArea));
                                        btn(ui, ic::CROP, tr("Recortar la página a la zona", "Crop page to area"), Cmd::Crop);
                                    }
                                });
                            });
                        });
                    }
                }

                // ---------------- minimenú de la marca seleccionada ----------------
                if let (Some(m), true) = (dv.sel_mark.clone(), dv.drag.is_none() && dv.sel_text.is_none() && dv.sel_area.is_none()) {
                    if let (Some(pr), Some(q)) = (page_rect(m.page), m.quads.first()) {
                        let pos = pr.min + vec2(q[0] * scale, q[1] * scale - 46.0);
                        let pos = pos2(pos.x.clamp(view.min.x + 6.0, (view.max.x - 330.0).max(view.min.x + 6.0)), pos.y.clamp(view.min.y + 6.0, view.max.y - 50.0));
                        egui::Area::new(egui::Id::unique("mark_bar")).order(egui::Order::Foreground).fixed_pos(pos).show(&ctx, |ui| {
                            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    // colores rápidos
                                    for c in crate::side::MARK_COLORS {
                                        let (r, resp) = ui.allocate_exact_size(vec2(26.0, 32.0), Sense::click());
                                        if resp.hovered() {
                                            ui.painter().rect_filled(r.shrink2(vec2(1.0, 4.0)), 6.0, p.hover);
                                        }
                                        let dot = Rect::from_center_size(r.center(), vec2(16.0, 16.0));
                                        ui.painter().rect_filled(dot, 4.0, c);
                                        if m.color == c {
                                            ui.painter().rect_stroke(dot.expand(2.5), 6.0, Stroke::new(1.5, p.accent), StrokeKind::Outside);
                                        }
                                        if resp.clicked() && m.color != c {
                                            cmds.push(Cmd::MarkEdit(c, m.opacity));
                                        }
                                    }
                                    w::vsep(ui, &p, 18.0);
                                    let mut btn = |ui: &mut egui::Ui, icon: &str, tip: &str, cmd: Cmd| {
                                        if w::icon_btn(ui, &p, icon, 32.0, 18.0, false, true).on_hover_text(tip).clicked() {
                                            cmds.push(cmd);
                                        }
                                    };
                                    let note_tip = if m.note.is_empty() { tr("Añadir comentario", "Add comment") } else { tr("Editar comentario", "Edit comment") };
                                    btn(ui, ic::CHAT_TEXT, note_tip, Cmd::MarkNoteFocus(true));
                                    btn(ui, ic::COPY, tr("Copiar el texto marcado", "Copy marked text"), Cmd::MarkCopy);
                                    btn(ui, ic::TRASH, tr("Eliminar la marca (Supr)", "Delete mark (Del)"), Cmd::MarkDelete);
                                });
                            });
                        });
                    }
                }

                // ---------------- cuadro de edición ----------------
                let mut done: Option<bool> = None;
                if let Some(eb) = dv.editing.as_mut() {
                    if let Some(pr) = page_rect(eb.page) {
                        // el texto se ve del tamaño que tendrá en la página
                        let font = (eb.size * scale).clamp(6.0, 200.0);
                        let widest = eb.text.split('\n').map(|l| ui.painter().layout_no_wrap(format!("{l} "), theme::reg(font), Color32::BLACK).size().x).fold(0.0f32, f32::max);
                        let rows = eb.text.split('\n').count().max(1);
                        // alto de cada renglón tal como lo pone el cuadro de texto (dos renglones menos uno)
                        let one = ui.painter().layout_no_wrap("Ág".into(), theme::reg(font), Color32::BLACK).size().y;
                        let two = ui.painter().layout_no_wrap("Ág\nÁg".into(), theme::reg(font), Color32::BLACK).size().y;
                        let row_h = (two - one).max(one);
                        let size = vec2((widest + font * 0.6).max(font * 2.5), rows as f32 * row_h);
                        let pad = 5.0;
                        let outer = Rect::from_min_size(pr.min + vec2(eb.rect[0] * scale, eb.rect[1] * scale), size).expand(pad);
                        let blue = Color32::from_rgb(70, 130, 255);
                        egui::Area::new(egui::Id::unique("edit_box")).order(egui::Order::Foreground).fixed_pos(outer.min).show(&ctx, |ui| {
                            // el texto va en negro sobre el papel en cualquier tema
                            ui.visuals_mut().override_text_color = Some(Color32::BLACK);
                            ui.visuals_mut().selection.bg_fill = Color32::from_rgb(0xb9, 0xd3, 0xff);
                            ui.visuals_mut().text_cursor.stroke = Stroke::new(1.5, Color32::BLACK);
                            let (area, _) = ui.allocate_exact_size(outer.size(), Sense::hover());
                            // fondo de papel: lo de debajo no se mezcla con lo que se escribe
                            ui.painter().rect_filled(area.shrink(2.0), 0.0, Color32::WHITE);
                            if eb.boxed {
                                ui.painter().rect_filled(area.shrink(2.0), 0.0, Color32::from_rgba_unmultiplied(60, 120, 255, 22));
                            }
                            // Intro pasa a otra línea; se termina haciendo clic fuera
                            let r = ui.put(
                                area.shrink(pad),
                                egui::TextEdit::multiline(&mut eb.text)
                                    .font(theme::reg(font))
                                    .desired_width(area.width() - 2.0 * pad)
                                    .desired_rows(rows)
                                    .text_color(Color32::BLACK)
                                    .frame(egui::Frame::NONE)
                                    .margin(egui::Margin::ZERO),
                            );
                            // borde: agarrarlo mueve el cuadro; un clic lo selecciona entero
                            let t = 6.0;
                            let strips = [
                                Rect::from_min_max(area.min, pos2(area.max.x, area.min.y + t)),
                                Rect::from_min_max(pos2(area.min.x, area.max.y - t), area.max),
                                Rect::from_min_max(area.min, pos2(area.min.x + t, area.max.y)),
                                Rect::from_min_max(pos2(area.max.x - t, area.min.y), area.max),
                            ];
                            let mut on_border = false;
                            for (i, sr) in strips.iter().enumerate() {
                                let br = ui.interact(*sr, ui.scope_id().with(("edit_box_border", i)), Sense::click_and_drag());
                                if br.hovered() || br.dragged() || br.is_pointer_button_down_on() {
                                    on_border = true;
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
                                }
                                if br.dragged() {
                                    let d = br.drag_delta() / scale;
                                    eb.rect = [eb.rect[0] + d.x, eb.rect[1] + d.y, eb.rect[2] + d.x, eb.rect[3] + d.y];
                                }
                                if br.clicked() {
                                    eb.boxed = true;
                                }
                            }
                            let frame = area.shrink(2.0);
                            ui.painter().rect_stroke(frame, 0.0, Stroke::new(1.0, blue), StrokeKind::Inside);
                            for c in six_handles(frame) {
                                ui.painter().circle_filled(c, 4.5, Color32::WHITE);
                                ui.painter().circle_stroke(c, 4.5, Stroke::new(1.5, blue));
                            }
                            if r.clicked() || r.gained_focus() {
                                eb.boxed = false;
                            }
                            if std::mem::take(&mut eb.focus) {
                                r.request_focus();
                            }
                            if eb.boxed {
                                // seleccionado entero: Suprimir lo quita, Esc lo deja escrito
                                if ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
                                    done = Some(false);
                                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    done = Some(true);
                                }
                            } else if r.lost_focus() && !on_border {
                                done = Some(!ui.input(|i| i.key_pressed(egui::Key::Escape)) || !eb.text.trim().is_empty());
                            }
                        });
                    }
                }
                match done {
                    Some(true) => cmds.push(Cmd::CommitEdit),
                    Some(false) => cmds.push(Cmd::CancelEdit),
                    None => {}
                }
            });
        self.cmds.extend(cmds);
        if let Some(e) = note {
            let ctx = ui.ctx().clone();
            self.fail(&ctx, crate::app::edit_error(&e));
        } else if let Some(f) = substituted {
            let ctx = ui.ctx().clone();
            self.say(
                &ctx,
                format!(
                    "{} {f}.",
                    tr("La fuente original no tiene ese carácter; se escribió con", "The original font lacks that character; it was written with")
                ),
            );
        }
    }
}

/// Los seis tiradores de un cuadro de texto: las cuatro esquinas y el centro de arriba y de abajo.
fn six_handles(r: Rect) -> [Pos2; 6] {
    [r.left_top(), r.center_top(), r.right_top(), r.left_bottom(), r.center_bottom(), r.right_bottom()]
}

/// Esquinas del contorno de un párrafo en pantalla (sigue la inclinación del texto).
fn quad_screen(b: &crate::engine::BlockGeom, origin: Pos2, scale: f32) -> [Pos2; 4] {
    b.quad.map(|p| origin + vec2(p[0] * scale, p[1] * scale))
}

/// Centro del lado superior del contorno, posición del asa de giro y centro del párrafo.
fn rot_handle_pos(q: &[Pos2; 4]) -> (Pos2, Pos2, Pos2) {
    let c = pos2((q[0].x + q[1].x + q[2].x + q[3].x) / 4.0, (q[0].y + q[1].y + q[2].y + q[3].y) / 4.0);
    let top = pos2((q[0].x + q[1].x) / 2.0, (q[0].y + q[1].y) / 2.0);
    let out = top - c;
    let len = out.length().max(0.001);
    (top, top + out / len * ROT_HANDLE, c)
}

/// Ángulo en pantalla del lado superior del contorno (0 = texto horizontal).
fn quad_angle(q: &[Pos2; 4]) -> f32 {
    let d = q[1] - q[0];
    d.y.atan2(d.x)
}

/// Distancia de un punto al borde del contorno.
fn quad_edge_dist(q: &[Pos2; 4], p: Pos2) -> f32 {
    (0..4)
        .map(|i| {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_sq().max(0.0001)).clamp(0.0, 1.0);
            (a + ab * t).distance(p)
        })
        .fold(f32::MAX, f32::min)
}

/// Cursor de giro: una flecha circular dibujada en el puntero (Windows no trae uno).
pub fn rotate_cursor(ctx: &egui::Context, at: Option<Pos2>) {
    let Some(at) = at else { return };
    ctx.set_cursor_icon(egui::CursorIcon::None);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("rotate_cursor")));
    // borde blanco alrededor para que se vea sobre cualquier fondo
    for d in [vec2(-1.2, 0.0), vec2(1.2, 0.0), vec2(0.0, -1.2), vec2(0.0, 1.2), vec2(-0.9, -0.9), vec2(0.9, 0.9), vec2(-0.9, 0.9), vec2(0.9, -0.9)] {
        painter.text(at + d, egui::Align2::CENTER_CENTER, ic::ARROW_CLOCKWISE, theme::icon(21.0), Color32::WHITE);
    }
    painter.text(at, egui::Align2::CENTER_CENTER, ic::ARROW_CLOCKWISE, theme::icon(21.0), Color32::from_rgb(25, 25, 30));
}

/// Enlaces del documento: la mano al pasar por encima, y se siguen con un clic. Devuelve si se
/// quedó con el clic.
fn link_layer(ctx: &egui::Context, dv: &mut DocView, locate: &dyn Fn(Pos2) -> Option<(usize, (f32, f32))>, resp: &egui::Response, cmds: &mut Vec<Cmd>) -> bool {
    if dv.edit_all || dv.add_text || dv.mark_tool.is_some() || dv.note_tool {
        return false;
    }
    if resp.secondary_clicked() {
        dv.ctx_link = resp.interact_pointer_pos().and_then(locate).and_then(|(k, pt)| dv.link_at(k, pt).map(|l| (k, l)));
    }
    let Some((k, pt)) = resp.hover_pos().and_then(locate) else { return false };
    let Some(l) = dv.link_at(k, pt) else { return false };
    if dv.drag.is_none() && !egui::Popup::is_any_open(ctx) {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        let tip = match &l.target {
            crate::doctools::Target::Url(u) => u.clone(),
            crate::doctools::Target::Page(p) => format!("{} {}", tr("Ir a la página", "Go to page"), p + 1),
            crate::doctools::Target::Other => tr("Enlace", "Link").into(),
        };
        egui::Area::new(egui::Id::unique("link_tip")).order(egui::Order::Tooltip).fixed_pos(resp.hover_pos().unwrap_or_default() + vec2(14.0, 18.0)).interactable(false).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(360.0);
                ui.label(egui::RichText::new(tip).font(theme::reg(12.0)));
            });
        });
    }
    // el doble clic selecciona la palabra: solo cuenta el clic simple
    if resp.clicked() && !resp.double_clicked() {
        cmds.push(Cmd::Tool(ToolCmd::LinkOpen(l.target)));
        return true;
    }
    false
}
