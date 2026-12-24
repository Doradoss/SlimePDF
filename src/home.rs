//! Pantalla de inicio: a la izquierda abrir/crear y los
//! grupos de herramientas; a la derecha los archivos recientes o las herramientas del grupo.

use crate::app::{App, Cmd, HomeNav, RecentMeta, RibbonTab};
use crate::engine;
use crate::i18n::{self, tr, Lang};
use crate::icons as ic;
use crate::theme::{self, tint};
use crate::toolsui::ToolCmd;
use crate::widgets::{self as w, menu_item, menu_sep};
use egui::{pos2, vec2, Align, Align2, Color32, Layout, Rect, Sense, Stroke, StrokeKind, Vec2};
use std::path::{Path, PathBuf};

fn fmt_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.1} KB", b / 1024.0)
    }
}

fn fmt_date(t: std::time::SystemTime) -> String {
    use chrono::Datelike;
    let d: chrono::DateTime<chrono::Local> = t.into();
    let now = chrono::Local::now();
    let (es, en) = (
        ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"],
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
    );
    let m = d.month0() as usize;
    match (i18n::get(), d.year() == now.year()) {
        (Lang::Es, true) => format!("{} {}", d.day(), es[m]),
        (Lang::Es, false) => format!("{} {} {}", d.day(), es[m], d.year()),
        (Lang::En, true) => format!("{} {}", en[m], d.day()),
        (Lang::En, false) => format!("{} {}, {}", en[m], d.day(), d.year()),
    }
}

fn meta_of(path: &Path) -> RecentMeta {
    match std::fs::metadata(path) {
        Ok(m) => RecentMeta {
            exists: true,
            modified: m.modified().map(fmt_date).unwrap_or_default(),
            size: fmt_size(m.len()),
        },
        Err(_) => RecentMeta { exists: false, modified: "—".into(), size: "—".into() },
    }
}

enum Act {
    Open(PathBuf),
    Star(PathBuf),
    Remove(PathBuf),
    Reveal(PathBuf),
    Clear,
}

impl App {
    pub fn home(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let now = ui.input(|i| i.time);
        if now - self.recent_meta_at > 3.0 || self.recent_meta.len() != self.settings.recents.len() {
            self.recent_meta = self.settings.recents.iter().map(|r| meta_of(&r.path)).collect();
            self.recent_meta_at = now;
        }

        // ----- barra lateral -----
        egui::Panel::left("home_side")
            .exact_size(256.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.chrome).inner_margin(egui::Margin::same(16)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    if let Some(t) = &self.logo {
                        ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(34.0)));
                    }
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("SlimePDF").font(theme::semi(19.0)).color(p.text));
                });
                ui.add_space(18.0);
                if w::big_btn(ui, &p, ic::FOLDER_OPEN, tr("Abrir PDF", "Open PDF"), true, false).clicked() {
                    self.cmds.push(Cmd::OpenDialog);
                }
                ui.add_space(6.0);
                let r = w::big_btn(ui, &p, ic::FILE_PLUS, tr("Crear PDF", "Create PDF"), false, true);
                egui::Popup::menu(&r).show(|ui| {
                    ui.set_min_width(224.0);
                    if menu_item(ui, &p, ic::IMAGE, tr("Desde imágenes…", "From images…"), "", true) {
                        self.cmds.push(Cmd::CreateFromImages);
                    }
                    if menu_item(ui, &p, ic::STACK, tr("Combinando archivos…", "By combining files…"), "", true) {
                        self.cmds.push(Cmd::Combine);
                    }
                    if menu_item(ui, &p, ic::FILE, tr("PDF en blanco", "Blank PDF"), "Ctrl+N", true) {
                        self.cmds.push(Cmd::CreateBlank);
                    }
                });
                ui.add_space(18.0);
                if w::nav_item(ui, &p, ic::HOUSE, tr("Inicio", "Home"), self.home_group.is_none()).clicked() {
                    self.home_group = None;
                }
                ui.add_space(10.0);
                let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment([sep.left_center(), sep.right_center()], Stroke::new(1.0, p.border));
                ui.add_space(10.0);
                ui.label(egui::RichText::new(tr("HERRAMIENTAS", "TOOLS")).font(theme::semi(11.0)).color(p.muted));
                ui.add_space(2.0);
                for (i, g) in groups().iter().enumerate() {
                    if w::nav_item(ui, &p, g.icon, g.name, self.home_group == Some(i)).clicked() {
                        self.home_group = Some(i);
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    if w::nav_item(ui, &p, ic::GEAR, tr("Preferencias", "Preferences"), false).clicked() {
                        self.cmds.push(Cmd::Prefs);
                    }
                });
            });

        // ----- contenido -----
        let mut acts: Vec<Act> = Vec::new();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin { left: 40, right: 40, top: 30, bottom: 32 })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                            match self.home_group {
                                Some(g) => self.tool_group(ui, g),
                                None => self.recents(ui, &mut acts),
                            }
                        });
                });
            });

        for a in acts {
            match a {
                Act::Open(path) => {
                    if path.exists() {
                        self.cmds.push(Cmd::OpenPaths(vec![path]));
                    } else {
                        self.settings.recents.retain(|r| r.path != path);
                        self.settings.save();
                        let ctx = ui.ctx().clone();
                        self.fail(&ctx, tr("El archivo ya no existe; se quitó de la lista", "The file no longer exists; removed from the list"));
                    }
                }
                Act::Star(path) => {
                    if let Some(r) = self.settings.recents.iter_mut().find(|r| r.path == path) {
                        r.starred = !r.starred;
                    }
                    self.settings.save();
                }
                Act::Remove(path) => {
                    self.settings.recents.retain(|r| r.path != path);
                    self.settings.save();
                }
                Act::Reveal(path) => {
                    let _ = std::process::Command::new("explorer").arg("/select,").arg(&path).spawn();
                }
                Act::Clear => {
                    self.settings.recents.retain(|r| r.starred);
                    self.settings.save();
                }
            }
        }
    }

    /// Herramientas de un grupo, en tarjetas (y por apartados si el grupo los tiene).
    fn tool_group(&mut self, ui: &mut egui::Ui, index: usize) {
        let p = self.pal;
        let all = groups();
        let Some(g) = all.get(index) else { return };
        ui.horizontal(|ui| {
            let tile = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover()).0;
            ui.painter().rect_filled(tile, 12.0, g.tint.gamma_multiply(if p.dark { 0.22 } else { 0.14 }));
            ui.painter().text(tile.center(), Align2::CENTER_CENTER, g.icon, theme::icon(24.0), g.tint);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(g.name).font(theme::semi(23.0)));
                ui.label(egui::RichText::new(g.desc).font(theme::reg(13.5)).color(p.muted));
            });
        });
        ui.add_space(6.0);
        let gap = 14.0;
        let avail = ui.available_width();
        let cols = (((avail + gap) / (250.0 + gap)).floor() as usize).clamp(1, 4);
        let cw = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        for (section, tools) in &g.sections {
            if !section.is_empty() {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(*section).font(theme::semi(15.0)).color(p.text));
            }
            for row in tools.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for t in row {
                        if w::tool_card(ui, &p, vec2(cw, 112.0), t.icon, t.tint, t.name, t.desc).clicked() {
                            self.cmds.push(t.cmd.clone());
                        }
                    }
                });
            }
        }
    }

    fn recents(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let p = self.pal;
        let nav = self.home_nav;
        ui.label(egui::RichText::new(tr("Inicio", "Home")).font(theme::semi(26.0)));
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (n, label) in [
                (HomeNav::Recent, tr("Recientes", "Recent")),
                (HomeNav::Starred, tr("Destacados", "Starred")),
                (HomeNav::Folders, tr("Carpetas", "Folders")),
            ] {
                if pill(ui, &p, label, nav == n).clicked() {
                    self.home_nav = n;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if nav == HomeNav::Recent
                    && w::icon_btn(ui, &p, ic::BROOM, 32.0, 18.0, false, !self.settings.recents.is_empty())
                        .on_hover_text(tr("Limpiar la lista (conserva los destacados)", "Clear the list (keeps starred files)"))
                        .clicked()
                {
                    acts.push(Act::Clear);
                }
                if nav != HomeNav::Folders {
                    if w::icon_btn(ui, &p, ic::SQUARES_FOUR, 32.0, 18.0, self.settings.home_grid, true)
                        .on_hover_text(tr("Cuadrícula", "Grid"))
                        .clicked()
                    {
                        self.settings.home_grid = true;
                        self.settings.save();
                    }
                    if w::icon_btn(ui, &p, ic::LIST_BULLETS, 32.0, 18.0, !self.settings.home_grid, true)
                        .on_hover_text(tr("Lista", "List"))
                        .clicked()
                    {
                        self.settings.home_grid = false;
                        self.settings.save();
                    }
                }
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.home_search)
                                .hint_text(tr("Buscar un archivo", "Search for a file"))
                                .frame(egui::Frame::NONE)
                                .desired_width(260.0),
                        );
                        ui.label(egui::RichText::new(ic::MAGNIFYING_GLASS).font(theme::icon(16.0)).color(p.muted));
                    });
            });
        });

        let q = self.home_search.trim().to_lowercase();

        if nav == HomeNav::Folders {
            let mut dirs: Vec<PathBuf> = Vec::new();
            for r in &self.settings.recents {
                if let Some(d) = r.path.parent() {
                    if !dirs.iter().any(|x| x == d) {
                        dirs.push(d.to_path_buf());
                    }
                }
            }
            dirs.retain(|d| q.is_empty() || d.to_string_lossy().to_lowercase().contains(&q));
            if dirs.is_empty() {
                empty_state(ui, &p, ic::FOLDER, tr("Aún no hay carpetas recientes", "No recent folders yet"), "");
                return;
            }
            ui.spacing_mut().item_spacing.y = 2.0;
            for d in dirs {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                let painter = ui.painter();
                if resp.hovered() {
                    painter.rect_filled(rect, 10.0, p.hover);
                }
                let tile = Rect::from_center_size(pos2(rect.min.x + 28.0, rect.center().y), Vec2::splat(34.0));
                painter.rect_filled(tile, 9.0, tint::AMBER.gamma_multiply(0.16));
                painter.text(tile.center(), Align2::CENTER_CENTER, ic::FOLDER, theme::icon(19.0), tint::AMBER);
                let name = d.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| d.display().to_string());
                painter.text(pos2(rect.min.x + 56.0, rect.center().y - 9.0), Align2::LEFT_CENTER, name, theme::reg(14.0), p.text);
                let path = w::elide(ui, &d.display().to_string(), theme::reg(12.0), rect.width() - 80.0);
                ui.painter().text(pos2(rect.min.x + 56.0, rect.center().y + 10.0), Align2::LEFT_CENTER, path, theme::reg(12.0), p.muted);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.cmds.push(Cmd::OpenIn(d));
                }
            }
            return;
        }

        let items: Vec<(PathBuf, bool, RecentMeta)> = self
            .settings
            .recents
            .iter()
            .zip(self.recent_meta.iter())
            .filter(|(r, _)| nav != HomeNav::Starred || r.starred)
            .filter(|(r, _)| q.is_empty() || engine::file_name(&r.path).to_lowercase().contains(&q))
            .map(|(r, m)| (r.path.clone(), r.starred, m.clone()))
            .collect();

        if items.is_empty() {
            if !q.is_empty() {
                empty_state(ui, &p, ic::MAGNIFYING_GLASS, tr("Sin resultados", "No results"), "");
            } else if nav == HomeNav::Starred {
                empty_state(
                    ui,
                    &p,
                    ic::STAR,
                    tr("Aún no hay archivos destacados", "No starred files yet"),
                    tr("Pulsa la estrella de un archivo reciente para tenerlo siempre a mano.", "Click the star on a recent file to keep it handy."),
                );
            } else {
                empty_state(
                    ui,
                    &p,
                    ic::FILE_PDF,
                    tr("Aún no hay archivos recientes", "No recent files yet"),
                    tr("Abre un PDF o una imagen, o arrástralos a esta ventana.", "Open a PDF or an image, or drop them onto this window."),
                );
            }
            return;
        }

        if self.settings.home_grid {
            let gap = 14.0;
            let avail = ui.available_width();
            let cols = (((avail + gap) / (176.0 + gap)).floor() as usize).max(1);
            let cw = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
            for row in items.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (path, starred, meta) in row {
                        self.recent_card(ui, vec2(cw, 150.0), path, *starred, meta, acts);
                    }
                });
            }
            return;
        }

        // cabecera de la tabla
        let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        let col_date = hr.max.x - 300.0;
        let col_size = hr.max.x - 56.0;
        let painter = ui.painter();
        painter.text(pos2(hr.min.x + 14.0, hr.center().y), Align2::LEFT_CENTER, tr("Nombre", "Name"), theme::reg(12.5), p.muted);
        painter.text(pos2(col_date, hr.center().y), Align2::LEFT_CENTER, tr("Modificado", "Modified"), theme::reg(12.5), p.muted);
        painter.text(pos2(col_size, hr.center().y), Align2::RIGHT_CENTER, tr("Tamaño", "Size"), theme::reg(12.5), p.muted);
        painter.line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0, p.border));

        ui.spacing_mut().item_spacing.y = 2.0;
        for (path, starred, meta) in &items {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
            let hovered = resp.hovered() || resp.context_menu_opened();
            let star_rect = Rect::from_center_size(pos2(rect.max.x - 24.0, rect.center().y), Vec2::splat(30.0));
            let star = ui.interact(star_rect, ui.scope_id().with(("star", path)), Sense::click());
            let painter = ui.painter();
            if hovered || star.hovered() {
                painter.rect_filled(rect, 10.0, p.hover);
            }
            let is_img = engine::is_image(path);
            let tcol = if is_img { tint::BLUE } else { p.accent };
            let tile = Rect::from_center_size(pos2(rect.min.x + 30.0, rect.center().y), Vec2::splat(34.0));
            painter.rect_filled(tile, 9.0, tcol.gamma_multiply(if p.dark { 0.2 } else { 0.12 }));
            painter.text(tile.center(), Align2::CENTER_CENTER, if is_img { ic::IMAGE } else { ic::FILE_PDF }, theme::icon(19.0), tcol);
            let name_w = col_date - rect.min.x - 80.0;
            let name = w::elide(ui, &engine::file_name(path), theme::reg(14.5), name_w);
            let dir = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
            let dir = w::elide(ui, &dir, theme::reg(12.0), name_w);
            let painter = ui.painter();
            let ncol = if meta.exists { p.text } else { p.muted };
            painter.text(pos2(rect.min.x + 58.0, rect.center().y - 9.0), Align2::LEFT_CENTER, name, theme::reg(14.5), ncol);
            painter.text(pos2(rect.min.x + 58.0, rect.center().y + 10.0), Align2::LEFT_CENTER, dir, theme::reg(12.0), p.muted);
            painter.text(pos2(col_date, rect.center().y), Align2::LEFT_CENTER, &meta.modified, theme::reg(13.0), p.muted);
            painter.text(pos2(col_size, rect.center().y), Align2::RIGHT_CENTER, &meta.size, theme::reg(13.0), p.muted);
            if *starred {
                painter.text(star_rect.center(), Align2::CENTER_CENTER, ic::STAR, theme::icon_fill(17.0), tint::AMBER);
            } else if hovered || star.hovered() {
                painter.text(star_rect.center(), Align2::CENTER_CENTER, ic::STAR, theme::icon(17.0), if star.hovered() { tint::AMBER } else { p.muted });
            }
            if star.on_hover_text(if *starred { tr("Quitar de destacados", "Remove star") } else { tr("Destacar", "Star") }).clicked() {
                acts.push(Act::Star(path.clone()));
            } else if resp.clicked() {
                acts.push(Act::Open(path.clone()));
            }
            recent_menu(&resp, &p, path, *starred, acts);
        }
    }

    fn recent_card(&mut self, ui: &mut egui::Ui, size: Vec2, path: &PathBuf, starred: bool, meta: &RecentMeta, acts: &mut Vec<Act>) {
        let p = self.pal;
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let star_rect = Rect::from_center_size(pos2(rect.max.x - 22.0, rect.min.y + 22.0), Vec2::splat(28.0));
        let star = ui.interact(star_rect, ui.scope_id().with(("star", path)), Sense::click());
        let hovered = resp.hovered() || star.hovered();
        let painter = ui.painter();
        painter.rect_filled(rect, 14.0, p.card);
        painter.rect_stroke(rect, 14.0, Stroke::new(1.0, if hovered { p.accent.gamma_multiply(0.7) } else { p.border }), StrokeKind::Inside);
        let is_img = engine::is_image(path);
        let tcol = if is_img { tint::BLUE } else { p.accent };
        let tile = Rect::from_center_size(pos2(rect.center().x, rect.min.y + 52.0), vec2(54.0, 64.0));
        painter.rect_filled(tile, 10.0, tcol.gamma_multiply(if p.dark { 0.2 } else { 0.12 }));
        painter.text(tile.center(), Align2::CENTER_CENTER, if is_img { ic::IMAGE } else { ic::FILE_PDF }, theme::icon(30.0), tcol);
        let name = w::elide(ui, &engine::file_name(path), theme::reg(13.5), rect.width() - 24.0);
        let painter = ui.painter();
        painter.text(pos2(rect.center().x, rect.max.y - 40.0), Align2::CENTER_CENTER, name, theme::reg(13.5), p.text);
        painter.text(
            pos2(rect.center().x, rect.max.y - 20.0),
            Align2::CENTER_CENTER,
            format!("{}  ·  {}", meta.modified, meta.size),
            theme::reg(11.5),
            p.muted,
        );
        if starred {
            painter.text(star_rect.center(), Align2::CENTER_CENTER, ic::STAR, theme::icon_fill(16.0), tint::AMBER);
        } else if hovered {
            painter.text(star_rect.center(), Align2::CENTER_CENTER, ic::STAR, theme::icon(16.0), p.muted);
        }
        if star.clicked() {
            acts.push(Act::Star(path.clone()));
        } else if resp.clicked() {
            acts.push(Act::Open(path.clone()));
        }
        recent_menu(&resp, &p, path, starred, acts);
    }
}

/// Pestaña redondeada (Recientes, Destacados…): rellena con el color de marca si está elegida.
fn pill(ui: &mut egui::Ui, p: &theme::Palette, label: &str, on: bool) -> egui::Response {
    let tw = w::text_width(ui, label, theme::reg(14.0));
    let (rect, resp) = ui.allocate_exact_size(vec2(tw + 30.0, 34.0), Sense::click());
    let painter = ui.painter();
    if on {
        painter.rect_filled(rect, 17.0, p.accent_fill);
    } else {
        painter.rect_filled(rect, 17.0, if resp.hovered() { p.hover } else { p.card });
        painter.rect_stroke(rect, 17.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
    }
    painter.text(rect.center(), Align2::CENTER_CENTER, label, theme::reg(14.0), if on { p.on_accent } else { p.text });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Una herramienta de la pantalla de inicio.
struct Tool {
    icon: &'static str,
    tint: Color32,
    name: &'static str,
    desc: &'static str,
    cmd: Cmd,
}

/// Grupo de herramientas de la barra lateral de inicio, con sus apartados.
struct Group {
    icon: &'static str,
    tint: Color32,
    name: &'static str,
    desc: &'static str,
    sections: Vec<(&'static str, Vec<Tool>)>,
}

/// Las herramientas que más se piden en un editor de PDF, repartidas en cinco grupos para no
/// llenar la barra lateral de botones. Las que aún no existen avisan de que llegarán.
fn groups() -> Vec<Group> {
    let t = |icon, tint, name, desc, cmd| Tool { icon, tint, name, desc, cmd };
    let soon = |es: &'static str, en: &'static str| Cmd::Soon(es, en);
    // abre un PDF y pasa directamente a la herramienta
    let open = |c: ToolCmd| Cmd::OpenThen(Box::new(Cmd::Tool(c)));
    let pdf_to = Color32::from_rgb(0x4a, 0x8f, 0xe3);
    let to_pdf = Color32::from_rgb(0xd9, 0x5f, 0x8f);
    vec![
        Group {
            icon: ic::SQUARES_FOUR,
            tint: tint::CORAL,
            name: tr("Organizar", "Organize"),
            desc: tr("Une, divide, ordena y gira las páginas de tus PDF.", "Merge, split, reorder and rotate the pages of your PDFs."),
            sections: vec![(
                "",
                vec![
                    t(ic::ARROWS_MERGE, tint::CORAL, tr("Unir PDF", "Merge PDF"), tr("Junta varios PDF e imágenes en uno, en el orden que quieras.", "Join several PDFs and images into one, in any order."), Cmd::MergeStart),
                    t(ic::ARROWS_SPLIT, tint::CORAL, tr("Dividir PDF", "Split PDF"), tr("Saca unas páginas o separa cada página en su propio PDF.", "Extract some pages or put each page in its own PDF."), open(ToolCmd::Split)),
                    t(ic::SORT_ASCENDING, tint::AMBER, tr("Ordenar páginas", "Reorder pages"), tr("Mueve, añade o elimina páginas arrastrando las miniaturas.", "Move, add or delete pages by dragging thumbnails."), Cmd::OpenFor(RibbonTab::Organize)),
                    t(ic::ARROW_CLOCKWISE, tint::VIOLET, tr("Rotar PDF", "Rotate PDF"), tr("Gira una página, varias o el documento entero.", "Rotate one page, several or the whole document."), Cmd::OpenFor(RibbonTab::Organize)),
                    t(ic::LIST_NUMBERS, tint::TEAL, tr("Números de página", "Page numbers"), tr("Numera las páginas eligiendo posición, formato y letra.", "Number pages choosing position, format and font."), open(ToolCmd::Numbers(false))),
                    t(ic::CROP, tint::BLUE, tr("Recortar PDF", "Crop PDF"), tr("Quita márgenes de todas las páginas o de unas concretas.", "Trim margins from all pages or just some."), Cmd::OpenFor(RibbonTab::Organize)),
                ],
            )],
        },
        Group {
            icon: ic::ARROWS_LEFT_RIGHT,
            tint: tint::BLUE,
            name: tr("Convertir", "Convert"),
            desc: tr("Pasa tus PDF a otros formatos y otros archivos a PDF.", "Turn PDFs into other formats and other files into PDF."),
            sections: vec![
                (
                    tr("Desde PDF", "From PDF"),
                    vec![
                        t(ic::FILE_DOC, pdf_to, tr("PDF a Word", "PDF to Word"), tr("Documento DOCX con el texto editable.", "A DOCX document with editable text."), Cmd::ConvertTo(crate::convert::Target::Word)),
                        t(ic::FILE_XLS, tint::GREEN, tr("PDF a Excel", "PDF to Excel"), tr("Saca las tablas del PDF a una hoja de cálculo.", "Pull tables out of the PDF into a spreadsheet."), Cmd::ConvertTo(crate::convert::Target::Excel)),
                        t(ic::FILE_PPT, tint::CORAL, tr("PDF a PowerPoint", "PDF to PowerPoint"), tr("Una diapositiva por página, en PPTX.", "One slide per page, as PPTX."), Cmd::ConvertTo(crate::convert::Target::PowerPoint)),
                        t(ic::FILE_JPG, tint::AMBER, tr("PDF a imagen", "PDF to image"), tr("Cada página como JPG o PNG, o las imágenes que contiene.", "Each page as JPG or PNG, or the images it contains."), Cmd::OpenFor(RibbonTab::Convert)),
                        t(ic::ARCHIVE, tint::TEAL, tr("PDF a PDF/A", "PDF to PDF/A"), tr("Versión normalizada para archivar a largo plazo.", "A standardised version for long-term archiving."), soon("PDF a PDF/A", "PDF to PDF/A")),
                        t(ic::MARKDOWN_LOGO, tint::VIOLET, tr("PDF a Markdown", "PDF to Markdown"), tr("Texto con títulos, listas, tablas e imágenes.", "Text with headings, lists, tables and images."), Cmd::ConvertTo(crate::convert::Target::Markdown)),
                    ],
                ),
                (
                    tr("A PDF", "To PDF"),
                    vec![
                        t(ic::FILE_DOC, to_pdf, tr("Word a PDF", "Word to PDF"), tr("De DOC o DOCX a PDF, igual que el original.", "From DOC or DOCX to PDF, just like the original."), Cmd::ConvertFrom(crate::convert::Source::Word)),
                        t(ic::FILE_XLS, to_pdf, tr("Excel a PDF", "Excel to PDF"), tr("Hojas de cálculo ajustadas al ancho de la página.", "Spreadsheets fitted to the page width."), Cmd::ConvertFrom(crate::convert::Source::Excel)),
                        t(ic::FILE_PPT, to_pdf, tr("PowerPoint a PDF", "PowerPoint to PDF"), tr("Presentaciones PPT o PPTX a PDF.", "PPT or PPTX presentations to PDF."), Cmd::ConvertFrom(crate::convert::Source::PowerPoint)),
                        t(ic::IMAGE, to_pdf, tr("Imagen a PDF", "Image to PDF"), tr("Fotos o capturas en un PDF, con su orientación y márgenes.", "Photos or screenshots into a PDF, with orientation and margins."), Cmd::CreateFromImages),
                        t(ic::FILE_HTML, to_pdf, tr("Página web a PDF", "Web page to PDF"), tr("Guarda una página web como PDF a partir de su dirección.", "Save a web page as PDF from its address."), Cmd::ConvertFrom(crate::convert::Source::Web)),
                        t(ic::CAMERA, to_pdf, tr("Escanear a PDF", "Scan to PDF"), tr("Desde el escáner o la cámara, directamente a PDF.", "From the scanner or camera, straight to PDF."), soon("Escanear a PDF", "Scan to PDF")),
                    ],
                ),
            ],
        },
        Group {
            icon: ic::ARROWS_IN,
            tint: tint::GREEN,
            name: tr("Optimizar", "Optimize"),
            desc: tr("Haz tus PDF más ligeros, recupéralos o vuelve buscable su texto.", "Make PDFs lighter, recover them or make their text searchable."),
            sections: vec![(
                "",
                vec![
                    t(ic::ARROWS_IN, tint::GREEN, tr("Comprimir PDF", "Compress PDF"), tr("Que pese menos manteniendo la mejor calidad posible.", "Make it smaller while keeping the best possible quality."), open(ToolCmd::Compress)),
                    t(ic::SCAN, tint::TEAL, tr("OCR PDF", "OCR PDF"), tr("Convierte escaneos en PDF con texto que se puede buscar y copiar.", "Turn scans into PDFs with searchable, copyable text."), Cmd::OpenFor(RibbonTab::Tools)),
                    t(ic::BANDAIDS, tint::AMBER, tr("Reparar PDF", "Repair PDF"), tr("Recupera lo que se pueda de un PDF dañado.", "Recover what can be saved from a damaged PDF."), soon("Reparar PDF", "Repair PDF")),
                ],
            )],
        },
        Group {
            icon: ic::PENCIL_SIMPLE_LINE,
            tint: tint::ROSE,
            name: tr("Editar y firmar", "Edit & sign"),
            desc: tr("Cambia el contenido, fírmalo, márcalo o compáralo.", "Change the content, sign it, mark it or compare it."),
            sections: vec![(
                "",
                vec![
                    t(ic::PENCIL_SIMPLE_LINE, tint::ROSE, tr("Editar PDF", "Edit PDF"), tr("Cambia texto, añade imágenes, formas o notas.", "Change text, add images, shapes or notes."), Cmd::OpenFor(RibbonTab::Edit)),
                    t(ic::SIGNATURE, tint::BLUE, tr("Firmar PDF", "Sign PDF"), tr("Firma tú o prepara el documento para que firmen otros.", "Sign it yourself or prepare it for others to sign."), open(ToolCmd::Sign)),
                    t(ic::STAMP, tint::VIOLET, tr("Marca de agua", "Watermark"), tr("Texto o imagen encima del PDF, con posición y transparencia.", "Text or image over the PDF, with position and transparency."), open(ToolCmd::Decor(crate::pagedecor::DecorKind::Watermark))),
                    t(ic::TEXTBOX, tint::AMBER, tr("Formularios", "Forms"), tr("Rellena formularios o añade campos, casillas y listas.", "Fill in forms or add fields, checkboxes and lists."), Cmd::OpenFor(RibbonTab::Form)),
                    t(ic::GIT_DIFF, tint::TEAL, tr("Comparar PDF", "Compare PDF"), tr("Dos versiones lado a lado con las diferencias marcadas.", "Two versions side by side with the differences marked."), soon("Comparar PDF", "Compare PDF")),
                ],
            )],
        },
        Group {
            icon: ic::SHIELD_CHECK,
            tint: tint::VIOLET,
            name: tr("Seguridad", "Security"),
            desc: tr("Protege, desbloquea o censura la información de tus PDF.", "Protect, unlock or redact the information in your PDFs."),
            sections: vec![(
                "",
                vec![
                    t(ic::LOCK, tint::VIOLET, tr("Proteger PDF", "Protect PDF"), tr("Ponle contraseña para que nadie más lo abra.", "Add a password so no one else can open it."), open(ToolCmd::Protect)),
                    t(ic::LOCK_OPEN, tint::BLUE, tr("Desbloquear PDF", "Unlock PDF"), tr("Quita la contraseña de un PDF que puedes abrir.", "Remove the password from a PDF you can open."), open(ToolCmd::Unlock)),
                    t(ic::EYE_SLASH, tint::CORAL, tr("Censurar PDF", "Redact PDF"), tr("Borra de verdad texto y gráficos sensibles.", "Permanently remove sensitive text and graphics."), Cmd::OpenThen(Box::new(Cmd::Draw(crate::draw::DrawCmd::Tool(crate::draw::DrawTool::Redact))))),
                ],
            )],
        },
    ]
}

fn recent_menu(resp: &egui::Response, p: &theme::Palette, path: &PathBuf, starred: bool, acts: &mut Vec<Act>) {
    resp.context_menu(|ui| {
        ui.set_min_width(220.0);
        if menu_item(ui, p, ic::FOLDER_OPEN, tr("Abrir", "Open"), "", true) {
            acts.push(Act::Open(path.clone()));
            ui.close();
        }
        if menu_item(ui, p, ic::STAR, if starred { tr("Quitar de destacados", "Remove star") } else { tr("Destacar", "Star") }, "", true) {
            acts.push(Act::Star(path.clone()));
            ui.close();
        }
        if menu_item(ui, p, ic::FOLDER, tr("Mostrar en la carpeta", "Show in folder"), "", true) {
            acts.push(Act::Reveal(path.clone()));
            ui.close();
        }
        menu_sep(ui, p);
        if menu_item(ui, p, ic::X, tr("Quitar de la lista", "Remove from list"), "", true) {
            acts.push(Act::Remove(path.clone()));
            ui.close();
        }
    });
}

fn empty_state(ui: &mut egui::Ui, p: &theme::Palette, icon: &str, title: &str, hint: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 220.0), Sense::hover());
    let painter = ui.painter();
    let c = pos2(rect.center().x, rect.min.y + 80.0);
    painter.circle_filled(c, 40.0, p.accent_soft);
    painter.text(c, Align2::CENTER_CENTER, icon, theme::icon(36.0), p.accent);
    painter.text(pos2(c.x, c.y + 64.0), Align2::CENTER_CENTER, title, theme::semi(15.5), p.text);
    if !hint.is_empty() {
        painter.text(pos2(c.x, c.y + 88.0), Align2::CENTER_CENTER, hint, theme::reg(13.0), p.muted);
    }
}
