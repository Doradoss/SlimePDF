//! Diálogos y órdenes de las herramientas del documento: marca de agua, fondo, encabezado y
//! numeración, dividir, tamaño y etiquetas de página, comprimir, aplanar, datos ocultos,
//! contraseña, censura, enlaces, marcadores, firma y formularios.
//!
//! Lo que hacen con el PDF está en `pagedecor.rs`, `doctools.rs`, `shapes.rs` y `forms.rs`.

use crate::app::{edit_error, App, Cmd, Dialog, DocView, Side};
use crate::doctools::{self, Bookmark, Clean, Link, Protect, Target};
use crate::forms::{Field, FieldKind};
use crate::i18n::tr;
use crate::icons as ic;
use crate::pagedecor::{self, Decor, DecorKind};
use crate::panels::parse_pages;
use crate::shapes::{Spec, P};
use crate::theme::{self, Palette};
use crate::widgets as w;
use egui::{pos2, vec2, Align, Color32, Layout, Pos2, Rect, Sense, Stroke, StrokeKind};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum ToolCmd {
    Decor(DecorKind),
    /// Encabezado preparado para numeración Bates (`true`) o para números de página.
    Numbers(bool),
    Split,
    PageSize,
    Labels,
    Compress,
    /// Enderezar páginas torcidas.
    Straighten,
    Flatten,
    Clean,
    Protect,
    Unlock,
    Redact,
    Sign,
    /// Todas las páginas como imagen, en un PDF nuevo.
    ImagePdf,
    AddBookmark,
    Bookmarks(Vec<Bookmark>),
    ReplaceImage,
    CropImage,
    /// Leer el texto de la zona seleccionada (o de la imagen) y copiarlo.
    OcrArea,
    LinkEdit(usize, usize),
    LinkOpen(Target),
    LinkText,
    FieldDelete,
    FormClear,
}

/// Páginas a las que se aplica una herramienta.
#[derive(Clone, Default)]
pub struct Range {
    /// 0 = todas, 1 = la actual, 2 = las escritas.
    mode: u8,
    text: String,
    current: usize,
    count: usize,
}

impl Range {
    fn pages(&self) -> Vec<usize> {
        match self.mode {
            1 => vec![self.current],
            2 => { let mut v = parse_pages(&self.text, self.count); v.sort(); v }
            _ => (0..self.count).collect(),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.radio_value(&mut self.mode, 0, tr("Todas las páginas", "All pages"));
        ui.radio_value(&mut self.mode, 1, format!("{} ({})", tr("Página actual", "Current page"), self.current + 1));
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.mode, 2, tr("Personalizado", "Custom"));
            let r = ui.add(egui::TextEdit::singleline(&mut self.text).hint_text("1-3, 5").desired_width(100.0));
            if r.changed() || r.gained_focus() {
                self.mode = 2;
            }
            ui.label(egui::RichText::new(format!("/ {}", self.count)).color(p.muted));
        });
    }
}

pub struct DecorState {
    d: Decor,
    range: Range,
    /// La página que se ve en la vista previa, sin el añadido.
    base: Option<crate::engine::Doc>,
    tex: Option<egui::TextureHandle>,
    stale: bool,
    bates: bool,
}

/// Diálogo de enderezar: la página en pequeño y lo que se ha medido en ella.
pub struct StraightState {
    base: image::RgbaImage,
    tilt: Option<crate::scan::Tilt>,
    /// Es un escaneo o una foto: se puede corregir también la perspectiva.
    photo: bool,
    /// Grados puestos a mano; None = automático.
    hand: Option<f32>,
    perspective: bool,
    tex: Option<egui::TextureHandle>,
    stale: bool,
    range: Range,
}

impl StraightState {
    fn angle(&self) -> f32 {
        self.hand.or(self.tilt.map(|t| t.angle)).unwrap_or(0.0)
    }

    fn preview(&self) -> image::RgbaImage {
        let quad = match (self.hand, self.tilt) {
            (None, Some(t)) if t.perspective && self.perspective && self.photo => t.quad,
            _ => crate::scan::turn_quad(self.angle(), self.base.width() as f32, self.base.height() as f32),
        };
        crate::scan::straighten(&self.base, quad)
    }
}

pub enum Tool {
    Decor(Box<DecorState>),
    Split { mode: u8, every: usize, text: String },
    Size { preset: usize, w: f32, h: f32, scale: bool, range: Range },
    Labels { style: usize, prefix: String, start: usize, from: usize },
    Compress { level: usize },
    Straighten(Box<StraightState>),
    Clean(Clean),
    Protect { p: Protect, again: String, open: bool, limits: bool },
    Unlock { pw: String, wrong: bool },
    /// `meta`: quitar también los metadatos (autor, programa…).
    Redact { meta: bool },
    Link { page: usize, index: Option<usize>, rects: Vec<[f32; 4]>, url: bool, addr: String, to: usize },
    Sign { strokes: Vec<Vec<P>>, color: [u8; 3], width: f32, field: Option<(usize, [f32; 4])> },
    CropImage { sel: crate::objects::ImgSel, img: image::RgbaImage, tex: Option<egui::TextureHandle>, m: [f32; 4] },
}

const PAPERS: [(&str, f32, f32); 7] = [("A4", 595.28, 841.89), ("Carta", 612.0, 792.0), ("Legal", 612.0, 1008.0), ("A3", 841.89, 1190.55), ("A5", 419.53, 595.28), ("B5", 498.9, 708.66), ("Tabloide", 792.0, 1224.0)];
const LEVELS: [(u32, u8); 3] = [(2400, 82), (1600, 70), (1000, 55)];
const CM: f32 = 2.54 / 72.0;

fn mb(n: usize) -> String {
    if n >= 1_000_000 { format!("{:.2} MB", n as f32 / 1_048_576.0) } else { format!("{:.0} KB", n as f32 / 1024.0) }
}

/// Al abrir un diálogo, el cursor ya está en su primera casilla.
fn focus_empty(r: &egui::Response, text: &str) {
    if text.is_empty() && r.enabled() && r.ctx.memory(|m| m.focused().is_none()) {
        r.request_focus();
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn head(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(text).font(theme::semi(13.5)));
}

fn hint(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(theme::reg(12.0)).color(p.muted)).wrap());
}

fn color_btn(ui: &mut egui::Ui, c: &mut [u8; 3]) -> bool {
    let mut k = Color32::from_rgb(c[0], c[1], c[2]);
    let ch = ui.color_edit_button_srgba(&mut k).changed();
    if ch {
        *c = [k.r(), k.g(), k.b()];
    }
    ch
}

/// Fila de botones de un diálogo: Some(true) = aceptar, Some(false) = cancelar.
fn buttons(ui: &mut egui::Ui, p: &Palette, ok: &str, ready: bool) -> Option<bool> {
    let mut out = None;
    ui.add_space(14.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
        if w::dialog_btn(ui, p, tr("Cancelar", "Cancel"), false).clicked() {
            out = Some(false);
        }
        ui.add_enabled_ui(ready, |ui| {
            if w::dialog_btn(ui, p, ok, true).clicked() && ready {
                out = Some(true);
            }
        });
    });
    out
}

impl Tool {
    pub fn title(&self) -> &'static str {
        match self {
            Tool::Decor(s) => match s.d.kind {
                DecorKind::Watermark => tr("Marca de agua", "Watermark"),
                DecorKind::Background => tr("Fondo de página", "Page background"),
                DecorKind::Header if s.bates => tr("Numeración Bates", "Bates numbering"),
                DecorKind::Header => tr("Encabezado y pie de página", "Header & footer"),
            },
            Tool::Split { .. } => tr("Dividir el PDF", "Split PDF"),
            Tool::Size { .. } => tr("Tamaño de página", "Page size"),
            Tool::Labels { .. } => tr("Etiquetas de página", "Page labels"),
            Tool::Compress { .. } => tr("Comprimir el PDF", "Compress PDF"),
            Tool::Straighten(_) => tr("Enderezar páginas", "Straighten pages"),
            Tool::Clean(_) => tr("Quitar datos ocultos", "Remove hidden data"),
            Tool::Protect { .. } => tr("Proteger con contraseña", "Protect with a password"),
            Tool::Unlock { .. } => tr("Quitar la contraseña", "Remove password"),
            Tool::Redact { .. } => tr("Aplicar la censura", "Apply redaction"),
            Tool::Link { index: Some(_), .. } => tr("Cambiar el enlace", "Edit link"),
            Tool::Link { .. } => tr("Nuevo enlace", "New link"),
            Tool::Sign { .. } => tr("Tu firma", "Your signature"),
            Tool::CropImage { .. } => tr("Recortar la imagen", "Crop image"),
        }
    }
}

impl App {
    fn range(&self) -> Range {
        let (current, count) = self.cur().map(|d| (d.current.min(d.doc.page_count().saturating_sub(1)), d.doc.page_count())).unwrap_or((0, 0));
        Range { mode: 0, text: String::new(), current, count }
    }

    fn open_tool(&mut self, t: Tool) {
        self.dialog = Some(Dialog::Tool(Box::new(t)));
    }

    /// Aplica un cambio con el editor propio y avisa si falla. Devuelve si se hizo.
    fn try_edit<T>(&mut self, ctx: &egui::Context, f: impl FnOnce(&mut crate::pdfedit::Editor, crate::pdfedit::StdWidths, &[crate::engine::PageInfo]) -> crate::engine::Res<T>) -> Option<T> {
        let dv = self.cur_mut()?;
        let infos = dv.doc.pages.clone();
        let r = dv.doc.edit(|ed, std| f(ed, std, &infos));
        dv.after_change();
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.fail(ctx, edit_error(&e));
                None
            }
        }
    }

    fn decor_dialog(&mut self, kind: DecorKind, bates: bool, numbers: bool) {
        let range = self.range();
        let mut d = Decor::new(kind);
        if kind == DecorKind::Header {
            if bates {
                d.digits = 6;
                d.slots[5] = "DOC-{n}".into();
            } else if numbers {
                d.slots[4] = "{n} / {total}".into();
            }
        }
        let base = self.cur().and_then(|dv| dv.doc.single_page(range.current).ok());
        self.open_tool(Tool::Decor(Box::new(DecorState { d, range, base, tex: None, stale: true, bates })));
    }

    pub fn tool_cmd(&mut self, ctx: &egui::Context, cmd: ToolCmd) {
        if self.cur().is_none() {
            return;
        }
        match cmd {
            ToolCmd::Decor(k) => self.decor_dialog(k, false, false),
            ToolCmd::Numbers(b) => self.decor_dialog(DecorKind::Header, b, !b),
            ToolCmd::Split => self.open_tool(Tool::Split { mode: 0, every: 1, text: String::new() }),
            ToolCmd::PageSize => {
                let mut range = self.range();
                // con varias miniaturas elegidas, actúa sobre ellas
                if let Some(dv) = self.cur().filter(|d| d.sel.len() > 1) {
                    range.mode = 2;
                    range.text = dv.targets().iter().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ");
                }
                self.open_tool(Tool::Size { preset: 0, w: PAPERS[0].1, h: PAPERS[0].2, scale: true, range });
            }
            ToolCmd::Labels => {
                let from = self.range().current;
                self.open_tool(Tool::Labels { style: 0, prefix: String::new(), start: 1, from });
            }
            ToolCmd::Compress => self.open_tool(Tool::Compress { level: 1 }),
            ToolCmd::Straighten => {
                let mut range = self.range();
                range.mode = 1;
                let Some(dv) = self.cur() else { return };
                if dv.sel.len() > 1 {
                    range.mode = 2;
                    range.text = dv.targets().iter().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ");
                }
                let Some(base) = crate::scan::render(&dv.doc, range.current, 1100) else { return };
                let photo = crate::scan::scan_width(&dv.doc, range.current).is_some();
                let tilt = crate::scan::measure(&base);
                self.open_tool(Tool::Straighten(Box::new(StraightState { base, tilt, photo, hand: None, perspective: true, tex: None, stale: true, range })));
            }
            ToolCmd::Flatten => {
                // sin nada que aplanar no se toca el documento (ni queda «sin guardar»)
                if self.cur().map(|d| matches!(d.doc.try_out(doctools::flatten), Ok(0))).unwrap_or(false) {
                    self.say(ctx, tr("No había comentarios ni campos que aplanar", "There were no comments or fields to flatten"));
                    return;
                }
                if let Some(n) = self.try_edit(ctx, |ed, _, _| doctools::flatten(ed)) {
                    let t = plural(n, tr("elemento pasado al contenido de la página", "item merged into the page content"), tr("elementos pasados al contenido de la página", "items merged into the page content"));
                    self.say(ctx, t);
                }
            }
            ToolCmd::Clean => self.open_tool(Tool::Clean(Clean { meta: true, files: true, scripts: true, comments: false, marks: false })),
            ToolCmd::Protect => {
                let p = self.cur().and_then(|d| d.doc.protect.clone()).unwrap_or(Protect { user: String::new(), owner: String::new(), print: true, copy: true, edit: true });
                let limits = !(p.print && p.copy && p.edit);
                self.open_tool(Tool::Protect { again: p.user.clone(), p, open: true, limits });
            }
            ToolCmd::Unlock => {
                let Some(dv) = self.cur_mut() else { return };
                if dv.doc.protect.take().is_some() {
                    // todavía no se había guardado con ella
                    self.say(ctx, tr("Se guardará sin contraseña", "It will be saved without a password"));
                    return;
                }
                if !doctools::is_protected(&dv.doc.bytes) {
                    self.say(ctx, tr("Este PDF no tiene contraseña", "This PDF has no password"));
                    return;
                }
                if let Some(pw) = dv.doc.password.clone() {
                    if self.unlock(ctx, &pw) {
                        return;
                    }
                }
                self.open_tool(Tool::Unlock { pw: String::new(), wrong: false });
            }
            ToolCmd::Redact => {
                if self.cur().map(|d| d.redact.is_empty()).unwrap_or(true) {
                    self.say(ctx, tr("Marca antes las zonas que quieres ocultar", "Mark the areas you want to hide first"));
                    self.run(ctx, Cmd::Draw(crate::draw::DrawCmd::Tool(crate::draw::DrawTool::Redact)));
                    return;
                }
                self.open_tool(Tool::Redact { meta: true });
            }
            ToolCmd::Sign => self.open_tool(Tool::Sign { strokes: Vec::new(), color: [25, 45, 120], width: 2.2, field: None }),
            ToolCmd::ImagePdf => {
                let Some(dv) = self.cur() else { return };
                let pages = self.rasters(dv, &(0..dv.doc.page_count()).map(|p| (p, Vec::new())).collect::<Vec<_>>(), false);
                let (infos, name) = (dv.doc.pages.clone(), format!("{} - {}.pdf", dv.doc.name.trim_end_matches(".pdf"), tr("imagen", "image")));
                let Ok(pdfium) = self.pdfium.clone() else { return };
                let bytes = crate::pdfedit::Editor::open(&dv.doc.bytes).and_then(|mut ed| {
                    doctools::rasterize(&mut ed, pages, &infos, &|b: &str| crate::engine::std_widths(pdfium, b))?;
                    ed.save()
                });
                match bytes {
                    Ok(b) => self.open_new_pdf(ctx, b, name),
                    Err(e) => self.fail(ctx, edit_error(&e)),
                }
            }
            ToolCmd::AddBookmark => {
                let Some(dv) = self.cur_mut() else { return };
                let page = dv.current;
                // con texto seleccionado, ese es el título
                let sel = dv.selected_text().split_whitespace().collect::<Vec<_>>().join(" ");
                let title: String = if sel.is_empty() { format!("{} {}", tr("Página", "Page"), page + 1) } else { sel.chars().take(80).collect() };
                let mut list = dv.bookmarks().as_ref().clone();
                // en su sitio según la página, al nivel del que tenga antes
                let at = list.iter().rposition(|b| b.page.map(|p| p <= page).unwrap_or(false)).map(|i| i + 1).unwrap_or(0);
                let level = at.checked_sub(1).and_then(|i| list.get(i)).map(|b| b.level).unwrap_or(0);
                list.insert(at, Bookmark::new(title.clone(), level, page));
                dv.side = Some(Side::Bookmarks);
                dv.book_edit = sel.is_empty().then_some((at, title));
                self.tool_cmd(ctx, ToolCmd::Bookmarks(list));
            }
            ToolCmd::Bookmarks(list) => {
                self.try_edit(ctx, |ed, _, _| doctools::set_bookmarks(ed, &list));
            }
            ToolCmd::ReplaceImage => {
                let Some(s) = self.cur().and_then(|d| d.sel_image.clone()) else { return };
                let Some(path) = self.file_dialog().add_filter(tr("Imágenes", "Images"), crate::engine::IMAGE_EXTS).pick_file() else { return };
                match crate::engine::open_image(&path) {
                    Ok(img) => {
                        // la nueva se ajusta al hueco sin deformarse
                        let (bw, bh) = (s.disp[2] - s.disp[0], s.disp[3] - s.disp[1]);
                        let k = (bw / img.width().max(1) as f32).min(bh / img.height().max(1) as f32);
                        let (nw, nh) = (img.width() as f32 * k, img.height() as f32 * k);
                        let r = [s.disp[0] + (bw - nw) / 2.0, s.disp[1] + (bh - nh) / 2.0];
                        self.swap_image(ctx, &s, &img, [r[0], r[1], r[0] + nw, r[1] + nh]);
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            ToolCmd::CropImage => {
                let Some(dv) = self.cur() else { return };
                let Some(s) = dv.sel_image.clone() else { return };
                match dv.doc.image_pixels(s.page, s.pdf).or_else(|| dv.doc.render_area(s.page, s.disp, 200.0)) {
                    Some(img) => self.open_tool(Tool::CropImage { sel: s, img, tex: None, m: [0.0; 4] }),
                    None => self.fail(ctx, tr("No se pudo leer la imagen", "Could not read the image")),
                }
            }
            ToolCmd::OcrArea => self.ocr_area(ctx),
            ToolCmd::LinkEdit(page, index) => {
                let Some(dv) = self.cur_mut() else { return };
                let Some(l) = dv.links().get(page).and_then(|v| v.iter().find(|l| l.index == index).cloned()) else { return };
                let (url, addr, to) = match &l.target {
                    Target::Url(u) => (true, u.clone(), page + 1),
                    Target::Page(p) => (false, String::new(), p + 1),
                    Target::Other => (true, String::new(), page + 1),
                };
                self.open_tool(Tool::Link { page, index: Some(index), rects: vec![l.rect], url, addr, to });
            }
            ToolCmd::LinkOpen(t) => match t {
                Target::Page(p) => self.run(ctx, Cmd::GoToPage(p)),
                Target::Url(u) => {
                    // solo direcciones web y de correo: un PDF no debe poder abrir otra cosa
                    let low = u.trim().to_lowercase();
                    let u = if low.starts_with("www.") { format!("https://{}", u.trim()) } else { u.trim().to_string() };
                    if ["http://", "https://", "mailto:"].iter().any(|s| u.to_lowercase().starts_with(s)) {
                        ctx.open_url(egui::OpenUrl::new_tab(&u));
                        self.say(ctx, format!("{} {u}", tr("Abriendo", "Opening")));
                    } else {
                        self.fail(ctx, format!("{} {u}", tr("Este enlace no es una página web y no se abre:", "This link is not a web page, so it was not opened:")));
                    }
                }
                Target::Other => self.say(ctx, tr("Este enlace abre algo que SlimePDF no sigue", "This link opens something SlimePDF doesn't follow")),
            },
            ToolCmd::LinkText => {
                let Some(dv) = self.cur_mut() else { return };
                let Some(sel) = dv.sel_text else { return };
                let text = dv.selected_text();
                let rects = dv.selection_rects();
                let t = text.trim();
                let addr = if t.starts_with("http") || t.starts_with("www.") { t.to_string() } else { String::new() };
                self.open_tool(Tool::Link { page: sel.page, index: None, rects, url: true, addr, to: sel.page + 1 });
            }
            ToolCmd::FieldDelete => {
                let Some((page, index)) = self.cur_mut().and_then(|d| d.sel_field.take()) else { return };
                self.try_edit(ctx, |ed, _, _| crate::forms::delete(ed, page, index));
            }
            ToolCmd::FormClear => {
                if let Some(n) = self.try_edit(ctx, |ed, std, infos| crate::forms::clear(ed, infos, std)) {
                    self.say(ctx, plural(n, tr("campo vaciado", "field cleared"), tr("campos vaciados", "fields cleared")));
                }
            }
        }
    }

    fn swap_image(&mut self, ctx: &egui::Context, s: &crate::objects::ImgSel, img: &image::DynamicImage, r: [f32; 4]) {
        let done = self.try_edit(ctx, |ed, std, infos| {
            ed.delete_image(s.page, s.op, std)?;
            pagedecor::add_image(ed, s.page, r, img, &infos[s.page])
        });
        if done.is_some() {
            if let Some(dv) = self.cur_mut() {
                let pdf = dv.doc.pages[s.page].rect_to_pdf(r);
                dv.sel_image = Some(crate::objects::ImgSel { page: s.page, op: usize::MAX, pdf, disp: r });
            }
        }
    }

    fn unlock(&mut self, ctx: &egui::Context, pw: &str) -> bool {
        let Some(dv) = self.cur_mut() else { return false };
        let Ok(b) = doctools::unprotect(&dv.doc.bytes, pw) else { return false };
        dv.doc.password = None;
        match dv.doc.replace(b) {
            Ok(()) => self.say(ctx, tr("Contraseña quitada. Guarda el PDF para conservar el cambio.", "Password removed. Save the PDF to keep the change.")),
            Err(e) => self.fail(ctx, e),
        }
        true
    }

    /// Páginas como imagen a 200 ppp, listas para `doctools::rasterize`.
    fn rasters(&self, dv: &DocView, list: &[(usize, Vec<[f32; 4]>)], text: bool) -> Vec<doctools::Raster> {
        list.iter()
            .filter_map(|(p, rects)| {
                let wpx = (dv.doc.pages.get(*p)?.w * 200.0 / 72.0).clamp(200.0, 6000.0) as u32;
                let ci = dv.doc.render_with(*p, wpx, true, true)?;
                let image = image::RgbaImage::from_raw(ci.size[0] as u32, ci.size[1] as u32, ci.pixels.iter().flat_map(|c| c.to_array()).collect())?;
                let chars = Rc::new(if text { dv.doc.chars(*p) } else { Vec::new() });
                Some(doctools::Raster { page: *p, image, rects: rects.clone(), chars })
            })
            .collect()
    }

    /// Reconoce el texto de la zona o la imagen seleccionada y lo copia.
    fn ocr_area(&mut self, ctx: &egui::Context) {
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let Some(dv) = self.cur() else { return };
        let Some((page, r)) = dv.sel_area.or(dv.sel_image.as_ref().map(|s| (s.page, s.disp))) else { return };
        let (bytes, pw) = (dv.doc.bytes.clone(), dv.doc.password.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let all = crate::ocr::languages();
            let mut langs: Vec<String> = ["es", "en"].iter().filter_map(|w| all.iter().find(|l| l.0.to_lowercase().starts_with(w)).map(|l| l.0.clone())).collect();
            if langs.is_empty() {
                langs.extend(all.first().map(|l| l.0.clone()));
            }
            let stop = std::sync::atomic::AtomicBool::new(false);
            let res = crate::ocr::run(pdfium, bytes, pw, &[page], &langs, 300, 1, &stop, None).map(|pages| {
                let mut out = String::new();
                for l in pages.iter().flat_map(|p| &p.lines) {
                    let words: Vec<&str> = l.words.iter().filter(|w| { let (x, y) = ((w.rect[0] + w.rect[2]) / 2.0, (w.rect[1] + w.rect[3]) / 2.0); x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3] }).map(|w| w.text.as_str()).collect();
                    if !words.is_empty() {
                        out += &words.join(" ");
                        out.push('\n');
                    }
                }
                out
            });
            let _ = tx.send(res);
            ctx2.request_repaint();
        });
        self.area_ocr = Some(rx);
        self.say(ctx, tr("Leyendo el texto de la zona…", "Reading the text in the area…"));
    }

    /// Recoge lo que terminan los trabajos en segundo plano (comprimir y leer una zona).
    pub fn poll_tools(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.area_ocr.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.area_ocr = None;
            match r {
                Ok(t) if t.trim().is_empty() => self.say(ctx, tr("No se encontró texto en esa zona", "No text was found in that area")),
                Ok(t) => {
                    let n = t.split_whitespace().count();
                    ctx.copy_text(t.trim_end().to_string());
                    self.say(ctx, format!("{} ({n} {})", tr("Texto copiado al portapapeles", "Text copied to the clipboard"), tr("palabras", "words")));
                }
                Err(e) => self.fail(ctx, e),
            }
        }
        let Some((rx, id)) = &self.compressing else { return };
        let Ok(res) = rx.try_recv() else { return };
        let id = *id;
        self.compressing = None;
        let Some(dv) = self.docs.iter_mut().find(|d| d.id == id) else { return };
        let old = dv.doc.bytes.len();
        match res {
            Ok(b) if b.len() as f32 > old as f32 * 0.98 => self.say(ctx, tr("El PDF ya estaba bien comprimido: se deja como estaba", "The PDF was already well compressed: left as it was")),
            Ok(b) => {
                let new = b.len();
                match dv.doc.replace(b) {
                    Ok(()) => {
                        dv.after_change();
                        self.say(ctx, format!("{} {} → {} (−{} %)", tr("Comprimido:", "Compressed:"), mb(old), mb(new), 100 - new * 100 / old.max(1)));
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            Err(e) => self.fail(ctx, edit_error(&e)),
        }
    }

    // ------------------------------------------------------------ diálogos

    /// Contenido de los diálogos de herramientas. Some(true) = aplicar, Some(false) = cancelar.
    pub fn tool_ui(&mut self, ui: &mut egui::Ui, t: &mut Tool) -> Option<bool> {
        let p = self.pal;
        ui.spacing_mut().item_spacing.y = 7.0;
        match t {
            Tool::Decor(s) => self.decor_ui(ui, s),
            Tool::Split { mode, every, text } => {
                ui.set_width(440.0);
                let n = self.cur().map(|d| d.doc.page_count()).unwrap_or(0);
                ui.horizontal(|ui| {
                    ui.radio_value(mode, 0, tr("Un PDF cada", "One PDF every"));
                    if ui.add(egui::DragValue::new(every).range(1..=n.max(1)).speed(0.1)).changed() {
                        *mode = 0;
                    }
                    ui.label(tr("páginas", "pages"));
                });
                ui.horizontal(|ui| {
                    ui.radio_value(mode, 1, tr("Un PDF por intervalo:", "One PDF per range:"));
                    if ui.add(egui::TextEdit::singleline(text).hint_text("1-3, 4-6, 9").desired_width(170.0)).changed() {
                        *mode = 1;
                    }
                });
                let g = split_groups(*mode, *every, text, n);
                hint(ui, &p, &if g.is_empty() { tr("Escribe los intervalos separados por comas.", "Type the ranges separated by commas.").to_string() } else { format!("{} {} PDF. {}", tr("Saldrán", "This will create"), g.len(), tr("Al continuar se elige la carpeta; el original no cambia.", "You'll pick the folder next; the original is not changed.")) });
                buttons(ui, &p, tr("Dividir…", "Split…"), !g.is_empty())
            }
            Tool::Size { preset, w: wd, h: ht, scale, range } => {
                ui.set_width(420.0);
                head(ui, tr("Papel", "Paper"));
                let custom = tr("Personalizado", "Custom");
                egui::ComboBox::from_id_salt("ps_paper").width(220.0).selected_text(PAPERS.get(*preset).map(|x| x.0).unwrap_or(custom)).show_ui(ui, |ui| {
                    for (i, (n, a, b)) in PAPERS.iter().enumerate() {
                        if ui.selectable_label(*preset == i, format!("{n} · {:.1} × {:.1} cm", a * CM, b * CM)).clicked() {
                            *preset = i;
                            (*wd, *ht) = if *wd > *ht { (*b, *a) } else { (*a, *b) };
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let (mut a, mut b) = (*wd * CM, *ht * CM);
                    let r = ui.add(egui::DragValue::new(&mut a).range(2.0..=200.0).speed(0.05).max_decimals(2).suffix(" cm"));
                    ui.label("×");
                    let r2 = ui.add(egui::DragValue::new(&mut b).range(2.0..=200.0).speed(0.05).max_decimals(2).suffix(" cm"));
                    if r.changed() || r2.changed() {
                        (*wd, *ht) = (a / CM, b / CM);
                        *preset = usize::MAX;
                    }
                    if w::icon_btn(ui, &p, ic::SWAP, 30.0, 17.0, false, true).on_hover_text(tr("Cambiar vertical / horizontal", "Swap portrait / landscape")).clicked() {
                        std::mem::swap(wd, ht);
                    }
                });
                ui.checkbox(scale, tr("Ajustar el contenido al papel nuevo", "Scale the content to the new paper"));
                head(ui, tr("Páginas", "Pages"));
                range.ui(ui, &p);
                buttons(ui, &p, tr("Aplicar", "Apply"), !range.pages().is_empty())
            }
            Tool::Labels { style, prefix, start, from } => {
                ui.set_width(420.0);
                let n = self.cur().map(|d| d.doc.page_count()).unwrap_or(1).max(1);
                hint(ui, &p, tr("Es el número que se ve en las miniaturas y en otros lectores; no se escribe en la página.", "This is the number shown in thumbnails and other readers; it is not written on the page."));
                egui::Grid::new("labels").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
                    ui.label(tr("Desde la página", "From page"));
                    let mut f = *from + 1;
                    ui.add(egui::DragValue::new(&mut f).range(1..=n).speed(0.1));
                    *from = f - 1;
                    ui.end_row();
                    ui.label(tr("Estilo", "Style"));
                    let names = ["1, 2, 3…", "i, ii, iii…", "I, II, III…", "a, b, c…", "A, B, C…", tr("Sin número", "No number")];
                    egui::ComboBox::from_id_salt("lb_style").width(150.0).selected_text(names[(*style).min(5)]).show_ui(ui, |ui| {
                        for (i, s) in names.iter().enumerate() {
                            ui.selectable_value(style, i, *s);
                        }
                    });
                    ui.end_row();
                    ui.label(tr("Prefijo", "Prefix"));
                    ui.add(egui::TextEdit::singleline(prefix).hint_text("A-").desired_width(140.0));
                    ui.end_row();
                    ui.label(tr("Empezar en", "Start at"));
                    ui.add(egui::DragValue::new(start).range(1..=99999).speed(0.1));
                    ui.end_row();
                });
                buttons(ui, &p, tr("Aplicar", "Apply"), true)
            }
            Tool::Compress { level } => {
                ui.set_width(430.0);
                let size = self.cur().map(|d| d.doc.bytes.len()).unwrap_or(0);
                ui.label(format!("{} {}", tr("Tamaño actual:", "Current size:"), mb(size)));
                for (i, (es, en, a, b)) in [
                    ("Calidad alta", "High quality", "Para imprimir. Reduce poco.", "For printing. Reduces a little."),
                    ("Recomendada", "Recommended", "Se ve igual en pantalla.", "Looks the same on screen."),
                    ("Lo más pequeño", "Smallest", "Para enviar por correo; las fotos pierden detalle.", "For e-mailing; photos lose detail."),
                ].into_iter().enumerate() {
                    ui.radio_value(level, i, tr(es, en));
                    ui.indent(("lv", i), |ui| hint(ui, &p, tr(a, b)));
                }
                hint(ui, &p, tr("El texto no pierde calidad: solo se reducen las imágenes y se agrupan los datos.", "Text keeps its quality: only images are reduced and data is packed."));
                buttons(ui, &p, tr("Comprimir", "Compress"), true)
            }
            Tool::Straighten(s) => {
                ui.set_width(560.0);
                if s.stale {
                    let i = s.preview();
                    let ci = egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw());
                    match s.tex.as_mut() {
                        Some(t) => t.set(ci, egui::TextureOptions::LINEAR),
                        None => s.tex = Some(ui.ctx().load_texture("straight", ci, egui::TextureOptions::LINEAR)),
                    }
                    s.stale = false;
                }
                let (iw, ih) = (s.base.width() as f32, s.base.height() as f32);
                let k = (540.0 / iw).min(400.0 / ih);
                let (area, _) = ui.allocate_exact_size(vec2(560.0, ih * k + 12.0), Sense::hover());
                let r = Rect::from_center_size(area.center(), vec2(iw * k, ih * k));
                if let Some(t) = &s.tex {
                    ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                // cuadrícula para comprobar a ojo que ha quedado recta
                let line = Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 130, 255, 70));
                for i in 1..12 {
                    let y = r.min.y + r.height() * i as f32 / 12.0;
                    ui.painter().line_segment([pos2(r.min.x, y), pos2(r.max.x, y)], line);
                }
                for i in 1..8 {
                    let x = r.min.x + r.width() * i as f32 / 8.0;
                    ui.painter().line_segment([pos2(x, r.min.y), pos2(x, r.max.y)], line);
                }
                ui.painter().rect_stroke(r, 0.0, Stroke::new(1.0, p.border), StrokeKind::Outside);
                ui.horizontal(|ui| {
                    ui.label(tr("Giro", "Rotation"));
                    // redondeado: si no, el propio deslizador lo cambiaría y se perdería el automático
                    let was = (s.angle() * 10.0).round() / 10.0;
                    let mut a = was;
                    ui.spacing_mut().slider_width = 300.0;
                    if ui.add(egui::Slider::new(&mut a, -15.0..=15.0).step_by(0.1).fixed_decimals(1).suffix("°")).changed() && (a - was).abs() > 0.05 {
                        s.hand = Some(a);
                        s.stale = true;
                    }
                    let auto = ui.add_enabled(s.hand.is_some(), egui::Button::new(tr("Automático", "Automatic")));
                    crate::widgets::seen(tr("Automático", "Automatic"), auto.rect);
                    if auto.clicked() {
                        s.hand = None;
                        s.stale = true;
                    }
                });
                match s.tilt {
                    None if s.hand.is_none() => hint(ui, &p, tr("No se ve texto con el que medir la inclinación. Puedes girarla a mano.", "There is no text to measure the tilt with. You can rotate it by hand.")),
                    Some(t) if s.hand.is_none() && t.angle.abs() < 0.08 && !(t.perspective && s.photo) => hint(ui, &p, tr("Esta página ya está recta.", "This page is already straight.")),
                    _ => {}
                }
                if s.photo && s.hand.is_none() && s.tilt.is_some_and(|t| t.perspective) && ui.checkbox(&mut s.perspective, tr("Corregir también la perspectiva de la foto", "Also correct the photo's perspective")).changed() {
                    s.stale = true;
                }
                head(ui, tr("Páginas", "Pages"));
                s.range.ui(ui, &p);
                if s.hand.is_none() {
                    hint(ui, &p, tr("Cada página se mide por separado.", "Each page is measured separately."));
                }
                buttons(ui, &p, tr("Enderezar", "Straighten"), !s.range.pages().is_empty())
            }
            Tool::Clean(c) => {
                ui.set_width(440.0);
                hint(ui, &p, tr("Elige qué quitar del archivo. No cambia lo que se ve en las páginas.", "Choose what to remove from the file. What you see on the pages does not change."));
                ui.checkbox(&mut c.meta, tr("Metadatos (autor, programa, fechas, miniaturas)", "Metadata (author, program, dates, thumbnails)"));
                ui.checkbox(&mut c.files, tr("Archivos adjuntos", "Attached files"));
                ui.checkbox(&mut c.scripts, tr("Guiones y acciones automáticas", "Scripts and automatic actions"));
                ui.checkbox(&mut c.comments, tr("Comentarios, marcas y dibujos", "Comments, marks and drawings"));
                ui.checkbox(&mut c.marks, tr("Marcadores", "Bookmarks"));
                buttons(ui, &p, tr("Quitar", "Remove"), c.meta || c.files || c.scripts || c.comments || c.marks)
            }
            Tool::Protect { p: pr, again, open, limits } => {
                ui.set_width(450.0);
                let field = |ui: &mut egui::Ui, s: &mut String, h: &str| {
                    let r = ui.add(egui::TextEdit::singleline(s).password(true).hint_text(h).desired_width(300.0));
                    focus_empty(&r, s);
                };
                ui.checkbox(open, tr("Pedir una contraseña para abrirlo", "Require a password to open it"));
                if *open {
                    field(ui, &mut pr.user, tr("Contraseña", "Password"));
                    field(ui, again, tr("Repítela", "Repeat it"));
                    if !again.is_empty() && *again != pr.user {
                        ui.label(egui::RichText::new(tr("No coinciden", "They don't match")).font(theme::reg(12.0)).color(p.danger));
                    }
                }
                ui.checkbox(limits, tr("Limitar lo que se puede hacer con él", "Limit what can be done with it"));
                if *limits {
                    field(ui, &mut pr.owner, tr("Contraseña de propietario", "Owner password"));
                    ui.checkbox(&mut pr.print, tr("Permitir imprimir", "Allow printing"));
                    ui.checkbox(&mut pr.copy, tr("Permitir copiar texto e imágenes", "Allow copying text and images"));
                    ui.checkbox(&mut pr.edit, tr("Permitir modificar y comentar", "Allow editing and commenting"));
                    if !pr.owner.is_empty() && *open && pr.owner == pr.user {
                        ui.label(egui::RichText::new(tr("Debe ser distinta de la de abrir", "It must differ from the opening one")).font(theme::reg(12.0)).color(p.danger));
                    }
                }
                hint(ui, &p, tr("Cifrado AES de 256 bits. Se aplica al guardar. Si olvidas la contraseña no hay forma de recuperarla.", "256-bit AES encryption, applied when saving. If you forget the password there is no way to recover it."));
                let ready = (*open || *limits) && (!*open || (!pr.user.is_empty() && pr.user == *again)) && (!*limits || (!pr.owner.is_empty() && !(*open && pr.owner == pr.user)));
                buttons(ui, &p, tr("Proteger", "Protect"), ready)
            }
            Tool::Unlock { pw, wrong } => {
                ui.set_width(420.0);
                hint(ui, &p, tr("Escribe la contraseña del documento (la de propietario si solo tiene restricciones).", "Type the document's password (the owner one if it only has restrictions)."));
                let r = ui.add(egui::TextEdit::singleline(pw).password(true).hint_text(tr("Contraseña", "Password")).desired_width(f32::INFINITY));
                if *wrong {
                    ui.label(egui::RichText::new(tr("Contraseña incorrecta", "Wrong password")).font(theme::reg(12.5)).color(p.danger));
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !pw.is_empty();
                buttons(ui, &p, tr("Quitar", "Remove"), !pw.is_empty()).or(enter.then_some(true))
            }
            Tool::Redact { meta } => {
                ui.set_width(440.0);
                let (z, n) = self.cur().map(|d| { let mut v: Vec<usize> = d.redact.iter().map(|r| r.0).collect(); v.dedup(); v.sort(); v.dedup(); (d.redact.len(), v.len()) }).unwrap_or((0, 0));
                ui.label(format!("{} {} {}", plural(z, tr("zona", "area"), tr("zonas", "areas")), tr("en", "on"), plural(n, tr("página", "page"), tr("páginas", "pages"))));
                hint(ui, &p, tr(
                    "Lo que hay debajo se borra del archivo de verdad. Para que no quede rastro, esas páginas se convierten en imagen (200 ppp); el resto de su texto se puede seguir buscando y copiando, pero ya no editar.",
                    "What is underneath is really removed from the file. To leave no trace, those pages become images (200 dpi); the rest of their text can still be searched and copied, but no longer edited.",
                ));
                // el autor y el programa que hizo el PDF quedan en los metadatos aunque se censure
                // el texto de las páginas
                ui.checkbox(meta, tr("Quitar también los metadatos (autor, programa, fechas)", "Also remove metadata (author, program, dates)"));
                hint(ui, &p, tr("Guarda una copia del original si la necesitas.", "Keep a copy of the original if you need it."));
                buttons(ui, &p, tr("Censurar", "Redact"), z > 0)
            }
            Tool::Link { url, addr, to, .. } => {
                ui.set_width(430.0);
                let n = self.cur().map(|d| d.doc.page_count()).unwrap_or(1).max(1);
                ui.radio_value(url, true, tr("Abrir una página web", "Open a web page"));
                let r = ui.add_enabled(*url, egui::TextEdit::singleline(addr).hint_text("https://…").desired_width(f32::INFINITY));
                focus_empty(&r, addr);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    ui.radio_value(url, false, tr("Ir a la página", "Go to page"));
                    if ui.add(egui::DragValue::new(to).range(1..=n).speed(0.1)).changed() {
                        *url = false;
                    }
                    ui.label(egui::RichText::new(format!("/ {n}")).color(p.muted));
                });
                let ready = !*url || addr.trim().len() > 3;
                buttons(ui, &p, tr("Aceptar", "OK"), ready).or((enter && ready).then_some(true))
            }
            Tool::Sign { strokes, color, width, .. } => {
                ui.set_width(520.0);
                hint(ui, &p, tr("Dibuja tu firma con el ratón o el lápiz. Al aceptar, haz clic en la página para ponerla.", "Draw your signature with the mouse or pen. After accepting, click on the page to place it."));
                let (r, resp) = ui.allocate_exact_size(vec2(520.0, 190.0), Sense::click_and_drag());
                ui.painter().rect_filled(r, 8.0, Color32::WHITE);
                ui.painter().rect_stroke(r, 8.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
                let y = r.max.y - 44.0;
                ui.painter().line_segment([pos2(r.min.x + 28.0, y), pos2(r.max.x - 28.0, y)], Stroke::new(1.0, Color32::from_gray(205)));
                let at = |q: Pos2| [(q.x - r.min.x).clamp(2.0, 518.0), (q.y - r.min.y).clamp(2.0, 188.0)];
                if resp.drag_started() {
                    let o = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
                    strokes.push(o.map(at).into_iter().collect());
                }
                if resp.dragged() {
                    let moves: Vec<Pos2> = ui.input(|i| i.events.iter().filter_map(|e| if let egui::Event::PointerMoved(q) = e { Some(*q) } else { None }).collect());
                    if let Some(s) = strokes.last_mut() {
                        s.extend(moves.into_iter().map(at));
                    }
                }
                let ink = Color32::from_rgb(color[0], color[1], color[2]);
                for s in strokes.iter() {
                    for q in s.windows(2) {
                        ui.painter().line_segment([r.min + vec2(q[0][0], q[0][1]), r.min + vec2(q[1][0], q[1][1])], Stroke::new(*width, ink));
                    }
                }
                let mut image = false;
                ui.horizontal(|ui| {
                    for c in [[25u8, 45, 120], [20, 20, 20], [140, 30, 60]] {
                        let (q, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                        ui.painter().circle_filled(q.center(), 8.0, Color32::from_rgb(c[0], c[1], c[2]));
                        if *color == c {
                            ui.painter().circle_stroke(q.center(), 11.0, Stroke::new(1.5, p.accent));
                        }
                        if resp.clicked() {
                            *color = c;
                        }
                    }
                    ui.spacing_mut().slider_width = 90.0;
                    ui.add(egui::Slider::new(width, 1.0..=5.0).show_value(false)).on_hover_text(tr("Grosor", "Thickness"));
                    if ui.button(tr("Borrar", "Clear")).clicked() {
                        strokes.clear();
                    }
                    if ui.button(tr("Usar una imagen…", "Use an image…")).on_hover_text(tr("Una foto o un escaneo de tu firma; se le quita el fondo blanco", "A photo or scan of your signature; the white background is removed")).clicked() {
                        image = true;
                    }
                });
                if image {
                    self.sign_image(ui.ctx(), t);
                    return self.dialog_done.take();
                }
                let Tool::Sign { strokes, .. } = t else { return None };
                buttons(ui, &p, tr("Aceptar", "OK"), strokes.iter().any(|s| s.len() > 2))
            }
            Tool::CropImage { img, tex, m, .. } => {
                ui.set_width(560.0);
                let (iw, ih) = (img.width() as f32, img.height() as f32);
                let t = tex.get_or_insert_with(|| {
                    let s = image::imageops::thumbnail(img, (iw * (1100.0 / iw.max(ih)).min(1.0)) as u32, (ih * (1100.0 / iw.max(ih)).min(1.0)) as u32);
                    ui.ctx().load_texture("crop_img", egui::ColorImage::from_rgba_unmultiplied([s.width() as usize, s.height() as usize], s.as_raw()), egui::TextureOptions::LINEAR)
                });
                let k = (540.0 / iw).min(400.0 / ih);
                let (area, _) = ui.allocate_exact_size(vec2(560.0, ih * k + 16.0), Sense::hover());
                let r = Rect::from_center_size(area.center(), vec2(iw * k, ih * k));
                ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                let keep = Rect::from_min_max(r.min + vec2(m[0] * r.width(), m[1] * r.height()), r.max - vec2(m[2] * r.width(), m[3] * r.height()));
                let dim = Color32::from_black_alpha(140);
                for q in [Rect::from_min_max(r.min, pos2(r.max.x, keep.min.y)), Rect::from_min_max(pos2(r.min.x, keep.max.y), r.max), Rect::from_min_max(pos2(r.min.x, keep.min.y), pos2(keep.min.x, keep.max.y)), Rect::from_min_max(pos2(keep.max.x, keep.min.y), pos2(r.max.x, keep.max.y))] {
                    ui.painter().rect_filled(q, 0.0, dim);
                }
                let blue = Color32::from_rgb(70, 130, 255);
                ui.painter().rect_stroke(keep, 0.0, Stroke::new(1.5, blue), StrokeKind::Inside);
                for (i, c) in crate::viewer::handle_points(keep).into_iter().enumerate() {
                    let resp = ui.interact(Rect::from_center_size(c, vec2(18.0, 18.0)), ui.scope_id().with(("ci", i)), Sense::drag());
                    ui.painter().circle_filled(c, 5.0, Color32::WHITE);
                    ui.painter().circle_stroke(c, 5.0, Stroke::new(1.5, blue));
                    let d = resp.drag_delta() / r.size();
                    if matches!(i, 0 | 2 | 6) { m[0] = (m[0] + d.x).clamp(0.0, 0.95 - m[2]); }
                    if matches!(i, 1 | 3 | 7) { m[2] = (m[2] - d.x).clamp(0.0, 0.95 - m[0]); }
                    if matches!(i, 0 | 1 | 4) { m[1] = (m[1] + d.y).clamp(0.0, 0.95 - m[3]); }
                    if matches!(i, 2 | 3 | 5) { m[3] = (m[3] - d.y).clamp(0.0, 0.95 - m[1]); }
                }
                buttons(ui, &p, tr("Recortar", "Crop"), m.iter().any(|v| *v > 0.001))
            }
        }
    }

    /// Firma a partir de una foto: lo blanco se vuelve transparente.
    fn sign_image(&mut self, ctx: &egui::Context, t: &Tool) {
        let Tool::Sign { field, .. } = t else { return };
        let Some(path) = self.file_dialog().add_filter(tr("Imágenes", "Images"), crate::engine::IMAGE_EXTS).pick_file() else { return };
        match crate::engine::open_image(&path) {
            Ok(i) => {
                let mut i = i.thumbnail(1200, 1200).to_rgba8();
                for q in i.pixels_mut() {
                    let l = (q[0] as f32 * 0.3 + q[1] as f32 * 0.59 + q[2] as f32 * 0.11).max(1.0);
                    let a = ((235.0 - l) / 90.0).clamp(0.0, 1.0);
                    q[3] = (q[3] as f32 * a) as u8;
                }
                self.dialog_done = Some(false);
                self.place_sign(ctx, Spec::Image(image::DynamicImage::ImageRgba8(i)), *field);
            }
            Err(e) => self.fail(ctx, e),
        }
    }

    /// Pone la firma en su campo, o la deja lista para ponerla con un clic.
    fn place_sign(&mut self, ctx: &egui::Context, spec: Spec, field: Option<(usize, [f32; 4])>) {
        let Some((page, r)) = field else {
            self.arm(ctx, spec, false);
            return;
        };
        let at = [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
        let done = self.try_edit(ctx, |ed, std, infos| {
            let info = &infos[page];
            let i = crate::shapes::stamp(ed, page, at, &spec, info, std)?;
            // se ajusta al hueco del campo
            let (sw, sh) = spec.size(std);
            let k = ((r[2] - r[0]) / sw).min((r[3] - r[1]) / sh);
            let (hw, hh) = (sw * k / 2.0, sh * k / 2.0);
            let q = vec![[at[0] - hw, at[1] - hh], [at[0] + hw, at[1] - hh], [at[0] + hw, at[1] + hh], [at[0] - hw, at[1] + hh]];
            let s = crate::shapes::Shape { kind: crate::shapes::Kind::Stamp, strokes: vec![q], rot: 0.0, style: Default::default(), text: String::new(), external: false };
            crate::shapes::put(ed, page, Some(i), &s, info, std)
        });
        if let (Some(i), Some(dv)) = (done, self.cur_mut()) {
            dv.sel_shape = Some((page, i));
        }
    }

    pub fn sign_field(&mut self, page: usize, r: [f32; 4]) {
        self.open_tool(Tool::Sign { strokes: Vec::new(), color: [25, 45, 120], width: 2.2, field: Some((page, r)) });
    }

    pub fn new_link(&mut self, page: usize, r: [f32; 4]) {
        if r[2] - r[0] > 3.0 && r[3] - r[1] > 3.0 {
            self.open_tool(Tool::Link { page, index: None, rects: vec![r], url: true, addr: String::new(), to: page + 1 });
        }
    }

    fn decor_ui(&mut self, ui: &mut egui::Ui, s: &mut DecorState) -> Option<bool> {
        let p = self.pal;
        ui.set_width(800.0);
        let snap = |d: &Decor| (d.text.clone(), d.slots.clone(), [d.size, d.opacity, d.angle, d.scale, d.margin], d.color, (d.tile, d.above, d.start, d.digits), d.image.as_ref().map(Rc::as_ptr));
        let before = snap(&s.d);
        let tall = (ui.ctx().content_rect().height() - 240.0).clamp(320.0, 540.0);
        let mut pick = false;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(370.0);
                egui::ScrollArea::vertical().id_salt("decor").max_height(tall).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_width(352.0);
                    let d = &mut s.d;
                    match d.kind {
                        DecorKind::Watermark => {
                            let mut img = d.image.is_some();
                            if ui.radio(!img, tr("Texto", "Text")).clicked() {
                                d.image = None;
                                img = false;
                            }
                            if ui.radio(img, tr("Imagen…", "Image…")).clicked() {
                                pick = true;
                            }
                            if img {
                                ui.horizontal(|ui| {
                                    ui.label(tr("Tamaño", "Size"));
                                    let mut v = d.scale * 100.0;
                                    ui.add(egui::Slider::new(&mut v, 5.0..=100.0).suffix(" %").max_decimals(0));
                                    d.scale = v / 100.0;
                                });
                            } else {
                                ui.add(egui::TextEdit::multiline(&mut d.text).desired_rows(2).desired_width(f32::INFINITY));
                                ui.horizontal(|ui| {
                                    ui.label(tr("Tamaño", "Size"));
                                    ui.add(egui::DragValue::new(&mut d.size).range(6.0..=400.0).suffix(" pt"));
                                    ui.label(tr("Color", "Color"));
                                    color_btn(ui, &mut d.color);
                                });
                            }
                            ui.horizontal(|ui| {
                                ui.label(tr("Giro", "Rotation"));
                                ui.add(egui::Slider::new(&mut d.angle, -90.0..=90.0).suffix("°").max_decimals(0));
                            });
                            ui.checkbox(&mut d.tile, tr("Repetir por toda la página", "Repeat across the page"));
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut d.above, true, tr("Encima del contenido", "Above the content"));
                                ui.selectable_value(&mut d.above, false, tr("Detrás", "Behind"));
                            });
                        }
                        DecorKind::Background => {
                            let img = d.image.is_some();
                            ui.horizontal(|ui| {
                                if ui.radio(!img, tr("Color", "Color")).clicked() {
                                    d.image = None;
                                }
                                color_btn(ui, &mut d.color);
                                if ui.radio(img, tr("Imagen…", "Image…")).clicked() {
                                    pick = true;
                                }
                            });
                            hint(ui, &p, tr("El fondo va detrás del contenido. En páginas escaneadas no se ve: la imagen las cubre enteras.", "The background goes behind the content. On scanned pages it won't show: the image covers them."));
                        }
                        DecorKind::Header => {
                            let names = [tr("Izquierda", "Left"), tr("Centro", "Center"), tr("Derecha", "Right")];
                            for (row, title) in [(0, tr("Encabezado", "Header")), (3, tr("Pie de página", "Footer"))] {
                                head(ui, title);
                                for (i, n) in names.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.add_sized(vec2(70.0, 20.0), egui::Label::new(egui::RichText::new(*n).font(theme::reg(12.5)).color(p.muted)));
                                        ui.add(egui::TextEdit::singleline(&mut d.slots[row + i]).desired_width(255.0));
                                    });
                                }
                            }
                            hint(ui, &p, tr("{n} = número de página, {total} = total de páginas, {fecha} = fecha de hoy, {archivo} = nombre del PDF.", "{n} = page number, {total} = total pages, {date} = today's date, {file} = PDF name."));
                            egui::Grid::new("hf").num_columns(4).spacing([10.0, 7.0]).show(ui, |ui| {
                                ui.label(tr("Empezar en", "Start at"));
                                ui.add(egui::DragValue::new(&mut d.start).range(0..=9_999_999));
                                ui.label(tr("Cifras", "Digits"));
                                ui.add(egui::DragValue::new(&mut d.digits).range(1..=12).speed(0.05));
                                ui.end_row();
                                ui.label(tr("Tamaño", "Size"));
                                ui.add(egui::DragValue::new(&mut d.size).range(4.0..=72.0).suffix(" pt"));
                                ui.label(tr("Margen", "Margin"));
                                let mut m = d.margin * CM;
                                ui.add(egui::DragValue::new(&mut m).range(0.2..=10.0).speed(0.02).max_decimals(2).suffix(" cm"));
                                d.margin = m / CM;
                                ui.end_row();
                                ui.label(tr("Color", "Color"));
                                color_btn(ui, &mut d.color);
                                ui.end_row();
                            });
                        }
                    }
                    if d.kind != DecorKind::Header {
                        ui.horizontal(|ui| {
                            ui.label(tr("Opacidad", "Opacity"));
                            let mut v = (d.opacity * 100.0).round();
                            if ui.add(egui::Slider::new(&mut v, 5.0..=100.0).suffix(" %").max_decimals(0)).changed() {
                                d.opacity = v / 100.0;
                            }
                        });
                    }
                    head(ui, tr("Páginas", "Pages"));
                    s.range.ui(ui, &p);
                });
            });
            ui.add_space(12.0);
            // vista previa: el resultado de verdad sobre una copia de la página
            ui.vertical(|ui| {
                let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
                ui.painter().rect_filled(area, 8.0, p.canvas);
                if let Some(t) = &s.tex {
                    let [tw, th] = t.size();
                    let k = ((area.width() - 28.0) / tw as f32).min((area.height() - 28.0) / th as f32);
                    let r = Rect::from_center_size(area.center(), vec2(tw as f32 * k, th as f32 * k));
                    ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    ui.painter().rect_stroke(r, 0.0, Stroke::new(1.0, p.border), StrokeKind::Outside);
                }
            });
        });
        if pick {
            if let Some(path) = self.file_dialog().add_filter(tr("Imágenes", "Images"), crate::engine::IMAGE_EXTS).pick_file() {
                match crate::engine::open_image(&path) {
                    Ok(i) => s.d.image = Some(Rc::new(i)),
                    Err(e) => self.fail(ui.ctx(), e),
                }
            }
        }
        let after = snap(&s.d);
        s.stale |= before != after;
        // se rehace al soltar el ratón: con una imagen grande cada vez cuesta
        if s.stale && !ui.input(|i| i.pointer.any_down()) {
            s.stale = false;
            let (total, name) = self.cur().map(|d| (d.doc.page_count(), d.doc.name.clone())).unwrap_or((1, String::new()));
            if let (Some(b), Ok(pdfium)) = (&s.base, self.pdfium.clone()) {
                if let Ok(mut m) = crate::engine::Doc::from_bytes(pdfium, b.bytes.clone(), None, String::new(), None) {
                    let infos = m.pages.clone();
                    let mut d = s.d.clone();
                    d.start += s.range.pages().iter().position(|x| *x == s.range.current).unwrap_or(0);
                    if m.edit(|ed, std| pagedecor::apply(ed, &[0], &infos, &d, &name, total, std)).is_ok() {
                        s.tex = m.render(0, 760).map(|i| ui.ctx().load_texture("decor", i, egui::TextureOptions::LINEAR));
                    }
                }
            }
        }
        // quitar lo que ya hubiera
        let kind = s.d.kind;
        let mut gone = false;
        ui.add_space(8.0);
        if ui.link(tr("Quitar los que ya tiene el documento", "Remove the ones already in the document")).clicked() {
            gone = true;
        }
        if gone {
            let ctx = ui.ctx().clone();
            let pages = s.range.pages();
            if let Some(n) = self.try_edit(&ctx, |ed, _, _| pagedecor::remove(ed, &pages, kind)) {
                self.say(&ctx, format!("{} {}", tr("Quitado de", "Removed from"), plural(n, tr("página", "page"), tr("páginas", "pages"))));
            }
            return Some(false);
        }
        let empty = match kind {
            DecorKind::Watermark => s.d.image.is_none() && s.d.text.trim().is_empty(),
            DecorKind::Header => s.d.slots.iter().all(|x| x.trim().is_empty()),
            _ => false,
        };
        buttons(ui, &p, tr("Aplicar", "Apply"), !empty && !s.range.pages().is_empty())
    }

    /// Hace lo elegido en el diálogo. Devuelve el diálogo si hay que seguir en él.
    pub fn tool_apply(&mut self, ctx: &egui::Context, t: Tool) -> Option<Tool> {
        match t {
            Tool::Decor(s) => {
                let (total, name) = self.cur().map(|d| (d.doc.page_count(), d.doc.name.trim_end_matches(".pdf").to_string())).unwrap_or((1, String::new()));
                let pages = s.range.pages();
                if self.try_edit(ctx, |ed, std, infos| pagedecor::apply(ed, &pages, infos, &s.d, &name, total, std)).is_some() {
                    self.say(ctx, format!("{} {}", tr("Aplicado a", "Applied to"), plural(pages.len(), tr("página", "page"), tr("páginas", "pages"))));
                }
            }
            Tool::Split { mode, every, text } => {
                let Some(dir) = self.file_dialog().pick_folder() else { return Some(Tool::Split { mode, every, text }) };
                let Some(dv) = self.cur() else { return None };
                let groups = split_groups(mode, every, &text, dv.doc.page_count());
                match split_to(&dv.doc, &groups, &dir) {
                    Ok(n) => self.say(ctx, format!("{n} {} {}", tr("PDF guardados en", "PDFs saved in"), dir.display())),
                    Err(e) => self.fail(ctx, e),
                }
            }
            Tool::Size { w, h, scale, range, .. } => {
                let pages = range.pages();
                self.try_edit(ctx, |ed, _, infos| doctools::resize_pages(ed, &pages, infos, w, h, scale));
            }
            Tool::Labels { style, prefix, start, from } => {
                let s = ["D", "r", "R", "a", "A", ""][style.min(5)];
                self.try_edit(ctx, |ed, _, _| doctools::set_labels(ed, from, s, &prefix, start));
            }
            Tool::Compress { level } => {
                let Some(dv) = self.cur() else { return None };
                let (bytes, id) = (dv.doc.bytes.clone(), dv.id);
                let (max, q) = LEVELS[level.min(2)];
                let (tx, rx) = std::sync::mpsc::channel();
                let ctx2 = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(doctools::compress(&bytes, max, q));
                    ctx2.request_repaint();
                });
                self.compressing = Some((rx, id));
                self.say(ctx, tr("Comprimiendo…", "Compressing…"));
            }
            Tool::Clean(c) => {
                if self.try_edit(ctx, |ed, _, _| doctools::clean(ed, c)).is_some() {
                    self.say(ctx, tr("Datos ocultos quitados. Guarda el PDF para conservar el cambio.", "Hidden data removed. Save the PDF to keep the change."));
                }
            }
            Tool::Protect { mut p, open, limits, .. } => {
                if !open {
                    p.user.clear();
                }
                if !limits {
                    p.owner.clear();
                    (p.print, p.copy, p.edit) = (true, true, true);
                }
                let Some(dv) = self.cur_mut() else { return None };
                if doctools::is_protected(&dv.doc.bytes) {
                    self.fail(ctx, tr("Este PDF ya está protegido: quítale antes la contraseña", "This PDF is already protected: remove its password first"));
                    return None;
                }
                dv.doc.protect = Some(p);
                dv.doc.dirty = true;
                self.say(ctx, tr("Listo: el PDF se protegerá al guardarlo (Ctrl+S)", "Done: the PDF will be protected when you save it (Ctrl+S)"));
            }
            Tool::Unlock { pw, .. } => {
                if !self.unlock(ctx, &pw) {
                    return Some(Tool::Unlock { pw, wrong: true });
                }
            }
            Tool::Redact { meta } => {
                let Some(dv) = self.cur_mut() else { return None };
                let zones = std::mem::take(&mut dv.redact);
                let mut by: Vec<(usize, Vec<[f32; 4]>)> = Vec::new();
                for (k, r) in &zones {
                    match by.iter_mut().find(|x| x.0 == *k) {
                        Some(x) => x.1.push(*r),
                        None => by.push((*k, vec![*r])),
                    }
                }
                let Some(dv) = self.cur() else { return None };
                let list = self.rasters(dv, &by, true);
                if list.len() != by.len() {
                    if let Some(dv) = self.cur_mut() {
                        dv.redact = zones;
                    }
                    self.fail(ctx, tr("No se pudo dibujar alguna página: no se cambió nada", "Some page could not be rendered: nothing was changed"));
                    return None;
                }
                let done = self
                    .try_edit(ctx, |ed, std, infos| {
                        let r = doctools::rasterize(ed, list, infos, std)?;
                        if meta {
                            doctools::clean(ed, doctools::Clean { meta: true, files: false, scripts: false, comments: false, marks: false })?;
                        }
                        Ok(r)
                    })
                    .is_some();
                if let Some(dv) = self.cur_mut() {
                    dv.draw_tool = None;
                    if !done {
                        dv.redact = zones;
                    }
                }
                if done {
                    self.say(ctx, tr("Censura aplicada. Guarda el PDF para conservarla.", "Redaction applied. Save the PDF to keep it."));
                }
            }
            Tool::Link { page, index, rects, url, addr, to } => {
                if let Some(dv) = self.cur_mut() {
                    dv.draw_tool = None;
                }
                let target = if url {
                    let a = addr.trim().to_string();
                    let low = a.to_lowercase();
                    // «ejemplo.com» → «https://ejemplo.com»; «yo@correo.com» → «mailto:…»
                    Target::Url(if low.contains("://") || low.starts_with("mailto:") { a } else if a.contains('@') && !a.contains('/') { format!("mailto:{a}") } else { format!("https://{a}") })
                } else {
                    Target::Page(to.saturating_sub(1))
                };
                self.try_edit(ctx, |ed, _, infos| {
                    let info = infos.get(page).ok_or("page")?;
                    for r in &rects {
                        doctools::put_link(ed, page, index, info.rect_to_pdf(*r), &target)?;
                    }
                    Ok(())
                });
                if let Some(dv) = self.cur_mut() {
                    dv.sel_text = None;
                }
            }
            Tool::Straighten(s) => self.start_straighten(ctx, s.range.pages(), s.hand, s.perspective),
            Tool::Sign { strokes, color, width, field } => self.place_sign(ctx, Spec::Ink { strokes, color, width }, field),
            Tool::CropImage { sel, img, m, .. } => {
                let (iw, ih) = (img.width() as f32, img.height() as f32);
                let (x, y) = ((m[0] * iw) as u32, (m[1] * ih) as u32);
                let (cw, ch) = (((1.0 - m[0] - m[2]) * iw).max(1.0) as u32, ((1.0 - m[1] - m[3]) * ih).max(1.0) as u32);
                let cut = image::imageops::crop_imm(&img, x, y, cw, ch).to_image();
                let d = sel.disp;
                let (bw, bh) = (d[2] - d[0], d[3] - d[1]);
                let r = [d[0] + m[0] * bw, d[1] + m[1] * bh, d[2] - m[2] * bw, d[3] - m[3] * bh];
                self.swap_image(ctx, &sel, &image::DynamicImage::ImageRgba8(cut), r);
            }
        }
        None
    }

    // ------------------------------------------------------------ campos de formulario

    pub fn field_add(&mut self, ctx: &egui::Context, page: usize, r: [f32; 4], kind: FieldKind) {
        if let Some(i) = self.try_edit(ctx, |ed, std, infos| crate::forms::add(ed, page, r, kind, &infos[page], std)) {
            if let Some(dv) = self.cur_mut() {
                // las casillas y opciones suelen ponerse varias seguidas
                if !matches!(kind, FieldKind::Check | FieldKind::Radio) {
                    dv.draw_tool = None;
                }
                dv.sel_field = Some((page, i));
                dv.show_props = true;
            }
        }
    }

    pub fn field_value(&mut self, ctx: &egui::Context, page: usize, index: usize, value: String) {
        let Some(f) = self.cur_mut().and_then(|d| d.fields().get(page).and_then(|v| v.iter().find(|f| f.index == index).cloned())) else { return };
        self.try_edit(ctx, |ed, std, infos| crate::forms::set_value(ed, page, &f, &value, infos, std));
    }

    pub fn field_set(&mut self, ctx: &egui::Context, page: usize, f: Field) {
        let i = f.index;
        self.try_edit(ctx, |ed, std, infos| crate::forms::update(ed, page, &f, &infos[page], std));
        if let Some(dv) = self.cur_mut() {
            dv.sel_field = Some((page, i));
        }
    }
}

fn split_groups(mode: u8, every: usize, text: &str, n: usize) -> Vec<Vec<usize>> {
    if mode == 0 {
        return (0..n).collect::<Vec<_>>().chunks(every.max(1)).map(|c| c.to_vec()).collect();
    }
    text.split([',', ';']).map(|t| parse_pages(t.trim(), n)).filter(|v| !v.is_empty()).collect()
}

/// Guarda cada grupo de páginas en su propio PDF, sin pisar archivos que ya existan.
pub fn split_to(doc: &crate::engine::Doc, groups: &[Vec<usize>], dir: &std::path::Path) -> crate::engine::Res<usize> {
    let stem = doc.name.trim_end_matches(".pdf");
    for g in groups {
        let bytes = doc.extract(g)?;
        let tag = if g.len() == 1 { format!("{}", g[0] + 1) } else { format!("{}-{}", g[0] + 1, g[g.len() - 1] + 1) };
        let mut path = dir.join(format!("{stem} - {} {tag}.pdf", tr("pág.", "p.")));
        let mut k = 2;
        while path.exists() {
            path = dir.join(format!("{stem} - {} {tag} ({k}).pdf", tr("pág.", "p.")));
            k += 1;
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    }
    Ok(groups.len())
}

// ---------------------------------------------------------------- enlaces y marcadores en el visor

impl DocView {
    pub fn links(&mut self) -> Rc<Vec<Vec<Link>>> {
        if let Some((rev, v)) = &self.links_cache {
            if *rev == self.doc.revision {
                return v.clone();
            }
        }
        let v = Rc::new(self.doc.links().unwrap_or_default());
        self.links_cache = Some((self.doc.revision, v.clone()));
        v
    }

    pub fn bookmarks(&mut self) -> Rc<Vec<Bookmark>> {
        if let Some((rev, v)) = &self.books_cache {
            if *rev == self.doc.revision {
                return v.clone();
            }
        }
        let v = Rc::new(crate::pdfedit::Editor::open(&self.doc.bytes).map(|e| doctools::bookmarks(&e)).unwrap_or_default());
        self.books_cache = Some((self.doc.revision, v.clone()));
        v
    }

    pub fn link_at(&mut self, page: usize, pt: (f32, f32)) -> Option<Link> {
        self.links().get(page)?.iter().rev().find(|l| pt.0 >= l.rect[0] && pt.0 <= l.rect[2] && pt.1 >= l.rect[1] && pt.1 <= l.rect[3]).cloned()
    }
}

/// Panel «Marcadores».
pub fn bookmarks_ui(ui: &mut egui::Ui, p: &Palette, dv: &mut DocView, cmds: &mut Vec<Cmd>) {
    let list = dv.bookmarks();
    let mut push = |c: ToolCmd| cmds.push(Cmd::Tool(c));
    ui.horizontal(|ui| {
        if w::icon_btn(ui, p, ic::BOOKMARK_SIMPLE, 30.0, 17.0, false, true).on_hover_text(tr("Añadir un marcador a esta página", "Add a bookmark to this page")).clicked() {
            push(ToolCmd::AddBookmark);
        }
        ui.label(egui::RichText::new(tr("Añade la página actual, o el texto seleccionado", "Adds the current page, or the selected text")).font(theme::reg(11.5)).color(p.muted));
    });
    ui.add_space(4.0);
    if list.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(ic::BOOKMARK_SIMPLE).font(theme::icon(34.0)).color(p.accent));
            ui.label(egui::RichText::new(tr("Este PDF no tiene marcadores", "This PDF has no bookmarks")).font(theme::semi(13.0)));
        });
        return;
    }
    let mut new: Option<Vec<Bookmark>> = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        for (i, b) in list.iter().enumerate() {
            let indent = b.level.min(8) as f32 * 14.0 + 6.0;
            if dv.book_edit.as_ref().map(|e| e.0) == Some(i) {
                let mut done = None;
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    if let Some((_, t)) = dv.book_edit.as_mut() {
                        let r = ui.add(egui::TextEdit::singleline(t).desired_width(f32::INFINITY));
                        if r.lost_focus() {
                            done = Some(!ui.input(|i| i.key_pressed(egui::Key::Escape)));
                        } else if !r.has_focus() {
                            r.request_focus();
                            // con todo seleccionado: lo que se escriba sustituye al nombre
                            let mut st = egui::text_edit::TextEditState::load(ui.ctx(), r.id).unwrap_or_default();
                            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(t.chars().count()))));
                            st.store(ui.ctx(), r.id);
                        }
                    }
                });
                if let Some(ok) = done {
                    if let Some((_, t)) = dv.book_edit.take().filter(|e| ok && !e.1.trim().is_empty() && e.1 != b.title) {
                        let mut l = list.as_ref().clone();
                        l[i].title = t;
                        new = Some(l);
                    }
                }
                continue;
            }
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
            let here = b.page == Some(dv.current);
            if resp.hovered() || here {
                ui.painter().rect_filled(r, 6.0, if here { p.accent_soft } else { p.hover });
            }
            let num = b.page.map(|x| (x + 1).to_string()).unwrap_or_default();
            let nw = w::text_width(ui, &num, theme::reg(11.5));
            let title = w::elide(ui, if b.title.is_empty() { "—" } else { &b.title }, theme::reg(13.0), r.width() - indent - nw - 20.0);
            ui.painter().text(pos2(r.min.x + indent, r.center().y), egui::Align2::LEFT_CENTER, title, theme::reg(13.0), p.text);
            ui.painter().text(pos2(r.max.x - 8.0, r.center().y), egui::Align2::RIGHT_CENTER, num, theme::reg(11.5), p.muted);
            if resp.clicked() {
                if let Some(x) = b.page {
                    dv.goto_page = Some(x);
                    dv.thumbs_follow = true;
                }
            }
            if resp.double_clicked() {
                dv.book_edit = Some((i, b.title.clone()));
            }
            resp.on_hover_text(&b.title).context_menu(|ui| {
                ui.set_min_width(210.0);
                let kids = list[i + 1..].iter().take_while(|x| x.level > b.level).count();
                if w::menu_item(ui, p, ic::PENCIL_SIMPLE, tr("Cambiar el nombre", "Rename"), "", true) {
                    dv.book_edit = Some((i, b.title.clone()));
                    ui.close();
                }
                if w::menu_item(ui, p, ic::MAP_PIN, tr("Llevar a la página actual", "Point to the current page"), "", true) {
                    let mut l = list.as_ref().clone();
                    l[i].aim(dv.current);
                    new = Some(l);
                    ui.close();
                }
                let can = i > 0 && list[i - 1].level >= b.level;
                if w::menu_item(ui, p, ic::ARROW_RIGHT, tr("Meter dentro del anterior", "Nest under the previous"), "", can) {
                    let mut l = list.as_ref().clone();
                    l[i..=i + kids].iter_mut().for_each(|x| x.level += 1);
                    new = Some(l);
                    ui.close();
                }
                if w::menu_item(ui, p, ic::ARROW_LEFT, tr("Sacar un nivel", "Move out one level"), "", b.level > 0) {
                    let mut l = list.as_ref().clone();
                    l[i..=i + kids].iter_mut().for_each(|x| x.level -= 1);
                    new = Some(l);
                    ui.close();
                }
                if w::menu_item(ui, p, ic::TRASH, if kids > 0 { tr("Eliminar con los que contiene", "Delete with its children") } else { tr("Eliminar", "Delete") }, "", true) {
                    let mut l = list.as_ref().clone();
                    l.drain(i..=i + kids);
                    new = Some(l);
                    ui.close();
                }
            });
        }
    });
    if let Some(l) = new {
        push(ToolCmd::Bookmarks(l));
    }
}

/// Panel «Campos»: los del formulario, por página.
pub fn fields_ui(ui: &mut egui::Ui, p: &Palette, dv: &mut DocView) {
    let all = dv.fields();
    if all.iter().all(|v| v.is_empty()) {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(ic::TEXTBOX).font(theme::icon(34.0)).color(p.accent));
            ui.label(egui::RichText::new(tr("Este PDF no tiene campos", "This PDF has no fields")).font(theme::semi(13.0)));
            ui.label(egui::RichText::new(tr("Añádelos desde la pestaña Formulario.", "Add them from the Form tab.")).font(theme::reg(12.0)).color(p.muted));
        });
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (k, v) in all.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(format!("{} {}", tr("Página", "Page"), k + 1)).font(theme::semi(12.0)).color(p.muted));
            for f in v {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                let on = dv.sel_field == Some((k, f.index));
                if on || resp.hovered() {
                    ui.painter().rect_filled(r, 6.0, if on { p.accent_soft } else { p.hover });
                }
                let val = match f.kind {
                    FieldKind::Check | FieldKind::Radio => if f.checked() { tr("marcada", "checked").to_string() } else { "—".into() },
                    _ if f.value.is_empty() => "—".into(),
                    _ => f.value.clone(),
                };
                ui.painter().text(r.min + vec2(8.0, 11.0), egui::Align2::LEFT_CENTER, w::elide(ui, &f.name, theme::reg(13.0), r.width() - 16.0), theme::reg(13.0), p.text);
                ui.painter().text(r.min + vec2(8.0, 27.0), egui::Align2::LEFT_CENTER, w::elide(ui, &format!("{} · {val}", f.kind.label()), theme::reg(11.5), r.width() - 16.0), theme::reg(11.5), p.muted);
                if resp.clicked() {
                    dv.goto_page = Some(k);
                    dv.sel_field = Some((k, f.index));
                }
            }
        }
    });
}

/// Propiedades del campo seleccionado.
pub fn field_props(ui: &mut egui::Ui, p: &Palette, page: usize, f: &Field, cmds: &mut Vec<Cmd>) {
    let id = egui::Id::unique(("field_props", page, f.index));
    let mut e: Field = ui.data_mut(|d| d.get_temp::<(Field, Field)>(id)).filter(|(base, _)| base == f).map(|x| x.1).unwrap_or_else(|| f.clone());
    let mut apply = false;
    let lab = |ui: &mut egui::Ui, t: &str| {
        ui.add_space(6.0);
        ui.label(egui::RichText::new(t).font(theme::reg(12.0)).color(p.muted));
    };
    ui.label(egui::RichText::new(f.kind.label()).font(theme::semi(13.5)));
    lab(ui, tr("Nombre", "Name"));
    apply |= ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(236.0)).lost_focus();
    if matches!(f.kind, FieldKind::Combo | FieldKind::List) {
        lab(ui, tr("Opciones (una por línea)", "Options (one per line)"));
        let tid = id.with("opts");
        let mut t = ui.data_mut(|d| d.get_temp::<String>(tid)).unwrap_or_else(|| e.options.join("\n"));
        let r = ui.add(egui::TextEdit::multiline(&mut t).desired_rows(5).desired_width(236.0));
        ui.data_mut(|d| d.insert_temp(tid, t.clone()));
        if r.lost_focus() {
            e.options = t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
            apply = true;
        }
    }
    if !matches!(f.kind, FieldKind::Check | FieldKind::Radio | FieldKind::Sign) {
        lab(ui, tr("Tamaño de letra (0 = automático)", "Font size (0 = automatic)"));
        let r = ui.add(egui::DragValue::new(&mut e.size).range(0.0..=72.0).speed(0.1).max_decimals(1).suffix(" pt"));
        apply |= r.drag_stopped() || r.lost_focus();
    }
    ui.add_space(6.0);
    if f.kind == FieldKind::Text {
        apply |= ui.checkbox(&mut e.multiline, tr("Varias líneas", "Multiple lines")).changed();
    }
    apply |= ui.checkbox(&mut e.required, tr("Obligatorio", "Required")).changed();
    apply |= ui.checkbox(&mut e.readonly, tr("Solo lectura", "Read only")).changed();
    ui.add_space(10.0);
    if ui.button(tr("Eliminar el campo", "Delete field")).clicked() {
        cmds.push(Cmd::Tool(ToolCmd::FieldDelete));
    }
    ui.add_space(8.0);
    ui.add(egui::Label::new(egui::RichText::new(tr("Para rellenar el formulario, pasa a otra pestaña (Inicio, por ejemplo) y haz clic en los campos.", "To fill in the form, switch to another tab (Home, for example) and click the fields.")).font(theme::reg(11.5)).color(p.muted)).wrap());
    if apply && e != *f && !e.name.trim().is_empty() {
        cmds.push(Cmd::FieldSet(page, Box::new(e)));
        ui.data_mut(|d| {
            d.remove::<(Field, Field)>(id);
            d.remove::<String>(id.with("opts"));
        });
    } else {
        ui.data_mut(|d| d.insert_temp(id, (f.clone(), e)));
    }
}
