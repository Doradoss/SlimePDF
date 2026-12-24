//! PDF → Excel (XLSX).
//!
//! Las tablas se reconstruyen con las líneas que el PDF dibuja para ellas (bordes y rellenos):
//! las líneas forman una cuadrícula, cada hueco de la cuadrícula es una celda y, donde falta
//! una línea interior, las celdas se combinan. El texto de una celda se junta aunque ocupe
//! varias líneas, y conserva su letra, tamaño, color, alineación, bordes y relleno. Los anchos
//! de columna y los altos de fila son los del PDF.
//!
//! Lo que no está dentro de una tabla va en filas sueltas, en la columna donde empieza. Si en
//! una página no hay líneas de tabla, las columnas se deducen de cómo se alinea el texto.
//!
//! Con «una hoja», todas las páginas van seguidas en la misma hoja y se quita lo que cada
//! página repite: el título, la cabecera de la tabla que continúa y el pie de página.
//! Con «varias hojas», cada página va en su propia hoja.

use crate::convert::{bands, chars_of, hex, images_at, lines_of, push_run, push_text, starts_item, write_zip, xml, Ch, Line, Run};
use crate::engine::Res;
use pdfium_render::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Puntos → unidades de dibujo de Office (EMU).
const EMU: f32 = 12700.0;

/// Opciones de la conversión (las de la pantalla «PDF a…»).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Todas las páginas en una sola hoja (si no, una hoja por página).
    pub one_sheet: bool,
    /// Reconocer el texto de las páginas escaneadas (las que no tienen texto).
    pub ocr: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { one_sheet: true, ocr: false }
    }
}

// ---------------------------------------------------------------- líneas y rellenos del PDF

/// Tramo recto horizontal (y = `at`, x de `a` a `b`) o vertical (x = `at`, y de `a` a `b`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seg {
    pub(crate) at: f32,
    pub(crate) a: f32,
    pub(crate) b: f32,
}

/// Rectángulo relleno de color (fondo de celda).
#[derive(Clone, Debug)]
struct Fill {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    color: [u8; 3],
}

#[derive(Default)]
pub(crate) struct Gfx {
    pub(crate) h: Vec<Seg>,
    v: Vec<Seg>,
    fills: Vec<Fill>,
    /// Bordes de los rellenos (cuentan como líneas solo donde no hay una línea de verdad cerca).
    fill_h: Vec<Seg>,
    fill_v: Vec<Seg>,
}

/// Matriz de transformación [a b c d e f]: x' = a·x + c·y + e, y' = b·x + d·y + f.
type M = [f32; 6];

fn mat(m: PdfMatrix) -> M {
    [m.a(), m.b(), m.c(), m.d(), m.e(), m.f()]
}

/// Aplica primero `c` y después `p`.
fn mul(c: M, p: M) -> M {
    [
        c[0] * p[0] + c[1] * p[2],
        c[0] * p[1] + c[1] * p[3],
        c[2] * p[0] + c[3] * p[2],
        c[2] * p[1] + c[3] * p[3],
        c[4] * p[0] + c[5] * p[2] + p[4],
        c[4] * p[1] + c[5] * p[3] + p[5],
    ]
}

fn ap(m: &M, x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn white(c: [u8; 3]) -> bool {
    c.iter().all(|&v| v >= 245)
}

fn color_of(c: Result<PdfColor, PdfiumError>) -> Option<[u8; 3]> {
    c.ok().filter(|k| k.alpha() > 20).map(|k| [k.red(), k.green(), k.blue()])
}

/// Recorre los objetos de la página (también los de dentro de los formularios XObject) y
/// guarda los tramos rectos visibles y los rectángulos rellenos.
fn walk(obj: &PdfPageObject, parent: M, page: (f32, f32), g: &mut Gfx, depth: u8) {
    if let Some(form) = obj.as_x_object_form_object() {
        if depth > 6 {
            return;
        }
        let m = form.matrix().map(|m| mul(mat(m), parent)).unwrap_or(parent);
        for child in form.iter() {
            walk(&child, m, page, g, depth + 1);
        }
        return;
    }
    let Some(path) = obj.as_path_object() else { return };
    let m = path.matrix().map(|m| mul(mat(m), parent)).unwrap_or(parent);
    let fill = if path.fill_mode().map(|f| f != PdfPathFillMode::None).unwrap_or(false) { color_of(obj.fill_color()) } else { None };
    let stroke = if path.is_stroked().unwrap_or(false) { color_of(obj.stroke_color()).filter(|c| !white(*c)) } else { None };
    if fill.is_none() && stroke.is_none() {
        return;
    }
    // subtrazados: puntos y si tienen curvas
    let mut subs: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
    for s in path.segments().iter() {
        let (x, y) = ap(&m, s.x().value, s.y().value);
        match s.segment_type() {
            PdfPathSegmentType::MoveTo => subs.push((vec![(x, y)], false)),
            t @ (PdfPathSegmentType::LineTo | PdfPathSegmentType::BezierTo) => {
                if subs.is_empty() {
                    subs.push((Vec::new(), false));
                }
                let last = subs.last_mut().unwrap();
                if t == PdfPathSegmentType::BezierTo {
                    last.1 = true;
                }
                last.0.push((x, y));
            }
            _ => {}
        }
        if s.is_close() {
            if let Some(last) = subs.last_mut() {
                if let Some(&f) = last.0.first() {
                    last.0.push(f);
                }
            }
        }
    }
    let (pw, ph) = page;
    for (pts, curved) in subs {
        if curved || pts.len() < 2 {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in &pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let (w, h) = (x1 - x0, y1 - y0);
        // el fondo de toda la página no es una tabla
        if w > 0.95 * pw && h > 0.95 * ph {
            continue;
        }
        let axis = pts.windows(2).all(|p| (p[0].0 - p[1].0).abs() < 0.8 || (p[0].1 - p[1].1).abs() < 0.8);
        let boxed = axis && pts.len() >= 4 && w > 0.0 && h > 0.0;
        if boxed {
            let visible = fill.map(|c| !white(c)).unwrap_or(false) || stroke.is_some();
            // rectángulo muy fino: es una línea
            if h <= 3.0 && w > 2.0 {
                if visible {
                    g.h.push(Seg { at: (y0 + y1) / 2.0, a: x0, b: x1 });
                }
                continue;
            }
            if w <= 3.0 && h > 2.0 {
                if visible {
                    g.v.push(Seg { at: (x0 + x1) / 2.0, a: y0, b: y1 });
                }
                continue;
            }
            let colored = fill.filter(|c| !white(*c));
            if let Some(c) = colored {
                g.fills.push(Fill { x0, y0, x1, y1, color: c });
                if stroke.is_none() {
                    g.fill_h.push(Seg { at: y0, a: x0, b: x1 });
                    g.fill_h.push(Seg { at: y1, a: x0, b: x1 });
                    g.fill_v.push(Seg { at: x0, a: y0, b: y1 });
                    g.fill_v.push(Seg { at: x1, a: y0, b: y1 });
                }
            }
            if stroke.is_some() {
                g.h.push(Seg { at: y0, a: x0, b: x1 });
                g.h.push(Seg { at: y1, a: x0, b: x1 });
                g.v.push(Seg { at: x0, a: y0, b: y1 });
                g.v.push(Seg { at: x1, a: y0, b: y1 });
            }
            continue;
        }
        if stroke.is_some() {
            for p in pts.windows(2) {
                let ((ax, ay), (bx, by)) = (p[0], p[1]);
                if (ay - by).abs() < 0.8 && (ax - bx).abs() > 1.5 {
                    g.h.push(Seg { at: (ay + by) / 2.0, a: ax.min(bx), b: ax.max(bx) });
                } else if (ax - bx).abs() < 0.8 && (ay - by).abs() > 1.5 {
                    g.v.push(Seg { at: (ax + bx) / 2.0, a: ay.min(by), b: ay.max(by) });
                }
            }
        }
    }
}

pub(crate) fn graphics(page: &PdfPage) -> Gfx {
    let mut g = Gfx::default();
    let size = (page.width().value, page.height().value);
    for obj in page.objects().iter() {
        walk(&obj, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], size, &mut g, 0);
    }
    // un relleno algo más pequeño que su celda (fondo gris con margen) no crea filas ni
    // columnas nuevas: sus bordes se descartan si hay una línea paralela a pocos puntos
    let near = |list: &[Seg], s: &Seg| list.iter().any(|r| (r.at - s.at).abs() < 8.0 && r.a < s.b && s.a < r.b);
    let fh: Vec<Seg> = g.fill_h.iter().filter(|s| !near(&g.h, s)).copied().collect();
    let fv: Vec<Seg> = g.fill_v.iter().filter(|s| !near(&g.v, s)).copied().collect();
    g.h.extend(fh);
    g.v.extend(fv);
    g.h = merge_segs(std::mem::take(&mut g.h));
    g.v = merge_segs(std::mem::take(&mut g.v));
    g
}

/// Junta los tramos de la misma línea que se tocan o se solapan.
fn merge_segs(mut s: Vec<Seg>) -> Vec<Seg> {
    s.sort_by(|p, q| p.at.total_cmp(&q.at));
    let mut groups: Vec<Vec<Seg>> = Vec::new();
    for x in s {
        match groups.last_mut() {
            Some(g) if (x.at - g[0].at).abs() <= 1.5 => g.push(x),
            _ => groups.push(vec![x]),
        }
    }
    let mut out = Vec::new();
    for mut g in groups {
        let at = g.iter().map(|x| x.at).sum::<f32>() / g.len() as f32;
        g.sort_by(|p, q| p.a.total_cmp(&q.a));
        let mut cur: Option<Seg> = None;
        for x in g {
            match &mut cur {
                // tramos que se tocan (las rayas de dos fracciones seguidas no se juntan)
                Some(c) if x.a <= c.b + 0.8 => c.b = c.b.max(x.b),
                _ => {
                    if let Some(c) = cur.take() {
                        out.push(c);
                    }
                    cur = Some(Seg { at, a: x.a, b: x.b });
                }
            }
        }
        out.extend(cur);
    }
    out
}

/// Agrupa valores parecidos (a menos de `tol`) en su media. Devuelve la lista ordenada.
fn cluster(mut v: Vec<f32>, tol: f32) -> Vec<f32> {
    v.sort_by(|a, b| a.total_cmp(b));
    let mut out: Vec<(f32, f32, usize)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some((first, sum, n)) if x - *first <= tol => {
                *sum += x;
                *n += 1;
            }
            _ => out.push((x, x, 1)),
        }
    }
    out.into_iter().map(|(_, s, n)| s / n as f32).collect()
}

// ---------------------------------------------------------------- tablas

/// Una celda de la tabla (combinada si abarca varias filas o columnas de la cuadrícula).
#[derive(Clone, Debug)]
pub(crate) struct TCell {
    pub(crate) r0: usize,
    pub(crate) c0: usize,
    pub(crate) r1: usize,
    pub(crate) c1: usize,
    pub(crate) runs: Vec<Run>,
    pub(crate) wrap: bool,
    /// Alineación horizontal: 0 general, 1 izquierda, 2 centro, 3 derecha.
    pub(crate) h: u8,
    /// Alineación vertical: 0 abajo, 1 arriba, 2 centro.
    pub(crate) v: u8,
    pub(crate) fill: Option<[u8; 3]>,
    /// Bordes: izquierda, derecha, arriba, abajo.
    pub(crate) borders: [bool; 4],
}

#[derive(Clone, Debug)]
pub(crate) struct Table {
    /// Bordes de las columnas, de izquierda a derecha.
    pub(crate) xs: Vec<f32>,
    /// Bordes de las filas, de arriba abajo (y del PDF, de mayor a menor).
    pub(crate) ys: Vec<f32>,
    pub(crate) cells: Vec<TCell>,
}

impl Table {
    /// Texto de una fila de la cuadrícula (para reconocer cabeceras repetidas).
    fn row_text(&self, r: usize) -> String {
        let mut cs: Vec<&TCell> = self.cells.iter().filter(|c| c.r0 == r).collect();
        cs.sort_by_key(|c| c.c0);
        cs.iter().map(|c| c.runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("|")
    }
    fn same_columns(&self, o: &Table) -> bool {
        self.xs.len() == o.xs.len() && self.xs.iter().zip(&o.xs).all(|(a, b)| (a - b).abs() < 3.0)
    }
}

fn center(c: &Ch) -> (f32, f32) {
    ((c.x0 + c.x1) / 2.0, c.y + 0.3 * c.size)
}

/// Texto de una celda: sus líneas juntas (con salto de línea donde el texto lo pide).
fn cell_runs(lines: &[Line]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let maxw = lines.iter().map(|l| l.x1() - l.x0()).fold(0.0f32, f32::max);
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            let prev = &lines[i - 1];
            let pt = prev.text();
            let pt = pt.trim_end();
            let t = l.text();
            let hyphen = pt.ends_with('-') && pt.chars().rev().nth(1).map(|c| c.is_alphabetic()).unwrap_or(false) && t.starts_with(|c: char| c.is_lowercase());
            if hyphen {
                if let Some(last) = runs.last_mut() {
                    let trimmed = last.text.trim_end().trim_end_matches('-').to_string();
                    last.text = trimmed;
                }
            } else if pt.ends_with(':') || starts_item(&t) || (pt.ends_with('.') && prev.x1() - prev.x0() < 0.8 * maxw) {
                push_text(&mut runs, "\n", None);
            } else {
                push_text(&mut runs, " ", None);
            }
        }
        for r in l.runs() {
            push_run(&mut runs, r);
        }
    }
    runs
}

/// Alineación del texto dentro de la caja [x0, x1] × [yb, yt].
fn alignment(lines: &[Line], x0: f32, x1: f32, yt: f32, yb: f32) -> (u8, u8) {
    let Some(first) = lines.first() else { return (0, 0) };
    let last = lines.last().unwrap();
    // la línea que menos llena la celda es la que mejor dice cómo se alinea
    let l = lines.iter().min_by(|a, b| (a.x1() - a.x0()).total_cmp(&(b.x1() - b.x0()))).unwrap();
    let (lg, rg) = (l.x0() - x0, x1 - l.x1());
    let h = if lg > 2.0 && rg > 2.0 && (lg - rg).abs() <= (0.25 * lg.min(rg)).max(2.0) {
        2
    } else if rg < 3.0 && lg > 6.0 {
        3
    } else {
        1
    };
    let (tg, bg) = (yt - (first.y + 0.75 * first.size), (last.y - 0.25 * last.size) - yb);
    let v = if (tg - bg).abs() <= (0.3 * tg.min(bg)).max(1.5) {
        2
    } else if tg < bg {
        1
    } else {
        0
    };
    (h, v)
}

/// Busca las tablas de la página. Devuelve las tablas y los caracteres que quedan fuera.
pub(crate) fn tables_of(g: &Gfx, chars: Vec<Ch>) -> (Vec<Table>, Vec<Ch>) {
    // líneas a menos de esta distancia son la misma (bordes dobles, marcos con margen)
    const TOL: f32 = 4.5;
    let (nh, nv) = (g.h.len(), g.v.len());
    // grupos de líneas que se cruzan o se tocan
    let mut parent: Vec<usize> = (0..nh + nv).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..nh {
        for j in 0..nv {
            let (h, v) = (g.h[i], g.v[j]);
            if v.at >= h.a - TOL && v.at <= h.b + TOL && h.at >= v.a - TOL && h.at <= v.b + TOL {
                let (a, b) = (find(&mut parent, i), find(&mut parent, nh + j));
                parent[a] = b;
            }
        }
    }
    let mut groups: HashMap<usize, (Vec<Seg>, Vec<Seg>)> = HashMap::new();
    for i in 0..nh + nv {
        let root = find(&mut parent, i);
        let e = groups.entry(root).or_default();
        if i < nh {
            e.0.push(g.h[i]);
        } else {
            e.1.push(g.v[i - nh]);
        }
    }
    let mut free = chars;
    let mut tables = Vec::new();
    let mut regions: Vec<(Vec<Seg>, Vec<Seg>)> = groups.into_values().filter(|(h, v)| h.len() >= 2 && v.len() >= 2).collect();
    regions.sort_by(|a, b| b.0.iter().map(|s| s.at).fold(f32::MIN, f32::max).total_cmp(&a.0.iter().map(|s| s.at).fold(f32::MIN, f32::max)));
    for (hs, mut vs) in regions {
        let left = hs.iter().map(|s| s.a).fold(f32::MAX, f32::min);
        let right = hs.iter().map(|s| s.b).fold(f32::MIN, f32::max);
        let bottom = vs.iter().map(|s| s.a).fold(f32::MAX, f32::min);
        let top = vs.iter().map(|s| s.b).fold(f32::MIN, f32::max);
        let mut xs = cluster(vs.iter().map(|s| s.at).chain([left, right]).collect(), TOL);
        let mut ys = cluster(hs.iter().map(|s| s.at).chain([bottom, top]).collect(), TOL);
        ys.reverse();
        if xs.len() < 2 || ys.len() < 2 || right - left < 20.0 || top - bottom < 8.0 {
            continue;
        }
        let (bx0, bx1, by0, by1) = (xs[0] - 1.0, xs[xs.len() - 1] + 1.0, ys[ys.len() - 1] - 1.0, ys[0] + 1.0);
        let (inside, rest): (Vec<Ch>, Vec<Ch>) = free.into_iter().partition(|c| {
            let (x, y) = center(c);
            x >= bx0 && x <= bx1 && y >= by0 && y <= by1
        });
        free = rest;
        if inside.is_empty() {
            continue;
        }
        // columnas sin línea que las separe: si el texto de una columna se reparte siempre en
        // grupos separados por huecos, cada grupo es una columna
        let mut virt: Vec<Seg> = Vec::new();
        for c in 0..xs.len() - 1 {
            let col: Vec<Ch> = inside.iter().filter(|ch| (xs[c]..xs[c + 1]).contains(&center(ch).0)).cloned().collect();
            let lines = lines_of(col);
            let multi = lines.iter().filter(|l| l.cells.len() >= 2).count();
            if lines.len() < 3 || multi < 3 || (multi as f32) < 0.5 * lines.len() as f32 {
                continue;
            }
            let b = bands(&lines);
            for k in 1..b.len() {
                if b[k][0] - b[k - 1][1] >= 2.0 {
                    virt.push(Seg { at: (b[k - 1][1] + b[k][0]) / 2.0, a: by0, b: by1 });
                }
            }
        }
        if !virt.is_empty() {
            xs = cluster(xs.into_iter().chain(virt.iter().map(|s| s.at)).collect(), TOL);
        }
        let real_v = vs.clone();
        vs.extend(virt);
        let has_v = |list: &[Seg], x: f32, y: f32| list.iter().any(|s| (s.at - x).abs() <= TOL && s.a - 1.0 <= y && y <= s.b + 1.0);
        let has_h = |y: f32, x: f32| hs.iter().any(|s| (s.at - y).abs() <= TOL && s.a - 1.0 <= x && x <= s.b + 1.0);
        let (nr, nc) = (ys.len() - 1, xs.len() - 1);
        let ymid = |r: usize| (ys[r] + ys[r + 1]) / 2.0;
        let xmid = |c: usize| (xs[c] + xs[c + 1]) / 2.0;
        // celdas combinadas: se juntan con la vecina mientras no haya línea entre ellas
        let mut owner = vec![vec![usize::MAX; nc]; nr];
        let mut spans: Vec<[usize; 4]> = Vec::new();
        for r in 0..nr {
            for c in 0..nc {
                if owner[r][c] != usize::MAX {
                    continue;
                }
                let mut c1 = c;
                while c1 + 1 < nc && owner[r][c1 + 1] == usize::MAX && !has_v(&vs, xs[c1 + 1], ymid(r)) {
                    c1 += 1;
                }
                let mut r1 = r;
                while r1 + 1 < nr
                    && (c..=c1).all(|cc| owner[r1 + 1][cc] == usize::MAX && !has_h(ys[r1 + 1], xmid(cc)))
                    && (c + 1..=c1).all(|cc| !has_v(&vs, xs[cc], ymid(r1 + 1)))
                {
                    r1 += 1;
                }
                for row in owner.iter_mut().take(r1 + 1).skip(r) {
                    for o in row.iter_mut().take(c1 + 1).skip(c) {
                        *o = spans.len();
                    }
                }
                spans.push([r, c, r1, c1]);
            }
        }
        // texto de cada celda
        let mut per: Vec<Vec<Ch>> = vec![Vec::new(); spans.len()];
        for ch in inside {
            let (x, y) = center(&ch);
            let c = xs.iter().rposition(|&v| v <= x).unwrap_or(0).min(nc - 1);
            let r = ys.iter().rposition(|&v| v >= y).unwrap_or(0).min(nr - 1);
            per[owner[r][c]].push(ch);
        }
        let mut cells = Vec::new();
        for (k, [r0, c0, r1, c1]) in spans.into_iter().enumerate() {
            let (x0, x1, yt, yb) = (xs[c0], xs[c1 + 1], ys[r0], ys[r1 + 1]);
            let (cx, cy) = ((x0 + x1) / 2.0, (yt + yb) / 2.0);
            let fill = g
                .fills
                .iter()
                .filter(|f| f.x0 - 1.0 <= cx && cx <= f.x1 + 1.0 && f.y0 - 1.0 <= cy && cy <= f.y1 + 1.0)
                .min_by(|a, b| ((a.x1 - a.x0) * (a.y1 - a.y0)).total_cmp(&((b.x1 - b.x0) * (b.y1 - b.y0))))
                .map(|f| f.color);
            let borders = [has_v(&real_v, x0, cy), has_v(&real_v, x1, cy), has_h(yt, cx), has_h(yb, cx)];
            let lines = lines_of(std::mem::take(&mut per[k]));
            let (h, v) = alignment(&lines, x0, x1, yt, yb);
            let runs = cell_runs(&lines);
            cells.push(TCell { r0, c0, r1, c1, wrap: lines.len() > 1, runs, h, v, fill, borders });
        }
        tables.push(Table { xs, ys, cells });
    }
    (tables, free)
}

// ---------------------------------------------------------------- OCR

/// Caracteres reconocidos por OCR en las páginas sin texto (índice de página → caracteres).
pub(crate) fn ocr_chars(pdfium: &'static Pdfium, bytes: &[u8], password: Option<&str>, doc: &PdfDocument) -> Res<HashMap<usize, Vec<Ch>>> {
    let empty: Vec<usize> = doc
        .pages()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.text().map(|t| t.chars().iter().filter(|c| c.unicode_char().map(|ch| !ch.is_whitespace()).unwrap_or(false)).count() < 10).unwrap_or(true))
        .map(|(i, _)| i)
        .collect();
    let mut out = HashMap::new();
    if empty.is_empty() {
        return Ok(out);
    }
    let heights: Vec<f32> = doc.pages().iter().map(|p| p.height().value).collect();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let pages = crate::ocr::run(pdfium, bytes.to_vec(), password.map(String::from), &empty, &[], 300, 1, &cancel, None)?;
    for p in pages {
        let ph = heights.get(p.page).copied().unwrap_or(842.0);
        let mut chars = Vec::new();
        for l in &p.lines {
            for w in &l.words {
                let r = w.rect;
                let h = (r[3] - r[1]).max(1.0);
                let n = w.text.chars().count().max(1);
                let cw = (r[2] - r[0]) / n as f32;
                for (i, c) in w.text.chars().enumerate() {
                    chars.push(Ch {
                        space: i == 0,
                        math: false,
                        underline: false,
                        c,
                        x0: r[0] + cw * i as f32,
                        x1: r[0] + cw * (i + 1) as f32,
                        y: ph - (r[3] - 0.2 * h),
                        size: h * 0.95,
                        bold: false,
                        italic: false,
                        font: "Calibri".into(),
                        color: [0, 0, 0],
                    });
                }
            }
        }
        out.insert(p.page, chars);
    }
    Ok(out)
}

// ---------------------------------------------------------------- números

/// Separador decimal del documento, por los números que no dejan duda («0.486», «12,5»,
/// «1,234.56»). `None` si no se puede saber.
fn decimal_sep<'a>(texts: impl Iterator<Item = &'a str>) -> Option<char> {
    let (mut dot, mut comma) = (0, 0);
    for t in texts {
        for tok in t.split_whitespace() {
            let tok = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != ',');
            if tok.is_empty() || !tok.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
                continue;
            }
            let (d, c) = (tok.rfind('.'), tok.rfind(','));
            match (d, c) {
                (Some(d), Some(c)) => {
                    if d > c {
                        dot += 1
                    } else {
                        comma += 1
                    }
                }
                (Some(i), None) | (None, Some(i)) => {
                    let after = tok.len() - i - 1;
                    let one = tok.matches(['.', ',']).count() == 1;
                    // «0.5», «12.25», «0.0889»: decimal seguro (tres cifras tras el separador
                    // podrían ser miles, salvo que delante haya un cero)
                    if one && (after != 3 || tok.starts_with('0')) && after > 0 {
                        if d.is_some() {
                            dot += 1
                        } else {
                            comma += 1
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if dot > comma {
        Some('.')
    } else if comma > dot {
        Some(',')
    } else {
        None
    }
}

/// El texto como número de Excel y el formato que lo muestra igual que en el PDF.
/// `dec` es el separador decimal del documento. Devuelve (valor, formato).
fn parse_num(t: &str, dec: Option<char>) -> Option<(String, String)> {
    let t = t.trim();
    let (t, percent) = match t.strip_suffix('%') {
        Some(s) => (s.trim_end(), true),
        None => (t, false),
    };
    let plain: String = t.chars().filter(|c| !c.is_whitespace() && *c != '\u{a0}').collect();
    let (neg, body) = match plain.strip_prefix('-').or_else(|| plain.strip_prefix('−')) {
        Some(b) => (true, b.to_string()),
        None => (false, plain.strip_prefix('+').unwrap_or(&plain).to_string()),
    };
    if body.is_empty() || !body.starts_with(|c: char| c.is_ascii_digit()) || !body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') || body.ends_with(['.', ',']) {
        return None;
    }
    let (dots, commas) = (body.matches('.').count(), body.matches(',').count());
    // qué separador es el decimal
    let decimal: Option<char> = match (dots, commas) {
        (0, 0) => None,
        (_, 0) | (0, _) => {
            let sep = if dots > 0 { '.' } else { ',' };
            if dots + commas > 1 {
                None
            } else {
                let after = body.len() - body.rfind(sep).unwrap() - 1;
                match dec {
                    Some(d) => (d == sep).then_some(sep),
                    // sin saber el separador, «43,766» podría ser de miles o decimal
                    None if after == 3 && !body.starts_with('0') => return None,
                    None => Some(sep),
                }
            }
        }
        _ => {
            let (d, c) = (body.rfind('.').unwrap(), body.rfind(',').unwrap());
            Some(if d > c { '.' } else { ',' })
        }
    };
    let (int, frac) = match decimal {
        Some(d) => {
            let i = body.rfind(d).unwrap();
            (&body[..i], &body[i + 1..])
        }
        None => (body.as_str(), ""),
    };
    if frac.contains(['.', ',']) {
        return None;
    }
    // separador de miles: grupos de tres cifras
    let groups: Vec<&str> = int.split(['.', ',']).collect();
    let thousands = groups.len() > 1;
    if thousands && (groups[0].is_empty() || groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3)) {
        return None;
    }
    let digits: String = groups.concat();
    // «007» no es un número, es un código
    if digits.len() > 1 && digits.starts_with('0') {
        return None;
    }
    let mut value = format!("{}{digits}{}{frac}", if neg { "-" } else { "" }, if frac.is_empty() { "" } else { "." });
    let mut fmt = String::new();
    if thousands {
        fmt.push_str("#,##0");
    } else if !frac.is_empty() || percent {
        fmt.push('0');
    }
    if !frac.is_empty() {
        fmt.push('.');
        fmt.push_str(&"0".repeat(frac.len()));
    }
    if percent {
        let v: f64 = value.parse().ok()?;
        value = format!("{:.*}", frac.len() + 2, v / 100.0);
        fmt.push('%');
    }
    value.parse::<f64>().ok()?;
    Some((value, fmt))
}

// ---------------------------------------------------------------- estilos de Excel

#[derive(Clone, PartialEq, Eq, Hash)]
struct FontK {
    name: String,
    /// Tamaño en décimas de punto.
    sz: i32,
    b: bool,
    i: bool,
    color: [u8; 3],
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct XfK {
    font: usize,
    fill: usize,
    border: usize,
    fmt: u32,
    h: u8,
    v: u8,
    wrap: bool,
}

struct Styles {
    fonts: Vec<FontK>,
    fills: Vec<[u8; 3]>,
    borders: Vec<[bool; 4]>,
    fmts: Vec<String>,
    xfs: Vec<XfK>,
}

fn find_or_push<T: PartialEq>(v: &mut Vec<T>, x: T) -> usize {
    match v.iter().position(|y| *y == x) {
        Some(i) => i,
        None => {
            v.push(x);
            v.len() - 1
        }
    }
}

fn font_key(r: &Run) -> FontK {
    FontK { name: if r.font.is_empty() { "Calibri".into() } else { r.font.clone() }, sz: ((r.size * 2.0).round() * 5.0) as i32, b: r.bold, i: r.italic, color: r.color }
}

impl Styles {
    fn new() -> Self {
        Styles {
            fonts: vec![FontK { name: "Calibri".into(), sz: 110, b: false, i: false, color: [0, 0, 0] }],
            fills: Vec::new(),
            borders: vec![[false; 4]],
            fmts: Vec::new(),
            xfs: vec![XfK { font: 0, fill: 0, border: 0, fmt: 0, h: 0, v: 0, wrap: false }],
        }
    }
    fn font(&mut self, k: FontK) -> usize {
        find_or_push(&mut self.fonts, k)
    }
    /// 0 = sin relleno (los índices 0 y 1 de Excel están reservados).
    fn fill(&mut self, c: Option<[u8; 3]>) -> usize {
        match c {
            None => 0,
            Some(c) => find_or_push(&mut self.fills, c) + 2,
        }
    }
    fn border(&mut self, b: [bool; 4]) -> usize {
        find_or_push(&mut self.borders, b)
    }
    fn fmt(&mut self, code: &str) -> u32 {
        if code.is_empty() {
            0
        } else {
            find_or_push(&mut self.fmts, code.to_string()) as u32 + 164
        }
    }
    fn xf(&mut self, k: XfK) -> usize {
        find_or_push(&mut self.xfs, k)
    }
    fn xml(&self) -> String {
        let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">");
        if !self.fmts.is_empty() {
            s.push_str(&format!("<numFmts count=\"{}\">", self.fmts.len()));
            for (i, f) in self.fmts.iter().enumerate() {
                s.push_str(&format!("<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", i + 164, xml(f)));
            }
            s.push_str("</numFmts>");
        }
        s.push_str(&format!("<fonts count=\"{}\">", self.fonts.len()));
        for f in &self.fonts {
            s.push_str("<font>");
            if f.b {
                s.push_str("<b/>");
            }
            if f.i {
                s.push_str("<i/>");
            }
            s.push_str(&format!("<sz val=\"{}\"/><color rgb=\"FF{}\"/><name val=\"{}\"/></font>", f.sz as f32 / 10.0, hex(f.color), xml(&f.name)));
        }
        s.push_str(&format!("</fonts><fills count=\"{}\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>", self.fills.len() + 2));
        for c in &self.fills {
            s.push_str(&format!("<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{}\"/><bgColor indexed=\"64\"/></patternFill></fill>", hex(*c)));
        }
        s.push_str(&format!("</fills><borders count=\"{}\">", self.borders.len()));
        for b in &self.borders {
            s.push_str("<border>");
            for (on, side) in b.iter().zip(["left", "right", "top", "bottom"]) {
                if *on {
                    s.push_str(&format!("<{side} style=\"thin\"><color rgb=\"FF000000\"/></{side}>"));
                } else {
                    s.push_str(&format!("<{side}/>"));
                }
            }
            s.push_str("<diagonal/></border>");
        }
        s.push_str("</borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>");
        s.push_str(&format!("<cellXfs count=\"{}\">", self.xfs.len()));
        for x in &self.xfs {
            s.push_str(&format!(
                "<xf numFmtId=\"{}\" fontId=\"{}\" fillId=\"{}\" borderId=\"{}\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\"><alignment",
                x.fmt, x.font, x.fill, x.border
            ));
            if x.h > 0 {
                s.push_str(&format!(" horizontal=\"{}\"", ["general", "left", "center", "right"][x.h as usize]));
            }
            if x.v > 0 {
                s.push_str(&format!(" vertical=\"{}\"", ["bottom", "top", "center"][x.v as usize]));
            }
            if x.wrap {
                s.push_str(" wrapText=\"1\"");
            }
            s.push_str("/></xf>");
        }
        s.push_str("</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>");
        s
    }
}

// ---------------------------------------------------------------- hojas

/// Lo que hay en una página, de arriba abajo.
enum Item {
    Table(Table),
    Line(Line),
    /// Párrafo de varias líneas fuera de las tablas: va en una sola celda.
    Para(Vec<Line>),
    /// Imagen (logotipo, enunciado pegado como captura…): izquierda, arriba, PNG, ancho, alto.
    Image(f32, f32, Vec<u8>, f32, f32),
}

impl Item {
    fn top(&self) -> f32 {
        match self {
            Item::Table(t) => t.ys[0],
            Item::Line(l) => l.y + 0.8 * l.size,
            Item::Para(ls) => ls[0].y + 0.8 * ls[0].size,
            Item::Image(_, top, ..) => *top,
        }
    }
    fn bottom(&self) -> f32 {
        match self {
            Item::Table(t) => *t.ys.last().unwrap(),
            Item::Line(l) => l.y - 0.25 * l.size,
            Item::Para(ls) => ls[ls.len() - 1].y - 0.25 * ls[ls.len() - 1].size,
            Item::Image(_, top, _, _, h) => top - h,
        }
    }
}

struct PageOut {
    w: f32,
    h: f32,
    items: Vec<Item>,
}

/// Una celda ya colocada en la hoja.
struct OutCell {
    col: usize,
    runs: Vec<Run>,
    fill: Option<[u8; 3]>,
    borders: [bool; 4],
    h: u8,
    v: u8,
    wrap: bool,
}

struct Row {
    ht: f32,
    cells: Vec<OutCell>,
}

/// Imagen colocada en la hoja: fila, columna, desplazamiento dentro de la columna (pt), PNG,
/// ancho y alto (pt).
struct Pic {
    row: usize,
    col: usize,
    dx: f32,
    png: Vec<u8>,
    w: f32,
    h: f32,
}

struct Sheet {
    name: String,
    xs: Vec<f32>,
    rows: Vec<Row>,
    pics: Vec<Pic>,
    /// Celdas combinadas: fila, columna, última fila, última columna.
    merges: Vec<[usize; 4]>,
}

/// Una parte de la página como línea de texto: las ecuaciones, escritas en una línea.
fn math_line(p: crate::math::Part, bars: &[Seg]) -> Line {
    use crate::math::{flat_runs, linear, pieces, tree, Part, Piece, M};
    match p {
        Part::Text(l) => {
            let ps = pieces(&l, bars);
            let structured = ps.iter().any(|x| matches!(x, Piece::Math(m, _) if m.iter().any(|e| !matches!(e, M::T(..)))));
            if !structured {
                return l;
            }
            let runs = flat_runs(&ps, None);
            Line { y: l.y, size: l.size, cells: vec![crate::convert::Cell { x0: l.x0(), x1: l.x1(), runs }], chars: l.chars }
        }
        Part::Math(chars) => {
            let l0 = crate::convert::make_line(chars.clone());
            let m = tree(chars, bars);
            let run = Run { text: linear(&m), size: l0.size, bold: false, italic: false, font: "Cambria Math".into(), color: [0, 0, 0], script: 0, underline: false };
            Line { y: l0.y, size: l0.size, cells: vec![crate::convert::Cell { x0: l0.x0(), x1: l0.x1(), runs: vec![run] }], chars: l0.chars }
        }
    }
}

/// Junta en párrafos las líneas de texto seguido (cada línea llega hasta el margen derecho
/// y la siguiente empieza donde la primera).
fn paragraphs(lines: Vec<Line>) -> Vec<Item> {
    let right = lines.iter().map(|l| l.x1()).fold(f32::MIN, f32::max);
    let mut out: Vec<Vec<Line>> = Vec::new();
    for l in lines {
        if let Some(g) = out.last_mut() {
            let p = g.last().unwrap();
            let left = g[0].x0();
            let join = p.cells.len() == 1
                && l.cells.len() == 1
                && (p.size - l.size).abs() < 0.15 * p.size
                && p.y - l.y < 1.6 * p.size
                && (l.x0() - left).abs() < 3.0
                && p.x1() > right - 0.15 * (right - left)
                && !starts_item(&l.text());
            if join {
                g.push(l);
                continue;
            }
        }
        out.push(vec![l]);
    }
    out.into_iter().map(|mut g| if g.len() == 1 { Item::Line(g.pop().unwrap()) } else { Item::Para(g) }).collect()
}

/// Clave de una línea para reconocerla repetida en otras páginas (los números no cuentan:
/// «Página 1 de 4» y «Página 2 de 4» son la misma línea).
fn line_key(l: &Line) -> String {
    l.text().trim().chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect()
}

fn build_sheet(name: String, pages: &[&PageOut], one_sheet: bool) -> Sheet {
    // columnas de la hoja: los bordes de todas las tablas; sin tablas, los grupos de texto
    let table_xs: Vec<f32> = pages.iter().flat_map(|p| p.items.iter()).filter_map(|i| if let Item::Table(t) = i { Some(t.xs.clone()) } else { None }).flatten().collect();
    let mut xs = if !table_xs.is_empty() {
        cluster(table_xs, 3.0)
    } else {
        let lines: Vec<Line> = pages.iter().flat_map(|p| p.items.iter()).filter_map(|i| if let Item::Line(l) = i { Some(l.clone()) } else { None }).collect();
        let b = bands(&lines);
        if b.len() >= 2 {
            b.iter().map(|b| b[0]).chain([b[b.len() - 1][1]]).collect()
        } else {
            let x0 = lines.iter().map(|l| l.x0()).fold(f32::MAX, f32::min);
            let x1 = lines.iter().map(|l| l.x1()).fold(f32::MIN, f32::max);
            if x0 < x1 { vec![x0, x1] } else { vec![0.0, 400.0] }
        }
    };
    if xs.len() < 2 {
        xs.push(xs.first().copied().unwrap_or(0.0) + 100.0);
    }
    let nc = xs.len() - 1;
    let col_of = |x: f32| xs.iter().rposition(|&v| v <= x + 3.0).unwrap_or(0).min(nc - 1);
    let col_at = |x: f32| xs.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map(|(i, _)| i).unwrap_or(0);

    // líneas que se repiten en varias páginas (título, pie de página)
    let mut seen_on: HashMap<String, HashSet<usize>> = HashMap::new();
    for (pi, p) in pages.iter().enumerate() {
        for it in &p.items {
            if let Item::Line(l) = it {
                seen_on.entry(line_key(l)).or_default().insert(pi);
            }
        }
    }
    let repeated = |k: &str| one_sheet && pages.len() > 1 && seen_on.get(k).map(|s| s.len() >= 2).unwrap_or(false);

    let mut rows: Vec<Row> = Vec::new();
    let mut merges = Vec::new();
    let mut pics: Vec<Pic> = Vec::new();
    let mut emitted: HashSet<String> = HashSet::new();
    let mut footers: Vec<Line> = Vec::new();
    // primera tabla de la serie que continúa de una página a otra (tiene la cabecera)
    let mut head: Option<Table> = None;
    for (pi, p) in pages.iter().enumerate() {
        let mut prev_bottom: Option<f32> = None;
        let mut first_on_page = true;
        for it in &p.items {
            if let Item::Line(l) = it {
                let k = line_key(l);
                if repeated(&k) {
                    // pie de página: se pone una vez, al final
                    if l.y < 0.1 * p.h {
                        if !emitted.contains(&k) {
                            emitted.insert(k);
                            footers.push(l.clone());
                        }
                        continue;
                    }
                    if !emitted.insert(k) {
                        continue;
                    }
                }
            }
            // tabla que sigue de la página anterior: sin repetir su cabecera
            let mut skip = 0;
            let mut continues = false;
            if let Item::Table(t) = it {
                match &head {
                    Some(h0) if one_sheet && pi > 0 && h0.same_columns(t) => {
                        continues = true;
                        let n = (t.ys.len() - 1).min(h0.ys.len() - 1);
                        while skip < n && !t.row_text(skip).replace('|', "").trim().is_empty() && t.row_text(skip) == h0.row_text(skip) {
                            skip += 1;
                        }
                        // sin partir una celda combinada
                        for c in &t.cells {
                            if c.r0 < skip && c.r1 >= skip {
                                skip = c.r0;
                            }
                        }
                        if skip >= t.ys.len() - 1 {
                            skip = 0;
                        }
                    }
                    _ => head = Some(t.clone()),
                }
            }
            // separación entre páginas y entre bloques
            if first_on_page && pi > 0 && !rows.is_empty() && !continues {
                rows.push(Row { ht: 8.0, cells: Vec::new() });
            }
            if let Some(pb) = prev_bottom {
                let gap = pb - it.top();
                let size = match it {
                    Item::Line(l) => l.size,
                    Item::Para(ls) => ls[0].size,
                    Item::Table(_) | Item::Image(..) => 0.0,
                };
                if gap > size.max(6.0) {
                    rows.push(Row { ht: gap.min(24.0), cells: Vec::new() });
                }
            }
            first_on_page = false;
            prev_bottom = Some(it.bottom());
            match it {
                Item::Line(l) => rows.push(line_row(l, &col_of)),
                Item::Image(x0, _, png, w, h) => {
                    // se reserva su alto en filas (Excel no admite filas de más de 409 pt)
                    let col = col_of(*x0);
                    let dx = (x0 - xs[col]).clamp(0.0, (xs[col + 1] - xs[col]).max(0.0));
                    pics.push(Pic { row: rows.len(), col, dx, png: png.clone(), w: *w, h: *h });
                    let n = (h / 400.0).ceil().max(1.0);
                    for _ in 0..n as usize {
                        rows.push(Row { ht: h / n, cells: Vec::new() });
                    }
                }
                Item::Para(ls) => {
                    let c0 = col_of(ls[0].x0());
                    let c1 = col_of(ls.iter().map(|l| l.x1()).fold(f32::MIN, f32::max) - 4.0).max(c0);
                    let r = rows.len();
                    let size = ls[0].size;
                    rows.push(Row {
                        ht: (ls[0].y - ls[ls.len() - 1].y + 1.4 * size).max(6.0),
                        cells: (c0..=c1).map(|col| OutCell { col, runs: if col == c0 { cell_runs(ls) } else { Vec::new() }, fill: None, borders: [false; 4], h: 1, v: 1, wrap: true }).collect(),
                    });
                    if c1 > c0 {
                        merges.push([r, c0, r, c1]);
                    }
                }
                Item::Table(t) => {
                    let base = rows.len();
                    for r in skip..t.ys.len() - 1 {
                        rows.push(Row { ht: (t.ys[r] - t.ys[r + 1]).max(3.0), cells: Vec::new() });
                    }
                    for c in t.cells.iter().filter(|c| c.r0 >= skip) {
                        let sc0 = col_at(t.xs[c.c0]);
                        let sc1 = col_at(t.xs[c.c1 + 1]).saturating_sub(1).max(sc0);
                        let (sr0, sr1) = (base + c.r0 - skip, base + c.r1 - skip);
                        for r in sr0..=sr1 {
                            for col in sc0..=sc1 {
                                let top_left = r == sr0 && col == sc0;
                                rows[r].cells.push(OutCell {
                                    col,
                                    runs: if top_left { c.runs.clone() } else { Vec::new() },
                                    fill: c.fill,
                                    borders: [c.borders[0] && col == sc0, c.borders[1] && col == sc1, c.borders[2] && r == sr0, c.borders[3] && r == sr1],
                                    h: c.h,
                                    v: c.v,
                                    wrap: c.wrap || sr1 > sr0 || sc1 > sc0,
                                });
                            }
                        }
                        if sr1 > sr0 || sc1 > sc0 {
                            merges.push([sr0, sc0, sr1, sc1]);
                        }
                    }
                }
            }
        }
    }
    if !footers.is_empty() {
        rows.push(Row { ht: 8.0, cells: Vec::new() });
        for l in &footers {
            rows.push(line_row(l, &col_of));
        }
    }
    Sheet { name, xs, rows, pics, merges }
}

/// Fila con una línea de texto suelta: cada trozo en la columna donde empieza.
fn line_row(l: &Line, col_of: &dyn Fn(f32) -> usize) -> Row {
    let mut cells: Vec<OutCell> = Vec::new();
    for c in &l.cells {
        let col = col_of(c.x0);
        match cells.iter_mut().find(|o| o.col == col) {
            Some(o) => {
                push_text(&mut o.runs, " ", None);
                for r in &c.runs {
                    push_run(&mut o.runs, r.clone());
                }
            }
            None => cells.push(OutCell { col, runs: c.runs.clone(), fill: None, borders: [false; 4], h: 0, v: 0, wrap: false }),
        }
    }
    Row { ht: (l.size * 1.4).max(6.0), cells }
}

fn col_name(mut c: usize) -> String {
    c += 1;
    let mut s = String::new();
    while c > 0 {
        s.insert(0, (b'A' + ((c - 1) % 26) as u8) as char);
        c = (c - 1) / 26;
    }
    s
}

/// Quita los espacios del principio y del final del texto de la celda.
fn trim_runs(mut runs: Vec<Run>) -> Vec<Run> {
    if let Some(f) = runs.first_mut() {
        f.text = f.text.trim_start().to_string();
    }
    if let Some(l) = runs.last_mut() {
        l.text = l.text.trim_end().to_string();
    }
    runs.retain(|r| !r.text.is_empty());
    runs
}

/// El trozo que más letras tiene (da el estilo a la celda).
fn dominant(runs: &[Run]) -> Option<&Run> {
    runs.iter().filter(|r| r.script == 0).max_by_key(|r| r.text.chars().filter(|c| !c.is_whitespace()).count()).or(runs.first())
}

fn sheet_xml(s: &Sheet, st: &mut Styles, dec: Option<char>, zoom: u32, first: bool, landscape: bool) -> String {
    let drawing = if s.pics.is_empty() { "" } else { "<drawing r:id=\"rIdDr\"/>" };
    let mut data = String::new();
    for (ri, row) in s.rows.iter().enumerate() {
        data.push_str(&format!("<row r=\"{}\" ht=\"{:.2}\" customHeight=\"1\">", ri + 1, row.ht));
        let mut cells: Vec<&OutCell> = row.cells.iter().collect();
        cells.sort_by_key(|c| c.col);
        cells.dedup_by_key(|c| c.col);
        for c in cells {
            let r = format!("{}{}", col_name(c.col), ri + 1);
            let runs = trim_runs(c.runs.clone());
            let text: String = runs.iter().map(|r| r.text.as_str()).collect();
            let dom = dominant(&runs);
            let font = dom.map(|d| st.font(font_key(d))).unwrap_or(0);
            let num = if !text.is_empty() && runs.iter().all(|r| r.script == 0) { parse_num(&text, dec) } else { None };
            let fmt = num.as_ref().map(|(_, f)| st.fmt(f)).unwrap_or(0);
            let fill = st.fill(c.fill);
            let border = st.border(c.borders);
            let xf = st.xf(XfK { font, fill, border, fmt, h: c.h, v: c.v, wrap: c.wrap && num.is_none() });
            if text.is_empty() {
                if xf != 0 {
                    data.push_str(&format!("<c r=\"{r}\" s=\"{xf}\"/>"));
                }
                continue;
            }
            if let Some((v, _)) = num {
                data.push_str(&format!("<c r=\"{r}\" s=\"{xf}\"><v>{v}</v></c>"));
                continue;
            }
            let d = dom.unwrap();
            let rich = runs.iter().any(|x| x.bold != d.bold || x.italic != d.italic || x.script != 0 || x.color != d.color || (x.size - d.size).abs() > 0.6 || x.font != d.font);
            if rich {
                data.push_str(&format!("<c r=\"{r}\" s=\"{xf}\" t=\"inlineStr\"><is>"));
                for x in &runs {
                    let mut pr = format!("<rFont val=\"{}\"/>", xml(if x.font.is_empty() { "Calibri" } else { &x.font }));
                    if x.bold {
                        pr.push_str("<b/>");
                    }
                    if x.italic {
                        pr.push_str("<i/>");
                    }
                    let size = if x.script != 0 { d.size } else { x.size };
                    pr.push_str(&format!("<sz val=\"{}\"/><color rgb=\"FF{}\"/>", (size * 2.0).round() / 2.0, hex(x.color)));
                    match x.script {
                        1 => pr.push_str("<vertAlign val=\"superscript\"/>"),
                        -1 => pr.push_str("<vertAlign val=\"subscript\"/>"),
                        _ => {}
                    }
                    data.push_str(&format!("<r><rPr>{pr}</rPr><t xml:space=\"preserve\">{}</t></r>", xml(&x.text)));
                }
                data.push_str("</is></c>");
            } else {
                data.push_str(&format!("<c r=\"{r}\" s=\"{xf}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", xml(&text)));
            }
        }
        data.push_str("</row>");
    }
    // ancho de Excel: caracteres de la letra normal (Calibri 11, unos 7 píxeles cada uno)
    let cols: String = s
        .xs
        .windows(2)
        .enumerate()
        .map(|(i, w)| format!("<col min=\"{0}\" max=\"{0}\" width=\"{1:.2}\" customWidth=\"1\"/>", i + 1, ((w[1] - w[0]) * 4.0 / 3.0 / 7.0).max(0.3)))
        .collect();
    let merges = if s.merges.is_empty() {
        String::new()
    } else {
        let list: String = s.merges.iter().map(|m| format!("<mergeCell ref=\"{}{}:{}{}\"/>", col_name(m[1]), m[0] + 1, col_name(m[3]), m[2] + 1)).collect();
        format!("<mergeCells count=\"{}\">{list}</mergeCells>", s.merges.len())
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr><sheetViews><sheetView{} zoomScale=\"{zoom}\" zoomScaleNormal=\"{zoom}\" workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><cols>{cols}</cols><sheetData>{data}</sheetData>{merges}<pageMargins left=\"0.5\" right=\"0.5\" top=\"0.6\" bottom=\"0.6\" header=\"0.3\" footer=\"0.3\"/><pageSetup orientation=\"{}\" fitToWidth=\"1\" fitToHeight=\"0\"/>{drawing}</worksheet>",
        if first { " tabSelected=\"1\"" } else { "" },
        if landscape { "landscape" } else { "portrait" }
    )
}

/// Nombre válido para una hoja de Excel (sin \ / ? * [ ] : y como mucho 31 letras).
fn sheet_name(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':')).take(31).collect()
}

pub fn to_xlsx(pdfium: &'static Pdfium, bytes: &[u8], password: Option<&str>, opts: Options, out: &Path) -> Res<()> {
    let doc = pdfium.load_pdf_from_byte_slice(bytes, password).map_err(crate::engine::err)?;
    let mut ocr = if opts.ocr { ocr_chars(pdfium, bytes, password, &doc)? } else { HashMap::new() };
    let mut pages: Vec<PageOut> = Vec::new();
    for (pi, page) in doc.pages().iter().enumerate() {
        let mut chars = chars_of(&page);
        crate::convert::drop_hidden(&page, &mut chars);
        let scanned = match ocr.remove(&pi) {
            Some(extra) => {
                chars.extend(extra);
                true
            }
            None => false,
        };
        let g = graphics(&page);
        if std::env::var("SLIME_CONVERT_DEBUG").is_ok() {
            eprintln!("página {}: {} líneas horizontales, {} verticales, {} rellenos", pi + 1, g.h.len(), g.v.len(), g.fills.len());
        }
        let (tables, free) = tables_of(&g, chars);
        let (pw, ph) = (page.width().value, page.height().value);
        let images = images_at(&doc, &page)
            .into_iter()
            // una página escaneada que ya se leyó con OCR no se repite como imagen
            .filter(|(_, _, _, w, h)| !(scanned && w * h > 0.6 * pw * ph))
            .map(|(x, top, png, w, h)| Item::Image(x, top, png, w, h));
        // ecuaciones: cada una en una línea de texto («λ = L/W = 1/12»)
        let bars: Vec<Seg> = g.h.iter().filter(|s| !tables.iter().any(|t| s.at <= t.ys[0] + 2.0 && s.at >= t.ys[t.ys.len() - 1] - 2.0 && s.a >= t.xs[0] - 2.0 && s.b <= t.xs[t.xs.len() - 1] + 2.0)).copied().collect();
        let lines: Vec<Line> = crate::math::split(lines_of(free), &bars).into_iter().map(|p| math_line(p, &bars)).collect();
        let mut items: Vec<Item> = tables.into_iter().map(Item::Table).chain(paragraphs(lines)).chain(images).collect();
        items.sort_by(|a, b| b.top().total_cmp(&a.top()));
        pages.push(PageOut { w: page.width().value, h: page.height().value, items });
    }
    if pages.is_empty() {
        return Err("nopages".into());
    }
    // separador decimal y tamaño de letra habitual de todo el documento
    let mut texts: Vec<String> = Vec::new();
    let mut sizes: HashMap<i32, usize> = HashMap::new();
    for p in &pages {
        for it in &p.items {
            let runs: Vec<&Run> = match it {
                Item::Table(t) => t.cells.iter().flat_map(|c| c.runs.iter()).collect(),
                Item::Line(l) => l.cells.iter().flat_map(|c| c.runs.iter()).collect(),
                Item::Para(ls) => ls.iter().flat_map(|l| l.cells.iter().flat_map(|c| c.runs.iter())).collect(),
                Item::Image(..) => Vec::new(),
            };
            for r in runs {
                texts.push(r.text.clone());
                *sizes.entry((r.size * 2.0).round() as i32).or_default() += r.text.len();
            }
        }
    }
    let dec = decimal_sep(texts.iter().map(|s| s.as_str()));
    let body = sizes.into_iter().max_by_key(|(_, n)| *n).map(|(s, _)| s as f32 / 2.0).unwrap_or(11.0);
    // letra pequeña: la hoja se abre ampliada para que se lea bien
    let zoom = ((1000.0 / body.max(1.0)) as u32 / 10 * 10).clamp(100, 200);

    let sheets: Vec<Sheet> = if opts.one_sheet {
        vec![build_sheet(crate::i18n::tr("Hoja1", "Sheet1").to_string(), &pages.iter().collect::<Vec<_>>(), true)]
    } else {
        pages.iter().enumerate().map(|(i, p)| build_sheet(sheet_name(&format!("{} {}", crate::i18n::tr("Página", "Page"), i + 1)), &[p], false)).collect()
    };
    let mut st = Styles::new();
    // al imprimir, la hoja cabe a lo ancho, con la orientación de las páginas del PDF
    let landscape = |i: usize| pages.get(if opts.one_sheet { 0 } else { i }).map(|p| p.w > p.h).unwrap_or(false);
    let xmls: Vec<String> = sheets.iter().enumerate().map(|(i, s)| sheet_xml(s, &mut st, dec, zoom, i == 0, landscape(i))).collect();

    let mut ct = String::new();
    let mut wb = String::new();
    let mut rels = String::new();
    for (i, s) in sheets.iter().enumerate() {
        let n = i + 1;
        ct.push_str(&format!("<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"));
        wb.push_str(&format!("<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", xml(&s.name)));
        rels.push_str(&format!("<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"));
    }
    rels.push_str("<Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>");
    let mut parts = vec![
        (
            "[Content_Types].xml".to_string(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>{ct}</Types>").into_bytes(),
        ),
        ("_rels/.rels".to_string(), b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".to_vec()),
        (
            "xl/workbook.xml".to_string(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{wb}</sheets></workbook>").into_bytes(),
        ),
        ("xl/_rels/workbook.xml.rels".to_string(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>").into_bytes()),
        ("xl/styles.xml".to_string(), st.xml().into_bytes()),
    ];
    for (i, s) in xmls.into_iter().enumerate() {
        parts.push((format!("xl/worksheets/sheet{}.xml", i + 1), s.into_bytes()));
    }
    // imágenes: un dibujo por hoja, con cada imagen anclada a su celda
    let mut img_n = 0;
    let mut drawing_ct = String::new();
    for (i, s) in sheets.iter().enumerate() {
        if s.pics.is_empty() {
            continue;
        }
        let n = i + 1;
        let mut anchors = String::new();
        let mut drels = String::new();
        for (k, pic) in s.pics.iter().enumerate() {
            img_n += 1;
            let (cx, cy, off) = ((pic.w * EMU) as i64, (pic.h * EMU) as i64, (pic.dx * EMU) as i64);
            anchors.push_str(&format!(
                "<xdr:oneCellAnchor><xdr:from><xdr:col>{}</xdr:col><xdr:colOff>{off}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:ext cx=\"{cx}\" cy=\"{cy}\"/><xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"{}\" name=\"Imagen {}\"/><xdr:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=\"rIdImg{k}\"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic><xdr:clientData/></xdr:oneCellAnchor>",
                pic.col,
                pic.row,
                k + 2,
                k + 1
            ));
            drels.push_str(&format!("<Relationship Id=\"rIdImg{k}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/image{img_n}.png\"/>"));
            parts.push((format!("xl/media/image{img_n}.png"), pic.png.clone()));
        }
        parts.push((
            format!("xl/drawings/drawing{n}.xml"),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{anchors}</xdr:wsDr>").into_bytes(),
        ));
        parts.push((format!("xl/drawings/_rels/drawing{n}.xml.rels"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{drels}</Relationships>").into_bytes()));
        parts.push((
            format!("xl/worksheets/_rels/sheet{n}.xml.rels"),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdDr\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing\" Target=\"../drawings/drawing{n}.xml\"/></Relationships>").into_bytes(),
        ));
        drawing_ct.push_str(&format!("<Override PartName=\"/xl/drawings/drawing{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawing+xml\"/>"));
    }
    if !drawing_ct.is_empty() {
        let ct = String::from_utf8(parts[0].1.clone()).unwrap_or_default();
        parts[0].1 = ct.replace("</Types>", &format!("<Default Extension=\"png\" ContentType=\"image/png\"/>{drawing_ct}</Types>")).into_bytes();
    }
    write_zip(out, parts)
}

#[cfg(test)]
mod tests {
    use super::{decimal_sep, parse_num};

    fn v(t: &str, d: Option<char>) -> Option<String> {
        parse_num(t, d).map(|x| x.0)
    }

    #[test]
    fn numeros_con_separador() {
        assert_eq!(v("43,766", Some('.')).as_deref(), Some("43766"));
        assert_eq!(v("43,766", Some(',')).as_deref(), Some("43.766"));
        assert_eq!(v("43,766", None), None);
        assert_eq!(v("0.486", None).as_deref(), Some("0.486"));
        assert_eq!(v("1,234.5", None).as_deref(), Some("1234.5"));
        assert_eq!(v("1.234,5", None).as_deref(), Some("1234.5"));
        assert_eq!(v("1,100", Some('.')).as_deref(), Some("1100"));
        assert_eq!(v("12,34", Some('.')), None);
        assert_eq!(v("007", Some('.')), None);
        assert_eq!(v("-", Some('.')), None);
        assert_eq!(v("3.4", Some('.')).as_deref(), Some("3.4"));
        assert_eq!(v("12 %", Some('.')).as_deref(), Some("0.12"));
        assert_eq!(parse_num("0.70", Some('.')).unwrap().1, "0.00");
        assert_eq!(parse_num("1,100", Some('.')).unwrap().1, "#,##0");
        assert_eq!(decimal_sep(["0.486", "41.6", "43,766"].into_iter()), Some('.'));
        assert_eq!(decimal_sep(["0,5", "12,25"].into_iter()), Some(','));
    }
}
