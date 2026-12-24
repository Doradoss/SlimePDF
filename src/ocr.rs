//! Reconocimiento de texto (OCR) en páginas escaneadas.
//!
//! Se usa el motor que trae Windows (`Windows.Media.Ocr`): no hay que distribuir modelos ni
//! gasta memoria mientras no se usa. Los idiomas disponibles son los que el usuario tenga
//! instalados en Windows con «reconocimiento óptico de caracteres».
//!
//! El reconocimiento va en otro hilo, con su propia copia del documento; el resultado
//! (palabras con su posición) vuelve al hilo de la ventana, que lo escribe en el PDF.

use crate::app::{App, Dialog};
use crate::i18n::tr;
use crate::scan;
use crate::theme;
use crate::widgets as w;
use egui::vec2;
use pdfium_render::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

pub type Res<T> = Result<T, String>;

/// Palabra reconocida: caja en la página tal como se ve (puntos, origen arriba-izquierda).
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
}

pub struct Line {
    pub words: Vec<Word>,
    pub rect: [f32; 4],
    /// Color del papel y de la tinta en esa línea (para el modo «texto editable»).
    pub bg: [f64; 3],
    pub fg: [f64; 3],
}

pub struct Page {
    pub page: usize,
    pub lines: Vec<Line>,
    /// Estilo de cada línea y palabras que pasan a ser texto de verdad (modos 0 y 2).
    pub styled: Vec<(Option<scan::Styled>, Vec<bool>)>,
    /// Imagen de la página sin esas palabras, si la página es un escaneo.
    pub picture: Option<scan::Jpeg>,
}

/// Lo que devuelve el trabajo en segundo plano.
pub struct Done {
    /// El documento con las páginas ya enderezadas, si hubo que enderezar alguna.
    pub bytes: Option<Vec<u8>>,
    /// Páginas enderezadas y grados corregidos.
    pub turned: Vec<(usize, f32)>,
    pub pages: Vec<Page>,
}

pub enum Msg {
    /// Páginas terminadas y total.
    Progress(usize, usize),
    Done(Res<Done>),
}

fn werr(e: windows::core::Error) -> String {
    format!("ocr:{}", e.message())
}

/// Idiomas que Windows puede reconocer en este equipo: (etiqueta, nombre).
pub fn languages() -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(list) = OcrEngine::AvailableRecognizerLanguages() {
        for l in list {
            if let (Ok(tag), Ok(name)) = (l.LanguageTag(), l.DisplayName()) {
                out.push((tag.to_string(), name.to_string()));
            }
        }
    }
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    out
}

/// Reconoce una imagen RGBA. Devuelve las líneas con las cajas en píxeles.
fn recognize(engine: &OcrEngine, rgba: &[u8], w: u32, h: u32) -> Res<Vec<(Vec<(String, [f32; 4])>, [f32; 4])>> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for p in rgba.chunks_exact(4) {
        bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let writer = DataWriter::new().map_err(werr)?;
    writer.WriteBytes(&bgra).map_err(werr)?;
    let buffer = writer.DetachBuffer().map_err(werr)?;
    drop(bgra);
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32).map_err(werr)?;
    let result = engine.RecognizeAsync(&bitmap).map_err(werr)?.join().map_err(werr)?;
    let mut lines = Vec::new();
    for line in result.Lines().map_err(werr)? {
        let mut words = Vec::new();
        let mut rect = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for word in line.Words().map_err(werr)? {
            let (Ok(text), Ok(r)) = (word.Text(), word.BoundingRect()) else { continue };
            let b = [r.X, r.Y, r.X + r.Width, r.Y + r.Height];
            rect = [rect[0].min(b[0]), rect[1].min(b[1]), rect[2].max(b[2]), rect[3].max(b[3])];
            words.push((text.to_string(), b));
        }
        if !words.is_empty() {
            lines.push((words, rect));
        }
    }
    Ok(lines)
}

/// Color del papel y de la tinta dentro de una caja de la imagen (píxeles).
fn sample_colors(rgba: &[u8], w: u32, h: u32, r: [f32; 4]) -> ([f64; 3], [f64; 3]) {
    let (x0, y0) = ((r[0].floor().max(0.0)) as u32, (r[1].floor().max(0.0)) as u32);
    let (x1, y1) = ((r[2].ceil() as u32).min(w), (r[3].ceil() as u32).min(h));
    let mut px: Vec<(u32, [u8; 3])> = Vec::new();
    let step = (((x1.saturating_sub(x0)) * (y1.saturating_sub(y0))) / 4000).max(1) as usize;
    let mut n = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            n += 1;
            if n % step != 0 {
                continue;
            }
            let i = ((y * w + x) * 4) as usize;
            if let Some(p) = rgba.get(i..i + 3) {
                px.push((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29, [p[0], p[1], p[2]]));
            }
        }
    }
    if px.is_empty() {
        return ([1.0; 3], [0.0; 3]);
    }
    px.sort_by_key(|p| p.0);
    let avg = |s: &[(u32, [u8; 3])]| -> [f64; 3] {
        let mut a = [0.0; 3];
        for p in s {
            for k in 0..3 {
                a[k] += p.1[k] as f64;
            }
        }
        a.map(|v| v / (s.len().max(1) as f64 * 255.0))
    };
    let n = px.len();
    // el papel es lo más claro (la mayoría de los píxeles); la tinta, lo más oscuro
    (avg(&px[n * 6 / 10..]), avg(&px[..(n / 30).max(1)]))
}

/// Reconoce las páginas indicadas. Avisa del avance por `tx` y se detiene si `cancel`.
pub fn run(pdfium: &'static Pdfium, bytes: Vec<u8>, password: Option<String>, pages: &[usize], langs: &[String], dpi: u32, mode: u8, cancel: &AtomicBool, tx: Option<&Sender<Msg>>) -> Res<Vec<Page>> {
    // para dejar la página sin las letras hay que saber cómo es la imagen original
    let copy = if mode == 0 { Some(scan::open_copy(pdfium, bytes.clone(), password.clone())?) } else { None };
    let mut engines = Vec::new();
    for tag in langs {
        if let Ok(e) = Language::CreateLanguage(&HSTRING::from(tag.as_str())).and_then(|l| OcrEngine::TryCreateFromLanguage(&l)) {
            engines.push(e);
        }
    }
    if engines.is_empty() {
        engines.push(OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| "ocr:nolang".to_string())?);
    }
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(4000).min(6000) as f32;
    let pdf = pdfium.load_pdf_from_byte_vec(bytes, password.as_deref()).map_err(|e| format!("{e:?}"))?;
    let mut out = Vec::new();
    for (i, &p) in pages.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancel".into());
        }
        let page = pdf.pages().get(p as PdfPageIndex).map_err(|e| format!("{e:?}"))?;
        let (pw, ph) = (page.width().value.max(1.0), page.height().value.max(1.0));
        let scale = (dpi as f32 / 72.0).min(max_dim / pw).min(max_dim / ph);
        let (w, h) = ((pw * scale).round().max(8.0) as i32, (ph * scale).round().max(8.0) as i32);
        let cfg = PdfRenderConfig::new().set_target_width(w).set_maximum_height(h + 2).render_form_data(true).render_annotations(false);
        let bmp = page.render_with_config(&cfg).map_err(|e| format!("{e:?}"))?;
        let (w, h) = (bmp.width() as u32, bmp.height() as u32);
        let rgba = bmp.as_rgba_bytes();
        if rgba.len() < (w * h * 4) as usize {
            return Err("render".into());
        }
        // con varios idiomas se queda el que más texto reconoce en la página
        let mut best: Vec<(Vec<(String, [f32; 4])>, [f32; 4])> = Vec::new();
        let mut best_n = 0;
        for e in &engines {
            let lines = recognize(e, &rgba, w, h)?;
            let n: usize = lines.iter().map(|l| l.0.iter().map(|w| w.0.chars().count()).sum::<usize>()).sum();
            if n > best_n || best.is_empty() {
                best_n = n;
                best = lines;
            }
        }
        let k = (pw / w as f32, ph / h as f32);
        let to_pt = |r: [f32; 4]| [r[0] * k.0, r[1] * k.1, r[2] * k.0, r[3] * k.1];
        let mut lines: Vec<Line> = best
            .into_iter()
            .map(|(words, rect)| {
                let (bg, fg) = sample_colors(&rgba, w, h, rect);
                Line { words: words.into_iter().map(|(text, r)| Word { text, rect: to_pt(r) }).collect(), rect: to_pt(rect), bg, fg }
            })
            .collect();
        let (mut styled, mut picture) = (Vec::new(), None);
        if !lines.is_empty() {
            let len = (w * h * 4) as usize;
            if let Some(img) = image::RgbaImage::from_raw(w, h, rgba[..len].to_vec()) {
                let mut fixed = Vec::new();
                styled = scan::style(&img, &lines, w as f32 / pw, mode == 2, &mut fixed);
                for (l, i, t) in fixed {
                    lines[l].words[i].text = t;
                }
                if let Some((doc, sw)) = copy.as_ref().and_then(|d| scan::scan_width(d, p).map(|s| (d, s))) {
                    if let Some(mut pic) = scan::render(doc, p, sw) {
                        let k = pic.width() as f32 / pw;
                        scan::clean(&mut pic, &lines, &styled, k);
                        picture = Some(scan::Jpeg::new(&pic)?);
                    }
                }
            }
        }
        out.push(Page { page: p, lines, styled, picture });
        if let Some(tx) = tx {
            let _ = tx.send(Msg::Progress(i + 1, pages.len()));
        }
    }
    Ok(out)
}

/// Endereza (si se pide) y reconoce. Todo en segundo plano, sobre una copia del documento.
#[allow(clippy::too_many_arguments)]
pub fn job(pdfium: &'static Pdfium, bytes: Vec<u8>, password: Option<String>, pages: &[usize], langs: &[String], dpi: u32, mode: u8, straight: bool, cancel: &AtomicBool, tx: Option<&Sender<Msg>>) -> Res<Done> {
    let (mut bytes, mut turned) = (bytes, Vec::new());
    if straight {
        let mut doc = scan::open_copy(pdfium, bytes.clone(), password.clone())?;
        // solo los escaneos: una página con texto de verdad no se toca sin que se pida
        for &p in pages {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancel".into());
            }
            if scan::scan_width(&doc, p).is_some() {
                turned.extend(scan::straighten_pages(&mut doc, &[p], None, true)?);
            }
        }
        if !turned.is_empty() {
            bytes = doc.bytes.clone();
        }
    }
    let list = run(pdfium, bytes.clone(), password, pages, langs, dpi, mode, cancel, tx)?;
    Ok(Done { bytes: (!turned.is_empty()).then_some(bytes), turned, pages: list })
}

/// Pasa el estilo de una línea a coordenadas del PDF.
fn styled_line(info: &crate::engine::PageInfo, s: &scan::Styled) -> Option<crate::pdfedit::StyledLine> {
    let at = |x: f32, low: f32| {
        let p = info.to_pdf(x, s.base + s.slope * x + low);
        (p.0 as f64, p.1 as f64)
    };
    let (a, b) = (at(0.0, 0.0), at(100.0, 0.0));
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-6);
    let mut runs = Vec::new();
    for r in &s.runs {
        let f = crate::fonts::load(&r.family, r.bold, r.italic).ok()?;
        let spec = crate::pdfedit::FontSpec { base: f.ps_name.clone(), embed: Some(f) };
        runs.push((spec, r.words.iter().map(|(t, x)| (t.clone(), at(*x, 0.0))).collect()));
    }
    let rules = s.rules.iter().map(|(x0, x1, low, t)| [at(*x0, low - t / 2.0), at(*x1, low - t / 2.0), at(*x1, low + t / 2.0), at(*x0, low + t / 2.0)]).collect();
    Some(crate::pdfedit::StyledLine { dir: ((b.0 - a.0) / len, (b.1 - a.1) / len), size: s.size as f64, stretch: s.stretch as f64, fg: s.fg, runs, rules })
}

/// Pasa lo reconocido en una página a coordenadas del PDF, listo para escribirlo.
pub fn to_pdf(info: &crate::engine::PageInfo, page: &Page) -> Vec<crate::pdfedit::OcrLine> {
    page.lines
        .iter()
        .map(|l| {
            let h = (l.rect[3] - l.rect[1]).max(1.0);
            // la caja abraza las letras: la línea base queda algo por encima de su borde inferior
            let base_y = l.rect[3] - 0.2 * h;
            let size = (0.86 * h) as f64;
            let cover = info.rect_to_pdf([l.rect[0] - 1.0, l.rect[1] - 1.0, l.rect[2] + 1.0, l.rect[3] + 1.0]);
            crate::pdfedit::OcrLine {
                words: l
                    .words
                    .iter()
                    .map(|w| {
                        let (x, y) = info.to_pdf(w.rect[0], base_y);
                        crate::pdfedit::OcrWord { text: w.text.clone(), x: x as f64, y: y as f64, width: (w.rect[2] - w.rect[0]).max(0.5) as f64, size }
                    })
                    .collect(),
                cover: [cover[0].min(cover[2]) as f64, cover[1].min(cover[3]) as f64, cover[0].max(cover[2]) as f64, cover[1].max(cover[3]) as f64],
                bg: l.bg,
                fg: l.fg,
            }
        })
        .collect()
}

// ---------------------------------------------------------------- diálogo

pub struct OcrState {
    /// (etiqueta, nombre, elegido)
    langs: Vec<(String, String, bool)>,
    /// 0 = todas, 1 = página actual, 2 = intervalo.
    range: u8,
    from: usize,
    to: usize,
    current: usize,
    count: usize,
    pub advanced: bool,
    /// 0 = texto editable, 1 = texto buscable sobre la imagen, 2 = solo texto.
    pub mode: u8,
    pub dpi: u32,
    /// Enderezar antes las páginas torcidas.
    pub straight: bool,
}

impl OcrState {
    pub fn new(current: usize, count: usize, spanish_ui: bool) -> Self {
        let mut langs: Vec<(String, String, bool)> = languages().into_iter().map(|(t, n)| (t, n, false)).collect();
        // de entrada, el idioma de la interfaz y el inglés si están instalados
        let wanted = if spanish_ui { ["es", "en"] } else { ["en", "es"] };
        // una sola variante de cada uno: dos variantes del mismo idioma solo duplican el trabajo
        for w in wanted {
            if let Some(l) = langs.iter_mut().find(|l| l.0.to_lowercase().starts_with(w)) {
                l.2 = true;
            }
        }
        if !langs.iter().any(|l| l.2) {
            if let Some(l) = langs.first_mut() {
                l.2 = true;
            }
        }
        OcrState { langs, range: 0, from: 1, to: count.max(1), current, count, advanced: false, mode: 1, dpi: 300, straight: true }
    }

    pub fn pages(&self) -> Vec<usize> {
        match self.range {
            1 => vec![self.current.min(self.count.saturating_sub(1))],
            2 => {
                let (a, b) = (self.from.clamp(1, self.count.max(1)), self.to.clamp(1, self.count.max(1)));
                (a.min(b) - 1..a.max(b)).collect()
            }
            _ => (0..self.count).collect(),
        }
    }

    pub fn chosen(&self) -> Vec<String> {
        self.langs.iter().filter(|l| l.2).map(|l| l.0.clone()).collect()
    }
}

/// Valor de `OcrRun::mode` cuando el trabajo es solo enderezar páginas.
pub const STRAIGHTEN: u8 = 9;

/// Reconocimiento en marcha.
pub struct OcrRun {
    pub rx: Receiver<Msg>,
    pub cancel: Arc<AtomicBool>,
    pub mode: u8,
    pub doc_id: u64,
    pub done: usize,
    pub total: usize,
}

impl App {
    /// Contenido del diálogo de OCR. Some(true) = aplicar, Some(false) = cancelar.
    pub fn ocr_ui(&mut self, ui: &mut egui::Ui, st: &mut OcrState) -> Option<bool> {
        let p = self.pal;
        let mut out = None;
        ui.set_width(440.0);
        ui.spacing_mut().item_spacing.y = 7.0;
        let head = |ui: &mut egui::Ui, text: &str| {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(text).font(theme::semi(13.5)));
        };
        head(ui, tr("Idiomas del documento", "Selected Language"));
        if st.langs.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr(
                        "Windows no tiene instalado ningún idioma con reconocimiento de texto. Añade uno en Configuración › Hora e idioma › Idioma (con la opción «Reconocimiento óptico de caracteres») y vuelve a abrir este diálogo.",
                        "Windows has no language with text recognition installed. Add one in Settings › Time & Language › Language (with the \"Optical character recognition\" feature) and reopen this dialog.",
                    ))
                    .font(theme::reg(12.5))
                    .color(p.danger),
                )
                .wrap(),
            );
        } else {
            let names: Vec<&str> = st.langs.iter().filter(|l| l.2).map(|l| l.1.as_str()).collect();
            let shown = if names.is_empty() { tr("Elige al menos uno", "Pick at least one").to_string() } else { names.join(", ") };
            egui::ComboBox::from_id_salt("ocr_langs")
                .width(300.0)
                .selected_text(w::elide(ui, &shown, theme::reg(13.0), 262.0))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    for l in st.langs.iter_mut() {
                        ui.checkbox(&mut l.2, l.1.as_str());
                    }
                });
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr(
                        "Aparecen los idiomas con reconocimiento de texto instalados en Windows. Elegir más de tres ralentiza el proceso.",
                        "These are the languages with text recognition installed in Windows. More than three can slow down recognition.",
                    ))
                    .font(theme::reg(12.0))
                    .color(p.muted),
                )
                .wrap(),
            );
        }

        head(ui, tr("Páginas", "Page Range"));
        ui.radio_value(&mut st.range, 0, tr("Todas las páginas", "All Pages"));
        ui.radio_value(&mut st.range, 1, format!("{} ({})", tr("Página actual", "Current Page"), st.current + 1));
        ui.horizontal(|ui| {
            ui.radio_value(&mut st.range, 2, tr("Intervalo", "Range"));
            let on = st.range == 2;
            ui.add_enabled(on, egui::DragValue::new(&mut st.from).range(1..=st.count.max(1)).speed(0.1));
            ui.label(tr("a", "to"));
            ui.add_enabled(on, egui::DragValue::new(&mut st.to).range(1..=st.count.max(1)).speed(0.1));
            ui.label(egui::RichText::new(format!("/ {}", st.count)).color(p.muted));
        });

        head(ui, tr("Resultado", "Output"));
        ui.radio_value(&mut st.mode, 1, tr("Texto buscable sobre la imagen", "Searchable Text in Image"))
            .on_hover_text(tr("La página se ve igual; debajo queda una capa de texto invisible para buscar, seleccionar y copiar.", "The page looks the same; an invisible text layer lets you search, select and copy."));
        ui.radio_value(&mut st.mode, 0, tr("Texto editable", "Editable Text"))
            .on_hover_text(tr("Sustituye el texto de la imagen por texto de verdad, con la fuente instalada que más se le parece. Luego se puede cambiar con «Editar todo».", "Replaces the text in the image with real text, using the closest installed font. You can then change it with Edit All."));
        ui.radio_value(&mut st.mode, 2, tr("Solo texto", "Text Only")).on_hover_text(tr("Quita la imagen y deja únicamente el texto reconocido.", "Removes the image and keeps only the recognized text."));
        ui.add_space(2.0);
        ui.checkbox(&mut st.straight, tr("Enderezar antes las páginas torcidas", "Straighten tilted pages first"));

        ui.add_space(4.0);
        let label = if st.advanced { tr("Ocultar ajustes avanzados", "Hide Advanced Settings") } else { tr("Mostrar ajustes avanzados", "Show Advanced Settings") };
        if ui.link(label).clicked() {
            st.advanced = !st.advanced;
        }
        if st.advanced {
            head(ui, tr("Resolución de lectura", "Downsample To"));
            egui::ComboBox::from_id_salt("ocr_dpi").width(120.0).selected_text(format!("{} ppp", st.dpi)).show_ui(ui, |ui| {
                for d in [150u32, 300, 600] {
                    ui.selectable_value(&mut st.dpi, d, format!("{d} ppp"));
                }
            });
        }
        ui.add_space(12.0);
        let ready = st.langs.iter().any(|l| l.2);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::dialog_btn(ui, &p, tr("Cancelar", "Cancel"), false).clicked() {
                out = Some(false);
            }
            ui.add_enabled_ui(ready, |ui| {
                if w::dialog_btn(ui, &p, tr("Aplicar", "Apply"), true).clicked() && ready {
                    out = Some(true);
                }
            });
        });
        out
    }

    /// Empieza el reconocimiento en segundo plano y muestra el avance.
    pub fn start_ocr(&mut self, ctx: &egui::Context, st: &OcrState) {
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let Some(dv) = self.cur() else { return };
        let (bytes, password, doc_id) = (dv.doc.bytes.clone(), dv.doc.password.clone(), dv.id);
        let (pages, langs, dpi, mode, straight) = (st.pages(), st.chosen(), st.dpi, st.mode, st.straight);
        let total = pages.len();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (flag, ctx2) = (cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = job(pdfium, bytes, password, &pages, &langs, dpi, mode, straight, &flag, Some(&tx));
            let _ = tx.send(Msg::Done(res));
            ctx2.request_repaint();
        });
        self.ocr = Some(OcrRun { rx, cancel, mode: st.mode, doc_id, done: 0, total });
        self.dialog = Some(Dialog::OcrProgress);
    }

    /// Endereza páginas en segundo plano (`angle` = None: se mide cada una).
    pub fn start_straighten(&mut self, ctx: &egui::Context, pages: Vec<usize>, angle: Option<f32>, perspective: bool) {
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let Some(dv) = self.cur() else { return };
        let (bytes, password, doc_id) = (dv.doc.bytes.clone(), dv.doc.password.clone(), dv.id);
        let total = pages.len();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (flag, ctx2) = (cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || -> Res<Done> {
                let mut doc = scan::open_copy(pdfium, bytes, password)?;
                let mut turned = Vec::new();
                for (i, p) in pages.iter().enumerate() {
                    if flag.load(Ordering::Relaxed) {
                        return Err("cancel".into());
                    }
                    turned.extend(scan::straighten_pages(&mut doc, &[*p], angle, perspective)?);
                    let _ = tx.send(Msg::Progress(i + 1, total));
                }
                Ok(Done { bytes: (!turned.is_empty()).then(|| doc.bytes.clone()), turned, pages: Vec::new() })
            };
            let res = work();
            let _ = tx.send(Msg::Done(res));
            ctx2.request_repaint();
        });
        self.ocr = Some(OcrRun { rx, cancel, mode: STRAIGHTEN, doc_id, done: 0, total });
        self.dialog = Some(Dialog::OcrProgress);
    }

    /// Ventana de avance, con botón para cancelar. Devuelve true si se pulsó Cancelar.
    pub fn ocr_progress_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let p = self.pal;
        ui.set_width(380.0);
        let (done, total) = self.ocr.as_ref().map(|o| (o.done, o.total)).unwrap_or((0, 1));
        ui.label(egui::RichText::new(format!("{} {} {} {}…", if self.ocr.as_ref().is_some_and(|o| o.mode == STRAIGHTEN) { tr("Enderezando la página", "Straightening page") } else { tr("Leyendo la página", "Reading page") }, (done + 1).min(total.max(1)), tr("de", "of"), total)).font(theme::reg(13.5)));
        ui.add_space(6.0);
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(380.0).desired_height(8.0));
        ui.add_space(14.0);
        let mut cancel = false;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::dialog_btn(ui, &p, tr("Cancelar", "Cancel"), false).clicked() {
                cancel = true;
            }
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        cancel
    }

    /// Recoge el avance y, al terminar, escribe el texto reconocido en el documento.
    pub fn poll_ocr(&mut self, ctx: &egui::Context) {
        let Some(run) = self.ocr.as_mut() else { return };
        let mut finished: Option<Res<Done>> = None;
        loop {
            match run.rx.try_recv() {
                Ok(Msg::Progress(d, t)) => {
                    run.done = d;
                    run.total = t;
                }
                Ok(Msg::Done(r)) => {
                    finished = Some(r);
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finished = Some(Err("ocr:thread".into()));
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        let Some(result) = finished else { return };
        let Some(run) = self.ocr.take() else { return };
        if matches!(self.dialog, Some(Dialog::OcrProgress)) {
            self.dialog = None;
        }
        match result {
            Err(e) if e == "cancel" => self.say(ctx, tr("Reconocimiento cancelado", "Recognition cancelled")),
            Err(e) if run.mode == STRAIGHTEN => self.fail(ctx, crate::app::edit_error(&e)),
            Err(e) => self.fail(ctx, format!("{} ({e})", tr("No se pudo reconocer el texto", "Text recognition failed"))),
            Ok(mut done) => {
                let Some(dv) = self.docs.iter_mut().find(|d| d.id == run.doc_id) else { return };
                if run.mode == STRAIGHTEN {
                    let n = done.turned.len();
                    if let Some(b) = done.bytes {
                        if let Err(e) = dv.doc.replace(b) {
                            return self.fail(ctx, crate::app::edit_error(&e));
                        }
                        dv.after_change();
                    }
                    let text = match (n, done.turned.first()) {
                        (0, _) => tr("Las páginas ya estaban rectas", "The pages were already straight").to_string(),
                        (1, Some((p, a))) => format!("{} {} {} ({:.1}°)", tr("Página", "Page"), p + 1, tr("enderezada", "straightened"), a.abs()),
                        _ => format!("{n} {}", tr("páginas enderezadas", "pages straightened")),
                    };
                    return self.say(ctx, text);
                }
                let depth = dv.doc.undo_depth();
                if let Some(b) = done.bytes {
                    if let Err(e) = dv.doc.replace(b) {
                        return self.fail(ctx, crate::app::edit_error(&e));
                    }
                    dv.after_change();
                }
                let applied = apply(&mut dv.doc, &mut done.pages, run.mode);
                dv.doc.squash_undo(depth);
                match applied {
                    Ok(0) => {
                        self.say(ctx, tr("No se encontró texto en esas páginas", "No text was found on those pages"));
                    }
                    Ok(n) => {
                        dv.after_change();
                        self.say(ctx, format!("{n} {}", tr("palabras reconocidas. Ya puedes buscar, seleccionar y copiar el texto.", "words recognized. You can now search, select and copy the text.")));
                    }
                    Err(e) => self.fail(ctx, crate::app::edit_error(&e)),
                }
            }
        }
    }
}

/// Escribe en el documento lo reconocido (un solo paso de deshacer). Devuelve las palabras.
pub fn apply(doc: &mut crate::engine::Doc, pages: &mut [Page], mode: u8) -> Res<usize> {
    if pages.iter().all(|p| p.lines.is_empty()) {
        return Ok(0);
    }
    let infos = doc.pages.clone();
    doc.edit(|ed, std| {
        let mut n = 0;
        for p in pages {
            let Some(info) = infos.get(p.page) else { continue };
            if p.lines.is_empty() {
                continue;
            }
            let plain = to_pdf(info, p);
            if mode == 1 || p.styled.iter().all(|s| s.0.is_none()) {
                // sin nada que imitar (o sin fuentes): una capa invisible no estropea la página
                n += ed.add_ocr(p.page, &plain, if mode == 0 { 1 } else { mode }, info.rot, std)?;
                continue;
            }
            let lines: Vec<_> = p.styled.iter().filter_map(|s| s.0.as_ref()).filter_map(|s| styled_line(info, s)).collect();
            if lines.is_empty() {
                return Err("nofont".into());
            }
            let mut cover = Vec::new();
            match p.picture.take() {
                Some(img) => scan::set_picture(ed, p.page, img, info)?,
                None if mode == 0 => cover.extend(plain.iter().zip(&p.styled).filter(|v| v.1 .0.is_some()).map(|(l, _)| (l.cover, l.bg))),
                None => {}
            }
            n += ed.add_styled(p.page, &lines, &cover, mode == 2, std)?;
            // lo que se queda como imagen (firmas, sellos, logotipos) al menos se puede buscar
            let rest: Vec<crate::pdfedit::OcrLine> = plain
                .into_iter()
                .zip(&p.styled)
                .filter_map(|(mut l, (_, ok))| {
                    let mut i = 0;
                    l.words.retain(|_| { i += 1; !ok.get(i - 1).copied().unwrap_or(false) });
                    (!l.words.is_empty()).then_some(l)
                })
                .collect();
            if !rest.is_empty() && mode == 0 {
                n += ed.add_ocr(p.page, &rest, 1, info.rot, std)?;
            }
        }
        Ok(n)
    })
}
