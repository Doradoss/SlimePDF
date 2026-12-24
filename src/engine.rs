//! Motor PDF: carga PDFium, mantiene el documento abierto y aplica cambios con deshacer/rehacer.

use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};

pub type Res<T> = Result<T, String>;

pub fn err<E: std::fmt::Debug>(e: E) -> String {
    format!("{e:?}")
}

pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "webp", "tif", "tiff"];

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .map(|e| IMAGE_EXTS.contains(&e.as_str()))
        .unwrap_or(false)
}

/// Busca pdfium.dll junto al programa y lo carga.
pub fn init_pdfium() -> Res<&'static Pdfium> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.to_path_buf());
            dirs.push(d.join("pdfium"));
        }
    }
    if let Ok(c) = std::env::current_dir() {
        dirs.push(c.join("pdfium"));
        dirs.push(c);
    }
    let mut last = String::from("pdfium.dll");
    for d in dirs {
        let p = Pdfium::pdfium_platform_library_name_at_path(&d);
        if p.exists() {
            match Pdfium::bind_to_library(&p) {
                Ok(b) => return Ok(Box::leak(Box::new(Pdfium::new(b)))),
                Err(e) => last = err(e),
            }
        }
    }
    Err(last)
}

/// Geometría de una página tal como se ve (ya girada), en puntos PDF.
#[derive(Clone, Copy, Debug)]
pub struct PageInfo {
    pub w: f32,
    pub h: f32,
    pub rot: u8,
    pub ox: f32,
    pub oy: f32,
}

impl PageInfo {
    /// Convierte un punto PDF a coordenadas de pantalla de la página (origen arriba-izquierda).
    pub fn to_disp(&self, x: f32, y: f32) -> (f32, f32) {
        let (w0, h0) = if self.rot % 2 == 1 { (self.h, self.w) } else { (self.w, self.h) };
        let (x, y) = (x - self.ox, y - self.oy);
        match self.rot {
            1 => (y, x),
            2 => (w0 - x, y),
            3 => (h0 - y, w0 - x),
            _ => (x, h0 - y),
        }
    }

    /// Inversa de `to_disp`: de la pantalla de la página a coordenadas PDF.
    pub fn to_pdf(&self, u: f32, v: f32) -> (f32, f32) {
        let (w0, h0) = if self.rot % 2 == 1 { (self.h, self.w) } else { (self.w, self.h) };
        let (x, y) = match self.rot {
            1 => (v, u),
            2 => (w0 - u, v),
            3 => (w0 - v, h0 - u),
            _ => (u, h0 - v),
        };
        (x + self.ox, y + self.oy)
    }

    /// Rectángulo PDF [izq, abajo, der, arriba] de un rectángulo de pantalla [izq, arriba, der, abajo].
    pub fn rect_to_pdf(&self, r: [f32; 4]) -> [f32; 4] {
        let a = self.to_pdf(r[0], r[1]);
        let b = self.to_pdf(r[2], r[3]);
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
    }

    /// Rectángulo en pantalla [izq, arriba, der, abajo] de un rectángulo PDF.
    pub fn rect_to_disp(&self, r: &PdfRect) -> [f32; 4] {
        let a = self.to_disp(r.left().value, r.bottom().value);
        let b = self.to_disp(r.right().value, r.top().value);
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
    }
}

pub struct Doc {
    pdfium: &'static Pdfium,
    pub pdf: PdfDocument<'static>,
    pub bytes: Vec<u8>,
    pub path: Option<PathBuf>,
    pub name: String,
    pub password: Option<String>,
    pub pages: Vec<PageInfo>,
    undo: Vec<Vec<u8>>,
    redo: Vec<Vec<u8>>,
    pub dirty: bool,
    /// Cambia cada vez que cambia el contenido; sirve para invalidar las imágenes en caché.
    pub revision: u64,
    /// Dibujar los comentarios (notas, resaltados…) al ver el documento.
    pub show_annots: bool,
    /// Contraseña con la que se cifrará al guardar.
    pub protect: Option<crate::doctools::Protect>,
    /// Etiqueta de cada página («iv», «A-3»…) cuando no coincide con su número.
    pub labels: Vec<Option<String>>,
}

const UNDO_BYTES_LIMIT: usize = 512 * 1024 * 1024;

pub fn is_password_error(e: &PdfiumError) -> bool {
    matches!(
        e,
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)
    )
}

impl Doc {
    pub fn from_bytes(
        pdfium: &'static Pdfium,
        bytes: Vec<u8>,
        path: Option<PathBuf>,
        name: String,
        password: Option<String>,
    ) -> Result<Self, PdfiumError> {
        let pdf = pdfium.load_pdf_from_byte_vec(bytes.clone(), password.as_deref())?;
        let mut d = Doc {
            pdfium,
            pdf,
            bytes,
            path,
            name,
            password,
            pages: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
            revision: 1,
            show_annots: true,
            protect: None,
            labels: Vec::new(),
        };
        d.refresh_pages();
        Ok(d)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Funde en un solo paso de deshacer todo lo hecho desde que había `depth` pasos.
    pub fn squash_undo(&mut self, depth: usize) {
        if self.undo.len() > depth + 1 {
            self.undo.truncate(depth + 1);
        }
    }

    fn refresh_pages(&mut self) {
        let mut v = Vec::new();
        self.labels.clear();
        for (i, page) in self.pdf.pages().iter().enumerate() {
            self.labels.push(page.label().filter(|l| !l.is_empty() && *l != (i + 1).to_string()).map(|l| l.to_string()));
            let rot = match page.rotation() {
                Ok(PdfPageRenderRotation::Degrees90) => 1,
                Ok(PdfPageRenderRotation::Degrees180) => 2,
                Ok(PdfPageRenderRotation::Degrees270) => 3,
                _ => 0,
            };
            let (ox, oy) = page
                .boundaries()
                .crop()
                .or_else(|_| page.boundaries().media())
                .map(|b| (b.bounds.left().value, b.bounds.bottom().value))
                .unwrap_or((0.0, 0.0));
            v.push(PageInfo {
                w: page.width().value.max(1.0),
                h: page.height().value.max(1.0),
                rot,
                ox,
                oy,
            });
        }
        self.pages = v;
    }

    fn reload(&mut self, bytes: Vec<u8>) -> Res<()> {
        let pdf = self
            .pdfium
            .load_pdf_from_byte_vec(bytes.clone(), self.password.as_deref())
            .map_err(err)?;
        self.pdf = pdf;
        self.bytes = bytes;
        self.revision += 1;
        self.refresh_pages();
        Ok(())
    }

    /// Aplica un cambio al documento guardando el estado anterior para poder deshacerlo.
    pub fn modify<F>(&mut self, f: F) -> Res<()>
    where
        F: FnOnce(&'static Pdfium, &mut PdfDocument<'static>) -> Res<()>,
    {
        let before = self.bytes.clone();
        if let Err(e) = f(self.pdfium, &mut self.pdf) {
            let _ = self.reload(before);
            return Err(e);
        }
        let after = match self.pdf.save_to_bytes() {
            Ok(b) => b,
            Err(e) => {
                let _ = self.reload(before);
                return Err(err(e));
            }
        };
        if let Err(e) = self.reload(after) {
            let _ = self.reload(before);
            return Err(e);
        }
        self.undo.push(before);
        let mut total: usize = self.undo.iter().map(|b| b.len()).sum();
        while total > UNDO_BYTES_LIMIT && self.undo.len() > 1 {
            total -= self.undo.remove(0).len();
        }
        self.redo.clear();
        self.dirty = true;
        Ok(())
    }

    /// Sustituye el documento por otros bytes (p. ej. tras una edición del contenido),
    /// guardando el estado anterior para deshacer. Si los bytes nuevos no se pueden abrir
    /// o cambian el número de páginas, se conserva el documento tal como estaba.
    pub fn replace(&mut self, bytes: Vec<u8>) -> Res<()> {
        let before = self.bytes.clone();
        let pages = self.page_count();
        if let Err(e) = self.reload(bytes) {
            let _ = self.reload(before);
            return Err(e);
        }
        if self.page_count() != pages {
            let _ = self.reload(before);
            return Err("pages".into());
        }
        self.undo.push(before);
        self.redo.clear();
        self.dirty = true;
        Ok(())
    }

    /// Ejecuta una edición del contenido con el editor propio y recarga el resultado.
    pub fn edit<T>(&mut self, f: impl FnOnce(&mut crate::pdfedit::Editor, crate::pdfedit::StdWidths) -> Res<T>) -> Res<T> {
        let pdfium = self.pdfium;
        let std = move |base: &str| std_widths(pdfium, base);
        let mut ed = crate::pdfedit::Editor::open(&self.bytes)?;
        let out = f(&mut ed, &std)?;
        let bytes = ed.save()?;
        self.replace(bytes)?;
        Ok(out)
    }

    /// Prueba una edición sobre una copia y la descarta: sirve para saber si haría algo.
    pub fn try_out<T>(&self, f: impl FnOnce(&mut crate::pdfedit::Editor) -> Res<T>) -> Res<T> {
        f(&mut crate::pdfedit::Editor::open(&self.bytes)?)
    }

    /// Copia de una sola página como documento aparte (para editarla en vivo sin tocar el
    /// documento entero en cada pulsación).
    pub fn single_page(&self, index: usize) -> Res<Doc> {
        let bytes = self.extract(&[index])?;
        Doc::from_bytes(self.pdfium, bytes, None, String::new(), None).map_err(err)
    }

    /// Sustituye el contenido de la página `index` por el de la copia editada `mini`.
    pub fn adopt_page(&mut self, index: usize, mini: &Doc) -> Res<()> {
        let other = crate::pdfedit::Editor::open(&mini.bytes)?;
        self.edit(|ed, _| ed.adopt_page(index, &other))
    }

    /// Imágenes de una página: (operador que la pinta, caja PDF [izq, abajo, der, arriba]).
    pub fn images(&self, index: usize) -> Res<Vec<(usize, [f64; 4])>> {
        let pdfium = self.pdfium;
        let std = move |base: &str| std_widths(pdfium, base);
        crate::pdfedit::Editor::open(&self.bytes)?.images(index, &std)
    }

    /// Notas y comentarios de todas las páginas.
    pub fn notes(&self) -> Res<Vec<Vec<crate::notes::Note>>> {
        let ed = crate::pdfedit::Editor::open(&self.bytes)?;
        Ok(crate::notes::list_all(&ed))
    }

    /// Formas y dibujos de todas las páginas.
    pub fn shapes(&self) -> Res<Vec<Vec<crate::shapes::Item>>> {
        let ed = crate::pdfedit::Editor::open(&self.bytes)?;
        Ok(self.pages.iter().enumerate().map(|(p, i)| crate::shapes::list(&ed, p, i)).collect())
    }

    /// Campos de formulario de todas las páginas.
    pub fn fields(&self) -> Res<Vec<Vec<crate::forms::Field>>> {
        let ed = crate::pdfedit::Editor::open(&self.bytes)?;
        Ok(self.pages.iter().enumerate().map(|(p, i)| crate::forms::list(&ed, p, i)).collect())
    }

    /// Enlaces de todas las páginas.
    pub fn links(&self) -> Res<Vec<Vec<crate::doctools::Link>>> {
        let ed = crate::pdfedit::Editor::open(&self.bytes)?;
        Ok(self.pages.iter().enumerate().map(|(p, i)| crate::doctools::links(&ed, p, i)).collect())
    }

    /// Píxeles originales de la imagen que ocupa (más o menos) la caja PDF `r` de la página,
    /// con su máscara aplicada. `None` si PDFium no la encuentra.
    pub fn image_pixels(&self, index: usize, r: [f32; 4]) -> Option<image::RgbaImage> {
        let page = self.pdf.pages().get(index as PdfPageIndex).ok()?;
        let mut best: Option<(f32, image::RgbaImage)> = None;
        for obj in page.objects().iter() {
            let Some(img) = obj.as_image_object() else { continue };
            let Ok(q) = obj.bounds() else { continue };
            let b = [q.left().value, q.bottom().value, q.right().value, q.top().value];
            let d = (b[0] - r[0]).abs() + (b[1] - r[1]).abs() + (b[2] - r[2]).abs() + (b[3] - r[3]).abs();
            if d > 6.0 || best.as_ref().map(|x| d >= x.0).unwrap_or(false) {
                continue;
            }
            if let Ok(pix) = img.get_processed_image(&self.pdf).or_else(|_| img.get_raw_image()) {
                best = Some((d, pix.to_rgba8()));
            }
        }
        best.map(|b| b.1)
    }

    /// Geometría de edición de una página: líneas y párrafos con sus posiciones de cursor.
    pub fn edit_geom(&self, index: usize) -> Res<EditGeom> {
        let pdfium = self.pdfium;
        let std = move |base: &str| std_widths(pdfium, base);
        let ed = crate::pdfedit::Editor::open(&self.bytes)?;
        let model = ed.model(index, &std)?;
        let info = *self.pages.get(index).ok_or("page")?;
        let disp = |p: (f64, f64)| info.to_disp(p.0 as f32, p.1 as f32);
        let mut lines = Vec::with_capacity(model.lines.len());
        for l in &model.lines {
            let (d, nrm) = (l.dir, (-l.dir.1, l.dir.0));
            let n = l.text.chars().count();
            let mut alongs = Vec::with_capacity(n + 1);
            let mut carets = Vec::with_capacity(n + 1);
            for p in 0..=n {
                let a = l.caret_at(p);
                alongs.push(a);
                let base = (d.0 * a + nrm.0 * l.base, d.1 * a + nrm.1 * l.base);
                let lo = disp((base.0 - nrm.0 * 0.24 * l.size, base.1 - nrm.1 * 0.24 * l.size));
                let hi = disp((base.0 + nrm.0 * 0.80 * l.size, base.1 + nrm.1 * 0.80 * l.size));
                carets.push([lo.0, lo.1, hi.0, hi.1]);
            }
            let a = info.to_disp(l.bbox[0] as f32, l.bbox[1] as f32);
            let b = info.to_disp(l.bbox[2] as f32, l.bbox[3] as f32);
            lines.push(LineGeom {
                text: l.text.clone(),
                rect: [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)],
                carets,
                alongs,
                base: l.base,
                size: l.size,
                dir: l.dir,
                block: l.block,
                font: model.line_font(l),
                leading: model.leading(l.block, l.size),
                block_start: {
                    let s = model.block_start(l.block);
                    if s.is_finite() && s < 1e9 { s } else { l.start() }
                },
            });
        }
        let blocks = model
            .blocks
            .iter()
            .map(|b| {
                let r = b.lines.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, &li| {
                    let r = lines[li].rect;
                    [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]
                });
                let mut rect = [r[0] - 2.0, r[1] - 1.5, r[2] + 2.0, r[3] + 1.5];
                let mut quad = [[rect[0], rect[1]], [rect[2], rect[1]], [rect[2], rect[3]], [rect[0], rect[3]]];
                let mut tilted = false;
                // contorno a lo largo del texto: extensión de las líneas sobre su dirección y su perpendicular
                if let Some(first) = b.lines.first().map(|li| &lines[*li]) {
                    let (d, nrm) = (first.dir, (-first.dir.1, first.dir.0));
                    let (mut a0, mut a1, mut b0, mut b1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
                    for &li in &b.lines {
                        let l = &lines[li];
                        a0 = a0.min(l.alongs.first().copied().unwrap_or(0.0));
                        a1 = a1.max(l.alongs.last().copied().unwrap_or(0.0));
                        b0 = b0.min(l.base - 0.26 * l.size);
                        b1 = b1.max(l.base + 0.82 * l.size);
                    }
                    let (a0, a1, b0, b1) = (a0 - 2.0, a1 + 2.0, b0 - 1.0, b1 + 1.0);
                    let corner = |a: f64, p: f64| {
                        let v = disp((d.0 * a + nrm.0 * p, d.1 * a + nrm.1 * p));
                        [v.0, v.1]
                    };
                    let q = [corner(a0, b1), corner(a1, b1), corner(a1, b0), corner(a0, b0)];
                    let top = (q[1][0] - q[0][0], q[1][1] - q[0][1]);
                    let len = (top.0 * top.0 + top.1 * top.1).sqrt().max(0.001);
                    // solo cuenta como inclinado si no va en horizontal ni en vertical
                    if (top.0.abs() / len) > 0.01 && (top.1.abs() / len) > 0.01 {
                        tilted = true;
                        quad = q;
                        rect = q.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, p| [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])]);
                    }
                }
                BlockGeom { lines: b.lines.clone(), rect, quad, tilted }
            })
            .collect();
        let minis = model
            .small_runs()
            .into_iter()
            .map(|r| {
                let (a, b) = (disp((r[0], r[1])), disp((r[2], r[3])));
                [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
            })
            .collect();
        Ok(EditGeom { lines, blocks, minis })
    }

    /// Fija la caja de recorte de varias páginas a partir de márgenes en pantalla (puntos):
    /// [arriba, abajo, izquierda, derecha].
    pub fn crop_pages(&mut self, pages: &[usize], margins: [f32; 4]) -> Res<()> {
        let infos = self.pages.clone();
        self.edit(|ed, _| {
            for &p in pages {
                let info = infos.get(p).ok_or("page")?;
                let r = info.rect_to_pdf([margins[2], margins[0], info.w - margins[3], info.h - margins[1]]);
                if r[2] - r[0] < 8.0 || r[3] - r[1] < 8.0 {
                    return Err("small".into());
                }
                ed.set_crop(p, [r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64])?;
            }
            Ok(())
        })
    }

    /// Líneas de texto editables de una página: (caja en pantalla, texto).
    pub fn edit_lines(&self, index: usize) -> Res<Vec<([f32; 4], String, f32)>> {
        let pdfium = self.pdfium;
        let std = move |base: &str| std_widths(pdfium, base);
        let ed = crate::pdfedit::Editor::open(&self.bytes)?;
        let model = ed.model(index, &std)?;
        let info = *self.pages.get(index).ok_or("page")?;
        Ok(model
            .lines
            .iter()
            .map(|l| {
                let a = info.to_disp(l.bbox[0] as f32, l.bbox[1] as f32);
                let b = info.to_disp(l.bbox[2] as f32, l.bbox[3] as f32);
                ([a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)], l.text.clone(), l.size as f32)
            })
            .collect())
    }

    /// Caracteres de una página con su caja en pantalla, en orden de lectura.
    pub fn chars(&self, index: usize) -> Vec<CharBox> {
        let mut out = Vec::new();
        let Some(info) = self.pages.get(index).copied() else { return out };
        let Ok(page) = self.pdf.pages().get(index as PdfPageIndex) else { return out };
        let Ok(text) = page.text() else { return out };
        for c in text.chars().iter() {
            let s = c.unicode_string().unwrap_or_default();
            let r = c.loose_bounds().map(|b| info.rect_to_disp(&b)).unwrap_or([0.0; 4]);
            out.push(CharBox { r, s });
        }
        out
    }

    /// Recorta una zona de la página como imagen (rectángulo en pantalla, puntos).
    pub fn render_area(&self, index: usize, r: [f32; 4], dpi: f32) -> Option<image::RgbaImage> {
        let info = self.pages.get(index)?;
        let k = dpi / 72.0;
        let (pw, ph) = ((info.w * k).round() as u32, (info.h * k).round() as u32);
        let (x0, y0) = ((r[0] * k).max(0.0) as u32, (r[1] * k).max(0.0) as u32);
        let (x1, y1) = (((r[2] * k) as u32).min(pw), ((r[3] * k) as u32).min(ph));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let img = self.render_region(index, pw, ph, x0, y0, x1 - x0, y1 - y0)?;
        let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
        image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, bytes)
    }

    pub fn undo(&mut self) -> Res<()> {
        if let Some(prev) = self.undo.pop() {
            let cur = self.bytes.clone();
            self.reload(prev)?;
            self.redo.push(cur);
            self.dirty = true;
        }
        Ok(())
    }

    pub fn redo(&mut self) -> Res<()> {
        if let Some(next) = self.redo.pop() {
            let cur = self.bytes.clone();
            self.reload(next)?;
            self.undo.push(cur);
            self.dirty = true;
        }
        Ok(())
    }

    pub fn save_to(&mut self, path: &Path) -> Res<()> {
        match &self.protect {
            Some(p) => std::fs::write(path, crate::doctools::protect(&self.bytes, p)?),
            None => std::fs::write(path, &self.bytes),
        }
        .map_err(|e| e.to_string())?;
        self.path = Some(path.to_path_buf());
        self.name = file_name(path);
        self.dirty = false;
        Ok(())
    }

    /// Dibuja una página como imagen con el ancho indicado en píxeles.
    pub fn render(&self, index: usize, width_px: u32) -> Option<egui::ColorImage> {
        self.render_with(index, width_px, self.show_annots, true)
    }

    /// Como `render`, eligiendo si se dibujan las anotaciones y los formularios.
    pub fn render_with(&self, index: usize, width_px: u32, annots: bool, forms: bool) -> Option<egui::ColorImage> {
        let page = self.pdf.pages().get(index as PdfPageIndex).ok()?;
        let info = self.pages.get(index)?;
        let w = width_px.clamp(8, 8000) as i32;
        let h = ((w as f32) * info.h / info.w).ceil().max(8.0) as i32;
        let cfg = PdfRenderConfig::new()
            .set_target_width(w)
            .set_maximum_height(h + 2)
            .render_form_data(forms)
            .render_annotations(annots);
        let bmp = page.render_with_config(&cfg).ok()?;
        let (w, h) = (bmp.width() as usize, bmp.height() as usize);
        let rgba = bmp.as_rgba_bytes();
        if w == 0 || h == 0 || rgba.len() < w * h * 4 {
            return None;
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba[..w * h * 4]))
    }

    /// Dibuja solo una región de la página, como si la página entera midiera
    /// `page_w` × `page_h` píxeles. Permite zooms muy altos usando poca memoria.
    #[allow(clippy::too_many_arguments)]
    pub fn render_region(&self, index: usize, page_w: u32, page_h: u32, x: u32, y: u32, w: u32, h: u32) -> Option<egui::ColorImage> {
        let page = self.pdf.pages().get(index as PdfPageIndex).ok()?;
        let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
        let mut bmp = PdfBitmap::empty(w as i32, h as i32, PdfBitmapFormat::BGRA).ok()?;
        let cfg = PdfRenderConfig::new()
            .set_target_size(page_w as i32, page_h as i32)
            .set_origin(-(x as i32), -(y as i32))
            .render_form_data(true)
            .render_annotations(self.show_annots);
        page.render_into_bitmap_with_config(&mut bmp, &cfg).ok()?;
        let rgba = bmp.as_rgba_bytes();
        let (w, h) = (w as usize, h as usize);
        if rgba.len() < w * h * 4 {
            return None;
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba[..w * h * 4]))
    }

    pub fn render_rgba(&self, index: usize, width_px: u32) -> Option<image::RgbaImage> {
        let img = self.render(index, width_px)?;
        let (w, h) = (img.size[0] as u32, img.size[1] as u32);
        let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
        image::RgbaImage::from_raw(w, h, bytes)
    }

    pub fn page_text(&self, index: usize) -> String {
        self.pdf
            .pages()
            .get(index as PdfPageIndex)
            .ok()
            .and_then(|p| p.text().ok().map(|t| t.all()))
            .unwrap_or_default()
    }

    /// Bloques de texto de una página (en coordenadas de pantalla, puntos), agrupados
    /// por líneas y párrafos. Es lo que resalta «Editar todo».
    pub fn text_blocks(&self, index: usize) -> Vec<[f32; 4]> {
        let Some(info) = self.pages.get(index).copied() else { return Vec::new() };
        let Ok(page) = self.pdf.pages().get(index as PdfPageIndex) else { return Vec::new() };
        let mut rects: Vec<[f32; 4]> = Vec::new();
        for o in page.objects().iter() {
            if o.as_text_object().is_none() {
                continue;
            }
            if let Ok(q) = o.bounds() {
                let r = info.rect_to_disp(&q.to_rect());
                if r[2] - r[0] > 0.2 && r[3] - r[1] > 0.2 {
                    rects.push(r);
                }
            }
            if rects.len() > 4000 {
                break;
            }
        }
        // 1) unir trozos de la misma línea
        let lines = merge_rects(rects, |a, b| {
            let ha = a[3] - a[1];
            let hb = b[3] - b[1];
            let overlap = a[3].min(b[3]) - a[1].max(b[1]);
            let gap = (b[0] - a[2]).max(a[0] - b[2]);
            overlap > 0.5 * ha.min(hb) && gap < 0.9 * ha.max(hb)
        });
        // 2) unir líneas consecutivas en párrafos
        //    (cada bloque recuerda la altura de línea y el último interlineado)
        struct Block {
            r: [f32; 4],
            line_h: f32,
            gap: Option<f32>,
        }
        let mut lines = lines;
        lines.sort_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
        let mut blocks: Vec<Block> = Vec::new();
        'line: for l in lines {
            let lh = l[3] - l[1];
            let start = blocks.len().saturating_sub(16);
            for b in blocks[start..].iter_mut() {
                let vgap = l[1] - b.r[3];
                let overlap = b.r[2].min(l[2]) - b.r[0].max(l[0]);
                let similar = lh.max(b.line_h) < 1.35 * lh.min(b.line_h);
                // mismo interlineado que el resto del párrafo (o pequeño si es la segunda línea)
                let regular = match b.gap {
                    Some(g) => (vgap - g).abs() < 0.25 * b.line_h,
                    None => vgap < 0.75 * b.line_h,
                };
                if similar && regular && vgap > -0.4 * lh && overlap > 0.3 * (l[2] - l[0]).min(b.r[2] - b.r[0]) {
                    b.r = [b.r[0].min(l[0]), b.r[1].min(l[1]), b.r[2].max(l[2]), b.r[3].max(l[3])];
                    b.gap = Some(vgap);
                    continue 'line;
                }
            }
            blocks.push(Block { r: l, line_h: lh, gap: None });
        }
        blocks
            .into_iter()
            .map(|b| b.r)
            .map(|r| [r[0] - 1.5, r[1] - 1.5, r[2] + 1.5, r[3] + 1.5])
            .collect()
    }

    /// Busca un texto en todo el documento: devuelve (página, rectángulo en pantalla).
    pub fn search(&self, query: &str, match_case: bool) -> Vec<(usize, [f32; 4])> {
        let mut out = Vec::new();
        if query.trim().is_empty() {
            return out;
        }
        let opts = PdfSearchOptions::new().match_case(match_case);
        for (i, page) in self.pdf.pages().iter().enumerate() {
            let info = self.pages[i];
            if let Ok(text) = page.text() {
                if let Ok(search) = text.search(query, &opts) {
                    for segs in search.iter(PdfSearchDirection::SearchForward) {
                        for seg in segs.iter() {
                            out.push((i, info.rect_to_disp(&seg.bounds())));
                        }
                        if out.len() > 5000 {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }

    /// Crea un PDF nuevo solo con las páginas indicadas.
    pub fn extract(&self, pages: &[usize]) -> Res<Vec<u8>> {
        let mut new = self.pdfium.create_new_pdf().map_err(err)?;
        for (k, &i) in pages.iter().enumerate() {
            new.pages_mut()
                .copy_page_from_document(&self.pdf, i as PdfPageIndex, k as PdfPageIndex)
                .map_err(err)?;
        }
        new.save_to_bytes().map_err(err)
    }

    pub fn pdf_version(&self) -> String {
        let v = format!("{:?}", self.pdf.version());
        match v.strip_prefix("Pdf") {
            Some(rest) if rest.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) => rest.replace('_', "."),
            _ => v,
        }
    }

    /// Metadatos del documento (título, autor, fechas…). Cadena vacía si no existe.
    pub fn meta(&self, tag: PdfDocumentMetadataTagType) -> String {
        let v = self.pdf.metadata().get(tag).map(|t| t.value().to_string()).unwrap_or_default();
        if matches!(tag, PdfDocumentMetadataTagType::CreationDate | PdfDocumentMetadataTagType::ModificationDate) {
            pdf_date(&v)
        } else {
            v
        }
    }

    pub fn word_count(&self) -> usize {
        (0..self.page_count()).map(|i| self.page_text(i).split_whitespace().count()).sum()
    }

    /// true si el archivo está cifrado, y la lista de permisos (nombre en es/en, permitido).
    pub fn security(&self) -> (bool, Vec<(&'static str, &'static str, bool)>) {
        let perms = self.pdf.permissions();
        let protected = !matches!(perms.security_handler_revision(), Ok(PdfSecurityHandlerRevision::Unprotected));
        let list = vec![
            ("Imprimir", "Printing", perms.can_print_high_quality().unwrap_or(true) || perms.can_print_only_low_quality().unwrap_or(true)),
            ("Modificar el contenido", "Changing the content", perms.can_modify_document_content().unwrap_or(true)),
            ("Organizar páginas", "Document assembly", perms.can_assemble_document().unwrap_or(true)),
            ("Copiar texto e imágenes", "Copying text and images", perms.can_extract_text_and_graphics().unwrap_or(true)),
            ("Añadir comentarios", "Commenting", perms.can_add_or_modify_text_annotations().unwrap_or(true)),
            ("Rellenar formularios", "Filling form fields", perms.can_fill_existing_interactive_form_fields().unwrap_or(true)),
            ("Crear campos de formulario", "Creating form fields", perms.can_create_new_interactive_form_fields().unwrap_or(true)),
        ];
        (protected, list)
    }

    /// Fuentes usadas en el documento (mira como mucho las primeras 40 páginas).
    pub fn font_names(&self) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        for i in 0..self.page_count().min(40) {
            let Ok(page) = self.pdf.pages().get(i as PdfPageIndex) else { continue };
            for o in page.objects().iter() {
                if let Some(t) = o.as_text_object() {
                    let f = t.font();
                    let mut name = f.family();
                    if name.is_empty() {
                        name = f.name();
                    }
                    if !name.is_empty() && !out.iter().any(|(n, _)| *n == name) {
                        out.push((name, f.is_embedded().unwrap_or(false)));
                    }
                }
            }
        }
        out.sort();
        out
    }
}

/// Convierte una fecha de PDF («D:20190422214300-05'00'») en «22/04/2019 21:43».
fn pdf_date(s: &str) -> String {
    let d: String = s.trim_start_matches("D:").chars().take_while(|c| c.is_ascii_digit()).collect();
    if d.len() < 8 {
        return s.to_string();
    }
    let mut out = format!("{}/{}/{}", &d[6..8], &d[4..6], &d[0..4]);
    if d.len() >= 12 {
        out.push_str(&format!(" {}:{}", &d[8..10], &d[10..12]));
    }
    out
}

/// Une rectángulos mientras `near` diga que dos de ellos van juntos.
fn merge_rects(mut rects: Vec<[f32; 4]>, near: impl Fn(&[f32; 4], &[f32; 4]) -> bool) -> Vec<[f32; 4]> {
    rects.sort_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
    let mut changed = true;
    let mut guard = 0;
    while changed && guard < 12 {
        changed = false;
        guard += 1;
        let mut out: Vec<[f32; 4]> = Vec::with_capacity(rects.len());
        'next: for r in rects.drain(..) {
            // solo se compara con los últimos: están ordenados de arriba abajo
            let start = out.len().saturating_sub(24);
            for o in out[start..].iter_mut() {
                if near(o, &r) {
                    *o = [o[0].min(r[0]), o[1].min(r[1]), o[2].max(r[2]), o[3].max(r[3])];
                    changed = true;
                    continue 'next;
                }
            }
            out.push(r);
        }
        rects = out;
    }
    rects
}

/// Línea de texto editable. Las cajas van en pantalla (puntos de página, origen arriba-izq.).
#[derive(Clone, Debug)]
pub struct LineGeom {
    pub text: String,
    pub rect: [f32; 4],
    /// Segmento del cursor para cada posición 0..=n: [x abajo, y abajo, x arriba, y arriba].
    pub carets: Vec<[f32; 4]>,
    /// Posición de cada cursor a lo largo de la línea base (coordenadas de página).
    pub alongs: Vec<f64>,
    pub base: f64,
    pub size: f64,
    /// Nombre de la fuente principal de la línea (sin prefijo de subconjunto).
    pub font: String,
    pub dir: (f64, f64),
    pub block: usize,
    pub leading: f64,
    pub block_start: f64,
}

impl LineGeom {
    pub fn len(&self) -> usize {
        self.carets.len().saturating_sub(1)
    }
}

#[derive(Clone, Debug)]
pub struct BlockGeom {
    pub lines: Vec<usize>,
    /// Caja recta que lo contiene (para guías, ajuste y recortes de dibujo).
    pub rect: [f32; 4],
    /// Contorno que sigue la inclinación del texto: arriba-izq, arriba-der, abajo-der y
    /// abajo-izq según se lee el texto.
    pub quad: [[f32; 2]; 4],
    /// El texto está inclinado (el contorno no coincide con `rect`).
    pub tilted: bool,
}

impl BlockGeom {
    /// ¿Está el punto dentro del contorno (con un margen)?
    pub fn contains(&self, pt: (f32, f32), margin: f32) -> bool {
        if !self.tilted {
            let r = self.rect;
            return pt.0 >= r[0] - margin && pt.0 <= r[2] + margin && pt.1 >= r[1] - margin && pt.1 <= r[3] + margin;
        }
        // dentro de un cuadrilátero convexo: al mismo lado de sus cuatro bordes
        let mut sign = 0.0f32;
        for i in 0..4 {
            let (a, b) = (self.quad[i], self.quad[(i + 1) % 4]);
            let cross = (b[0] - a[0]) * (pt.1 - a[1]) - (b[1] - a[1]) * (pt.0 - a[0]);
            let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt().max(0.001);
            let d = cross / len;
            if d.abs() <= margin {
                continue;
            }
            if sign == 0.0 {
                sign = d.signum();
            } else if d.signum() != sign {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug, Default)]
pub struct EditGeom {
    pub lines: Vec<LineGeom>,
    pub blocks: Vec<BlockGeom>,
    /// Cajas (en pantalla) de subíndices, superíndices y demás texto pequeño dentro de una
    /// línea: se dibujan como bloques menores.
    pub minis: Vec<[f32; 4]>,
}

impl EditGeom {
    /// Línea cuya base y comienzo se parecen más a los dados (para seguirla tras un cambio).
    pub fn find_line(&self, base: f64, start: f64) -> Option<usize> {
        let mut best: Option<(usize, f64)> = None;
        for (i, l) in self.lines.iter().enumerate() {
            let d = (l.base - base).abs() * 6.0 + (l.alongs.first().copied().unwrap_or(0.0) - start).abs();
            if best.map(|b| d < b.1).unwrap_or(true) {
                best = Some((i, d));
            }
        }
        best.map(|b| b.0)
    }

    /// Línea y posición de cursor más cercanas a un punto de la página (pantalla).
    pub fn hit(&self, pt: (f32, f32)) -> Option<(usize, usize)> {
        let block = self.block_at(pt)?;
        self.hit_in_block(block, pt)
    }

    /// Párrafo que hay bajo un punto.
    pub fn block_at(&self, pt: (f32, f32)) -> Option<usize> {
        self.blocks.iter().position(|b| b.contains(pt, 1.0))
    }

    /// Como `hit`, pero dentro de un párrafo concreto aunque el punto caiga fuera.
    pub fn hit_in_block(&self, block: usize, pt: (f32, f32)) -> Option<(usize, usize)> {
        // dentro del párrafo, la línea más cercana en vertical
        let line = *self.blocks.get(block)?.lines.iter().min_by(|a, b| {
            let d = |l: usize| {
                let r = self.lines[l].rect;
                if pt.1 < r[1] {
                    r[1] - pt.1
                } else if pt.1 > r[3] {
                    pt.1 - r[3]
                } else {
                    0.0
                }
            };
            d(**a).total_cmp(&d(**b))
        })?;
        let l = &self.lines[line];
        let pos = (0..l.carets.len()).min_by(|a, b| {
            let d = |i: usize| {
                let c = l.carets[i];
                let (mx, my) = ((c[0] + c[2]) / 2.0, (c[1] + c[3]) / 2.0);
                (mx - pt.0).abs() + (my - pt.1).abs() * 0.05
            };
            d(*a).total_cmp(&d(*b))
        })?;
        Some((line, pos))
    }
}

/// Un carácter de la página: caja en pantalla [izq, arriba, der, abajo] y su texto.
#[derive(Clone, Debug)]
pub struct CharBox {
    pub r: [f32; 4],
    pub s: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Markup {
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
}

/// Anchos (milésimas de em, por código WinAnsi) de una fuente estándar, medidos con PDFium.
pub fn std_widths(pdfium: &'static Pdfium, base: &str) -> Option<Vec<f32>> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static CACHE: Mutex<Option<HashMap<String, Vec<f32>>>> = Mutex::new(None);
    if let Ok(g) = CACHE.lock() {
        if let Some(v) = g.as_ref().and_then(|m| m.get(base)) {
            return Some(v.clone());
        }
    }
    let mut doc = pdfium.create_new_pdf().ok()?;
    let font = {
        let f = doc.fonts_mut();
        match base {
            "Helvetica" => f.helvetica(),
            "Helvetica-Bold" => f.helvetica_bold(),
            "Helvetica-Oblique" => f.helvetica_oblique(),
            "Helvetica-BoldOblique" => f.helvetica_bold_oblique(),
            "Times-Roman" => f.times_roman(),
            "Times-Bold" => f.times_bold(),
            "Times-Italic" => f.times_italic(),
            "Times-BoldItalic" => f.times_bold_italic(),
            "Courier" => f.courier(),
            "Courier-Bold" => f.courier_bold(),
            "Courier-Oblique" => f.courier_oblique(),
            "Courier-BoldOblique" => f.courier_bold_oblique(),
            _ => return None,
        }
    };
    // El avance de un carácter c es ancho("xcx") − ancho("xx"): así se mide también el espacio.
    let measure = |s: &str| -> Option<f32> {
        let o = PdfPageTextObject::new(&doc, s, font, PdfPoints::new(1000.0)).ok()?;
        Some(o.bounds().ok()?.width().value)
    };
    let base_w = measure("xx")?;
    let mut out = vec![0.0f32; 256];
    for code in 32u32..256 {
        let ch = match code {
            0x20..=0x7e | 0xa0..=0xff => char::from_u32(code),
            _ => None,
        };
        let w = ch.and_then(|c| measure(&format!("x{c}x"))).map(|w| w - base_w).unwrap_or(0.0);
        out[code as usize] = if w > 1.0 && w < 2000.0 { w } else { 500.0 };
    }
    if let Ok(mut g) = CACHE.lock() {
        g.get_or_insert_with(HashMap::new).insert(base.to_string(), out.clone());
    }
    Some(out)
}

/// Añade una marca de texto (resaltado, subrayado…) sobre los rectángulos dados (PDF).
/// (La opacidad va en el canal alfa del color.)
pub fn add_markup(pdf: &mut PdfDocument<'static>, page: usize, kind: Markup, rects: &[[f32; 4]], color: PdfColor) -> Res<()> {
    if rects.is_empty() {
        return Ok(());
    }
    let mut page = pdf.pages().get(page as PdfPageIndex).map_err(err)?;
    let quads: Vec<PdfQuadPoints> = rects
        .iter()
        // PDFium espera los vértices en este orden: arriba-izq, arriba-der, abajo-izq, abajo-der
        .map(|r| PdfQuadPoints::new_from_values(r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]))
        .collect();
    // el rectángulo de la anotación debe abarcar todas las zonas marcadas (con algo de margen
    // para el subrayado ondulado), o PDFium recorta lo que dibuja
    let u = rects
        .iter()
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, r| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]);
    let bounds = PdfRect::new_from_values(u[1] - 2.0, u[0] - 1.0, u[3] + 1.0, u[2] + 1.0);
    let annots = page.annotations_mut();
    macro_rules! build {
        ($create:ident) => {{
            let mut a = annots.$create().map_err(err)?;
            a.set_bounds(bounds).map_err(err)?;
            a.set_stroke_color(color).map_err(err)?;
            for q in quads {
                a.attachment_points_mut().create_attachment_point_at_end(q).map_err(err)?;
            }
        }};
    }
    match kind {
        Markup::Highlight => build!(create_highlight_annotation),
        Markup::Underline => build!(create_underline_annotation),
        Markup::Strikeout => build!(create_strikeout_annotation),
        Markup::Squiggly => build!(create_squiggly_annotation),
    }
    Ok(())
}

/// Una marca de texto que ya está en la página.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkInfo {
    /// Posición entre las anotaciones de la página.
    pub index: usize,
    pub kind: Markup,
    /// Zonas marcadas, en coordenadas PDF [izq, abajo, der, arriba].
    pub quads: Vec<[f32; 4]>,
    /// Color y opacidad (rojo, verde, azul, alfa).
    pub color: [u8; 4],
    /// Comentario de la marca (el texto de la anotación).
    pub note: String,
}

/// Marcas de texto (resaltado, subrayado…) de una página.
pub fn marks(pdf: &PdfDocument<'static>, page: usize) -> Vec<MarkInfo> {
    let Ok(page) = pdf.pages().get(page as PdfPageIndex) else { return Vec::new() };
    let mut out = Vec::new();
    for (index, a) in page.annotations().iter().enumerate() {
        let kind = match a.annotation_type() {
            PdfPageAnnotationType::Highlight => Markup::Highlight,
            PdfPageAnnotationType::Underline => Markup::Underline,
            PdfPageAnnotationType::Strikeout => Markup::Strikeout,
            PdfPageAnnotationType::Squiggly => Markup::Squiggly,
            _ => continue,
        };
        let quads: Vec<[f32; 4]> = a.attachment_points().iter().map(|q| [q.left().value, q.bottom().value, q.right().value, q.top().value]).collect();
        if quads.is_empty() {
            continue;
        }
        // Cuando PDFium ya ha dibujado la anotación le guarda su dibujo, y entonces su color
        // solo se puede leer de ese dibujo: pedírselo a la anotación hace fallar a PDFium.
        let drawn = a.objects().iter().next().and_then(|o| if kind == Markup::Highlight { o.fill_color().ok() } else { o.stroke_color().ok() });
        let color = match drawn {
            Some(c) => Some(c),
            None if a.objects().is_empty() => a.stroke_color().ok(),
            None => None,
        };
        let color = color.map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).unwrap_or([255, 221, 51, 255]);
        out.push(MarkInfo { index, kind, quads, color, note: a.contents().unwrap_or_default() });
    }
    out
}

/// Quita una marca de la página.
pub fn delete_mark(pdf: &mut PdfDocument<'static>, page: usize, index: usize) -> Res<()> {
    let mut page = pdf.pages().get(page as PdfPageIndex).map_err(err)?;
    let annots = page.annotations_mut();
    let a = annots.get(index as PdfPageAnnotationIndex).map_err(err)?;
    annots.delete_annotation(a).map_err(err)
}

/// Cambia el color y la opacidad de una marca. Se quita y se vuelve a crear sobre las mismas
/// zonas (PDFium no deja cambiar el color de una anotación que ya tiene su dibujo guardado),
/// así que pasa a ser la última anotación de la página.
pub fn recolor_mark(pdf: &mut PdfDocument<'static>, page: usize, index: usize, color: PdfColor) -> Res<()> {
    let info = marks(pdf, page).into_iter().find(|m| m.index == index).ok_or_else(|| "mark".to_string())?;
    delete_mark(pdf, page, index)?;
    add_markup(pdf, page, info.kind, &info.quads, color)?;
    // la marca nueva es la última: conserva el comentario de la anterior
    match marks(pdf, page).last() {
        Some(new) if !info.note.is_empty() => set_mark_note(pdf, page, new.index, &info.note),
        _ => Ok(()),
    }
}

/// Pone (o quita, con texto vacío) el comentario de una marca.
pub fn set_mark_note(pdf: &mut PdfDocument<'static>, page: usize, index: usize, note: &str) -> Res<()> {
    let mut page = pdf.pages().get(page as PdfPageIndex).map_err(err)?;
    let mut a = page.annotations_mut().get(index as PdfPageAnnotationIndex).map_err(err)?;
    a.set_contents(note).map_err(err)
}

// ---------- operaciones de páginas ----------

pub fn rotate_pages(pdf: &mut PdfDocument<'static>, pages: &[usize], quarter_turns: i32) -> Res<()> {
    for &i in pages {
        let mut page = pdf.pages().get(i as PdfPageIndex).map_err(err)?;
        let cur = match page.rotation() {
            Ok(PdfPageRenderRotation::Degrees90) => 1,
            Ok(PdfPageRenderRotation::Degrees180) => 2,
            Ok(PdfPageRenderRotation::Degrees270) => 3,
            _ => 0,
        };
        let next = (cur + quarter_turns).rem_euclid(4);
        page.set_rotation(match next {
            1 => PdfPageRenderRotation::Degrees90,
            2 => PdfPageRenderRotation::Degrees180,
            3 => PdfPageRenderRotation::Degrees270,
            _ => PdfPageRenderRotation::None,
        });
    }
    Ok(())
}

pub fn delete_pages(pdf: &mut PdfDocument<'static>, pages: &[usize]) -> Res<()> {
    let mut v = pages.to_vec();
    v.sort_unstable();
    v.dedup();
    for &i in v.iter().rev() {
        pdf.pages().get(i as PdfPageIndex).map_err(err)?.delete().map_err(err)?;
    }
    Ok(())
}

/// Inserta todas las páginas de otro PDF (en bytes) en la posición `at`.
pub fn insert_pdf(pdfium: &'static Pdfium, pdf: &mut PdfDocument<'static>, src: &[u8], at: usize) -> Res<usize> {
    let other = pdfium.load_pdf_from_byte_slice(src, None).map_err(err)?;
    let n = other.pages().len();
    if n == 0 {
        return Ok(0);
    }
    let at = at.min(pdf.pages().len() as usize);
    pdf.pages_mut()
        .copy_page_range_from_document(&other, 0..=(n - 1), at as PdfPageIndex)
        .map_err(err)?;
    Ok(n as usize)
}

pub fn insert_blank(pdf: &mut PdfDocument<'static>, at: usize, w: f32, h: f32) -> Res<()> {
    let at = at.min(pdf.pages().len() as usize);
    pdf.pages_mut()
        .create_page_at_index(
            PdfPagePaperSize::Custom(PdfPoints::new(w), PdfPoints::new(h)),
            at as PdfPageIndex,
        )
        .map_err(err)?;
    Ok(())
}

pub fn count_pages(pdfium: &'static Pdfium, bytes: &[u8]) -> usize {
    pdfium
        .load_pdf_from_byte_slice(bytes, None)
        .map(|d| d.pages().len() as usize)
        .unwrap_or(0)
}

// ---------- creación de PDFs ----------

/// Lee una imagen del disco, ya girada como indique su orientación y con su transparencia.
pub fn open_image(path: &Path) -> Res<image::DynamicImage> {
    use image::ImageDecoder;
    let reader = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut dec = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(img)
}

pub fn load_image(path: &Path) -> Res<image::DynamicImage> {
    let img = open_image(path)?;
    // Fondo blanco para las imágenes con transparencia.
    if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        let mut out = image::RgbImage::new(rgba.width(), rgba.height());
        for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
            let a = p[3] as u32;
            for c in 0..3 {
                o[c] = ((p[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
            }
        }
        Ok(image::DynamicImage::ImageRgb8(out))
    } else {
        Ok(image::DynamicImage::ImageRgb8(img.to_rgb8()))
    }
}

/// Convierte una o varias imágenes en un PDF: una página por imagen, del tamaño de la imagen.
pub fn images_to_pdf(pdfium: &'static Pdfium, paths: &[PathBuf]) -> Res<Vec<u8>> {
    let mut doc = pdfium.create_new_pdf().map_err(err)?;
    for p in paths {
        let img = load_image(p).map_err(|e| format!("{}: {e}", file_name(p)))?;
        // 96 ppp: 1 píxel = 0,75 puntos; se limita al tamaño máximo de página de PDF.
        let (mut w, mut h) = (img.width() as f32 * 0.75, img.height() as f32 * 0.75);
        let k = (14000.0 / w.max(h)).min(1.0);
        w = (w * k).max(4.0);
        h = (h * k).max(4.0);
        let mut page = doc
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::Custom(PdfPoints::new(w), PdfPoints::new(h)))
            .map_err(err)?;
        page.objects_mut()
            .create_image_object(
                PdfPoints::new(0.0),
                PdfPoints::new(0.0),
                &img,
                Some(PdfPoints::new(w)),
                Some(PdfPoints::new(h)),
            )
            .map_err(err)?;
    }
    doc.save_to_bytes().map_err(err)
}

/// PDF de una página en blanco tamaño A4.
pub fn blank_pdf(pdfium: &'static Pdfium) -> Res<Vec<u8>> {
    let mut doc = pdfium.create_new_pdf().map_err(err)?;
    doc.pages_mut()
        .create_page_at_end(PdfPagePaperSize::Custom(PdfPoints::new(595.276), PdfPoints::new(841.89)))
        .map_err(err)?;
    doc.save_to_bytes().map_err(err)
}

/// Une varios archivos (PDF o imágenes) en un único PDF.
pub fn combine(pdfium: &'static Pdfium, paths: &[PathBuf]) -> Res<Vec<u8>> {
    let mut doc = pdfium.create_new_pdf().map_err(err)?;
    for p in paths {
        let bytes = if is_image(p) {
            images_to_pdf(pdfium, std::slice::from_ref(p))?
        } else {
            std::fs::read(p).map_err(|e| format!("{}: {e}", file_name(p)))?
        };
        let other = pdfium
            .load_pdf_from_byte_slice(&bytes, None)
            .map_err(|e| format!("{}: {}", file_name(p), err(e)))?;
        doc.pages_mut().append(&other).map_err(err)?;
    }
    doc.save_to_bytes().map_err(err)
}

pub fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "documento.pdf".into())
}
