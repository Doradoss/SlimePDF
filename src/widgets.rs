//! Componentes propios de la interfaz, dibujados a mano para controlar el diseño.

use crate::theme::{self, Palette};
use egui::{pos2, vec2, Align2, Color32, CursorIcon, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

/// Dibuja una textura en `rect`. Si va a tamaño real (un texel por píxel) recorta la última
/// fila y columna: así el rasterizador por CPU usa su ruta rápida de copia directa en vez del
/// muestreo bilineal, que es varias veces más lento.
pub fn image_fast(painter: &egui::Painter, tex: &egui::TextureHandle, rect: Rect, ppp: f32) {
    let [tw, th] = tex.size();
    let (tw, th) = (tw as f32, th as f32);
    let exact = (rect.width() * ppp - tw).abs() < 1.5 && (rect.height() * ppp - th).abs() < 1.5 && tw > 2.0 && th > 2.0;
    let (r, uv) = if exact {
        (
            Rect::from_min_size(rect.min, vec2((tw - 1.0) / ppp, (th - 1.0) / ppp)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2((tw - 1.0) / tw, (th - 1.0) / th)),
        )
    } else {
        (rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))
    };
    // El rasterizador solo reconoce un rectángulo si la malla tiene más de dos triángulos,
    // así que se añade un tercero sin área (no se dibuja).
    let mut mesh = egui::Mesh::with_texture(tex.id());
    mesh.add_rect_with_uv(r, uv, Color32::WHITE);
    mesh.indices.extend_from_slice(&[0, 0, 0]);
    painter.add(egui::Shape::mesh(mesh));
}

thread_local! {
    /// Rótulo y sitio de cada botón del último fotograma, para que los guiones de prueba pulsen
    /// los botones de verdad. `None` fuera de las pruebas.
    pub static SEEN: std::cell::RefCell<Option<Vec<(String, Rect)>>> = const { std::cell::RefCell::new(None) };
}

pub fn seen(label: &str, rect: Rect) {
    SEEN.with_borrow_mut(|s| {
        if let Some(v) = s {
            v.push((label.to_string(), rect));
        }
    });
}

pub fn text_width(ui: &Ui, text: &str, font: egui::FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x
}

/// Recorta un texto con «…» para que quepa en `max_w`.
pub fn elide(ui: &Ui, text: &str, font: egui::FontId, max_w: f32) -> String {
    if text_width(ui, text, font.clone()) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let s: String = chars[..mid].iter().collect::<String>() + "…";
        if text_width(ui, &s, font.clone()) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

/// Botón cuadrado solo con icono.
pub fn icon_btn(ui: &mut Ui, p: &Palette, icon: &str, side: f32, isz: f32, selected: bool, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), if enabled { Sense::click() } else { Sense::hover() });
    if ui.is_rect_visible(rect) {
        let bg = if selected {
            p.accent_soft
        } else if !enabled {
            Color32::TRANSPARENT
        } else if resp.is_pointer_button_down_on() {
            p.press
        } else if resp.hovered() {
            p.hover
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 7.0, bg);
        let col = if !enabled {
            p.muted.gamma_multiply(0.45)
        } else if selected {
            p.accent
        } else {
            p.icon
        };
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, theme::icon(isz), col);
    }
    resp
}

pub fn tool_btn_width(ui: &Ui, label: &str, caret: bool) -> f32 {
    10.0 + 19.0 + 7.0 + text_width(ui, label, theme::reg(13.5)) + if caret { 15.0 } else { 0.0 } + 10.0
}

/// Botón de la barra de herramientas: icono + texto (+ flecha de menú).
pub fn tool_btn(ui: &mut Ui, p: &Palette, icon: &str, label: &str, caret: bool, selected: bool) -> Response {
    let w = tool_btn_width(ui, label, caret);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    seen(label, rect);
    if ui.is_rect_visible(rect) {
        let bg = if selected {
            p.accent_soft
        } else if resp.is_pointer_button_down_on() {
            p.press
        } else if resp.hovered() {
            p.hover
        } else {
            Color32::TRANSPARENT
        };
        let painter = ui.painter();
        painter.rect_filled(rect, 8.0, bg);
        let col = if selected { p.accent } else { p.text };
        let icol = if selected { p.accent } else { p.icon };
        let mut x = rect.min.x + 10.0;
        painter.text(pos2(x + 9.5, rect.center().y), Align2::CENTER_CENTER, icon, theme::icon(19.0), icol);
        x += 19.0 + 7.0;
        let r = painter.text(pos2(x, rect.center().y - 0.5), Align2::LEFT_CENTER, label, theme::reg(13.5), col);
        if caret {
            painter.text(
                pos2(r.max.x + 9.0, rect.center().y + 0.5),
                Align2::CENTER_CENTER,
                crate::icons::CARET_DOWN,
                theme::icon(10.0),
                p.muted,
            );
        }
    }
    resp
}

/// Botón partido: la parte principal ejecuta la acción y la flecha abre un menú.
/// Devuelve (respuesta del botón, respuesta de la flecha).
pub fn split_btn(ui: &mut Ui, p: &Palette, icon: &str, label: &str, selected: bool) -> (Response, Response) {
    let main_w = tool_btn_width(ui, label, false) - 4.0;
    let (rect, _) = ui.allocate_exact_size(vec2(main_w + 20.0, 34.0), Sense::hover());
    let main_rect = Rect::from_min_size(rect.min, vec2(main_w, 34.0));
    let caret_rect = Rect::from_min_max(pos2(rect.min.x + main_w, rect.min.y), rect.max);
    seen(label, main_rect);
    seen(&format!("{label} ▾"), caret_rect);
    let main = ui.interact(main_rect, ui.scope_id().with(("split_main", label)), Sense::click());
    let caret = ui.interact(caret_rect, ui.scope_id().with(("split_caret", label)), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 8.0, p.accent_soft);
        }
        if main.hovered() {
            painter.rect_filled(main_rect, 8.0, if main.is_pointer_button_down_on() { p.press } else { p.hover });
        }
        if caret.hovered() {
            painter.rect_filled(caret_rect, 8.0, p.hover);
        }
        let col = if selected { p.accent } else { p.text };
        let icol = if selected { p.accent } else { p.icon };
        painter.text(pos2(rect.min.x + 19.5, rect.center().y), Align2::CENTER_CENTER, icon, theme::icon(19.0), icol);
        painter.text(pos2(rect.min.x + 36.0, rect.center().y - 0.5), Align2::LEFT_CENTER, label, theme::reg(13.5), col);
        painter.text(caret_rect.center() + vec2(0.0, 0.5), Align2::CENTER_CENTER, crate::icons::CARET_DOWN, theme::icon(10.0), p.muted);
    }
    (main, caret)
}

pub fn ribbon_tab_width(ui: &Ui, label: &str) -> f32 {
    text_width(ui, label, theme::semi(14.5)) + 24.0
}

/// Pestaña de la cinta (Inicio, Editar, …) con subrayado cuando está activa.
pub fn ribbon_tab(ui: &mut Ui, p: &Palette, label: &str, selected: bool) -> Response {
    let w = ribbon_tab_width(ui, label);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    seen(label, rect);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if resp.hovered() && !selected {
            painter.rect_filled(rect.shrink2(vec2(2.0, 4.0)), 7.0, p.hover);
        }
        let (font, col) = if selected {
            (theme::semi(14.5), p.accent)
        } else {
            (theme::reg(14.5), p.text)
        };
        let r = painter.text(rect.center() - vec2(0.0, 1.0), Align2::CENTER_CENTER, label, font, col);
        if selected {
            let y = rect.max.y - 3.5;
            painter.line_segment(
                [pos2(r.min.x, y), pos2(r.max.x, y)],
                Stroke::new(2.5, p.accent),
            );
        }
    }
    resp
}

/// Separador vertical fino para barras.
pub fn vsep(ui: &mut Ui, p: &Palette, h: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, h), Sense::hover());
    ui.painter().line_segment(
        [pos2(rect.center().x, rect.min.y), pos2(rect.center().x, rect.max.y)],
        Stroke::new(1.0, p.border),
    );
}

/// Botón grande (relleno de marca o con borde) para la barra lateral de inicio.
pub fn big_btn(ui: &mut Ui, p: &Palette, icon: &str, label: &str, primary: bool, caret: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let (bg, fg) = if primary {
            (if resp.hovered() { p.accent_fill_hover } else { p.accent_fill }, p.on_accent)
        } else {
            (if resp.hovered() { p.hover } else { p.card }, p.text)
        };
        painter.rect_filled(rect, 10.0, bg);
        if !primary {
            painter.rect_stroke(rect, 10.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
        }
        let tw = text_width(ui, label, theme::semi(14.5));
        let total = 18.0 + 8.0 + tw + if caret { 16.0 } else { 0.0 };
        let mut x = rect.center().x - total / 2.0;
        painter.text(pos2(x + 9.0, rect.center().y), Align2::CENTER_CENTER, icon, theme::icon(18.0), fg);
        x += 26.0;
        painter.text(pos2(x, rect.center().y - 0.5), Align2::LEFT_CENTER, label, theme::semi(14.5), fg);
        if caret {
            painter.text(
                pos2(x + tw + 11.0, rect.center().y + 0.5),
                Align2::CENTER_CENTER,
                crate::icons::CARET_DOWN,
                theme::icon(11.0),
                fg,
            );
        }
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Entrada de navegación de la barra lateral de inicio.
pub fn nav_item(ui: &mut Ui, p: &Palette, icon: &str, label: &str, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if selected {
            p.accent_soft
        } else if resp.hovered() {
            p.hover
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(rect, 9.0, bg);
        let col = if selected { p.accent } else { p.text };
        let font = if selected { theme::icon_fill(18.0) } else { theme::icon(18.0) };
        painter.text(pos2(rect.min.x + 21.0, rect.center().y), Align2::CENTER_CENTER, icon, font, if selected { p.accent } else { p.icon });
        painter.text(
            pos2(rect.min.x + 40.0, rect.center().y - 0.5),
            Align2::LEFT_CENTER,
            label,
            if selected { theme::semi(14.0) } else { theme::reg(14.0) },
            col,
        );
    }
    resp
}

/// Tarjeta de herramienta rápida: icono con color, título y descripción.
pub fn tool_card(ui: &mut Ui, p: &Palette, size: Vec2, icon: &str, tint: Color32, title: &str, desc: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let painter = ui.painter();
        if hovered {
            painter.rect_filled(rect.translate(vec2(0.0, 3.0)), 14.0, p.shadow.gamma_multiply(0.35));
        }
        painter.rect_filled(rect, 14.0, p.card);
        painter.rect_stroke(
            rect,
            14.0,
            Stroke::new(1.0, if hovered { tint.gamma_multiply(0.8) } else { p.border }),
            StrokeKind::Inside,
        );
        let tile = Rect::from_min_size(rect.min + vec2(16.0, 16.0), Vec2::splat(40.0));
        painter.rect_filled(tile, 11.0, tint.gamma_multiply(if p.dark { 0.22 } else { 0.14 }));
        painter.text(tile.center(), Align2::CENTER_CENTER, icon, theme::icon(22.0), tint);
        painter.text(
            pos2(tile.max.x + 12.0, tile.center().y - 1.0),
            Align2::LEFT_CENTER,
            title,
            theme::semi(15.0),
            p.text,
        );
        let galley = painter.layout(desc.to_string(), theme::reg(12.5), p.muted, rect.width() - 32.0);
        painter.galley(pos2(rect.min.x + 16.0, tile.max.y + 10.0), galley, p.muted);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Elemento de menú con icono, texto y atajo opcional. Devuelve true al pulsarlo.
pub fn menu_item(ui: &mut Ui, p: &Palette, icon: &str, label: &str, shortcut: &str, enabled: bool) -> bool {
    let lw = text_width(ui, label, theme::reg(13.5));
    let sw = if shortcut.is_empty() { 0.0 } else { text_width(ui, shortcut, theme::reg(12.0)) + 28.0 };
    ui.spacing_mut().item_spacing.y = 1.0;
    let w = (38.0 + lw + sw + 14.0).max(ui.min_rect().width()).max(200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled {
        seen(label, rect);
    }
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if enabled && resp.hovered() {
            painter.rect_filled(rect, 6.0, p.hover);
        }
        let (tc, ic) = if enabled { (p.text, p.icon) } else { (p.muted.gamma_multiply(0.6), p.muted.gamma_multiply(0.6)) };
        painter.text(pos2(rect.min.x + 18.0, rect.center().y), Align2::CENTER_CENTER, icon, theme::icon(16.5), ic);
        painter.text(pos2(rect.min.x + 38.0, rect.center().y - 0.5), Align2::LEFT_CENTER, label, theme::reg(13.5), tc);
        if !shortcut.is_empty() {
            painter.text(pos2(rect.max.x - 10.0, rect.center().y), Align2::RIGHT_CENTER, shortcut, theme::reg(12.0), p.muted);
        }
    }
    enabled && resp.clicked()
}

/// Elemento de menú que abre un submenú al pasar el ratón por encima.
pub fn submenu_item(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, content: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing.y = 1.0;
    let lw = text_width(ui, label, theme::reg(13.5));
    let w = (38.0 + lw + 40.0).max(ui.min_rect().width()).max(200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled {
        seen(label, rect);
    }
    let open = egui::Popup::is_id_open(ui.ctx(), egui::containers::menu::SubMenu::id_from_widget_id(resp.id));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if enabled && (resp.hovered() || open) {
            painter.rect_filled(rect, 6.0, p.hover);
        }
        let (tc, ic) = if enabled { (p.text, p.icon) } else { (p.muted.gamma_multiply(0.6), p.muted.gamma_multiply(0.6)) };
        painter.text(pos2(rect.min.x + 18.0, rect.center().y), Align2::CENTER_CENTER, icon, theme::icon(16.5), ic);
        painter.text(pos2(rect.min.x + 38.0, rect.center().y - 0.5), Align2::LEFT_CENTER, label, theme::reg(13.5), tc);
        painter.text(
            pos2(rect.max.x - 14.0, rect.center().y),
            Align2::CENTER_CENTER,
            crate::icons::CARET_RIGHT,
            theme::icon(11.0),
            p.muted,
        );
    }
    if enabled {
        egui::containers::menu::SubMenu::new().show(ui, &resp, |ui| {
            ui.set_min_width(210.0);
            content(ui);
        });
    }
}

pub fn menu_sep(ui: &mut Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.min_rect().width().max(200.0), 9.0), Sense::hover());
    ui.painter().line_segment(
        [pos2(rect.min.x + 6.0, rect.center().y), pos2(rect.max.x - 6.0, rect.center().y)],
        Stroke::new(1.0, p.border),
    );
}

/// Botón de texto para diálogos.
pub fn dialog_btn(ui: &mut Ui, p: &Palette, label: &str, primary: bool) -> Response {
    let w = (text_width(ui, label, theme::semi(13.5)) + 32.0).max(92.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    seen(label, rect);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let (bg, fg) = if primary {
            (if resp.hovered() { p.accent_fill_hover } else { p.accent_fill }, p.on_accent)
        } else {
            (if resp.hovered() { p.hover } else { Color32::TRANSPARENT }, p.text)
        };
        painter.rect_filled(rect, 8.0, bg);
        if !primary {
            painter.rect_stroke(rect, 8.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
        }
        painter.text(rect.center() - vec2(0.0, 0.5), Align2::CENTER_CENTER, label, theme::semi(13.5), fg);
    }
    resp
}

/// Selector de opciones en línea (segmentos).
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, p: &Palette, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    let widths: Vec<f32> = options.iter().map(|(_, l)| text_width(ui, l, theme::reg(13.5)) + 28.0).collect();
    let total: f32 = widths.iter().sum();
    let (rect, _) = ui.allocate_exact_size(vec2(total + 6.0, 36.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, p.surface);
    ui.painter().rect_stroke(rect, 9.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
    let mut x = rect.min.x + 3.0;
    for (i, (v, label)) in options.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.min.y + 3.0), vec2(widths[i], 30.0));
        let resp = ui.interact(r, ui.scope_id().with(("seg", label, i)), Sense::click());
        let sel = *value == *v;
        if sel {
            ui.painter().rect_filled(r, 7.0, p.accent_fill);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 7.0, p.hover);
        }
        ui.painter().text(
            r.center() - vec2(0.0, 0.5),
            Align2::CENTER_CENTER,
            *label,
            if sel { theme::semi(13.5) } else { theme::reg(13.5) },
            if sel { p.on_accent } else { p.text },
        );
        if resp.clicked() && !sel {
            *value = *v;
            changed = true;
        }
        x += widths[i];
    }
    changed
}
