//! Imprimir: diálogo con vista previa y envío a la impresora.
//!
//! Se imprime por GDI: cada página se dibuja con PDFium a la resolución elegida y se manda a
//! la impresora como imagen, por franjas para no gastar memoria. Los ajustes de la impresora
//! viajan en su `DEVMODE`, que es también lo que edita el diálogo de propiedades de Windows.

use crate::app::App;
use crate::i18n::tr;
use crate::icons as ic;
use crate::theme;
use crate::widgets as w;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke, StrokeKind};
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Graphics::Gdi::{CreateDCW, CreateFontW, CreatePen, DeleteDC, DeleteObject, GetDeviceCaps, IntersectClipRect, LineTo, MoveToEx, ResetDCW, RestoreDC, SaveDC, SelectObject, SetBkMode, SetStretchBltMode, SetTextAlign, StretchDIBits, TextOutW, BITMAPINFO, DEVMODEW};
use windows_sys::Win32::Graphics::Printing::{ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW, PRINTER_INFO_4W};
use windows_sys::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};

pub type Res<T> = Result<T, String>;

// ---------------------------------------------------------------- impresoras (Windows)

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Ejecuta `job` en el hilo de impresoras: un único hilo que vive mientras viva la app y por
/// el que pasa todo lo que toca al controlador (consultas, diálogo de propiedades y envío).
///
/// No vale un hilo nuevo para cada consulta. El controlador IPP de Windows («Microsoft IPP
/// Class Driver», el de casi todas las impresoras de red actuales) deja a medias, en el hilo
/// que le hizo la primera consulta, la petición con la que se entera de las capacidades de la
/// impresora; si ese hilo termina, la petición se cancela y el diálogo de propiedades se queda
/// esperándola para siempre (`RegeneratePrintDeviceCapabilities`). Con un hilo propio, que
/// además atiende mensajes entre trabajo y trabajo, las propiedades se abren en un momento.
fn on_printer_thread(job: impl FnOnce() + Send + 'static) {
    use std::sync::mpsc::{channel, Sender};
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Com::CoInitializeEx;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG};
    type Task = Box<dyn FnOnce() + Send>;
    // WM_APP: «hay trabajo en la cola»
    const WAKE: u32 = 0x8000;
    static WORKER: OnceLock<(Sender<Task>, u32)> = OnceLock::new();
    let (tx, thread) = WORKER.get_or_init(|| {
        let (tx, rx) = channel::<Task>();
        let (id_tx, id_rx) = channel();
        let _ = std::thread::Builder::new().name("impresoras".into()).spawn(move || unsafe {
            // la interfaz de muchos controladores usa COM (2 = apartamento de un solo hilo)
            CoInitializeEx(null(), 2);
            let mut msg: MSG = std::mem::zeroed();
            // crea la cola de mensajes del hilo antes de dar a conocer su identificador
            PeekMessageW(&mut msg, null_mut(), 0, 0, 0);
            let _ = id_tx.send(GetCurrentThreadId());
            loop {
                // Un diálogo abierto por un trabajo se traga los avisos que lleguen mientras
                // tanto: por eso se vacía la cola entera cada vez.
                while let Ok(task) = rx.try_recv() {
                    task();
                }
                // 0 = WM_QUIT: el diálogo de algunos controladores lo deja en la cola al cerrarse,
                // y este hilo no debe terminar nunca. -1 = error (no debería ocurrir).
                let got = GetMessageW(&mut msg, null_mut(), 0, 0);
                if got < 0 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                } else if got > 0 && !(msg.hwnd.is_null() && msg.message == WAKE) {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
        (tx, id_rx.recv().unwrap_or(0))
    });
    let _ = tx.send(Box::new(job));
    unsafe { PostThreadMessageW(*thread, WAKE, 0, 0) };
}

/// Impresoras instaladas y cuál es la predeterminada.
pub fn printers() -> (Vec<String>, usize) {
    let mut names = Vec::new();
    unsafe {
        let (mut needed, mut count) = (0u32, 0u32);
        // 2 = locales, 4 = conexiones de red
        EnumPrintersW(2 | 4, null(), 4, null_mut(), 0, &mut needed, &mut count);
        if needed > 0 {
            let mut buf = vec![0u64; needed as usize / 8 + 1];
            if EnumPrintersW(2 | 4, null(), 4, buf.as_mut_ptr() as *mut u8, needed, &mut needed, &mut count) != 0 {
                let items = buf.as_ptr() as *const PRINTER_INFO_4W;
                for i in 0..count as usize {
                    names.push(from_wide((*items.add(i)).pPrinterName));
                }
            }
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    let mut def = [0u16; 512];
    let mut len = def.len() as u32;
    let default = unsafe {
        if GetDefaultPrinterW(def.as_mut_ptr(), &mut len) != 0 {
            from_wide(def.as_ptr())
        } else {
            String::new()
        }
    };
    let at = names.iter().position(|n| *n == default).unwrap_or(0);
    (names, at)
}

/// Ajustes de la impresora tal como los entiende su controlador (`DEVMODE` más sus datos
/// privados). Se guarda alineado porque Windows lo lee como estructura.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct DevMode(Vec<u64>);

impl DevMode {
    fn ptr(&self) -> *const DEVMODEW {
        self.0.as_ptr() as *const DEVMODEW
    }

    fn get(&self) -> &DEVMODEW {
        unsafe { &*self.ptr() }
    }

    fn head(&mut self) -> &mut DEVMODEW {
        unsafe { &mut *(self.0.as_mut_ptr() as *mut DEVMODEW) }
    }
}

/// Llama a `DocumentProperties` con la impresora abierta. `mode`: 2 = devolver los ajustes,
/// 8 = partir de `input`, 4 = mostrar el diálogo de propiedades.
fn doc_props(hwnd: isize, name: &str, input: Option<&DevMode>, mode: u32) -> Option<DevMode> {
    let wname = wide(name);
    unsafe {
        let mut h = null_mut();
        if OpenPrinterW(wname.as_ptr(), &mut h, null()) == 0 {
            return None;
        }
        let size = DocumentPropertiesW(null_mut(), h, wname.as_ptr(), null_mut(), null(), 0);
        let mut out = None;
        if size > 0 {
            let mut buf = vec![0u64; size as usize / 8 + 2];
            let inp = input.map(|d| d.ptr()).unwrap_or(null());
            let r = DocumentPropertiesW(hwnd as _, h, wname.as_ptr(), buf.as_mut_ptr() as *mut DEVMODEW, inp, mode);
            // 1 = Aceptar
            if r == 1 {
                out = Some(DevMode(buf));
            }
        }
        ClosePrinter(h);
        out
    }
}

/// Zona imprimible de la impresora con los ajustes dados (en puntos del dispositivo).
#[derive(Clone, Copy, Debug)]
pub struct Caps {
    pub w: i32,
    pub h: i32,
    pub dpi_x: i32,
    pub dpi_y: i32,
    pub phys_w: i32,
    pub phys_h: i32,
    pub off_x: i32,
    pub off_y: i32,
}

impl Caps {
    /// A4 a 300 ppp, para la vista previa cuando no hay impresora.
    fn fallback(landscape: bool) -> Self {
        let (w, h) = if landscape { (3508, 2480) } else { (2480, 3508) };
        Caps { w: w - 150, h: h - 150, dpi_x: 300, dpi_y: 300, phys_w: w, phys_h: h, off_x: 75, off_y: 75 }
    }

    unsafe fn read(hdc: *mut core::ffi::c_void) -> Self {
        let g = |i: i32| GetDeviceCaps(hdc as _, i);
        Caps { w: g(8).max(1), h: g(10).max(1), dpi_x: g(88).max(1), dpi_y: g(90).max(1), phys_w: g(110).max(1), phys_h: g(111).max(1), off_x: g(112), off_y: g(113) }
    }

    fn swapped(self) -> Self {
        Caps { w: self.h, h: self.w, dpi_x: self.dpi_y, dpi_y: self.dpi_x, phys_w: self.phys_h, phys_h: self.phys_w, off_x: self.off_y, off_y: self.off_x }
    }

    /// Zona imprimible en puntos tipográficos.
    fn area_pt(&self) -> (f32, f32) {
        (self.w as f32 * 72.0 / self.dpi_x as f32, self.h as f32 * 72.0 / self.dpi_y as f32)
    }
}

fn caps_of(name: &str, dm: &DevMode) -> Option<Caps> {
    let wname = wide(name);
    unsafe {
        let hdc = CreateDCW(null(), wname.as_ptr(), null(), dm.ptr());
        if hdc.is_null() {
            return None;
        }
        let c = Caps::read(hdc as _);
        DeleteDC(hdc);
        Some(c)
    }
}

// ---------------------------------------------------------------- ajustes y composición

/// Tamaños de papel que se ofrecen: (nombre, código de Windows). 0 = el de la impresora.
const PAPERS: [(&str, i16); 9] = [
    ("", 0),
    ("A4 · 21 × 29,7 cm", 9),
    ("Carta · 21,6 × 27,9 cm", 1),
    ("Oficio (Legal) · 21,6 × 35,6 cm", 5),
    ("A3 · 29,7 × 42 cm", 8),
    ("A5 · 14,8 × 21 cm", 11),
    ("B5 (JIS) · 18,2 × 25,7 cm", 13),
    ("Ejecutivo · 18,4 × 26,7 cm", 7),
    ("Tabloide · 27,9 × 43,2 cm", 3),
];

const PER_SHEET: [usize; 5] = [2, 4, 6, 9, 16];
const QUALITY: [u32; 8] = [72, 96, 144, 150, 300, 360, 400, 600];

/// Medidas en milímetros de los papeles de `PAPERS`.
fn paper_mm(code: i16) -> Option<(f32, f32)> {
    Some(match code {
        9 => (210.0, 297.0),
        1 => (215.9, 279.4),
        5 => (215.9, 355.6),
        8 => (297.0, 420.0),
        11 => (148.0, 210.0),
        13 => (182.0, 257.0),
        7 => (184.2, 266.7),
        3 => (279.4, 431.8),
        _ => return None,
    })
}

/// Papel que corresponde a una página de `w` × `h` puntos: (código de Windows, ancho, largo),
/// con las medidas en décimas de milímetro. Si coincide con un papel normalizado se usa su
/// código; si no, 256 (tamaño definido por el usuario) con sus medidas.
fn paper_of(w: f32, h: f32) -> (i16, i16, i16) {
    let mm = |v: f32| v * 25.4 / 72.0;
    let (a, b) = (mm(w.min(h)), mm(w.max(h)));
    for (_, code) in PAPERS {
        if let Some((pw, ph)) = paper_mm(code) {
            if (pw - a).abs() < 1.5 && (ph - b).abs() < 1.5 {
                return (code, 0, 0);
            }
        }
    }
    (256, (a * 10.0).round().clamp(100.0, 32000.0) as i16, (b * 10.0).round().clamp(100.0, 32000.0) as i16)
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub gray: bool,
    /// 0 = una cara, 1 = doble cara (borde largo), 2 = doble cara (borde corto).
    pub duplex: u8,
    pub paper: i16,
    /// El papel es del tamaño de la página del documento (en vez de `paper`).
    pub source_size: bool,
    pub copies: u32,
    /// Mandar las páginas como imagen. Si no, PDFium las dibuja en la impresora con texto y
    /// trazos de verdad (vectorial): más nítido y trabajos más pequeños.
    pub as_image: bool,
    /// Resolución máxima a la que se dibujan las páginas (solo como imagen).
    pub dpi: u32,
    /// Orientación del papel. El contenido se gira aparte (`auto_rotate`).
    pub landscape: bool,
    /// 0 = tamaño, 1 = póster, 2 = varias páginas por hoja, 3 = folleto.
    pub mode: u8,
    /// Páginas por hoja; 0 = cuadrícula personalizada (`custom_cols` × `custom_rows`).
    pub per_sheet: usize,
    pub custom_cols: usize,
    pub custom_rows: usize,
    /// Orden de las páginas en la hoja: 0 = horizontal, 1 = horizontal invertido,
    /// 2 = vertical, 3 = vertical invertido.
    pub order: u8,
    /// 0 = ajustar, 1 = tamaño real, 2 = escala personalizada.
    pub size_mode: u8,
    pub scale: f32,
    /// Gira la página 90° cuando así aprovecha mejor la hoja (o su celda).
    pub auto_rotate: bool,
    pub auto_center: bool,
    /// Póster: escala de la página (%) y solape entre hojas (cm).
    pub tile_scale: f32,
    pub overlap_cm: f32,
    pub cut_marks: bool,
    pub labels: bool,
    /// Marcas de corte en las esquinas de la página (modo tamaño).
    pub bleed: bool,
    /// Folleto: 0 = ambas caras, 1 = solo el anverso, 2 = solo el reverso.
    pub booklet_subset: u8,
    /// Folleto: hojas que se imprimen, contando desde 1 (`booklet_to` 0 = hasta la última).
    pub booklet_from: usize,
    pub booklet_to: usize,
    /// Folleto encuadernado por la derecha (lectura de derecha a izquierda).
    pub binding_right: bool,
    pub document: bool,
    pub annots: bool,
    pub forms: bool,
    pub reverse: bool,
    /// 0 = todas, 1 = impares, 2 = pares.
    pub subset: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            gray: false,
            duplex: 0,
            // A4: el papel de casi todas las impresoras (el controlador suele proponer Carta)
            paper: 9,
            source_size: false,
            copies: 1,
            as_image: false,
            dpi: 300,
            landscape: false,
            mode: 0,
            per_sheet: 2,
            custom_cols: 2,
            custom_rows: 2,
            order: 0,
            size_mode: 0,
            scale: 100.0,
            auto_rotate: true,
            auto_center: true,
            tile_scale: 100.0,
            overlap_cm: 0.0,
            cut_marks: false,
            labels: false,
            bleed: false,
            booklet_subset: 0,
            booklet_from: 1,
            booklet_to: 0,
            binding_right: false,
            document: true,
            annots: true,
            forms: true,
            reverse: false,
            subset: 0,
        }
    }
}

/// Una hoja del trabajo (una cara): qué páginas lleva y en qué papel.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub landscape: bool,
    /// Tamaño de la página de origen cuando el papel se ajusta a ella (en puntos).
    pub paper: Option<(f32, f32)>,
    /// Páginas de la hoja, en orden; `None` es un hueco en blanco (folleto).
    pub slots: Vec<Option<usize>>,
    /// Póster: (columna, fila) del trozo de la página que va en esta hoja.
    pub tile: Option<(usize, usize)>,
}

/// Una página colocada en la hoja: rectángulo [x, y, ancho, alto] en puntos, con el origen en
/// la esquina de la zona imprimible. Con `rot` el contenido va girado 90° a la izquierda (la
/// cabecera de la página queda en el lado izquierdo del rectángulo).
#[derive(Clone, Debug)]
pub struct Item {
    pub page: usize,
    pub rect: [f32; 4],
    pub rot: bool,
}

/// Lo que se dibuja en una hoja.
#[derive(Default)]
pub struct Layout {
    pub items: Vec<Item>,
    /// Marcas: segmentos [x0, y0, x1, y1] en puntos.
    pub lines: Vec<[f32; 4]>,
    /// Rótulo del póster y su posición (esquina inferior izquierda del texto).
    pub label: Option<(String, [f32; 2])>,
}

impl Settings {
    /// Papel de una hoja: (código de Windows, ancho, largo); ver `paper_of`.
    fn paper_code(&self, paper: Option<(f32, f32)>) -> (i16, i16, i16) {
        match paper {
            Some((w, h)) => paper_of(w, h),
            None => (self.paper, 0, 0),
        }
    }

    /// Pasa los ajustes al `DEVMODE`, con la orientación y el papel de una hoja concreta.
    fn apply(&self, dm: &mut DevMode, landscape: bool, paper: Option<(f32, f32)>) {
        let (code, pw, pl) = self.paper_code(paper);
        // un folleto a doble cara se voltea siempre por el borde corto
        let duplex = if self.mode == 3 && self.booklet_subset == 0 { 3 } else { [1, 2, 3][self.duplex.min(2) as usize] };
        let h = dm.head();
        h.Anonymous1.Anonymous1.dmOrientation = if landscape { 2 } else { 1 };
        h.Anonymous1.Anonymous1.dmCopies = self.copies.clamp(1, 999) as i16;
        if code != 0 {
            h.Anonymous1.Anonymous1.dmPaperSize = code;
            // 2 = tamaño de papel, 4 = largo, 8 = ancho
            h.dmFields |= 2;
            if code == 256 {
                h.Anonymous1.Anonymous1.dmPaperWidth = pw;
                h.Anonymous1.Anonymous1.dmPaperLength = pl;
                h.dmFields |= 4 | 8;
            } else {
                h.dmFields &= !(4 | 8);
            }
        }
        h.dmColor = if self.gray { 1 } else { 2 } as _;
        h.dmDuplex = duplex as _;
        // orientación, copias, color y doble cara
        h.dmFields |= 1 | 0x100 | 0x800 | 0x1000;
    }

    /// Lee del `DEVMODE` lo que el usuario cambió en el diálogo de propiedades de Windows.
    fn read(&mut self, dm: &DevMode) {
        let h = dm.get();
        unsafe {
            self.landscape = h.Anonymous1.Anonymous1.dmOrientation == 2;
            self.copies = (h.Anonymous1.Anonymous1.dmCopies.max(1)) as u32;
            let paper = h.Anonymous1.Anonymous1.dmPaperSize;
            self.paper = if PAPERS.iter().any(|p| p.1 == paper) { paper } else { 0 };
        }
        self.gray = h.dmColor as i32 == 1;
        self.duplex = match h.dmDuplex as i32 {
            2 => 1,
            3 => 2,
            _ => 0,
        };
    }

    /// Orientación y papel de la primera hoja (los de todas, salvo que el papel siga al
    /// tamaño de cada página).
    fn base(&self, pages: &[usize], size: &dyn Fn(usize) -> (f32, f32)) -> (bool, Option<(f32, f32)>) {
        let paper = match (self.source_size && self.mode != 3, pages.first()) {
            (true, Some(&p)) => Some(size(p)),
            _ => None,
        };
        match (self.follows_page(), paper) {
            // el papel se pone como la página: apaisado si ella lo es
            (true, Some((w, h))) => (w > h, paper),
            // el folleto lleva dos páginas, una al lado de la otra
            _ => (self.landscape || self.mode == 3, paper),
        }
    }

    /// El papel sigue a cada página en tamaño y orientación («tamaño del archivo de origen»
    /// con una página por hoja).
    fn follows_page(&self) -> bool {
        self.source_size && self.mode == 0
    }

    /// Cuadrícula de «varias páginas por hoja»: (columnas, filas).
    fn grid(&self, wide: bool) -> (usize, usize) {
        match (self.per_sheet, wide) {
            (0, _) => (self.custom_cols.clamp(1, 10), self.custom_rows.clamp(1, 10)),
            (2, false) => (1, 2),
            (2, true) => (2, 1),
            (4, _) => (2, 2),
            (6, false) => (2, 3),
            (6, true) => (3, 2),
            (9, _) => (3, 3),
            _ => (4, 4),
        }
    }

    /// Póster: solape y avance entre hojas (en puntos) y cuántas hojas hacen falta
    /// (columnas, filas) para una página de ese tamaño.
    fn poster(&self, page: (f32, f32), area: (f32, f32)) -> (f32, (f32, f32), (usize, usize)) {
        let s = (self.tile_scale / 100.0).clamp(0.1, 20.0);
        let overlap = (self.overlap_cm.max(0.0) * 72.0 / 2.54).min(area.0.min(area.1) / 3.0);
        let step = ((area.0 - overlap).max(36.0), (area.1 - overlap).max(36.0));
        let n = |len: f32, st: f32| ((((len * s - overlap) / st) - 0.01).ceil().max(1.0) as usize).min(30);
        (overlap, step, (n(page.0, step.0), n(page.1, step.1)))
    }

    /// Hojas del folleto que se imprimen: (primera, última), contando desde 1.
    fn booklet_range(&self, total: usize) -> (usize, usize) {
        let to = if self.booklet_to == 0 { total } else { self.booklet_to.min(total) };
        (self.booklet_from.clamp(1, to.max(1)), to)
    }

    /// Reparte las páginas en hojas. `area` es la zona imprimible (en puntos) con la
    /// orientación y el papel de `base`; solo la usa el póster.
    fn sheets(&self, pages: &[usize], size: &dyn Fn(usize) -> (f32, f32), area: (f32, f32)) -> Vec<Sheet> {
        let (landscape, first_paper) = self.base(pages, size);
        let paper_of_page = |p: usize| if self.source_size { Some(size(p)) } else { None };
        match self.mode {
            1 => {
                let mut out = Vec::new();
                for &p in pages {
                    let (_, _, (cols, rows)) = self.poster(size(p), area);
                    for r in 0..rows {
                        for c in 0..cols {
                            out.push(Sheet { landscape, paper: first_paper, slots: vec![Some(p)], tile: Some((c, r)) });
                        }
                    }
                }
                out
            }
            2 => {
                let (c, r) = self.grid(false);
                pages.chunks((c * r).max(1)).map(|ch| Sheet { landscape, paper: first_paper, slots: ch.iter().map(|&p| Some(p)).collect(), tile: None }).collect()
            }
            3 => {
                // Cada hoja lleva cuatro páginas: dos por delante y dos por detrás. Dobladas
                // por la mitad y metidas una dentro de otra quedan en orden de lectura.
                let total = pages.len().div_ceil(4);
                let n = total * 4;
                let get = |i: usize| pages.get(i).copied();
                let (from, to) = self.booklet_range(total);
                let mut out = Vec::new();
                for s in (from - 1)..to {
                    let mut front = vec![get(n - 1 - 2 * s), get(2 * s)];
                    let mut back = vec![get(2 * s + 1), get(n - 2 - 2 * s)];
                    if self.binding_right {
                        front.reverse();
                        back.reverse();
                    }
                    if self.booklet_subset != 2 {
                        out.push(Sheet { landscape, paper: None, slots: front, tile: None });
                    }
                    if self.booklet_subset != 1 {
                        out.push(Sheet { landscape, paper: None, slots: back, tile: None });
                    }
                }
                out
            }
            _ => pages
                .iter()
                .map(|&p| {
                    let (w, h) = size(p);
                    Sheet { landscape: if self.follows_page() { w > h } else { landscape }, paper: paper_of_page(p), slots: vec![Some(p)], tile: None }
                })
                .collect(),
        }
    }

    /// Qué se dibuja en una hoja y dónde. `area` es su zona imprimible en puntos.
    fn place(&self, sheet: &Sheet, size: &dyn Fn(usize) -> (f32, f32), area: (f32, f32), title: &str) -> Layout {
        let mut out = Layout::default();
        // Coloca una página en una celda. `scale` None = la mayor que quepa; `ax`, `ay`:
        // 0 = pegada al inicio de la celda, 0,5 = centrada, 1 = pegada al final.
        let fit = |p: usize, cell: [f32; 4], scale: Option<f32>, rotate: bool, ax: f32, ay: f32| -> Item {
            let (pw, ph) = size(p);
            let rot = rotate && (pw - ph).abs() > 0.5 && (cell[2] - cell[3]).abs() > 0.5 && (pw > ph) != (cell[2] > cell[3]);
            let (w0, h0) = if rot { (ph, pw) } else { (pw, ph) };
            let s = scale.unwrap_or_else(|| (cell[2] / w0.max(1.0)).min(cell[3] / h0.max(1.0)));
            let (w, h) = (w0 * s, h0 * s);
            Item { page: p, rect: [cell[0] + (cell[2] - w) * ax, cell[1] + (cell[3] - h) * ay, w, h], rot }
        };
        let center = if self.auto_center { 0.5 } else { 0.0 };
        let whole = [0.0, 0.0, area.0, area.1];
        match self.mode {
            1 => {
                let (Some(&Some(p)), Some((c, r))) = (sheet.slots.first(), sheet.tile) else { return out };
                let (pw, ph) = size(p);
                let s = (self.tile_scale / 100.0).clamp(0.1, 20.0);
                let (overlap, step, (cols, rows)) = self.poster((pw, ph), area);
                let (w, h) = (pw * s, ph * s);
                // la página ampliada va centrada en el conjunto de hojas
                let off = ((step.0 * cols as f32 + overlap - w) / 2.0, (step.1 * rows as f32 + overlap - h) / 2.0);
                out.items.push(Item { page: p, rect: [off.0 - c as f32 * step.0, off.1 - r as f32 * step.1, w, h], rot: false });
                let m = (overlap / 2.0).max(0.5);
                if self.cut_marks {
                    // una escuadra en cada esquina de lo que queda tras recortar el solape
                    let len = 14.0;
                    for (x, dx) in [(m, 1.0), (area.0 - m, -1.0)] {
                        for (y, dy) in [(m, 1.0), (area.1 - m, -1.0)] {
                            out.lines.push([x, y, x + len * dx, y]);
                            out.lines.push([x, y, x, y + len * dy]);
                        }
                    }
                }
                if self.labels {
                    let text = format!("{title} · {} {} · ({}, {})", tr("pág.", "p."), p + 1, r + 1, c + 1);
                    out.label = Some((text, [m + 5.0, area.1 - m - 4.0]));
                }
            }
            2 => {
                let (cols, rows) = self.grid(area.0 > area.1);
                let gap = 8.0;
                let (cw, ch) = ((area.0 - gap * (cols - 1) as f32) / cols as f32, (area.1 - gap * (rows - 1) as f32) / rows as f32);
                for (i, slot) in sheet.slots.iter().enumerate() {
                    let Some(p) = *slot else { continue };
                    let (c, r) = match self.order {
                        1 => (cols - 1 - i % cols, i / cols),
                        2 => (i / rows, i % rows),
                        3 => (cols - 1 - (i / rows).min(cols - 1), i % rows),
                        _ => (i % cols, i / cols),
                    };
                    out.items.push(fit(p, [c as f32 * (cw + gap), r as f32 * (ch + gap), cw, ch], None, self.auto_rotate, center, center));
                }
            }
            3 => {
                // dos mitades, con cada página pegada al doblez
                let wide = area.0 >= area.1;
                for (i, slot) in sheet.slots.iter().take(2).enumerate() {
                    let Some(p) = *slot else { continue };
                    let hug = if i == 0 { 1.0 } else { 0.0 };
                    let item = if wide {
                        fit(p, [i as f32 * area.0 / 2.0, 0.0, area.0 / 2.0, area.1], None, false, hug, 0.5)
                    } else {
                        fit(p, [0.0, i as f32 * area.1 / 2.0, area.0, area.1 / 2.0], None, false, 0.5, hug)
                    };
                    out.items.push(item);
                }
            }
            _ => {
                let Some(&Some(p)) = sheet.slots.first() else { return out };
                let scale = match self.size_mode {
                    1 => Some(1.0),
                    2 => Some((self.scale / 100.0).clamp(0.05, 8.0)),
                    _ => None,
                };
                let item = fit(p, whole, scale, self.auto_rotate, center, center);
                if self.bleed {
                    // marcas de corte por fuera de cada esquina de la página
                    let [x, y, w, h] = item.rect;
                    let (gap, len) = (4.0, 14.0);
                    for (cx, dx) in [(x, -1.0), (x + w, 1.0)] {
                        for (cy, dy) in [(y, -1.0), (y + h, 1.0)] {
                            out.lines.push([cx + gap * dx, cy, cx + (gap + len) * dx, cy]);
                            out.lines.push([cx, cy + gap * dy, cx, cy + (gap + len) * dy]);
                        }
                    }
                }
                out.items.push(item);
            }
        }
        out
    }
}

/// Zona imprimible de una hoja a partir de la medida de la impresora (`base`, tomada con la
/// orientación `base_land`): se gira si la hoja va en la otra orientación y, si el papel sigue
/// al tamaño de la página, se cambia el papel conservando los márgenes de la impresora.
fn caps_for(base: Caps, base_land: bool, landscape: bool, paper: Option<(f32, f32)>) -> Caps {
    let mut c = if landscape != base_land { base.swapped() } else { base };
    if let Some((w, h)) = paper {
        let (a, b) = (w.min(h), w.max(h));
        let (pw, ph) = if landscape { (b, a) } else { (a, b) };
        let (right, bottom) = ((c.phys_w - c.off_x - c.w).max(0), (c.phys_h - c.off_y - c.h).max(0));
        c.phys_w = ((pw * c.dpi_x as f32 / 72.0).round() as i32).max(1);
        c.phys_h = ((ph * c.dpi_y as f32 / 72.0).round() as i32).max(1);
        c.w = (c.phys_w - c.off_x - right).max(1);
        c.h = (c.phys_h - c.off_y - bottom).max(1);
    }
    c
}

// ---------------------------------------------------------------- envío a la impresora

/// Datos del documento que necesita el trabajo de impresión (va en otro hilo).
pub struct Job {
    pub bytes: Vec<u8>,
    pub password: Option<String>,
    pub title: String,
    pub printer: String,
    pub dm: DevMode,
    pub st: Settings,
    pub pages: Vec<usize>,
    /// Archivo de salida (para impresoras a archivo y para las pruebas).
    pub output: Option<String>,
}

/// El trabajo tal como se le pasa al proceso que imprime (el PDF va en un archivo aparte).
#[derive(serde::Serialize, serde::Deserialize)]
struct JobFile {
    pdf: String,
    password: Option<String>,
    title: String,
    printer: String,
    dm: DevMode,
    st: Settings,
    pages: Vec<usize>,
    output: Option<String>,
}

/// Imprime en un proceso aparte (este mismo programa con `--printjob`). PDFium no admite que
/// dos hilos lo usen a la vez, y la impresión vectorial lo llama directamente, sin el
/// cerrojo de `pdfium-render`: en otro proceso no estorba a la ventana, que sigue dibujando.
pub fn spawn_job(job: Job) -> Res<usize> {
    use std::os::windows::process::CommandExt;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join("SlimePDF").join(format!("print-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (pdf, json) = (dir.join("job.pdf"), dir.join("job.json"));
    let run = || -> Res<usize> {
        std::fs::write(&pdf, &job.bytes).map_err(|e| e.to_string())?;
        let file = JobFile { pdf: pdf.display().to_string(), password: job.password.clone(), title: job.title.clone(), printer: job.printer.clone(), dm: job.dm.clone(), st: job.st.clone(), pages: job.pages.clone(), output: job.output.clone() };
        std::fs::write(&json, serde_json::to_string(&file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // 0x08000000 = sin ventana de consola
        let out = std::process::Command::new(exe).arg("--printjob").arg(&json).creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        match text.lines().last().unwrap_or("").split_once(' ') {
            Some(("ok", n)) => n.trim().parse().map_err(|_| "result".to_string()),
            Some(("err", e)) => Err(e.trim().to_string()),
            _ => Err("process".into()),
        }
    };
    let res = run();
    let _ = std::fs::remove_dir_all(&dir);
    res
}

/// Lado del proceso que imprime: lee el trabajo que dejó `spawn_job` y lo manda.
pub fn run_job_file(json: &std::path::Path) -> Res<usize> {
    let text = std::fs::read_to_string(json).map_err(|e| e.to_string())?;
    let f: JobFile = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(&f.pdf).map_err(|e| e.to_string())?;
    let pdfium = crate::engine::init_pdfium()?;
    run_job(pdfium, Job { bytes, password: f.password, title: f.title, printer: f.printer, dm: f.dm, st: f.st, pages: f.pages, output: f.output })
}

/// Un documento abierto directamente con `pdfium.dll` (sin pasar por `pdfium-render`, que no
/// da acceso a `FPDF_RenderPage`): es lo que permite dibujar una página en la impresora con
/// órdenes de GDI en vez de como imagen.
struct RawDoc {
    doc: *mut core::ffi::c_void,
    load_page: unsafe extern "system" fn(*mut core::ffi::c_void, i32) -> *mut core::ffi::c_void,
    render: unsafe extern "system" fn(*mut core::ffi::c_void, *mut core::ffi::c_void, i32, i32, i32, i32, i32, i32),
    close_page: unsafe extern "system" fn(*mut core::ffi::c_void),
    close_doc: unsafe extern "system" fn(*mut core::ffi::c_void),
    /// PDFium lee de estos bytes mientras el documento esté abierto.
    _bytes: Vec<u8>,
}

impl RawDoc {
    /// Abre el documento. `pdfium.dll` ya está cargada e iniciada por `pdfium-render`.
    unsafe fn open(bytes: Vec<u8>, password: Option<&str>) -> Option<RawDoc> {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        let module = GetModuleHandleW(wide("pdfium.dll").as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = |name: &[u8]| GetProcAddress(module, name.as_ptr());
        type Load = unsafe extern "system" fn(*const u8, i32, *const u8) -> *mut core::ffi::c_void;
        let load: Load = std::mem::transmute(sym(b"FPDF_LoadMemDocument\0")?);
        let pass = password.map(|p| std::ffi::CString::new(p).unwrap_or_default());
        let doc = load(bytes.as_ptr(), bytes.len() as i32, pass.as_ref().map(|p| p.as_ptr() as *const u8).unwrap_or(null()));
        if doc.is_null() {
            return None;
        }
        Some(RawDoc {
            doc,
            load_page: std::mem::transmute(sym(b"FPDF_LoadPage\0")?),
            render: std::mem::transmute(sym(b"FPDF_RenderPage\0")?),
            close_page: std::mem::transmute(sym(b"FPDF_ClosePage\0")?),
            close_doc: std::mem::transmute(sym(b"FPDF_CloseDocument\0")?),
            _bytes: bytes,
        })
    }

    /// Dibuja la página en el rectángulo dado del dispositivo. `turns`: giros de 90° a la
    /// derecha (3 = 90° a la izquierda).
    unsafe fn draw(&self, hdc: *mut core::ffi::c_void, page: usize, rect: [i32; 4], turns: i32, flags: i32) -> bool {
        let p = (self.load_page)(self.doc, page as i32);
        if p.is_null() {
            return false;
        }
        (self.render)(hdc, p, rect[0], rect[1], rect[2], rect[3], turns, flags);
        (self.close_page)(p);
        true
    }
}

impl Drop for RawDoc {
    fn drop(&mut self) {
        unsafe { (self.close_doc)(self.doc) };
    }
}

fn to_bgra(rgba: &[u8], gray: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for p in rgba.chunks_exact(4) {
        if gray {
            let l = ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8;
            out.extend_from_slice(&[l, l, l, 255]);
        } else {
            out.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
    }
    out
}

/// Dibuja una franja de la página: `w` × `h` píxeles a partir de (`x`, `y`), como si la página
/// entera midiera `full`. Devuelve los píxeles (4 bytes cada uno) en el orden que da PDFium.
fn render_strip(page: &PdfPage, st: &Settings, full: (i32, i32), x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u8>> {
    let need = (w * h * 4) as usize;
    let draw = |annots: bool, forms: bool| -> Option<Vec<u8>> {
        let cfg = PdfRenderConfig::new().set_target_size(full.0, full.1).set_origin(-x, -y).render_form_data(forms).render_annotations(annots);
        let mut bmp = PdfBitmap::empty(w, h, PdfBitmapFormat::BGRA).ok()?;
        page.render_into_bitmap_with_config(&mut bmp, &cfg).ok()?;
        let mut v = bmp.as_rgba_bytes().to_vec();
        if v.len() < need {
            return None;
        }
        v.truncate(need);
        Some(v)
    };
    if st.document {
        return draw(st.annots, st.forms);
    }
    if !st.annots && !st.forms {
        return Some(vec![255; need]);
    }
    // Sin el documento: solo queda lo que los comentarios y formularios cambian sobre él.
    let (with, base) = (draw(st.annots, st.forms)?, draw(false, false)?);
    let mut out = vec![255u8; need];
    for ((o, a), b) in out.chunks_exact_mut(4).zip(with.chunks_exact(4)).zip(base.chunks_exact(4)) {
        if a != b {
            o.copy_from_slice(a);
        }
    }
    Some(out)
}

/// Manda una página a la impresora en el sitio que le toca de la hoja, por franjas para no
/// gastar memoria y dibujando solo la parte que cae dentro de la zona imprimible.
unsafe fn draw_item(hdc: *mut core::ffi::c_void, pdf: &PdfDocument, raw: Option<&RawDoc>, st: &Settings, caps: &Caps, it: &Item) -> Res<()> {
    let Ok(page) = pdf.pages().get(it.page as PdfPageIndex) else { return Ok(()) };
    let k = (caps.dpi_x as f32 / 72.0, caps.dpi_y as f32 / 72.0);
    let r = it.rect;
    // rectángulo de destino y su parte visible, en puntos del dispositivo
    let (dx, dy) = ((r[0] * k.0).round() as i32, (r[1] * k.1).round() as i32);
    let (dw, dh) = (((r[2] * k.0).round() as i32).max(1), ((r[3] * k.1).round() as i32).max(1));
    let (vx0, vy0, vx1, vy1) = (dx.max(0), dy.max(0), (dx + dw).min(caps.w), (dy + dh).min(caps.h));
    if vx1 <= vx0 || vy1 <= vy0 {
        return Ok(());
    }
    if let Some(raw) = raw {
        // Vectorial: PDFium dibuja la página con órdenes de GDI. 0x800 = para imprimir,
        // 1 = con anotaciones (y campos de formulario), 8 = en grises.
        let flags = 0x800 | if st.annots || st.forms { 1 } else { 0 } | if st.gray { 8 } else { 0 };
        let saved = SaveDC(hdc as _);
        // lo que se salga de la zona imprimible (póster, tamaño real) no se dibuja
        IntersectClipRect(hdc as _, vx0, vy0, vx1, vy1);
        let ok = raw.draw(hdc, it.page, [dx, dy, dw, dh], if it.rot { 3 } else { 0 }, flags);
        RestoreDC(hdc as _, saved);
        return if ok { Ok(()) } else { Err("render".into()) };
    }
    // La página se dibuja como mucho a la calidad pedida; la impresora la escala. `fw` × `fh`
    // es la página entera sin girar a esa calidad.
    let f = (st.dpi as f32 / caps.dpi_x as f32).min(1.0);
    let (fw, fh) = if it.rot { (dh, dw) } else { (dw, dh) };
    let (fw, fh) = (((fw as f32 * f).round() as i32).max(1), ((fh as f32 * f).round() as i32).max(1));
    let scale = |v: i32, from: i32, to: i32| (v as i64 * to as i64 / from.max(1) as i64) as i32;
    // parte de la página (sin girar) que hace falta. Girada: su eje Y corre a lo largo del
    // ancho del destino y su eje X baja desde el borde inferior.
    let (sx0, sy0, sx1, sy1) = if it.rot {
        (fw - scale(vy1 - dy, dh, fw), scale(vx0 - dx, dw, fh), fw - scale(vy0 - dy, dh, fw), scale(vx1 - dx, dw, fh))
    } else {
        (scale(vx0 - dx, dw, fw), scale(vy0 - dy, dh, fh), scale(vx1 - dx, dw, fw), scale(vy1 - dy, dh, fh))
    };
    let (sx0, sy0) = (sx0.clamp(0, fw - 1), sy0.clamp(0, fh - 1));
    let (sx1, sy1) = (sx1.clamp(sx0 + 1, fw), sy1.clamp(sy0 + 1, fh));
    let wv = sx1 - sx0;
    let rows = (3_000_000 / wv).clamp(16, 4096);
    let mut y = sy0;
    while y < sy1 {
        let hs = rows.min(sy1 - y);
        let Some(px) = render_strip(&page, st, (fw, fh), sx0, y, wv, hs) else { return Err("render".into()) };
        let bits = to_bgra(&px, st.gray);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of_val(&bmi.bmiHeader) as u32;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        // las franjas se reparten sin dejar rendijas entre ellas
        let (a, b) = (y - sy0, y + hs - sy0);
        if it.rot {
            // la franja horizontal de la página es una franja vertical de la hoja
            let mut turned = vec![0u8; bits.len()];
            let (wv_u, hs_u) = (wv as usize, hs as usize);
            for ty in 0..wv_u {
                let sx = wv_u - 1 - ty;
                for tx in 0..hs_u {
                    let (s, d) = ((tx * wv_u + sx) * 4, (ty * hs_u + tx) * 4);
                    turned[d..d + 4].copy_from_slice(&bits[s..s + 4]);
                }
            }
            let x0 = vx0 + scale(a, sy1 - sy0, vx1 - vx0);
            let x1 = vx0 + scale(b, sy1 - sy0, vx1 - vx0);
            bmi.bmiHeader.biWidth = hs;
            // altura negativa: la primera fila es la de arriba
            bmi.bmiHeader.biHeight = -wv;
            StretchDIBits(hdc as _, x0, vy0, (x1 - x0).max(1), vy1 - vy0, 0, 0, hs, wv, turned.as_ptr() as _, &bmi, 0, 0x00CC_0020);
        } else {
            let y0 = vy0 + scale(a, sy1 - sy0, vy1 - vy0);
            let y1 = vy0 + scale(b, sy1 - sy0, vy1 - vy0);
            bmi.bmiHeader.biWidth = wv;
            bmi.bmiHeader.biHeight = -hs;
            StretchDIBits(hdc as _, vx0, y0, vx1 - vx0, (y1 - y0).max(1), 0, 0, wv, hs, bits.as_ptr() as _, &bmi, 0, 0x00CC_0020);
        }
        y += hs;
    }
    Ok(())
}

/// Dibuja las marcas de corte y el rótulo de la hoja.
unsafe fn draw_marks(hdc: *mut core::ffi::c_void, caps: &Caps, lay: &Layout) {
    let k = (caps.dpi_x as f32 / 72.0, caps.dpi_y as f32 / 72.0);
    if !lay.lines.is_empty() {
        let pen = CreatePen(0, (caps.dpi_x / 200).max(1), 0);
        let old = SelectObject(hdc as _, pen as _);
        for l in &lay.lines {
            MoveToEx(hdc as _, (l[0] * k.0).round() as i32, (l[1] * k.1).round() as i32, null_mut());
            LineTo(hdc as _, (l[2] * k.0).round() as i32, (l[3] * k.1).round() as i32);
        }
        SelectObject(hdc as _, old);
        DeleteObject(pen as _);
    }
    if let Some((text, at)) = &lay.label {
        let face = wide("Segoe UI");
        let font = CreateFontW(-((7.0 * k.1).round() as i32), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, face.as_ptr());
        let old = SelectObject(hdc as _, font as _);
        // 1 = fondo transparente; 8 = el punto dado es la base del texto
        SetBkMode(hdc as _, 1);
        SetTextAlign(hdc as _, 8);
        let w: Vec<u16> = text.encode_utf16().collect();
        TextOutW(hdc as _, (at[0] * k.0).round() as i32, (at[1] * k.1).round() as i32, w.as_ptr(), w.len() as i32);
        SelectObject(hdc as _, old);
        DeleteObject(font as _);
    }
}

/// Imprime el trabajo. Devuelve cuántas hojas se enviaron.
pub fn run_job(pdfium: &'static Pdfium, job: Job) -> Res<usize> {
    // Vectorial salvo que se pida como imagen (o sin el documento, que solo se sabe hacer
    // comparando imágenes).
    let raw = if job.st.as_image || !job.st.document { None } else { unsafe { RawDoc::open(job.bytes.clone(), job.password.as_deref()) } };
    let pdf = pdfium.load_pdf_from_byte_vec(job.bytes, job.password.as_deref()).map_err(|e| format!("{e:?}"))?;
    let sizes: Vec<(f32, f32)> = pdf.pages().iter().map(|p| (p.width().value.max(1.0), p.height().value.max(1.0))).collect();
    let size = |p: usize| sizes.get(p).copied().unwrap_or((595.0, 842.0));
    let st = job.st;
    if job.pages.is_empty() {
        return Err("nopages".into());
    }
    let mut dm = job.dm;
    // deja en el DEVMODE la orientación y el papel de una hoja, validados por el controlador
    let setup = |dm: &mut DevMode, landscape: bool, paper: Option<(f32, f32)>| {
        st.apply(dm, landscape, paper);
        if let Some(valid) = doc_props(0, &job.printer, Some(dm), 8 | 2) {
            *dm = valid;
        }
    };
    let (mut landscape, mut paper) = st.base(&job.pages, &size);
    setup(&mut dm, landscape, paper);
    let wname = wide(&job.printer);
    let title = wide(&job.title);
    let output = job.output.as_deref().map(wide);
    unsafe {
        let hdc = CreateDCW(null(), wname.as_ptr(), null(), dm.ptr());
        if hdc.is_null() {
            return Err("printer".into());
        }
        let sheets = st.sheets(&job.pages, &size, Caps::read(hdc as _).area_pt());
        if sheets.is_empty() {
            DeleteDC(hdc);
            return Err("nopages".into());
        }
        let di = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: title.as_ptr(), lpszOutput: output.as_ref().map(|o| o.as_ptr()).unwrap_or(null()), lpszDatatype: null(), fwType: 0 };
        if StartDocW(hdc, &di) <= 0 {
            DeleteDC(hdc);
            return Err("startdoc".into());
        }
        // 4 = HALFTONE: reducir o ampliar con suavizado
        SetStretchBltMode(hdc, 4);
        let mut done = 0;
        let mut failed: Option<String> = None;
        'sheets: for sheet in &sheets {
            if sheet.landscape != landscape || st.paper_code(sheet.paper) != st.paper_code(paper) {
                landscape = sheet.landscape;
                paper = sheet.paper;
                setup(&mut dm, landscape, paper);
                ResetDCW(hdc, dm.ptr());
                SetStretchBltMode(hdc, 4);
            }
            let caps = Caps::read(hdc as _);
            if StartPage(hdc) <= 0 {
                failed = Some("startpage".into());
                break;
            }
            let lay = st.place(sheet, &size, caps.area_pt(), &job.title);
            for item in &lay.items {
                if let Err(e) = draw_item(hdc as _, &pdf, raw.as_ref(), &st, &caps, item) {
                    failed = Some(e);
                    break 'sheets;
                }
            }
            draw_marks(hdc as _, &caps, &lay);
            if EndPage(hdc) <= 0 {
                failed = Some("endpage".into());
                break;
            }
            done += 1;
        }
        match failed {
            Some(e) => {
                AbortDoc(hdc);
                DeleteDC(hdc);
                Err(e)
            }
            None => {
                EndDoc(hdc);
                DeleteDC(hdc);
                Ok(done)
            }
        }
    }
}

// ---------------------------------------------------------------- diálogo

/// Respuestas de las consultas a la impresora. Se hacen en otro hilo porque cargar el
/// controlador de una impresora (sobre todo de red) puede tardar varios segundos.
enum Msg {
    List(Vec<String>, usize),
    Dm(usize, Option<DevMode>),
    Caps((usize, bool, i16, u32), Option<Caps>),
    /// El usuario cerró el diálogo de propiedades (con los ajustes nuevos si aceptó).
    Props(Option<DevMode>),
}

pub struct PrintState {
    printers: Vec<String>,
    printer: usize,
    dm: Option<DevMode>,
    caps: Option<Caps>,
    /// Con qué ajustes se pidió `caps` (para volver a medir cuando cambian).
    caps_key: Option<(usize, bool, i16, u32)>,
    dm_rev: u32,
    /// Consultas pendientes: lista de impresoras y ajustes de la elegida.
    loading: bool,
    /// El diálogo de propiedades del controlador está abierto (en el hilo de impresoras).
    pub props_open: bool,
    tx: std::sync::mpsc::Sender<Msg>,
    rx: std::sync::mpsc::Receiver<Msg>,
    ctx: egui::Context,
    pub st: Settings,
    /// 0 = página actual, 1 = todas, 2 = personalizado.
    range: u8,
    custom: String,
    pub advanced: bool,
    /// Impresora que el usuario acaba de elegir en la lista (para recordarla).
    pub chosen: Option<String>,
    /// Lleva la lista de ajustes hasta el final (para las capturas de prueba).
    pub scroll_end: bool,
    /// Hoja que se ve en la vista previa.
    sheet: usize,
    current: usize,
    /// Páginas ya dibujadas para la vista previa: (página, ancho, contenido elegido).
    tex: HashMap<(usize, u32, u8), egui::TextureHandle>,
}

impl PrintState {
    /// `last` es la impresora usada la última vez: sale marcada si sigue instalada; si no
    /// (otra casa, otra oficina), la predeterminada de Windows.
    pub fn new(ctx: &egui::Context, current: usize, last: &str) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let s = PrintState {
            printers: Vec::new(),
            printer: 0,
            dm: None,
            caps: None,
            caps_key: None,
            dm_rev: 0,
            loading: true,
            props_open: false,
            tx: tx.clone(),
            rx,
            ctx: ctx.clone(),
            st: Settings::default(),
            range: 1,
            custom: String::new(),
            advanced: false,
            chosen: None,
            scroll_end: false,
            sheet: 0,
            current,
            tex: HashMap::new(),
        };
        let ctx = ctx.clone();
        let last = last.to_string();
        on_printer_thread(move || {
            let (names, def) = printers();
            let def = names.iter().position(|n| *n == last).unwrap_or(def);
            let first = names.get(def).cloned();
            let _ = tx.send(Msg::List(names, def));
            ctx.request_repaint();
            let _ = tx.send(Msg::Dm(def, first.and_then(|n| doc_props(0, &n, None, 2))));
            ctx.request_repaint();
        });
        s
    }

    /// Abre el diálogo de propiedades del controlador de la impresora. No va en el hilo de la
    /// ventana: algunos controladores (los de red sobre todo) tardan o consultan a la impresora
    /// antes de mostrarse, y la dejaban colgada.
    pub fn open_properties(&mut self, hwnd: isize) {
        if self.props_open {
            return;
        }
        let (Some(name), Some(mut dm)) = (self.name().map(|s| s.to_string()), self.dm.clone()) else { return };
        self.st.apply(&mut dm, self.st.landscape, None);
        self.props_open = true;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        on_printer_thread(move || {
            // 4 = con diálogo, 8 = a partir de estos ajustes, 2 = devolver el resultado
            let new = doc_props(hwnd, &name, Some(&dm), 4 | 8 | 2);
            let _ = tx.send(Msg::Props(new));
            ctx.request_repaint();
        });
    }

    fn name(&self) -> Option<&str> {
        self.printers.get(self.printer).map(|s| s.as_str())
    }

    /// Pide los ajustes predeterminados de la impresora elegida.
    fn load_printer(&mut self) {
        self.dm = None;
        self.loading = true;
        let Some(name) = self.name().map(|s| s.to_string()) else { return };
        let (tx, ctx, at) = (self.tx.clone(), self.ctx.clone(), self.printer);
        on_printer_thread(move || {
            let _ = tx.send(Msg::Dm(at, doc_props(0, &name, None, 2)));
            ctx.request_repaint();
        });
    }

    fn set_devmode(&mut self, dm: Option<DevMode>) {
        self.dm = dm;
        self.dm_rev += 1;
        if let Some(dm) = &self.dm {
            let (keep_gray, keep_copies, keep_paper, keep_land) = (self.st.gray, self.st.copies, self.st.paper, self.st.landscape);
            self.st.read(dm);
            // lo que es del documento y no de la impresora se conserva; también la orientación y el papel
            // (A4 mientras no se elija otro), que el controlador cambiaría por el suyo
            self.st.gray = keep_gray;
            self.st.copies = keep_copies;
            self.st.paper = keep_paper;
            self.st.landscape = keep_land;
        }
    }

    /// Recoge las respuestas que hayan llegado.
    fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::List(names, def) => {
                    self.printers = names;
                    self.printer = def;
                    if self.printers.is_empty() {
                        self.loading = false;
                    }
                }
                Msg::Dm(at, dm) => {
                    if at == self.printer {
                        self.loading = false;
                        self.set_devmode(dm);
                    }
                }
                Msg::Caps(key, caps) => {
                    if self.caps_key == Some(key) {
                        self.caps = caps;
                    }
                }
                Msg::Props(new) => {
                    self.props_open = false;
                    if let Some(new) = new {
                        self.st.read(&new);
                        self.dm = Some(new);
                        self.dm_rev += 1;
                    }
                }
            }
        }
    }

    /// Zona imprimible con los ajustes actuales. Si han cambiado se vuelve a medir en segundo
    /// plano y entretanto vale la última conocida.
    fn caps(&mut self) -> Caps {
        let key = (self.printer, self.st.landscape, self.st.paper, self.dm_rev);
        if self.caps_key != Some(key) {
            if let (Some(name), Some(mut dm)) = (self.name().map(|s| s.to_string()), self.dm.clone()) {
                self.caps_key = Some(key);
                self.st.apply(&mut dm, self.st.landscape, None);
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                on_printer_thread(move || {
                    let dm = doc_props(0, &name, Some(&dm), 8 | 2).unwrap_or(dm);
                    let _ = tx.send(Msg::Caps(key, caps_of(&name, &dm)));
                    ctx.request_repaint();
                });
            }
        }
        match self.caps {
            // mientras llega la medida nueva, la anterior girada si cambió la orientación
            Some(c) if (c.phys_w > c.phys_h) != self.st.landscape && self.caps_key.map(|k| k.1) == Some(self.st.landscape) => c.swapped(),
            Some(c) => c,
            None => Caps::fallback(self.st.landscape),
        }
    }

    fn pages(&self, count: usize) -> Vec<usize> {
        let mut v: Vec<usize> = match self.range {
            0 => vec![self.current.min(count.saturating_sub(1))],
            2 => crate::panels::parse_pages(&self.custom, count),
            _ => (0..count).collect(),
        };
        match self.st.subset {
            1 => v.retain(|p| p % 2 == 0),
            2 => v.retain(|p| p % 2 == 1),
            _ => {}
        }
        if self.st.reverse {
            v.reverse();
        }
        v
    }
}

/// Página para la vista previa, con el contenido elegido (documento, comentarios, formularios)
/// y en grises si así se va a imprimir.
fn preview_image(doc: &crate::engine::Doc, page: usize, px: u32, st: &Settings) -> Option<egui::ColorImage> {
    let mut img = doc.render_with(page, px, st.annots, st.forms)?;
    if !st.document {
        // sin el documento: solo lo que los comentarios y formularios cambian sobre él
        let base = doc.render_with(page, px, false, false)?;
        for (c, b) in img.pixels.iter_mut().zip(base.pixels.iter()) {
            if *c == *b {
                *c = Color32::WHITE;
            }
        }
    }
    if st.gray {
        for c in img.pixels.iter_mut() {
            let l = ((c.r() as u32 * 77 + c.g() as u32 * 150 + c.b() as u32 * 29) >> 8) as u8;
            *c = Color32::from_rgb(l, l, l);
        }
    }
    Some(img)
}

fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(text).font(theme::semi(13.5)));
    ui.add_space(2.0);
}

impl App {
    /// Contenido del diálogo de imprimir. Devuelve Some(true) al pulsar Imprimir y
    /// Some(false) al cancelar.
    pub fn print_ui(&mut self, ui: &mut egui::Ui, ps: &mut PrintState) -> Option<bool> {
        let p = self.pal;
        let hwnd = match self.hwnd {
            Some(raw_window_handle::RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        let Some(dv) = self.cur() else { return Some(false) };
        ps.poll();
        let count = dv.doc.page_count();
        // el diálogo se adapta a la altura de la ventana
        let tall = (ui.ctx().content_rect().height() - 250.0).clamp(330.0, 590.0);
        let infos = dv.doc.pages.clone();
        let size = |i: usize| infos.get(i).map(|x| (x.w, x.h)).unwrap_or((595.0, 842.0));
        let soon = tr("Disponible en una próxima versión", "Available in a future version");
        let mut out = None;
        ui.set_width(900.0);
        ui.horizontal_top(|ui| {
            // ---------------- ajustes ----------------
            ui.vertical(|ui| {
                ui.set_width(310.0);
                egui::ScrollArea::vertical().max_height(tall).auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(292.0);
                    if ps.props_open {
                        ui.disable();
                    }
                    ui.spacing_mut().item_spacing.y = 7.0;
                    ui.label(egui::RichText::new(tr("Impresora", "Printer")).font(theme::semi(13.5)));
                    ui.horizontal(|ui| {
                        let before = ps.printer;
                        let shown = match (ps.name(), ps.loading) {
                            (Some(n), _) => n.to_string(),
                            (None, true) => tr("Buscando impresoras…", "Looking for printers…").to_string(),
                            (None, false) => tr("No hay impresoras instaladas", "No printers installed").to_string(),
                        };
                        egui::ComboBox::from_id_salt("print_printer").width(236.0).selected_text(w::elide(ui, &shown, theme::reg(13.0), 200.0)).show_ui(ui, |ui| {
                            for (i, n) in ps.printers.iter().enumerate() {
                                ui.selectable_value(&mut ps.printer, i, n);
                            }
                        });
                        if ps.printer != before {
                            ps.load_printer();
                            ps.chosen = ps.name().map(|s| s.to_string());
                        }
                        // propiedades de la impresora: el diálogo de su controlador
                        if w::icon_btn(ui, &p, ic::GEAR_SIX, 30.0, 17.0, false, ps.dm.is_some())
                            .on_hover_text(tr("Propiedades de la impresora…", "Printer properties…"))
                            .clicked()
                        {
                            ps.open_properties(hwnd);
                        }
                    });
                    if ps.props_open {
                        ui.add(egui::Label::new(egui::RichText::new(tr("Abriendo las propiedades de la impresora en otra ventana… Si la impresora está apagada o no responde, su controlador puede tardar cerca de un minuto en mostrarla.", "Opening the printer properties in another window… If the printer is off or not responding, its driver can take about a minute to show it.")).font(theme::reg(12.0)).color(p.muted)).wrap());
                    }
                    if ps.loading && ps.name().is_some() {
                        ui.label(egui::RichText::new(tr("Consultando la impresora…", "Querying the printer…")).font(theme::reg(12.0)).color(p.muted));
                    }
                    ui.checkbox(&mut ps.st.gray, tr("Imprimir en escala de grises", "Gray print"));

                    section(ui, tr("Ajustes de impresión", "Print Settings"));
                    let selected = ps.pages(count);
                    let booklet = ps.st.mode == 3;
                    let sides = [tr("Una cara", "Single side"), tr("Doble cara · girar por el borde largo", "Both sides · flip on long edge"), tr("Doble cara · girar por el borde corto", "Both sides · flip on short edge")];
                    ui.add_enabled_ui(!booklet, |ui| {
                        // el folleto decide las caras por su cuenta (ver «Modo de impresión»)
                        let shown = if booklet { [sides[2], sides[0], sides[0]][ps.st.booklet_subset.min(2) as usize] } else { sides[ps.st.duplex.min(2) as usize] };
                        egui::ComboBox::from_id_salt("print_sides").width(280.0).selected_text(shown).show_ui(ui, |ui| {
                            for (i, s) in sides.iter().enumerate() {
                                ui.selectable_value(&mut ps.st.duplex, i as u8, *s);
                            }
                        });
                    });
                    let paper_name = |code: i16| -> String {
                        match PAPERS.iter().find(|x| x.1 == code) {
                            Some((n, c)) if *c != 0 => n.to_string(),
                            _ => tr("Papel predeterminado de la impresora", "Printer's default paper").to_string(),
                        }
                    };
                    // con «tamaño del archivo de origen» el papel lo pone la página
                    let from_source = ps.st.source_size && !booklet;
                    let source_name = selected.first().map(|&pg| {
                        let (pw, ph) = size(pg);
                        match paper_of(pw, ph) {
                            (256, a, b) => format!("{} · {:.1} × {:.1} cm", tr("Personalizado", "Custom"), a as f32 / 100.0, b as f32 / 100.0).replace('.', ","),
                            (code, _, _) => paper_name(code),
                        }
                    });
                    ui.add_enabled_ui(!from_source, |ui| {
                        let shown = match (from_source, &source_name) {
                            (true, Some(n)) => n.clone(),
                            _ => paper_name(ps.st.paper),
                        };
                        egui::ComboBox::from_id_salt("print_paper").width(280.0).selected_text(shown).show_ui(ui, |ui| {
                            for (_, code) in PAPERS {
                                ui.selectable_value(&mut ps.st.paper, code, paper_name(code));
                            }
                        });
                    });
                    ui.add_enabled(!booklet, egui::Checkbox::new(&mut ps.st.source_size, tr("Tamaño de página del archivo de origen", "The page size of the source file")))
                        .on_hover_text(tr("El papel se pide a la impresora del mismo tamaño que cada página del documento.", "The paper is requested from the printer at the size of each document page."));
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(ic::COPY).font(theme::icon(17.0)).color(p.icon)).on_hover_text(tr("Copias", "Copies"));
                        ui.label(tr("Copias", "Copies"));
                        ui.add(egui::DragValue::new(&mut ps.st.copies).range(1..=999).speed(0.1));
                    });
                    ui.horizontal(|ui| {
                        // sin el documento (solo comentarios o formularios) siempre va como imagen
                        let forced = !ps.st.document;
                        let mut on = ps.st.as_image || forced;
                        if ui.add_enabled(!forced, egui::Checkbox::new(&mut on, tr("Imprimir como imagen", "Print as image"))).changed() {
                            ps.st.as_image = on;
                        }
                        ui.add_enabled_ui(on, |ui| {
                            egui::ComboBox::from_id_salt("print_dpi").width(96.0).selected_text(format!("{} ppp", ps.st.dpi)).show_ui(ui, |ui| {
                                for q in QUALITY {
                                    let label = match q {
                                        150 => format!("150 ppp · {}", tr("borrador", "draft")),
                                        300 => format!("300 ppp · {}", tr("normal", "normal")),
                                        600 => format!("600 ppp · {}", tr("alta", "high")),
                                        _ => format!("{q} ppp"),
                                    };
                                    ui.selectable_value(&mut ps.st.dpi, q, label);
                                }
                            });
                        });
                    })
                    .response
                    .on_hover_text(tr(
                        "Sin marcar, el texto y los trazos se envían tal cual (más nítido). Márcalo si algo sale mal impreso: la página se manda como imagen a esta resolución.",
                        "Unchecked, text and lines are sent as they are (sharper). Check it if something prints wrong: the page is sent as an image at this resolution.",
                    ));

                    section(ui, tr("Orientación", "Orientation"));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        // el folleto y el papel del tamaño de la página deciden la orientación
                        let follows = ps.st.follows_page();
                        let land = ps.st.base(&selected, &size).0;
                        let free = !booklet && !follows;
                        if w::icon_btn(ui, &p, ic::FILE_TEXT, 34.0, 20.0, !land, free).on_hover_text(tr("Vertical", "Portrait")).clicked() {
                            ps.st.landscape = false;
                        }
                        if w::icon_btn(ui, &p, ic::RECTANGLE, 34.0, 20.0, land, free).on_hover_text(tr("Horizontal", "Landscape")).clicked() {
                            ps.st.landscape = true;
                        }
                        if !free {
                            ui.add_space(6.0);
                            let why = if booklet { tr("Horizontal (folleto)", "Landscape (booklet)") } else { tr("Según cada página", "Follows each page") };
                            ui.label(egui::RichText::new(why).font(theme::reg(12.0)).color(p.muted));
                        }
                    });

                    section(ui, tr("Intervalo de páginas", "Page Range"));
                    ui.radio_value(&mut ps.range, 0, format!("{} ({})", tr("Página actual", "Current page"), ps.current + 1));
                    ui.add_enabled(false, egui::RadioButton::new(false, tr("Vista actual", "Current view"))).on_disabled_hover_text(soon);
                    ui.radio_value(&mut ps.range, 1, tr("Todas las páginas", "All pages"));
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut ps.range, 2, tr("Personalizado", "Custom"));
                        let r = ui.add(egui::TextEdit::singleline(&mut ps.custom).hint_text("1-3, 5").desired_width(100.0));
                        if r.gained_focus() || r.changed() {
                            ps.range = 2;
                        }
                        ui.label(egui::RichText::new(format!("/ {count}")).color(p.muted));
                    });

                    ui.add_space(8.0);
                    let label = if ps.advanced { tr("Ocultar ajustes avanzados", "Hide Advanced Settings") } else { tr("Mostrar ajustes avanzados", "Show Advanced Settings") };
                    if ui.link(label).clicked() {
                        ps.advanced = !ps.advanced;
                    }
                    if ps.advanced {
                        section(ui, tr("Contenido", "Print Content"));
                        ui.checkbox(&mut ps.st.document, tr("Documento", "Document"));
                        ui.checkbox(&mut ps.st.annots, tr("Comentarios y marcas", "Comments"));
                        ui.checkbox(&mut ps.st.forms, tr("Formularios", "Form"));

                        section(ui, tr("Subconjunto", "Page Range"));
                        let subs = [tr("Todas las páginas del intervalo", "All Pages"), tr("Solo las impares", "Odd pages only"), tr("Solo las pares", "Even pages only")];
                        egui::ComboBox::from_id_salt("print_subset").width(280.0).selected_text(subs[ps.st.subset.min(2) as usize]).show_ui(ui, |ui| {
                            for (i, s) in subs.iter().enumerate() {
                                ui.selectable_value(&mut ps.st.subset, i as u8, *s);
                            }
                        });
                        ui.checkbox(&mut ps.st.reverse, tr("Invertir el orden", "Reverse pages"));

                        section(ui, tr("Marcas", "Marks"));
                        ui.add_enabled(ps.st.mode == 0, egui::Checkbox::new(&mut ps.st.bleed, tr("Marcas de corte", "Bleed Marks")))
                            .on_hover_text(tr("Dibuja marcas de corte en las esquinas de la página (se ven cuando la página es más pequeña que el papel).", "Draws trim marks at the page corners (visible when the page is smaller than the paper)."))
                            .on_disabled_hover_text(tr("Solo en el modo Tamaño", "Only in Size mode"));

                        section(ui, tr("Modo de impresión", "Print Mode"));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for (i, name) in [tr("Tamaño", "Size"), tr("Póster", "Poster"), tr("Múltiple", "Multiple"), tr("Folleto", "Booklet")].into_iter().enumerate() {
                                if ui.selectable_label(ps.st.mode == i as u8, name).clicked() {
                                    ps.st.mode = i as u8;
                                }
                            }
                        });
                        match ps.st.mode {
                            1 => {
                                ui.horizontal(|ui| {
                                    ui.label(tr("Escala del mosaico", "Tile scale"));
                                    ui.add(egui::DragValue::new(&mut ps.st.tile_scale).range(10.0..=1000.0).speed(1.0).max_decimals(0).suffix(" %"));
                                });
                                ui.horizontal(|ui| {
                                    ui.label(tr("Solape", "Overlap"));
                                    ui.add(egui::DragValue::new(&mut ps.st.overlap_cm).range(0.0..=5.0).speed(0.02).max_decimals(1).suffix(" cm"));
                                });
                                ui.checkbox(&mut ps.st.cut_marks, tr("Marcas de corte", "Cut marks"));
                                ui.checkbox(&mut ps.st.labels, tr("Rótulos (archivo, página y posición)", "Labels"));
                            }
                            2 => {
                                ui.horizontal(|ui| {
                                    ui.label(tr("Páginas por hoja", "Pages per sheet"));
                                    let shown = if ps.st.per_sheet == 0 { tr("Otro", "Custom").to_string() } else { ps.st.per_sheet.to_string() };
                                    egui::ComboBox::from_id_salt("print_nup").width(64.0).selected_text(shown).show_ui(ui, |ui| {
                                        for n in PER_SHEET {
                                            ui.selectable_value(&mut ps.st.per_sheet, n, n.to_string());
                                        }
                                        ui.selectable_value(&mut ps.st.per_sheet, 0, tr("Otro", "Custom"));
                                    });
                                    // columnas × filas: editables solo con la cuadrícula personalizada
                                    let custom = ps.st.per_sheet == 0;
                                    let (mut c, mut r) = if custom { (ps.st.custom_cols, ps.st.custom_rows) } else { ps.st.grid(ps.st.landscape) };
                                    ui.add_enabled(custom, egui::DragValue::new(&mut c).range(1..=10).speed(0.05));
                                    ui.label("×");
                                    ui.add_enabled(custom, egui::DragValue::new(&mut r).range(1..=10).speed(0.05));
                                    if custom {
                                        (ps.st.custom_cols, ps.st.custom_rows) = (c, r);
                                    }
                                });
                                let orders = [tr("Horizontal", "Horizontal"), tr("Horizontal invertido", "Horizontal reversed"), tr("Vertical", "Vertical"), tr("Vertical invertido", "Vertical reversed")];
                                ui.horizontal(|ui| {
                                    ui.label(tr("Orden", "Page order"));
                                    egui::ComboBox::from_id_salt("print_order").width(180.0).selected_text(orders[ps.st.order.min(3) as usize]).show_ui(ui, |ui| {
                                        for (i, s) in orders.iter().enumerate() {
                                            ui.selectable_value(&mut ps.st.order, i as u8, *s);
                                        }
                                    });
                                });
                                ui.checkbox(&mut ps.st.auto_rotate, tr("Girar automáticamente", "Auto rotate"));
                                ui.checkbox(&mut ps.st.auto_center, tr("Centrar automáticamente", "Auto center"));
                            }
                            3 => {
                                let subsets = [tr("Ambas caras", "Both sides"), tr("Solo el anverso", "Front side only"), tr("Solo el reverso", "Back side only")];
                                egui::ComboBox::from_id_salt("print_booklet").width(280.0).selected_text(subsets[ps.st.booklet_subset.min(2) as usize]).show_ui(ui, |ui| {
                                    for (i, s) in subsets.iter().enumerate() {
                                        ui.selectable_value(&mut ps.st.booklet_subset, i as u8, *s);
                                    }
                                });
                                let total = selected.len().div_ceil(4).max(1);
                                let (mut from, mut to) = ps.st.booklet_range(total);
                                ui.horizontal(|ui| {
                                    ui.label(tr("Hojas de la", "Sheets from"));
                                    let a = ui.add(egui::DragValue::new(&mut from).range(1..=total).speed(0.05)).changed();
                                    ui.label(tr("a la", "to"));
                                    let b = ui.add(egui::DragValue::new(&mut to).range(1..=total).speed(0.05)).changed();
                                    if a || b {
                                        ps.st.booklet_from = from.min(to.max(1));
                                        // 0 = hasta la última, aunque cambie el número de páginas
                                        ps.st.booklet_to = if to >= total { 0 } else { to.max(from) };
                                    }
                                    ui.label(egui::RichText::new(format!("/ {total}")).color(p.muted));
                                });
                                ui.horizontal(|ui| {
                                    ui.label(tr("Encuadernación", "Binding"));
                                    ui.radio_value(&mut ps.st.binding_right, false, tr("Izquierda", "Left"));
                                    ui.radio_value(&mut ps.st.binding_right, true, tr("Derecha", "Right"));
                                });
                                let hint = match ps.st.booklet_subset {
                                    0 => tr("Se imprime a doble cara volteando por el borde corto. Si la impresora no lo hace sola, imprime primero el anverso y después el reverso.", "Printed on both sides, flipped on the short edge. If the printer cannot do it by itself, print the front sides first and then the back sides."),
                                    1 => tr("Después vuelve a meter las hojas e imprime «Solo el reverso».", "Then put the sheets back in and print \"Back side only\"."),
                                    _ => tr("Para las hojas ya impresas con «Solo el anverso».", "For sheets already printed with \"Front side only\"."),
                                };
                                ui.add(egui::Label::new(egui::RichText::new(hint).font(theme::reg(12.0)).color(p.muted)).wrap());
                            }
                            _ => {
                                ui.radio_value(&mut ps.st.size_mode, 0, tr("Ajustar a la hoja", "Fit"));
                                ui.radio_value(&mut ps.st.size_mode, 1, tr("Tamaño real", "Actual size"));
                                ui.horizontal(|ui| {
                                    ui.radio_value(&mut ps.st.size_mode, 2, tr("Escala personalizada", "Custom scale"));
                                    ui.add_enabled(ps.st.size_mode == 2, egui::DragValue::new(&mut ps.st.scale).range(5.0..=800.0).speed(0.5).max_decimals(0).suffix(" %"));
                                });
                                ui.checkbox(&mut ps.st.auto_rotate, tr("Girar automáticamente", "Auto rotate"));
                                ui.checkbox(&mut ps.st.auto_center, tr("Centrar automáticamente", "Auto center"));
                            }
                        }
                    }
                    ui.add_space(6.0);
                    if ps.scroll_end {
                        ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                    }
                });
            });

            // ---------------- vista previa ----------------
            ui.vertical(|ui| {
                let pages = ps.pages(count);
                let base = ps.caps();
                let (base_land, base_paper) = ps.st.base(&pages, &size);
                let sheets = ps.st.sheets(&pages, &size, caps_for(base, ps.st.landscape, base_land, base_paper).area_pt());
                ps.sheet = ps.sheet.min(sheets.len().saturating_sub(1));
                let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall - 42.0), Sense::hover());
                let _ = resp;
                ui.painter().rect_filled(area, 8.0, p.canvas);
                ui.painter().text(pos2(area.center().x, area.min.y + 16.0), egui::Align2::CENTER_CENTER, &dv.doc.name, theme::reg(12.5), p.muted);
                match sheets.get(ps.sheet) {
                    None => {
                        ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, tr("No hay páginas que imprimir", "No pages to print"), theme::reg(13.5), p.muted);
                    }
                    Some(sheet) => {
                        let caps = caps_for(base, ps.st.landscape, sheet.landscape, sheet.paper);
                        // papel entero, en puntos
                        let (pw, ph) = (caps.phys_w as f32 * 72.0 / caps.dpi_x as f32, caps.phys_h as f32 * 72.0 / caps.dpi_y as f32);
                        let room = Rect::from_min_max(area.min + vec2(18.0, 34.0), area.max - vec2(18.0, 14.0));
                        let k = (room.width() / pw).min(room.height() / ph);
                        let paper = Rect::from_center_size(room.center(), vec2(pw * k, ph * k));
                        ui.painter().rect_filled(paper.translate(vec2(0.0, 3.0)).expand(1.0), 0.0, Color32::from_black_alpha(60));
                        ui.painter().rect_filled(paper, 0.0, Color32::WHITE);
                        let origin = paper.min + vec2(caps.off_x as f32 * 72.0 / caps.dpi_x as f32 * k, caps.off_y as f32 * 72.0 / caps.dpi_y as f32 * k);
                        let ppp = ui.ctx().pixels_per_point();
                        if ps.tex.len() > 24 {
                            ps.tex.clear();
                        }
                        let lay = ps.st.place(sheet, &size, caps.area_pt(), &dv.doc.name);
                        let flags = ps.st.gray as u8 | (ps.st.annots as u8) << 1 | (ps.st.forms as u8) << 2 | (ps.st.document as u8) << 3;
                        for it in &lay.items {
                            let rect = Rect::from_min_size(origin + vec2(it.rect[0] * k, it.rect[1] * k), vec2(it.rect[2] * k, it.rect[3] * k));
                            // la textura se pide en escalones para no rehacerla con cada cambio mínimo
                            let across = if it.rot { rect.height() } else { rect.width() };
                            let px = (((across * ppp) / 96.0).ceil() * 96.0).clamp(96.0, 1600.0) as u32;
                            let key = (it.page, px, flags);
                            if !ps.tex.contains_key(&key) {
                                if let Some(img) = preview_image(&dv.doc, it.page, px, &ps.st) {
                                    ps.tex.insert(key, ui.ctx().load_texture("print_preview", img, egui::TextureOptions::LINEAR));
                                }
                            }
                            if let Some(t) = ps.tex.get(&key) {
                                // lo que se sale del papel no se imprime
                                let vis = rect.intersect(paper);
                                if vis.width() > 1.0 && vis.height() > 1.0 {
                                    // Girada 90° a la izquierda: la cabecera de la página queda en el
                                    // lado izquierdo, así que su eje X sube por el eje Y de la hoja.
                                    let uv = |q: egui::Pos2| {
                                        let (fx, fy) = ((q.x - rect.min.x) / rect.width(), (q.y - rect.min.y) / rect.height());
                                        if it.rot {
                                            pos2(1.0 - fy, fx)
                                        } else {
                                            pos2(fx, fy)
                                        }
                                    };
                                    let mut mesh = egui::Mesh::with_texture(t.id());
                                    for q in [vis.left_top(), vis.right_top(), vis.left_bottom(), vis.right_bottom()] {
                                        mesh.vertices.push(egui::epaint::Vertex { pos: q, uv: uv(q), color: Color32::WHITE });
                                    }
                                    mesh.indices.extend([0, 1, 2, 2, 1, 3]);
                                    ui.painter().add(egui::Shape::mesh(mesh));
                                }
                            }
                        }
                        let marks = ui.painter().with_clip_rect(paper);
                        for l in &lay.lines {
                            marks.line_segment([origin + vec2(l[0] * k, l[1] * k), origin + vec2(l[2] * k, l[3] * k)], Stroke::new(1.0, Color32::BLACK));
                        }
                        if let Some((text, at)) = &lay.label {
                            let mut font = theme::reg(12.0);
                            font.size = (7.0 * k).max(4.0);
                            marks.text(origin + vec2(at[0] * k, at[1] * k), egui::Align2::LEFT_BOTTOM, text, font, Color32::BLACK);
                        }
                        if ps.st.mode == 3 {
                            // doblez del folleto (solo en la vista previa)
                            let fold = if paper.width() >= paper.height() { [paper.center_top(), paper.center_bottom()] } else { [paper.left_center(), paper.right_center()] };
                            ui.painter().extend(egui::Shape::dashed_line(&fold, Stroke::new(1.0, Color32::from_gray(165)), 4.0, 4.0));
                        }
                        ui.painter().rect_stroke(paper, 0.0, Stroke::new(1.0, p.border), StrokeKind::Outside);
                    }
                }
                ui.add_space(8.0);
                // navegación entre hojas
                let n = sheets.len();
                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - 250.0) / 2.0).max(0.0));
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (first, last) = (ps.sheet == 0, ps.sheet + 1 >= n);
                    if w::icon_btn(ui, &p, ic::CARET_DOUBLE_LEFT, 30.0, 15.0, false, !first).clicked() {
                        ps.sheet = 0;
                    }
                    if w::icon_btn(ui, &p, ic::CARET_LEFT, 30.0, 15.0, false, !first).clicked() {
                        ps.sheet -= 1;
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(110.0, 30.0), Sense::hover());
                    let text = if n == 0 { "–".to_string() } else { format!("{} / {}", ps.sheet + 1, n) };
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, text, theme::reg(13.5), p.text);
                    if w::icon_btn(ui, &p, ic::CARET_RIGHT, 30.0, 15.0, false, !last).clicked() {
                        ps.sheet += 1;
                    }
                    if w::icon_btn(ui, &p, ic::CARET_DOUBLE_RIGHT, 30.0, 15.0, false, !last).clicked() {
                        ps.sheet = n.saturating_sub(1);
                    }
                });
                let hojas = if n == 1 { tr("1 hoja", "1 sheet").to_string() } else { format!("{n} {}", tr("hojas", "sheets")) };
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(format!("{} · {} {}", hojas, pages.len(), tr("páginas", "pages"))).font(theme::reg(12.0)).color(p.muted));
                });
            });
        });
        ui.add_space(10.0);
        let can_print = ps.dm.is_some() && !ps.props_open && !ps.pages(count).is_empty();
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::dialog_btn(ui, &p, tr("Cancelar", "Cancel"), false).clicked() {
                out = Some(false);
            }
            ui.add_enabled_ui(can_print, |ui| {
                if w::dialog_btn(ui, &p, tr("Imprimir", "Print"), true).clicked() && can_print {
                    out = Some(true);
                }
            });
        });
        out
    }

    /// Prepara el trabajo de impresión con lo elegido en el diálogo.
    pub fn print_job(&self, ps: &PrintState, output: Option<String>) -> Option<Job> {
        let dv = self.cur()?;
        Some(Job {
            bytes: dv.doc.bytes.clone(),
            password: dv.doc.password.clone(),
            title: dv.doc.name.clone(),
            printer: ps.name()?.to_string(),
            dm: ps.dm.clone()?,
            st: ps.st.clone(),
            pages: ps.pages(dv.doc.page_count()),
            output,
        })
    }

    /// Manda el documento a la impresora en segundo plano.
    pub fn start_print(&mut self, ctx: &egui::Context, ps: &PrintState) {
        let Some(job) = self.print_job(ps, None) else {
            self.fail(ctx, tr("No se pudo preparar la impresión", "Could not prepare the print job"));
            return;
        };
        let Ok(pdfium) = self.pdfium.clone() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx2 = ctx.clone();
        let _ = pdfium;
        std::thread::spawn(move || {
            let _ = tx.send(spawn_job(job));
            ctx2.request_repaint();
        });
        self.printing = Some(rx);
        self.say(ctx, tr("Enviando a la impresora…", "Sending to the printer…"));
    }

    /// Avisa cuando termina el trabajo de impresión en curso.
    pub fn poll_print(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.printing else { return };
        match rx.try_recv() {
            Ok(Ok(n)) => {
                self.printing = None;
                let hojas = if n == 1 { tr("1 hoja enviada a la impresora", "1 sheet sent to the printer").to_string() } else { format!("{n} {}", tr("hojas enviadas a la impresora", "sheets sent to the printer")) };
                self.say(ctx, hojas);
            }
            Ok(Err(e)) => {
                self.printing = None;
                self.fail(ctx, format!("{} ({e})", tr("No se pudo imprimir", "Printing failed")));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.printing = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
}

impl PrintState {
    /// Hoja que enseña la vista previa (para las pruebas).
    pub fn test_sheet(&mut self, sheet: usize) {
        self.sheet = sheet;
    }

    /// Elige una impresora por nombre (para las pruebas).
    pub fn select(&mut self, name: &str) -> bool {
        match self.printers.iter().position(|n| n == name) {
            Some(i) => {
                self.printer = i;
                let dm = doc_props(0, name, None, 2);
                self.loading = false;
                self.set_devmode(dm);
                true
            }
            None => false,
        }
    }
}
