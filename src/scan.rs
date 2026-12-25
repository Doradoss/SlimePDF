//! Tratamiento de páginas escaneadas o fotografiadas: enderezarlas y preparar el OCR para que
//! el texto editable se parezca al original.
//!
//! - `measure` mide la inclinación (y la perspectiva, si es una foto) y `straighten` la corrige.
//! - `style` busca, entre las fuentes instaladas, la que mejor encaja con lo impreso: dibuja
//!   cada palabra con cada fuente y la compara con la imagen. También saca negrita, cursiva,
//!   tamaño, línea base y subrayado.
//! - `clean` borra de la imagen las palabras que pasan a ser texto, rellenando con el papel.

use crate::engine::{Doc, PageInfo, Res};
use crate::ocr::Line;
use image::RgbaImage;
use pdfium_render::prelude::Pdfium;

// ---------------------------------------------------------------- papel y tinta

fn luma(p: &[u8]) -> f32 {
    (p[0] as f32 * 77.0 + p[1] as f32 * 150.0 + p[2] as f32 * 29.0) / 256.0
}

/// Color del papel en toda la página, sin la tinta: una rejilla que se interpola.
pub struct Paper {
    cell: f32,
    gw: usize,
    gh: usize,
    rgb: Vec<[f32; 3]>,
}

impl Paper {
    pub fn new(img: &RgbaImage) -> Self {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let cell = (w.max(h) as f32 / 90.0).max(6.0);
        let (gw, gh) = ((w as f32 / cell).ceil() as usize + 1, (h as f32 / cell).ceil() as usize + 1);
        let raw = img.as_raw();
        let mut rgb = vec![[255.0f32; 3]; gw * gh];
        let mut hist: Vec<(f32, [f32; 3])> = Vec::new();
        for gy in 0..gh {
            for gx in 0..gw {
                // cada nudo mira una ventana algo mayor que su celda y se queda con lo claro
                let c = (gx as f32 * cell, gy as f32 * cell);
                let r = cell * 1.1;
                let (x0, x1) = (((c.0 - r).max(0.0) as usize).min(w - 1), ((c.0 + r) as usize).min(w - 1));
                let (y0, y1) = (((c.1 - r).max(0.0) as usize).min(h - 1), ((c.1 + r) as usize).min(h - 1));
                let step = ((x1 - x0).max(y1 - y0) / 14).max(1);
                hist.clear();
                for y in (y0..=y1).step_by(step) {
                    for x in (x0..=x1).step_by(step) {
                        let p = &raw[(y * w + x) * 4..];
                        hist.push((luma(p), [p[0] as f32, p[1] as f32, p[2] as f32]));
                    }
                }
                hist.sort_by(|a, b| a.0.total_cmp(&b.0));
                let n = hist.len();
                let top = &hist[n * 65 / 100..(n * 92 / 100).max(n * 65 / 100 + 1).min(n)];
                let mut a = [0.0; 3];
                for p in top {
                    for k in 0..3 {
                        a[k] += p.1[k] / top.len() as f32;
                    }
                }
                rgb[gy * gw + gx] = a;
            }
        }
        Paper { cell, gw, gh, rgb }
    }

    pub fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (fx, fy) = ((x / self.cell).clamp(0.0, self.gw as f32 - 1.001), (y / self.cell).clamp(0.0, self.gh as f32 - 1.001));
        let (i, j) = (fx as usize, fy as usize);
        let (u, v) = (fx - i as f32, fy - j as f32);
        let g = |a: usize, b: usize| self.rgb[b.min(self.gh - 1) * self.gw + a.min(self.gw - 1)];
        let (p, q, r, s) = (g(i, j), g(i + 1, j), g(i, j + 1), g(i + 1, j + 1));
        std::array::from_fn(|k| (p[k] * (1.0 - u) + q[k] * u) * (1.0 - v) + (r[k] * (1.0 - u) + s[k] * u) * v)
    }
}

// ---------------------------------------------------------------- enderezar

/// Cuánto está torcida una página.
#[derive(Clone, Copy, Debug)]
pub struct Tilt {
    /// Grados que hay que girar el texto para ponerlo recto (positivo: el texto baja hacia la derecha).
    pub angle: f32,
    /// Dónde están en la foto las cuatro esquinas de la página recta (0..1):
    /// arriba-izq, arriba-der, abajo-der, abajo-izq.
    pub quad: [[f32; 2]; 4],
    /// Las líneas no son paralelas: es una foto hecha en ángulo.
    pub perspective: bool,
}

/// Puntos de tinta de una imagen (coordenadas en píxeles).
fn ink_points(img: &RgbaImage) -> Vec<(f32, f32)> {
    let paper = Paper::new(img);
    let (w, h) = (img.width() as usize, img.height() as usize);
    let raw = img.as_raw();
    let (mx, my) = (w / 40, h / 40);
    let mut out = Vec::new();
    for y in my..h - my {
        for x in mx..w - mx {
            let l = luma(&raw[(y * w + x) * 4..]);
            let b = paper.at(x as f32, y as f32);
            if l < 0.72 * luma(&[b[0] as u8, b[1] as u8, b[2] as u8]) {
                out.push((x as f32, y as f32));
            }
        }
    }
    out
}

/// Nitidez de las líneas de texto al mirar los puntos con una inclinación (tangente) dada.
fn sharpness(pts: &[(f32, f32)], t: f32, bins: &mut Vec<f32>) -> f64 {
    let k = 1.0 / (1.0 + t * t).sqrt();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in pts {
        let r = (p.1 - p.0 * t) * k;
        lo = lo.min(r);
        hi = hi.max(r);
    }
    bins.clear();
    bins.resize((hi - lo) as usize + 3, 0.0);
    for p in pts {
        let r = (p.1 - p.0 * t) * k - lo;
        let i = r as usize;
        let f = r - i as f32;
        bins[i] += 1.0 - f;
        bins[i + 1] += f;
    }
    bins.windows(2).map(|b| ((b[1] - b[0]) as f64).powi(2)).sum()
}

/// Mejor inclinación (tangente) alrededor de `around`, y cuánto destaca sobre las demás.
fn best_slope(pts: &[(f32, f32)], around: f32, reach: f32) -> Option<(f32, f64)> {
    if pts.len() < 150 {
        return None;
    }
    let step = (pts.len() / 60_000).max(1);
    let pts: Vec<(f32, f32)> = pts.iter().step_by(step).copied().collect();
    let mut bins = Vec::new();
    let mut best = (around, 0.0f64);
    let mut sum = 0.0;
    let n = (reach / 0.005) as i32;
    for i in -n..=n {
        let t = around + i as f32 * 0.005;
        let s = sharpness(&pts, t, &mut bins);
        sum += s;
        if s > best.1 {
            best = (t, s);
        }
    }
    let ratio = best.1 / (sum / (2 * n + 1) as f64).max(1.0);
    for step in [0.001f32, 0.0002] {
        let c = best.0;
        for i in -6..=6 {
            let t = c + i as f32 * step;
            let s = sharpness(&pts, t, &mut bins);
            if s > best.1 {
                best = (t, s);
            }
        }
    }
    Some((best.0, ratio))
}

/// Recta `x = a + b·y` por la que pasan más comienzos (o finales) de línea.
fn margin(rows: &[(f32, f32)], slope: f32, tol: f32) -> Option<(f32, f32, usize)> {
    let mut best: Option<(f32, f32, usize)> = None;
    for i in 0..rows.len() {
        for j in i + 1..rows.len() {
            let dy = rows[j].1 - rows[i].1;
            if dy.abs() < 40.0 {
                continue;
            }
            let b = (rows[j].0 - rows[i].0) / dy;
            if (b - slope).abs() > 0.06 {
                continue;
            }
            let a = rows[i].0 - b * rows[i].1;
            let hit: Vec<&(f32, f32)> = rows.iter().filter(|r| (a + b * r.1 - r.0).abs() < tol).collect();
            if best.map(|v| hit.len() > v.2).unwrap_or(true) {
                // ajuste fino por mínimos cuadrados con los que caen en la recta
                let n = hit.len() as f32;
                let (mx, my) = (hit.iter().map(|r| r.0).sum::<f32>() / n, hit.iter().map(|r| r.1).sum::<f32>() / n);
                let (sxy, syy) = hit.iter().fold((0.0, 0.0), |s, r| (s.0 + (r.0 - mx) * (r.1 - my), s.1 + (r.1 - my).powi(2)));
                let b = if syy > 0.0 { sxy / syy } else { b };
                best = Some((mx - b * my, b, hit.len()));
            }
        }
    }
    best
}

/// Esquinas de la página al girarla `angle` grados sobre su centro.
pub fn turn_quad(angle: f32, w: f32, h: f32) -> [[f32; 2]; 4] {
    let (s, c) = angle.to_radians().sin_cos();
    [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|p: [f32; 2]| {
        let (x, y) = (p[0] * w, p[1] * h);
        [(x * c - y * s) / w + 0.5, (x * s + y * c) / h + 0.5]
    })
}

/// Mide la inclinación de una página dibujada (conviene que mida unos 1000 píxeles de ancho).
pub fn measure(img: &RgbaImage) -> Option<Tilt> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let pts = ink_points(img);
    let (mid, ratio) = best_slope(&pts, 0.0, 0.27)?;
    if ratio < 1.35 {
        return None;
    }
    let plain = Tilt { angle: mid.atan().to_degrees(), quad: turn_quad(mid.atan().to_degrees(), w, h), perspective: false };

    // inclinación por franjas: en una foto en ángulo cambia de arriba abajo
    let mut ys: Vec<f32> = pts.iter().map(|p| p.1).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    let (top, bottom) = (ys[ys.len() / 50], ys[ys.len() * 49 / 50]);
    let tall = bottom - top;
    let mut bands: Vec<(f32, f32)> = Vec::new();
    for k in 0..4 {
        let (a, b) = (top + tall * k as f32 / 5.0, top + tall * (k + 2) as f32 / 5.0);
        let part: Vec<(f32, f32)> = pts.iter().filter(|p| { let y = p.1 - (p.0 - w / 2.0) * mid; y >= a && y <= b }).copied().collect();
        if part.len() * 16 < pts.len() {
            continue;
        }
        if let Some((t, r)) = best_slope(&part, mid, 0.04) {
            if r > 1.15 {
                bands.push(((a + b) / 2.0, t));
            }
        }
    }
    if bands.len() < 3 {
        return Some(plain);
    }
    let n = bands.len() as f32;
    let (my, mt) = (bands.iter().map(|b| b.0).sum::<f32>() / n, bands.iter().map(|b| b.1).sum::<f32>() / n);
    let (syt, syy) = bands.iter().fold((0.0, 0.0), |s, b| (s.0 + (b.0 - my) * (b.1 - mt), s.1 + (b.0 - my).powi(2)));
    let grow = if syy > 1.0 { syt / syy } else { 0.0 };
    let fit = |y: f32| mt + grow * (y - my);
    let err = bands.iter().map(|b| (b.1 - fit(b.0)).abs()).fold(0.0, f32::max);
    let (at, ab) = (fit(0.0), fit(h));
    if err > 0.008 || (ab - at).abs() > 0.12 {
        return Some(plain);
    }

    // márgenes: dónde empieza y acaba cada línea de texto
    let cy = h / 2.0;
    let slope_at = |y: f32| fit(y);
    let mut rows: Vec<Vec<f32>> = vec![Vec::new(); h as usize + 200];
    for p in &pts {
        let y0 = p.1 - (p.0 - w / 2.0) * slope_at(p.1);
        if y0 >= 0.0 {
            if let Some(r) = rows.get_mut(y0 as usize) {
                r.push(p.0);
            }
        }
    }
    let (mut lefts, mut rights) = (Vec::new(), Vec::new());
    let mut k = 0;
    while k < rows.len() {
        if rows[k].len() < 6 {
            k += 1;
            continue;
        }
        let from = k;
        let mut xs = Vec::new();
        while k < rows.len() && rows[k].len() >= 6 {
            xs.append(&mut rows[k]);
            k += 1;
        }
        if k - from < 5 || k - from > h as usize / 15 {
            continue;
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        // fuera motas sueltas: el borde es donde ya hay unos cuantos puntos seguidos
        let m = 8;
        let l = xs.windows(m).find(|v| v[m - 1] - v[0] < 14.0).map(|v| v[0]);
        let r = xs.windows(m).rev().find(|v| v[m - 1] - v[0] < 14.0).map(|v| v[m - 1]);
        let y = (from + k) as f32 / 2.0;
        if let (Some(l), Some(r)) = (l, r) {
            if r - l > w * 0.2 {
                lefts.push((l, y + (l - w / 2.0) * slope_at(y)));
                rights.push((r, y + (r - w / 2.0) * slope_at(y)));
            }
        }
    }
    let upright = -mt;
    let tol = w * 0.004;
    let l = margin(&lefts, upright, tol).filter(|m| m.2 >= 5);
    let r = margin(&rights, upright, tol).filter(|m| m.2 >= 5);
    let (sl, sr) = match (l, r) {
        (Some(l), Some(r)) if r.0 + r.1 * cy - l.0 - l.1 * cy > w * 0.3 => {
            // las dos rectas dan la convergencia: se prolonga hasta los bordes de la página
            let (xl, xr) = (l.0 + l.1 * cy, r.0 + r.1 * cy);
            let g = (r.1 - l.1) / (xr - xl);
            (l.1 - g * xl, r.1 + g * (w - xr))
        }
        (Some(l), _) => (l.1, l.1),
        (_, Some(r)) => (r.1, r.1),
        _ => (upright, upright),
    };
    // esquinas: cruces de los bordes de arriba y abajo con los de los lados
    let cross = |y0: f32, t: f32, x0: f32, s: f32| {
        // y = y0 + t (x − w/2);  x = x0 + s (y − cy)
        let x = (x0 + s * (y0 - t * w / 2.0 - cy)) / (1.0 - s * t);
        [x / w, (y0 + t * (x - w / 2.0)) / h]
    };
    let quad = [cross(0.0, at, 0.0, sl), cross(0.0, at, w, sr), cross(h, ab, w, sr), cross(h, ab, 0.0, sl)];
    let perspective = (ab - at).abs() > 0.003 || (sr - sl).abs() > 0.004 || (sl + mt).abs() > 0.004;
    Some(Tilt { angle: mid.atan().to_degrees(), quad: if perspective { quad } else { plain.quad }, perspective })
}

/// Transformación proyectiva que lleva el cuadrado unidad a cuatro puntos.
fn homography(q: [[f32; 2]; 4]) -> [f64; 8] {
    let p = q.map(|v| [v[0] as f64, v[1] as f64]);
    let (d1, d2) = ([p[1][0] - p[2][0], p[1][1] - p[2][1]], [p[3][0] - p[2][0], p[3][1] - p[2][1]]);
    let s = [p[0][0] - p[1][0] + p[2][0] - p[3][0], p[0][1] - p[1][1] + p[2][1] - p[3][1]];
    let det = d1[0] * d2[1] - d2[0] * d1[1];
    let (g, h) = if det.abs() < 1e-12 { (0.0, 0.0) } else { ((s[0] * d2[1] - d2[0] * s[1]) / det, (d1[0] * s[1] - s[0] * d1[1]) / det) };
    [
        p[1][0] - p[0][0] + g * p[1][0],
        p[3][0] - p[0][0] + h * p[3][0],
        p[0][0],
        p[1][1] - p[0][1] + g * p[1][1],
        p[3][1] - p[0][1] + h * p[3][1],
        p[0][1],
        g,
        h,
    ]
}

/// Fuera de la imagen se ve su reflejo: con el borde repetido quedarían rayas.
fn mirror(v: i64, n: i64) -> usize {
    let v = if v < 0 { -v - 1 } else if v >= n { 2 * n - 1 - v } else { v };
    v.clamp(0, n - 1) as usize
}

/// Endereza una imagen: la página recta sale del cuadrilátero `quad`. Lo que queda fuera de la
/// foto se rellena con el reflejo del borde.
pub fn straighten(img: &RgbaImage, quad: [[f32; 2]; 4]) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let m = homography(quad);
    let raw = img.as_raw();
    let mut out = vec![255u8; w * h * 4];
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 6);
    let rows = h.div_ceil(threads);
    // interpolación cúbica: la bilineal emborronaría las letras pequeñas
    let cubic = |t: f32| [((-0.5 * t + 1.0) * t - 0.5) * t, (1.5 * t - 2.5) * t * t + 1.0, ((-1.5 * t + 2.0) * t + 0.5) * t, (0.5 * t - 0.5) * t * t];
    std::thread::scope(|sc| {
        for (part, chunk) in out.chunks_mut(rows * w * 4).enumerate() {
            sc.spawn(move || {
                for (r, line) in chunk.chunks_exact_mut(w * 4).enumerate() {
                    let v = ((part * rows + r) as f64 + 0.5) / h as f64;
                    for (x, px) in line.chunks_exact_mut(4).enumerate() {
                        let u = (x as f64 + 0.5) / w as f64;
                        let z = m[6] * u + m[7] * v + 1.0;
                        let sx = ((m[0] * u + m[1] * v + m[2]) / z * w as f64 - 0.5) as f32;
                        let sy = ((m[3] * u + m[4] * v + m[5]) / z * h as f64 - 0.5) as f32;
                        let (fx, fy) = (sx.floor(), sy.floor());
                        let (cx, cy) = (cubic(sx - fx), cubic(sy - fy));
                        let mut acc = [0.0f32; 3];
                        for (j, wy) in cy.iter().enumerate() {
                            let yy = mirror(fy as i64 + j as i64 - 1, h as i64);
                            for (i, wx) in cx.iter().enumerate() {
                                let xx = mirror(fx as i64 + i as i64 - 1, w as i64);
                                let p = &raw[(yy * w + xx) * 4..];
                                for k in 0..3 {
                                    acc[k] += p[k] as f32 * wx * wy;
                                }
                            }
                        }
                        for k in 0..3 {
                            px[k] = acc[k].round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            });
        }
    });
    RgbaImage::from_raw(w as u32, h as u32, out).unwrap_or_else(|| img.clone())
}

/// Página dibujada sin comentarios, a `width` píxeles.
pub fn render(doc: &Doc, page: usize, width: u32) -> Option<RgbaImage> {
    let ci = doc.render_with(page, width, false, false)?;
    RgbaImage::from_raw(ci.size[0] as u32, ci.size[1] as u32, ci.pixels.iter().flat_map(|c| c.to_array()).collect())
}

/// Si la página es solo una imagen (un escaneo), el ancho en píxeles que tiene su contenido.
pub fn scan_width(doc: &Doc, page: usize) -> Option<u32> {
    let info = doc.pages.get(page)?;
    if doc.page_text(page).chars().any(|c| !c.is_whitespace()) {
        return None;
    }
    let area = (info.w * info.h).max(1.0) as f64;
    doc.images(page).ok()?.iter().find(|(_, r)| (r[2] - r[0]).abs() * (r[3] - r[1]).abs() > 0.7 * area)?;
    // resolución real de la imagen mayor
    let pdf = crate::pdfedit::Editor::open(&doc.bytes).ok()?;
    let widest = pdf.image_width(page).unwrap_or(0) as f32;
    let widest = if info.rot % 2 == 1 { widest * info.w / info.h } else { widest };
    Some(if widest < 50.0 { (info.w * 200.0 / 72.0) as u32 } else { widest as u32 }.clamp(200, 5000))
}

/// Endereza páginas de un documento. Con `angle` se giran eso; sin él, se mide cada una y las
/// que ya están rectas no se tocan. Devuelve las páginas cambiadas y los grados corregidos.
pub fn straighten_pages(doc: &mut Doc, pages: &[usize], angle: Option<f32>, perspective: bool) -> Res<Vec<(usize, f32)>> {
    let mut done = Vec::new();
    let mut flat: Vec<(usize, Jpeg)> = Vec::new();
    let mut turn: Vec<(usize, f32)> = Vec::new();
    for &p in pages {
        let Some(info) = doc.pages.get(p).copied() else { continue };
        let scan = scan_width(doc, p);
        let tilt = match angle {
            Some(a) => Tilt { angle: a, quad: turn_quad(a, info.w, info.h), perspective: false },
            None => match render(doc, p, 1100).as_ref().and_then(measure) {
                Some(t) => t,
                None => continue,
            },
        };
        let warp = tilt.perspective && perspective && scan.is_some();
        if tilt.angle.abs() < 0.08 && !warp {
            continue;
        }
        match scan {
            Some(w) => {
                let img = render(doc, p, w).ok_or("render")?;
                let quad = if warp { tilt.quad } else { turn_quad(tilt.angle, info.w, info.h) };
                flat.push((p, Jpeg::new(&straighten(&img, quad))?));
            }
            None => turn.push((p, tilt.angle)),
        }
        done.push((p, tilt.angle));
    }
    if done.is_empty() {
        return Ok(done);
    }
    let infos = doc.pages.clone();
    doc.edit(|ed, _| {
        for (p, img) in flat {
            set_picture(ed, p, img, &infos[p])?;
        }
        for (p, a) in &turn {
            let info = &infos[*p];
            let c = info.to_pdf(info.w / 2.0, info.h / 2.0);
            crate::pagedecor::turn_content(ed, *p, *a, c)?;
        }
        ed.lo().prune_objects();
        Ok(())
    })?;
    Ok(done)
}

/// Imagen ya comprimida (así se pueden preparar muchas páginas sin llenar la memoria).
pub struct Jpeg {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Jpeg {
    pub fn new(img: &RgbaImage) -> Res<Self> {
        let rgb: Vec<u8> = img.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut data = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 92).encode(&rgb, img.width(), img.height(), image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
        Ok(Jpeg { w: img.width(), h: img.height(), data })
    }
}

/// Deja como contenido de la página solo esa imagen, a página completa.
pub fn set_picture(ed: &mut crate::pdfedit::Editor, page: usize, img: Jpeg, info: &PageInfo) -> Res<()> {
    let pid = ed.page_ref(page)?;
    let d = ed.lo().get_dictionary_mut(pid).map_err(|e| e.to_string())?;
    d.set("Contents", lopdf::Object::Array(Vec::new()));
    d.set("Resources", lopdf::Object::Dictionary(lopdf::Dictionary::new()));
    d.remove(b"Thumb");
    crate::pagedecor::add_jpeg(ed, page, [0.0, 0.0, info.w, info.h], img, info)
}

// ---------------------------------------------------------------- dibujar palabras

/// Contorno de una letra, en milésimas de em (y hacia arriba).
struct Outline {
    k: f32,
    at: f32,
    cur: [f32; 2],
    start: [f32; 2],
    segs: Vec<[f32; 4]>,
}

impl Outline {
    fn p(&self, x: f32, y: f32) -> [f32; 2] {
        [x * self.k + self.at, y * self.k]
    }
    fn to(&mut self, p: [f32; 2]) {
        self.segs.push([self.cur[0], self.cur[1], p[0], p[1]]);
        self.cur = p;
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.cur = self.p(x, y);
        self.start = self.cur;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.to(p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.cur, self.p(x1, y1), self.p(x, y));
        for i in 1..=5 {
            let t = i as f32 / 5.0;
            let u = 1.0 - t;
            self.to(std::array::from_fn(|k| u * u * a[k] + 2.0 * u * t * b[k] + t * t * c[k]));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.cur, self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        for i in 1..=7 {
            let t = i as f32 / 7.0;
            let u = 1.0 - t;
            self.to(std::array::from_fn(|k| u * u * u * a[k] + 3.0 * u * u * t * b[k] + 3.0 * u * t * t * c[k] + t * t * t * d[k]));
        }
    }
    fn close(&mut self) {
        let s = self.start;
        self.to(s);
    }
}

/// Palabra trazada con una fuente, en unidades de em: contorno, caja de tinta y avance.
struct Shaped {
    segs: Vec<[f32; 4]>,
    /// [izq, abajo, der, arriba]
    ink: [f32; 4],
}

fn shape(face: &ttf_parser::Face, text: &str) -> Option<Shaped> {
    let k = 1.0 / face.units_per_em() as f32;
    let mut o = Outline { k, at: 0.0, cur: [0.0; 2], start: [0.0; 2], segs: Vec::new() };
    for ch in text.chars() {
        let g = face.glyph_index(ch)?;
        face.outline_glyph(g, &mut o);
        o.at += face.glyph_hor_advance(g).unwrap_or(0) as f32 * k;
    }
    let ink = o.segs.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, s| [b[0].min(s[0]).min(s[2]), b[1].min(s[1]).min(s[3]), b[2].max(s[0]).max(s[2]), b[3].max(s[1]).max(s[3])]);
    (ink[2] - ink[0] > 1e-3 && ink[3] - ink[1] > 1e-3).then_some(Shaped { segs: o.segs, ink })
}

/// Dibuja la palabra estirada para llenar una caja de `w` × `h` píxeles (0..1 por píxel).
fn raster(s: &Shaped, w: usize, h: usize) -> Vec<f32> {
    const SUB: usize = 4;
    let (sx, sy) = (w as f32 / (s.ink[2] - s.ink[0]), h as f32 / (s.ink[3] - s.ink[1]));
    let mut out = vec![0.0f32; w * h];
    let mut hits: Vec<(f32, i32)> = Vec::new();
    for y in 0..h {
        for q in 0..SUB {
            let yy = s.ink[3] - (y as f32 + (q as f32 + 0.5) / SUB as f32) / sy;
            hits.clear();
            for g in &s.segs {
                let (a, b) = (g[1], g[3]);
                if (a <= yy) != (b <= yy) {
                    let t = (yy - a) / (b - a);
                    hits.push(((g[0] + (g[2] - g[0]) * t - s.ink[0]) * sx, if a < b { 1 } else { -1 }));
                }
            }
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for i in 0..hits.len().saturating_sub(1) {
                wind += hits[i].1;
                if wind == 0 {
                    continue;
                }
                let (x0, x1) = (hits[i].0.clamp(0.0, w as f32), hits[i + 1].0.clamp(0.0, w as f32));
                let (i0, i1) = (x0 as usize, (x1.ceil() as usize).min(w));
                for (x, v) in out[y * w..(y + 1) * w].iter_mut().enumerate().take(i1).skip(i0) {
                    *v += ((x1.min(x as f32 + 1.0) - x0.max(x as f32)).max(0.0)) / SUB as f32;
                }
            }
        }
    }
    out
}

/// Desenfoque ligero, como el de una foto.
fn soften(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    if r == 0 {
        return v.to_vec();
    }
    let n = 2 * r + 1;
    let mut a = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for k in 0..n {
                let xx = x as i64 + k as i64 - r as i64;
                if xx >= 0 && (xx as usize) < w {
                    s += v[y * w + xx as usize];
                }
            }
            a[y * w + x] = s / n as f32;
        }
    }
    let mut b = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for k in 0..n {
                let yy = y as i64 + k as i64 - r as i64;
                if yy >= 0 && (yy as usize) < h {
                    s += a[yy as usize * w + x];
                }
            }
            b[y * w + x] = s / n as f32;
        }
    }
    b
}

/// Parecido entre dos imágenes del mismo tamaño (1 = iguales).
fn likeness(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().max(1) as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    if aa <= 1e-6 || bb <= 1e-6 { 0.0 } else { ab / (aa * bb).sqrt() }
}

// ---------------------------------------------------------------- estilo del texto reconocido

/// Trozo de línea con un mismo estilo.
#[derive(Clone, Debug)]
pub struct Run {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// Palabras y dónde empieza cada una (puntos a lo largo de la línea).
    pub words: Vec<(String, f32)>,
}

/// Línea lista para escribirla como texto de verdad (puntos, pantalla).
#[derive(Clone, Debug)]
pub struct Styled {
    pub size: f32,
    /// Estirado horizontal (1 = normal).
    pub stretch: f32,
    /// Línea base: altura en `x` = 0 y pendiente.
    pub base: f32,
    pub slope: f32,
    pub fg: [f64; 3],
    pub runs: Vec<Run>,
    /// Subrayados: (desde, hasta, distancia bajo la línea base, grosor).
    pub rules: Vec<(f32, f32, f32, f32)>,
}

/// Fuentes con las que se compara, de la más corriente a la menos.
const FAMILIES: [&str; 27] = [
    "Arial", "Times New Roman", "Calibri", "Cambria", "Verdana", "Tahoma", "Segoe UI", "Georgia", "Garamond", "Courier New", "Trebuchet MS", "Century Gothic", "Arial Narrow", "Book Antiqua",
    "Palatino Linotype", "Bookman Old Style", "Century Schoolbook", "Franklin Gothic Book", "Candara", "Corbel", "Constantia", "Consolas", "Comic Sans MS", "Aptos", "Roboto", "Open Sans", "Lato",
];

/// Palabra vista en la imagen: su tinta (0..1) recortada a su caja.
struct Seen {
    line: usize,
    word: usize,
    text: String,
    ink: Vec<f32>,
    w: usize,
    h: usize,
    /// Caja de la tinta, en píxeles.
    x: f32,
    y: f32,
    /// Subrayado: (alto desde el borde superior de la página, grosor).
    rule: Option<(f32, f32)>,
}

struct Fit {
    score: f32,
    /// Píxeles por em, a lo ancho y a lo alto.
    sx: f32,
    sy: f32,
    /// Cuánta tinta tiene respecto a la dibujada (logaritmo).
    mass: f32,
    /// Altura de la línea base y comienzo del texto, en píxeles.
    base: f32,
    x: f32,
}

fn fit(s: &Seen, face: &ttf_parser::Face, blur: usize) -> Option<Fit> {
    fit_as(s, &s.text, face, blur)
}

/// Como `fit`, suponiendo que la palabra dice `text`.
fn fit_as(s: &Seen, text: &str, face: &ttf_parser::Face, blur: usize) -> Option<Fit> {
    let g = shape(face, text)?;
    let mut h = s.h;
    if s.rule.is_some() {
        // el subrayado puede rozar las letras y alargar su caja por abajo: la altura sale del ancho
        let tall = (g.ink[3] - g.ink[1]) * s.w as f32 / (g.ink[2] - g.ink[0]);
        h = h.min(tall.round().max(3.0) as usize);
    }
    let ink = &s.ink[..s.w * h];
    let r = raster(&g, s.w, h);
    let (so, sr) = (ink.iter().sum::<f32>().max(0.01), r.iter().sum::<f32>().max(0.01));
    let r = soften(&r, s.w, h, blur);
    let (sx, sy) = (s.w as f32 / (g.ink[2] - g.ink[0]), h as f32 / (g.ink[3] - g.ink[1]));
    Some(Fit { score: likeness(ink, &r), sx, sy, mass: (so / sr).ln(), base: s.y + g.ink[3] * sy, x: s.x - g.ink[0] * sx })
}

/// Plano `a + b·x + c·y` que mejor pasa por los datos (con pocos, solo la media).
fn plane_fit(d: &[([f64; 3], f64)]) -> [f64; 3] {
    let n = d.len().max(1) as f64;
    let mean = [d.iter().map(|v| v.1).sum::<f64>() / n, 0.0, 0.0];
    if d.len() < 12 {
        return mean;
    }
    // ecuaciones normales, con un poco de freno en la pendiente
    let mut m = [[0.0f64; 4]; 3];
    for (q, v) in d {
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += q[i] * q[j];
            }
            m[i][3] += q[i] * v;
        }
    }
    m[1][1] += 0.3;
    m[2][2] += 0.3;
    for i in 0..3 {
        if m[i][i].abs() < 1e-9 {
            return mean;
        }
        for j in 0..3 {
            if i != j {
                let f = m[j][i] / m[i][i];
                for k in 0..4 {
                    m[j][k] -= f * m[i][k];
                }
            }
        }
    }
    std::array::from_fn(|i| m[i][3] / m[i][i])
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// Recorta la tinta de una palabra y separa su subrayado, si lo tiene.
fn see(img: &RgbaImage, paper: &Paper, line: usize, word: usize, text: &str, r: [f32; 4], dark: f32) -> Option<Seen> {
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let (x0, y0) = ((r[0].floor().max(1.0) as usize) - 1, (r[1].floor().max(1.0) as usize) - 1);
    // algo más abajo, por si hay subrayado
    let deep = r[3] + 0.28 * (r[3] - r[1]);
    let (x1, y1) = ((r[2].ceil() as usize + 1).min(iw), (deep.ceil() as usize).min(ih));
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return None;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let raw = img.as_raw();
    let mut ink = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let b = paper.at((x0 + x) as f32, (y0 + y) as f32);
            let bl = luma(&[b[0] as u8, b[1] as u8, b[2] as u8]);
            let v = luma(&raw[((y0 + y) * iw + x0 + x) * 4..]);
            ink[y * w + x] = ((bl - v) / (bl - dark).max(20.0)).clamp(0.0, 1.0);
        }
    }
    // subrayado: filas llenas casi de lado a lado en la parte de abajo
    let full: Vec<bool> = (0..h).map(|y| (0..w).filter(|x| ink[y * w + x] > 0.4).count() as f32 > 0.88 * w as f32).collect();
    let mut rule = None;
    if text.chars().count() > 1 {
        if let Some(a) = (h * 55 / 100..h).find(|y| full[*y]) {
            let b = (a..h).take_while(|y| full[*y]).last().unwrap_or(a);
            if ((b - a + 1) as f32) < 0.25 * h as f32 {
                rule = Some((y0 as f32 + (a + b + 1) as f32 / 2.0, (b - a + 1) as f32));
                // se quita con un poco de margen, sin tocar lo que cuelga por debajo
                for y in a.saturating_sub(1)..h {
                    ink[y * w..(y + 1) * w].fill(0.0);
                }
            }
        }
    }
    let limit = if rule.is_some() { h } else { ((r[3].ceil() as usize + 1).min(y1)) - y0 };
    let on = |x: usize, y: usize| ink[y * w + x] > 0.35;
    let top = (0..limit).find(|y| (0..w).any(|x| on(x, *y)))?;
    let bot = (0..limit).rev().find(|y| (0..w).any(|x| on(x, *y)))?;
    let lef = (0..w).find(|x| (top..=bot).any(|y| on(*x, y)))?;
    let rig = (0..w).rev().find(|x| (top..=bot).any(|y| on(*x, y)))?;
    let (cw, chh) = (rig - lef + 1, bot - top + 1);
    if cw < 2 || chh < 3 {
        return None;
    }
    let cut = (0..chh).flat_map(|y| ink[(top + y) * w + lef..(top + y) * w + lef + cw].to_vec()).collect();
    Some(Seen { line, word, text: text.to_string(), ink: cut, w: cw, h: chh, x: (x0 + lef) as f32, y: (y0 + top) as f32, rule })
}

/// Averigua el estilo de las líneas reconocidas. `k` son píxeles de `img` por punto de página.
/// Para cada línea, el texto listo para escribir y qué palabras se han dado por buenas (las
/// que no se parecen a ninguna fuente —firmas, logotipos— se quedan como imagen). En `fixed`
/// van las palabras mal leídas que se han corregido.
pub fn style(img: &RgbaImage, lines: &[Line], k: f32, all: bool, fixed: &mut Vec<(usize, usize, String)>) -> Vec<(Option<Styled>, Vec<bool>)> {
    let none = || lines.iter().map(|l| (None, vec![false; l.words.len()])).collect::<Vec<_>>();
    let paper = Paper::new(img);
    let mut seen: Vec<Seen> = Vec::new();
    for (li, l) in lines.iter().enumerate() {
        let dark = luma(&l.fg.map(|c| (c * 255.0) as u8)).min(200.0);
        for (wi, w) in l.words.iter().enumerate() {
            seen.extend(see(img, &paper, li, wi, &w.text, w.rect.map(|v| v * k), dark));
        }
    }
    // tipos de letra disponibles: [normal, negrita, cursiva, negrita cursiva]
    let mut fonts: Vec<(&str, [Option<(Vec<u8>, u32)>; 4])> = Vec::new();
    for f in FAMILIES {
        let v = [(false, false), (true, false), (false, true), (true, true)].map(|(b, i)| crate::fonts::file(f, b, i));
        if v[0].is_some() {
            fonts.push((f, v));
        }
    }
    let faces: Vec<(&str, [Option<ttf_parser::Face>; 4])> = fonts.iter().map(|(n, v)| (*n, std::array::from_fn(|i| v[i].as_ref().and_then(|d| ttf_parser::Face::parse(&d.0, d.1).ok())))).collect();
    if faces.is_empty() || seen.is_empty() {
        return none();
    }
    // desenfoque de la foto: el que mejor le va a la primera fuente
    let mut order: Vec<usize> = (0..seen.len()).filter(|i| seen[*i].text.chars().filter(|c| c.is_alphabetic()).count() >= 4).collect();
    order.sort_by_key(|i| std::cmp::Reverse(seen[*i].text.chars().count()));
    order.truncate(36);
    let blur = (0..6usize)
        .max_by(|a, b| {
            let s = |r: usize| order.iter().take(12).filter_map(|i| faces[0].1[0].as_ref().and_then(|f| fit(&seen[*i], f, r))).map(|f| f.score).sum::<f32>();
            s(*a).total_cmp(&s(*b))
        })
        .unwrap_or(1);
    // familia de la página: forma de las letras y proporción entre ancho y alto
    let rate = |seen: &[Seen], fam: usize, ids: &[usize]| -> f32 {
        let (mut sum, mut n, mut wide) = (0.0, 0.0, Vec::new());
        for &i in ids {
            let best = (0..2).filter_map(|v| faces[fam].1[v].as_ref().and_then(|f| fit(&seen[i], f, blur))).max_by(|a, b| a.score.total_cmp(&b.score));
            if let Some(f) = best {
                sum += f.score;
                n += 1.0;
                wide.push((f.sx / f.sy).ln());
            }
        }
        if n < 1.0 {
            return -1.0;
        }
        let m = median(&mut wide.clone());
        let dev = median(&mut wide.iter().map(|v| (v - m).abs()).collect::<Vec<_>>());
        sum / n - 0.6 * m.abs() - 1.2 * dev
    };
    let pick = |seen: &[Seen], ids: &[usize]| -> (usize, f32) {
        let mut best = (0, f32::MIN);
        for f in 0..faces.len() {
            let r = rate(seen, f, ids);
            // a igualdad, la más corriente
            if r > best.1 + 0.004 {
                best = (f, r);
            }
        }
        best
    };
    let main = if order.is_empty() { 0 } else { pick(&seen, &order).0 };
    if std::env::var("SLIME_OCR_DEBUG").is_ok() {
        for (i, f) in faces.iter().enumerate() {
            println!("  {:<22} {:.3}", f.0, rate(&seen, i, &order));
        }
        println!("  fuente {} · desenfoque {blur} · {} palabras", faces[main].0, seen.len());
    }

    // letras que el lector confunde («03111/2026»): se prueba la otra y se queda si encaja mejor
    let scale = median(&mut order.iter().filter_map(|&i| (0..2).filter_map(|v| faces[main].1[v].as_ref().and_then(|f| fit(&seen[i], f, blur))).max_by(|a, b| a.score.total_cmp(&b.score))).map(|f| (f.sx / f.sy).ln()).collect::<Vec<_>>());
    for s in seen.iter_mut() {
        let rate = |t: &str| (0..2).filter_map(|v| faces[main].1[v].as_ref().and_then(|f| fit_as(s, t, f, blur))).map(|f| f.score - 1.5 * ((f.sx / f.sy).ln() - scale).abs()).fold(f32::MIN, f32::max);
        let chars: Vec<char> = s.text.chars().collect();
        if chars.len() < 3 || chars.iter().filter(|c| c.is_ascii_digit()).count() * 2 < chars.len() {
            continue;
        }
        let mut best = (rate(&s.text) + 0.06, None);
        for i in 0..chars.len() {
            for (a, b) in [('1', '/'), ('l', '1'), ('I', '1'), ('l', '/'), ('I', '/'), ('O', '0'), ('S', '5'), ('B', '8')] {
                if chars[i] == a {
                    let mut c = chars.clone();
                    c[i] = b;
                    let t: String = c.into_iter().collect();
                    let r = rate(&t);
                    if r > best.0 {
                        best = (r, Some(t));
                    }
                }
            }
        }
        if let Some(t) = best.1 {
            fixed.push((s.line, s.word, t.clone()));
            s.text = t;
        }
    }

    let mut out = none();
    let mut sizes: Vec<(usize, f32, f32)> = Vec::new(); // línea, tamaño (px), anchura/altura
    let mut parts: Vec<(usize, usize, Vec<(usize, Fit, usize)>)> = Vec::new();
    // Peso normal de la tinta: sirve para distinguir la negrita aunque la foto sea borrosa. En
    // una foto cambia de un lado a otro (luz, enfoque), así que se ajusta un plano con las
    // palabras cuyo grosor no deja dudas.
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let place = |s: &Seen| [1.0, ((s.x + s.w as f32 / 2.0) / iw - 0.5) as f64, (s.y / ih - 0.5) as f64];
    let mut sure: Vec<([f64; 3], f64)> = Vec::new();
    for s in seen.iter().filter(|s| s.rule.is_none() && s.text.chars().count() >= 4) {
        if let (Some(a), Some(b)) = (faces[main].1[0].as_ref().and_then(|f| fit(s, f, blur)), faces[main].1[1].as_ref().and_then(|f| fit(s, f, blur))) {
            let best = if a.score > b.score + 0.05 { &a } else if b.score > a.score + 0.05 { &b } else { continue };
            if best.score > 0.7 {
                sure.push((place(s), best.mass as f64));
            }
        }
    }
    let plane = plane_fit(&sure);
    let normal = |s: &Seen| { let q = place(s); (0..3).map(|k| plane[k] * q[k]).sum::<f64>() as f32 };
    for li in 0..lines.len() {
        let ids: Vec<usize> = (0..seen.len()).filter(|i| seen[*i].line == li).collect();
        if ids.is_empty() {
            continue;
        }
        let long: Vec<usize> = ids.iter().copied().filter(|i| seen[*i].text.chars().count() >= 3).take(8).collect();
        let mut fam = main;
        if long.len() >= 2 {
            let here = rate(&seen, main, &long);
            if here < 0.7 {
                let other = pick(&seen, &long);
                if other.1 > here + 0.06 {
                    fam = other.0;
                }
            }
        }
        // estilo de cada palabra: el camino que mejor encaja sin cambiar sin motivo
        let table: Vec<Vec<Option<(f32, Fit)>>> = ids
            .iter()
            .map(|&i| {
                (0..4)
                    .map(|v| {
                        let f = fit(&seen[i], faces[fam].1[v].as_ref()?, blur)?;
                        let n = (seen[i].text.chars().count() as f32 / 5.0).clamp(0.3, 1.6);
                        let s = (f.score - 0.35 * (f.mass - normal(&seen[i])).abs() - 0.5 * (f.sx / f.sy).ln().abs()) * n - if v >= 2 { 0.05 } else { 0.0 };
                        Some((s, f))
                    })
                    .collect()
            })
            .collect();
        let dbg: Vec<String> = ids.iter().zip(&table).map(|(i, t)| format!("     {:<14}{}", seen[*i].text, t.iter().take(2).flatten().map(|(s, f)| format!(" [{s:.2} forma {:.2} masa {:.2} ancho {:.2}]", f.score, f.mass - normal(&seen[*i]), (f.sx / f.sy).ln())).collect::<String>())).collect();
        let mut cost = vec![[f32::MIN; 4]; ids.len()];
        let mut from = vec![[0usize; 4]; ids.len()];
        for j in 0..ids.len() {
            for v in 0..4 {
                let s = table[j][v].as_ref().map(|t| t.0).unwrap_or(-2.0);
                if j == 0 {
                    cost[j][v] = s;
                    continue;
                }
                for u in 0..4 {
                    let c = cost[j - 1][u] + s - if u != v { 0.03 } else { 0.0 };
                    if c > cost[j][v] {
                        cost[j][v] = c;
                        from[j][v] = u;
                    }
                }
            }
        }
        let last = ids.len() - 1;
        let mut v = (0..4).max_by(|a, b| cost[last][*a].total_cmp(&cost[last][*b])).unwrap_or(0);
        let mut chosen = vec![0; ids.len()];
        for j in (0..ids.len()).rev() {
            chosen[j] = v;
            v = from[j][v];
        }
        let mut fits: Vec<(usize, Fit, usize)> = Vec::new();
        for (j, mut row) in table.into_iter().enumerate() {
            if let Some((_, f)) = row[chosen[j]].take() {
                fits.push((ids[j], f, chosen[j]));
            }
        }
        if fits.is_empty() {
            continue;
        }
        // ¿se parece de verdad a texto impreso? (las firmas y los logotipos, no)
        let weight = |i: usize| seen[i].text.chars().count() as f32;
        let total: f32 = fits.iter().map(|f| weight(f.0)).sum();
        let mean = fits.iter().map(|f| f.1.score * weight(f.0)).sum::<f32>() / total;
        if std::env::var("SLIME_OCR_DEBUG").is_ok() {
            if std::env::var("SLIME_OCR_DEBUG").is_ok_and(|v| v == "2") {
                println!("{}", dbg.join("\n"));
            }
            println!("  {mean:.2} {:<16} {}", faces[fam].0, fits.iter().map(|f| format!("{}{}", seen[f.0].text, ["", "*", "/", "*/"][f.2])).collect::<Vec<_>>().join(" "));
        }
        if !all && mean < 0.62 {
            continue;
        }
        let mut wide: Vec<f32> = fits.iter().filter(|f| weight(f.0) >= 3.0).map(|f| f.1.sx).collect();
        let mut high: Vec<f32> = fits.iter().filter(|f| weight(f.0) >= 3.0).map(|f| f.1.sy).collect();
        if wide.is_empty() {
            wide = fits.iter().map(|f| f.1.sx).collect();
            high = fits.iter().map(|f| f.1.sy).collect();
        }
        sizes.push((li, median(&mut high), median(&mut wide)));
        parts.push((li, fam, fits));
    }
    // tamaños: las líneas casi iguales se igualan (el original usa pocos tamaños distintos)
    let mut rank: Vec<usize> = (0..sizes.len()).collect();
    rank.sort_by(|a, b| sizes[*a].2.total_cmp(&sizes[*b].2));
    let mut same = vec![0.0f32; sizes.len()];
    let mut i = 0;
    while i < rank.len() {
        let mut j = i;
        while j + 1 < rank.len() && sizes[rank[j + 1]].2 < sizes[rank[j]].2 * 1.012 && sizes[rank[j + 1]].2 < sizes[rank[i]].2 * 1.05 {
            j += 1;
        }
        let m = sizes[rank[i + (j - i) / 2]].2;
        for r in &rank[i..=j] {
            same[*r] = m;
        }
        i = j + 1;
    }
    let ink_of = |li: usize| lines[li].fg;
    let mut lum: Vec<f32> = parts.iter().map(|p| ink_of(p.0).iter().sum::<f64>() as f32 / 3.0).collect();
    let mid = median(&mut lum);
    let page_ink = parts.iter().map(|p| ink_of(p.0)).min_by(|a, b| ((a.iter().sum::<f64>() as f32 / 3.0) - mid).abs().total_cmp(&((b.iter().sum::<f64>() as f32 / 3.0) - mid).abs())).unwrap_or([0.0; 3]);

    for (n, (li, fam, fits)) in parts.into_iter().enumerate() {
        // el ancho manda (se mide mejor); si no cuadra con el alto, se estira la letra
        let odd = (same[n] / sizes[n].1).ln();
        // tamaño común, con el pelo de ancho de más o de menos que tenga cada línea en la foto
        let (size, stretch) = if odd.abs() < 0.12 { (same[n], (sizes[n].2 / same[n]).clamp(0.95, 1.05)) } else { (sizes[n].1, same[n] / sizes[n].1) };
        // línea base: recta por el centro de los datos
        let pts: Vec<(f32, f32)> = fits.iter().filter(|f| f.1.score > 0.5 || fits.len() < 3).map(|f| (f.1.x, f.1.base)).collect();
        let mut slopes: Vec<f32> = Vec::new();
        for a in 0..pts.len() {
            for b in a + 1..pts.len() {
                if (pts[b].0 - pts[a].0).abs() > 6.0 * size {
                    slopes.push((pts[b].1 - pts[a].1) / (pts[b].0 - pts[a].0));
                }
            }
        }
        let mut slope = if slopes.len() >= 3 { median(&mut slopes) } else { 0.0 };
        if slope.abs() < 0.004 {
            slope = 0.0;
        }
        let mut bases: Vec<f32> = if pts.is_empty() { fits.iter().map(|f| f.1.base - slope * f.1.x).collect() } else { pts.iter().map(|p| p.1 - slope * p.0).collect() };
        let base = median(&mut bases);
        let mut runs: Vec<Run> = Vec::new();
        let mut rules: Vec<(f32, f32, f32, f32)> = Vec::new();
        // Estilo de la línea: el de la mayoría de sus letras. Leída palabra a palabra, la
        // negrita y la cursiva bailan; solo se respeta un estilo distinto en el rótulo del
        // principio de la línea («Problem 1.», «Answer:», «Step 2 —»), que es donde suele ser
        // de verdad. Una palabra suelta distinta en medio de la línea toma el de la línea.
        let line_v = {
            let mut votes = [0usize; 4];
            for (i, _, v) in &fits {
                votes[(*v).min(3)] += seen[*i].text.chars().count();
            }
            (0..4).max_by_key(|k| votes[*k]).unwrap_or(0)
        };
        let lead = fits.iter().take_while(|(_, _, v)| *v == fits.first().map(|x| x.2).unwrap_or(line_v)).count();
        // el rótulo tiene pocas palabras y acaba como acaban los rótulos: «1.», «Answer:», «—»
        let label = |n: usize| {
            let t = seen[fits[n - 1].0].text.trim();
            let next = fits.get(n).map(|x| seen[x.0].text.trim().to_string()).unwrap_or_default();
            t.ends_with([':', '.', ')', '—', '–']) || t.chars().all(|c| c.is_ascii_digit()) || next.starts_with(['—', '–'])
        };
        let lead = if fits.first().map(|x| x.2) == Some(line_v) || lead == fits.len() || lead > 4 || !label(lead) { 0 } else { lead };
        let fits: Vec<(usize, Fit, usize)> = fits.into_iter().enumerate().map(|(n, (i, f, v))| (i, f, if n < lead { v } else { line_v })).collect();
        for (i, f, v) in &fits {
            let s = &seen[*i];
            if !all && f.score < 0.25 && s.text.chars().count() > 2 {
                continue;
            }
            out[li].1[s.word] = true;
            let (bold, italic) = (v % 2 == 1, *v >= 2);
            // Georgia, Constantia, Candara y Corbel dibujan las cifras «antiguas» (unas bajan,
            // otras suben), que casi nunca son las del original: los números van con una letra
            // parecida de cifras normales
            let family = match (faces[fam].0, s.text.chars().any(|c| c.is_ascii_digit()) && s.text.chars().all(|c| !c.is_alphabetic())) {
                ("Georgia" | "Constantia", true) => "Cambria",
                ("Candara" | "Corbel", true) => "Calibri",
                (f, _) => f,
            };
            if runs.last().map(|r| r.bold != bold || r.italic != italic || r.family != family).unwrap_or(true) {
                runs.push(Run { family: family.to_string(), bold, italic, words: Vec::new() });
            }
            runs.last_mut().unwrap().words.push((s.text.clone(), f.x / k));
            if let Some((y, t)) = s.rule {
                let (a, b) = (s.x / k, (s.x + s.w as f32) / k);
                let low = (y - base - slope * s.x) / k;
                match rules.last_mut() {
                    Some(r) if a - r.1 < 0.8 * size / k => {
                        r.1 = b;
                        r.2 = (r.2 + low) / 2.0;
                    }
                    _ => rules.push((a, b, low, t / k)),
                }
            }
        }
        if runs.is_empty() {
            continue;
        }
        let fg = ink_of(li);
        let near = (0..3).map(|c| (fg[c] - page_ink[c]).abs()).fold(0.0, f64::max) < 0.16;
        out[li].0 = Some(Styled { size: size / k, stretch, base: base / k, slope, fg: if near { page_ink } else { fg }, runs, rules });
    }
    out
}

/// Borra de la imagen las palabras que se van a escribir como texto y pone papel en su lugar.
/// `k` son píxeles por punto.
pub fn clean(img: &mut RgbaImage, lines: &[Line], styled: &[(Option<Styled>, Vec<bool>)], k: f32) {
    let paper = Paper::new(img);
    let (w, h) = (img.width() as i64, img.height() as i64);
    let src = img.clone();
    let mut mark = vec![false; (w * h) as usize];
    for (l, (st, ok)) in lines.iter().zip(styled) {
        let Some(st) = st else { continue };
        for (word, _) in l.words.iter().zip(ok).filter(|v| *v.1) {
            let r = word.rect.map(|v| v * k);
            let tall = (r[3] - r[1]).max(4.0);
            // hasta el subrayado, si lo hay
            let deep = st.rules.iter().map(|q| (st.base + q.2 + q.3 * 1.5) * k + st.slope * r[0]).fold(r[3] + 0.12 * tall, f32::max);
            let grow = (0.09 * tall).ceil().max(1.0) as i64;
            for y in ((r[1] - 0.12 * tall) as i64).max(0)..(deep.ceil() as i64).min(h) {
                for x in ((r[0] - 0.15 * tall) as i64).max(0)..((r[2] + 0.25 * tall).ceil() as i64).min(w) {
                    let p = src.get_pixel(x as u32, y as u32).0;
                    let b = paper.at(x as f32, y as f32);
                    if luma(&p) < luma(&[b[0] as u8, b[1] as u8, b[2] as u8]) - 14.0 {
                        for yy in (y - grow).max(0)..(y + grow + 1).min(h) {
                            for xx in (x - grow).max(0)..(x + grow + 1).min(w) {
                                mark[(yy * w + xx) as usize] = true;
                            }
                        }
                    }
                }
            }
        }
    }
    // el grano del papel se copia de un punto limpio cercano, para que no quede una mancha lisa
    let mut seed = 0x2545_F491u32;
    let mut rnd = |n: i64| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as i64) % n
    };
    let reach = (12.0 * k).max(10.0) as i64;
    for y in 0..h {
        for x in 0..w {
            if !mark[(y * w + x) as usize] {
                continue;
            }
            let b = paper.at(x as f32, y as f32);
            let mut grain = [0.0f32; 3];
            for _ in 0..6 {
                let (u, v) = ((x + rnd(2 * reach + 1) - reach).clamp(0, w - 1), (y + rnd(2 * reach + 1) - reach).clamp(0, h - 1));
                if !mark[(v * w + u) as usize] {
                    let (p, q) = (src.get_pixel(u as u32, v as u32).0, paper.at(u as f32, v as f32));
                    let d: [f32; 3] = std::array::from_fn(|c| p[c] as f32 - q[c]);
                    if d.iter().all(|v| v.abs() < 14.0) {
                        grain = d;
                        break;
                    }
                }
            }
            img.put_pixel(x as u32, y as u32, image::Rgba(std::array::from_fn(|c| if c == 3 { 255 } else { (b[c] + grain[c] * 0.6).clamp(0.0, 255.0) as u8 })));
        }
    }
}

/// Abre una copia del documento en otro hilo.
pub fn open_copy(pdfium: &'static Pdfium, bytes: Vec<u8>, password: Option<String>) -> Res<Doc> {
    Doc::from_bytes(pdfium, bytes, None, String::new(), password).map_err(crate::engine::err)
}
