//! Formas y dibujos sobre la página: rectángulos, elipses, líneas, flechas, polígonos, nubes,
//! trazos a mano, cuadros de texto, llamadas, sellos y medidas.
//!
//! Son anotaciones PDF estándar (`/Square`, `/Circle`, `/Line`, `/PolyLine`, `/Polygon`,
//! `/Ink`, `/FreeText`, `/Stamp`) con su dibujo ya hecho (`/AP`), así que se ven igual en
//! cualquier lector. Lo que el estándar no guarda (el giro, las esquinas de una forma girada,
//! qué figura es un polígono) va en claves propias: `/SlimeKind`, `/SlimePts` y `/SlimeRot`.
//!
//! La geometría se maneja en coordenadas de pantalla de la página (puntos, origen arriba a la
//! izquierda, página ya girada) y solo se pasa a coordenadas PDF al leer y al escribir.

use crate::engine::{PageInfo, Res};
use crate::notes::{annot_id, annots, dict, name, num, pdf_date, resolve, set_annots, show_date, string, text_of};
use crate::pdfedit::{winansi_byte, Editor, StdWidths};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::fmt::Write as _;

pub type P = [f32; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Rect,
    Oval,
    Line,
    Arrow,
    PolyLine,
    Polygon,
    Cloud,
    Check,
    Cross,
    Triangle,
    Plus,
    BentArrow,
    Bubble,
    Ink,
    TextBox,
    Callout,
    Stamp,
    /// Línea con su longitud escrita.
    Measure,
}

const KINDS: [(Kind, &str); 18] = [
    (Kind::Rect, "Rect"),
    (Kind::Oval, "Oval"),
    (Kind::Line, "Line"),
    (Kind::Arrow, "Arrow"),
    (Kind::PolyLine, "PolyLine"),
    (Kind::Polygon, "Polygon"),
    (Kind::Cloud, "Cloud"),
    (Kind::Check, "Check"),
    (Kind::Cross, "Cross"),
    (Kind::Triangle, "Triangle"),
    (Kind::Plus, "Plus"),
    (Kind::BentArrow, "BentArrow"),
    (Kind::Bubble, "Bubble"),
    (Kind::Ink, "Ink"),
    (Kind::TextBox, "TextBox"),
    (Kind::Callout, "Callout"),
    (Kind::Stamp, "Stamp"),
    (Kind::Measure, "Measure"),
];

impl Kind {
    fn tag(self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self).map(|k| k.1).unwrap_or("Rect")
    }

    pub fn from_tag(s: &[u8]) -> Option<Kind> {
        KINDS.iter().find(|k| k.1.as_bytes() == s).map(|k| k.0)
    }

    pub fn label(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Kind::Rect => tr("Rectángulo", "Rectangle"),
            Kind::Oval => tr("Elipse", "Ellipse"),
            Kind::Line => tr("Línea", "Line"),
            Kind::Arrow => tr("Flecha", "Arrow"),
            Kind::PolyLine => tr("Líneas conectadas", "Connected lines"),
            Kind::Polygon => tr("Polígono", "Polygon"),
            Kind::Cloud => tr("Nube", "Cloud"),
            Kind::Check => tr("Marca de verificación", "Check mark"),
            Kind::Cross => tr("Aspa", "Cross mark"),
            Kind::Triangle => tr("Triángulo", "Triangle"),
            Kind::Plus => tr("Cruz", "Plus"),
            Kind::BentArrow => tr("Flecha doblada", "Bent arrow"),
            Kind::Bubble => tr("Bocadillo", "Speech bubble"),
            Kind::Ink => tr("Dibujo a mano", "Freehand drawing"),
            Kind::TextBox => tr("Cuadro de texto", "Text box"),
            Kind::Callout => tr("Llamada", "Callout"),
            Kind::Stamp => tr("Sello", "Stamp"),
            Kind::Measure => tr("Medida", "Measurement"),
        }
    }

    /// Se dibuja marcando vértices uno a uno.
    pub fn by_points(self) -> bool {
        matches!(self, Kind::PolyLine | Kind::Polygon | Kind::Cloud)
    }

    /// Dos puntos: comienzo y final.
    pub fn is_line(self) -> bool {
        matches!(self, Kind::Line | Kind::Arrow | Kind::Measure)
    }

    /// Tiene un interior que se puede rellenar.
    pub fn has_fill(self) -> bool {
        !matches!(self, Kind::Ink | Kind::Stamp | Kind::PolyLine | Kind::Measure)
    }

    pub fn has_text(self) -> bool {
        matches!(self, Kind::TextBox | Kind::Callout)
    }

    /// Se edita por sus vértices en lugar de con un marco.
    pub fn by_vertex(self) -> bool {
        self.is_line() || self.by_points()
    }
}

/// Puntas de línea, en el orden en que se ofrecen (nombres del estándar PDF).
pub const ENDS: [&str; 10] = ["None", "OpenArrow", "ClosedArrow", "Circle", "Square", "Diamond", "Butt", "ROpenArrow", "RClosedArrow", "Slash"];

/// Trazos discontinuos: longitudes en múltiplos del grosor.
pub const DASHES: [&[f32]; 6] = [&[], &[1.0, 1.5], &[2.5, 2.0], &[4.5, 2.5], &[4.5, 2.0, 1.0, 2.0], &[7.0, 2.5, 1.0, 2.5, 1.0, 2.5]];

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    /// Color del trazo (`None` = sin borde).
    pub stroke: Option<[u8; 3]>,
    pub fill: Option<[u8; 3]>,
    pub width: f32,
    pub opacity: f32,
    pub dash: usize,
    pub start: usize,
    pub end: usize,
    pub text_color: [u8; 3],
    pub text_size: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style { stroke: Some([225, 45, 45]), fill: None, width: 1.5, opacity: 1.0, dash: 0, start: 0, end: 0, text_color: [20, 20, 20], text_size: 12.0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub kind: Kind,
    /// Puntos en coordenadas de pantalla de la página. En las formas con caja, las cuatro
    /// esquinas (arriba-izq, arriba-der, abajo-der, abajo-izq); en la llamada, además la punta.
    pub strokes: Vec<Vec<P>>,
    /// Giro del marco en pantalla (radianes, sentido horario).
    pub rot: f32,
    pub style: Style,
    pub text: String,
    /// La hizo otro programa: su dibujo se respeta y solo se cambia la caja.
    pub external: bool,
}

/// Una forma del documento.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Posición en `/Annots`.
    pub index: usize,
    pub shape: Shape,
    pub author: String,
    pub date: String,
}

// ---------------------------------------------------------------- geometría

fn rot(p: P, a: f32) -> P {
    let (s, c) = a.sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

fn dist(a: P, b: P) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn seg_dist(p: P, a: P, b: P) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 < 1e-9 { 0.0 } else { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) };
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

/// Marco de una forma: caja [izq, arriba, der, abajo] en sus ejes propios, girados `rot`
/// alrededor del origen de la página.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub b: [f32; 4],
    pub rot: f32,
}

impl Frame {
    /// Punto del marco: `u` y `v` van de 0 a 1.
    pub fn at(&self, u: f32, v: f32) -> P {
        rot([self.b[0] + (self.b[2] - self.b[0]) * u, self.b[1] + (self.b[3] - self.b[1]) * v], self.rot)
    }

    pub fn corners(&self) -> [P; 4] {
        [self.at(0.0, 0.0), self.at(1.0, 0.0), self.at(1.0, 1.0), self.at(0.0, 1.0)]
    }

    pub fn center(&self) -> P {
        self.at(0.5, 0.5)
    }

    /// Tiradores: esquinas (0 arriba-izq, 1 arriba-der, 2 abajo-izq, 3 abajo-der) y lados
    /// (4 arriba, 5 abajo, 6 izquierda, 7 derecha).
    pub fn handles(&self) -> [P; 8] {
        [self.at(0.0, 0.0), self.at(1.0, 0.0), self.at(0.0, 1.0), self.at(1.0, 1.0), self.at(0.5, 0.0), self.at(0.5, 1.0), self.at(0.0, 0.5), self.at(1.0, 0.5)]
    }

    /// Asa de giro, a `d` puntos por encima del borde superior.
    pub fn turn_handle(&self, d: f32) -> P {
        rot([(self.b[0] + self.b[2]) / 2.0, self.b[1] - d], self.rot)
    }

    pub fn contains(&self, p: P, margin: f32) -> bool {
        let q = rot(p, -self.rot);
        q[0] >= self.b[0] - margin && q[0] <= self.b[2] + margin && q[1] >= self.b[1] - margin && q[1] <= self.b[3] + margin
    }
}

/// Qué parte de una forma se está arrastrando.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grab {
    Move,
    Handle(u8),
    Vertex(u16),
    Turn,
}

/// Figuras predefinidas: vértices en una caja de 1 × 1.
fn template(kind: Kind) -> Option<&'static [P]> {
    Some(match kind {
        Kind::Rect | Kind::Oval | Kind::TextBox | Kind::Stamp => &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        Kind::Triangle => &[[0.5, 0.0], [1.0, 1.0], [0.0, 1.0]],
        Kind::Check => &[[0.0, 0.55], [0.14, 0.38], [0.37, 0.62], [0.86, 0.06], [1.0, 0.2], [0.38, 0.94]],
        Kind::Cross => &[[0.18, 0.0], [0.5, 0.32], [0.82, 0.0], [1.0, 0.18], [0.68, 0.5], [1.0, 0.82], [0.82, 1.0], [0.5, 0.68], [0.18, 1.0], [0.0, 0.82], [0.32, 0.5], [0.0, 0.18]],
        Kind::Plus => &[[0.34, 0.0], [0.66, 0.0], [0.66, 0.34], [1.0, 0.34], [1.0, 0.66], [0.66, 0.66], [0.66, 1.0], [0.34, 1.0], [0.34, 0.66], [0.0, 0.66], [0.0, 0.34], [0.34, 0.34]],
        Kind::BentArrow => &[[0.0, 0.72], [0.62, 0.72], [0.62, 0.32], [0.48, 0.32], [0.74, 0.0], [1.0, 0.32], [0.86, 0.32], [0.86, 1.0], [0.0, 1.0]],
        Kind::Bubble => &[[0.0, 0.0], [1.0, 0.0], [1.0, 0.74], [0.42, 0.74], [0.16, 1.0], [0.2, 0.74], [0.0, 0.74]],
        _ => return None,
    })
}

/// Forma nueva a partir de los dos puntos de un arrastre. `square` (Mayús) la hace regular o,
/// en las líneas, la ajusta a ángulos de 45°.
pub fn from_drag(kind: Kind, a: P, mut b: P, square: bool, style: &Style) -> Shape {
    let mut style = style.clone();
    let strokes = if kind.is_line() {
        if square {
            let l = dist(a, b);
            let q = std::f32::consts::FRAC_PI_4;
            let ang = ((b[1] - a[1]).atan2(b[0] - a[0]) / q).round() * q;
            b = [a[0] + l * ang.cos(), a[1] + l * ang.sin()];
        }
        match kind {
            Kind::Arrow if style.start == 0 && style.end == 0 => style.end = 1,
            Kind::Measure => {
                style.start = 6;
                style.end = 6;
            }
            _ => {}
        }
        vec![vec![a, b]]
    } else {
        if square {
            let l = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
            b = [a[0] + l * (b[0] - a[0]).signum(), a[1] + l * (b[1] - a[1]).signum()];
        }
        let r = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
        let quad: &[P] = &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        vec![template(kind).unwrap_or(quad).iter().map(|t| [r[0] + t[0] * (r[2] - r[0]), r[1] + t[1] * (r[3] - r[1])]).collect()]
    };
    if !matches!(kind, Kind::Line | Kind::Arrow | Kind::PolyLine | Kind::Measure) {
        style.start = 0;
        style.end = 0;
    }
    Shape { kind, strokes, rot: 0.0, style, text: String::new(), external: false }
}

/// Llamada: caja donde se soltó y punta donde se empezó a arrastrar.
pub fn callout(tip: P, at: P, style: &Style) -> Shape {
    let (w, h) = (150.0, 44.0);
    let x = if at[0] >= tip[0] { at[0] } else { at[0] - w };
    let mut s = from_drag(Kind::TextBox, [x, at[1] - h / 2.0], [x + w, at[1] + h / 2.0], false, style);
    s.kind = Kind::Callout;
    s.strokes.push(vec![tip]);
    s
}

#[derive(Clone, Copy, Debug)]
pub enum Seg {
    M(P),
    L(P),
    C(P, P, P),
    Z,
}

pub struct Path {
    pub segs: Vec<Seg>,
    /// Se rellena con el color de relleno de la forma.
    pub fill: bool,
    /// Se dibuja con línea continua aunque el trazo sea discontinuo (puntas).
    pub solid: bool,
}

fn poly(pts: &[P], closed: bool) -> Vec<Seg> {
    let mut v: Vec<Seg> = pts.iter().enumerate().map(|(i, p)| if i == 0 { Seg::M(*p) } else { Seg::L(*p) }).collect();
    if closed {
        v.push(Seg::Z);
    }
    v
}

fn oval(c: &[P]) -> Vec<Seg> {
    // cuatro curvas inscritas en el paralelogramo de las esquinas
    let k = 0.5523;
    let mid = |a: P, b: P| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let m = [mid(c[0], c[1]), mid(c[1], c[2]), mid(c[2], c[3]), mid(c[3], c[0])];
    let to = |a: P, b: P| [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
    vec![
        Seg::M(m[0]),
        Seg::C(to(m[0], c[1]), to(m[1], c[1]), m[1]),
        Seg::C(to(m[1], c[2]), to(m[2], c[2]), m[2]),
        Seg::C(to(m[2], c[3]), to(m[3], c[3]), m[3]),
        Seg::C(to(m[3], c[0]), to(m[0], c[0]), m[0]),
        Seg::Z,
    ]
}

fn cloud(pts: &[P], width: f32) -> Vec<Seg> {
    if pts.len() < 3 {
        return poly(pts, false);
    }
    let area: f32 = (0..pts.len()).map(|i| { let (a, b) = (pts[i], pts[(i + 1) % pts.len()]); a[0] * b[1] - b[0] * a[1] }).sum();
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    let bump = 11.0 + 2.0 * width;
    let mut v = vec![Seg::M(pts[0])];
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let l = dist(a, b);
        if l < 0.5 {
            continue;
        }
        let n = (l / bump).round().max(1.0);
        let d = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
        let out = [d[1] * sign, -d[0] * sign];
        let c = l / n;
        for k in 0..n as usize {
            let s = [a[0] + d[0] * c * k as f32, a[1] + d[1] * c * k as f32];
            let e = [a[0] + d[0] * c * (k + 1) as f32, a[1] + d[1] * c * (k + 1) as f32];
            let h = c * 0.62;
            v.push(Seg::C([s[0] + out[0] * h - d[0] * c * 0.08, s[1] + out[1] * h - d[1] * c * 0.08], [e[0] + out[0] * h + d[0] * c * 0.08, e[1] + out[1] * h + d[1] * c * 0.08], e));
        }
    }
    v.push(Seg::Z);
    v
}

/// Trazo a mano suavizado: una curva que pasa por todos los puntos.
fn smooth(p: &[P]) -> Vec<Seg> {
    match p.len() {
        0 => Vec::new(),
        // un toque sin arrastrar: un punto
        1 => vec![Seg::M(p[0]), Seg::L([p[0][0] + 0.01, p[0][1]])],
        2 => poly(p, false),
        n => {
            let mut v = vec![Seg::M(p[0])];
            for i in 0..n - 1 {
                let (a, b) = (p[i], p[i + 1]);
                let (z, c) = (p[i.saturating_sub(1)], p[(i + 2).min(n - 1)]);
                v.push(Seg::C([a[0] + (b[0] - z[0]) / 6.0, a[1] + (b[1] - z[1]) / 6.0], [b[0] - (c[0] - a[0]) / 6.0, b[1] - (c[1] - a[1]) / 6.0], b));
            }
            v
        }
    }
}

/// Punta de línea en `p`, mirando hacia `d` (vector unitario que sale de la línea). Devuelve el
/// dibujo, si es cerrado y cuánto hay que acortar la línea.
fn line_end(style: usize, p: P, d: P, width: f32) -> Option<(Vec<Seg>, bool, f32)> {
    let s = 6.0 + 3.0 * width;
    let n = [-d[1], d[0]];
    let at = |along: f32, side: f32| [p[0] + d[0] * along + n[0] * side, p[1] + d[1] * along + n[1] * side];
    let (h, r) = (s * 0.42, s * 0.36);
    Some(match ENDS.get(style).copied().unwrap_or("None") {
        "OpenArrow" => (poly(&[at(-s, h), p, at(-s, -h)], false), false, width * 0.6),
        "ClosedArrow" => (poly(&[at(-s, h), p, at(-s, -h)], true), true, s),
        "Circle" => (oval(&[at(-r, -r), at(r, -r), at(r, r), at(-r, r)]), true, r),
        "Square" => (poly(&[at(-r, -r), at(r, -r), at(r, r), at(-r, r)], true), true, r),
        "Diamond" => (poly(&[at(-r * 1.3, 0.0), at(0.0, -r * 1.3), at(r * 1.3, 0.0), at(0.0, r * 1.3)], true), true, r * 1.3),
        "Butt" => (poly(&[at(0.0, h), at(0.0, -h)], false), false, 0.0),
        "ROpenArrow" => (poly(&[at(s, h), p, at(s, -h)], false), false, 0.0),
        "RClosedArrow" => (poly(&[at(s, h), p, at(s, -h)], true), true, 0.0),
        "Slash" => (poly(&[at(h * 0.6, h), at(-h * 0.6, -h)], false), false, 0.0),
        _ => return None,
    })
}

impl Shape {
    /// Puntos que definen el marco (sin la punta de la llamada).
    fn framed(&self) -> impl Iterator<Item = &P> {
        let n = if self.kind == Kind::Callout { 1 } else { self.strokes.len() };
        self.strokes.iter().take(n).flatten()
    }

    pub fn frame(&self) -> Frame {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for p in self.framed() {
            let q = rot(*p, -self.rot);
            b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[0]), b[3].max(q[1])];
        }
        if b[0] > b[2] {
            b = [0.0; 4];
        }
        Frame { b, rot: self.rot }
    }

    /// Vértices que se pueden arrastrar uno a uno.
    pub fn vertices(&self) -> Vec<P> {
        match self.kind {
            k if k.by_vertex() => self.strokes.first().cloned().unwrap_or_default(),
            Kind::Callout => self.strokes.get(1).cloned().unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Contornos de la forma, en las mismas coordenadas que sus puntos.
    pub fn paths(&self) -> Vec<Path> {
        let w = if self.style.stroke.is_some() { self.style.width } else { 0.0 };
        let mut out = Vec::new();
        let first: &[P] = self.strokes.first().map(|v| v.as_slice()).unwrap_or(&[]);
        match self.kind {
            Kind::Oval if first.len() == 4 => out.push(Path { segs: oval(first), fill: true, solid: false }),
            Kind::Cloud => out.push(Path { segs: cloud(first, w), fill: true, solid: false }),
            Kind::Ink => out.extend(self.strokes.iter().map(|s| Path { segs: smooth(s), fill: false, solid: false })),
            Kind::Stamp => {}
            Kind::Line | Kind::Arrow | Kind::Measure | Kind::PolyLine if first.len() >= 2 => {
                let mut pts = first.to_vec();
                let n = pts.len();
                let unit = |a: P, b: P| { let l = dist(a, b).max(1e-4); [(b[0] - a[0]) / l, (b[1] - a[1]) / l] };
                let mut ends = Vec::new();
                for (i, j, st) in [(0, 1, self.style.start), (n - 1, n - 2, self.style.end)] {
                    let d = unit(first[j], first[i]);
                    if let Some((segs, closed, cut)) = line_end(st, first[i], d, w) {
                        let cut = cut.min(dist(first[i], first[j]) * 0.9);
                        pts[i] = [first[i][0] - d[0] * cut, first[i][1] - d[1] * cut];
                        ends.push(Path { segs, fill: closed, solid: true });
                    }
                }
                out.push(Path { segs: poly(&pts, false), fill: false, solid: false });
                out.extend(ends);
            }
            Kind::Callout => {
                if let (Some(tip), 4) = (self.strokes.get(1).and_then(|v| v.first()), first.len()) {
                    // la línea sale del centro del lado más cercano a la punta
                    let f = self.frame();
                    let sides = [f.at(0.5, 0.0), f.at(1.0, 0.5), f.at(0.5, 1.0), f.at(0.0, 0.5)];
                    let from = sides.into_iter().min_by(|a, b| dist(*a, *tip).total_cmp(&dist(*b, *tip))).unwrap_or(*tip);
                    let l = dist(from, *tip).max(1e-4);
                    let d = [(tip[0] - from[0]) / l, (tip[1] - from[1]) / l];
                    out.push(Path { segs: poly(&[from, *tip], false), fill: false, solid: false });
                    if let Some((segs, _, _)) = line_end(1, *tip, d, w) {
                        out.push(Path { segs, fill: false, solid: true });
                    }
                }
                out.push(Path { segs: poly(first, true), fill: true, solid: false });
            }
            _ => out.push(Path { segs: poly(first, true), fill: true, solid: false }),
        }
        out
    }

    /// ¿Toca el punto la forma? `tol` es el margen en puntos de página.
    pub fn hit(&self, p: P, tol: f32) -> bool {
        if matches!(self.kind, Kind::Stamp | Kind::TextBox | Kind::Callout) && self.frame().contains(p, tol) {
            return true;
        }
        let tol = tol + self.style.width / 2.0;
        for path in self.paths() {
            let lines = flatten(&path.segs);
            for l in &lines {
                if l.windows(2).any(|s| seg_dist(p, s[0], s[1]) <= tol) {
                    return true;
                }
                if path.fill && self.style.fill.is_some() && inside(l, p) {
                    return true;
                }
            }
        }
        false
    }

    pub fn translate(&mut self, d: P) {
        for p in self.strokes.iter_mut().flatten() {
            *p = [p[0] + d[0], p[1] + d[1]];
        }
    }

    /// Forma que resulta de arrastrar `grab` de `from` a `to`. Con `shift` se conserva la
    /// proporción (o se ajusta el ángulo a múltiplos de 15°).
    pub fn dragged(&self, grab: Grab, from: P, to: P, shift: bool) -> Shape {
        let mut s = self.clone();
        let d = [to[0] - from[0], to[1] - from[1]];
        match grab {
            Grab::Move => s.translate(d),
            Grab::Vertex(i) => {
                let row = if self.kind == Kind::Callout { 1 } else { 0 };
                if let Some(p) = s.strokes.get_mut(row).and_then(|v| v.get_mut(i as usize)) {
                    *p = [p[0] + d[0], p[1] + d[1]];
                }
                if shift && self.kind.is_line() && s.strokes[0].len() == 2 {
                    let (a, b) = (s.strokes[0][1 - (i as usize).min(1)], s.strokes[0][(i as usize).min(1)]);
                    let fixed = from_drag(self.kind, a, b, true, &self.style);
                    s.strokes[0][(i as usize).min(1)] = fixed.strokes[0][1];
                }
            }
            Grab::Turn => {
                let c = self.frame().center();
                let ang = |p: P| (p[1] - c[1]).atan2(p[0] - c[0]);
                let mut a = ang(to) - ang(from);
                let step = if shift { 15f32 } else { 90.0 }.to_radians();
                let near = ((self.rot + a) / step).round() * step;
                // siempre se detiene en horizontal y vertical al pasar cerca
                if shift || (self.rot + a - near).abs() < 4f32.to_radians() {
                    a = near - self.rot;
                }
                let turn = |p: &P| { let q = rot([p[0] - c[0], p[1] - c[1]], a); [q[0] + c[0], q[1] + c[1]] };
                let rows = if self.kind == Kind::Callout { 1 } else { s.strokes.len() };
                for p in s.strokes.iter_mut().take(rows).flatten() {
                    *p = turn(p);
                }
                s.rot = (self.rot + a).rem_euclid(std::f32::consts::TAU);
            }
            Grab::Handle(h) => {
                let f = self.frame();
                let l = rot(d, -self.rot);
                let min = 4.0;
                let (left, right, top, bottom) = match h {
                    0 => (true, false, true, false),
                    1 => (false, true, true, false),
                    2 => (true, false, false, true),
                    3 => (false, true, false, true),
                    4 => (false, false, true, false),
                    5 => (false, false, false, true),
                    6 => (true, false, false, false),
                    _ => (false, true, false, false),
                };
                let mut b = f.b;
                if left { b[0] = (b[0] + l[0]).min(b[2] - min); }
                if right { b[2] = (b[2] + l[0]).max(b[0] + min); }
                if top { b[1] = (b[1] + l[1]).min(b[3] - min); }
                if bottom { b[3] = (b[3] + l[1]).max(b[1] + min); }
                let (w, hh) = ((f.b[2] - f.b[0]).max(0.01), (f.b[3] - f.b[1]).max(0.01));
                // los sellos no se deforman por las esquinas
                if h < 4 && (shift || self.kind == Kind::Stamp) {
                    let k = ((b[2] - b[0]) / w).max((b[3] - b[1]) / hh);
                    if left { b[0] = b[2] - w * k } else { b[2] = b[0] + w * k }
                    if top { b[1] = b[3] - hh * k } else { b[3] = b[1] + hh * k }
                }
                let rows = if self.kind == Kind::Callout { 1 } else { s.strokes.len() };
                for p in s.strokes.iter_mut().take(rows).flatten() {
                    let q = rot(*p, -self.rot);
                    let u = [(q[0] - f.b[0]) / w, (q[1] - f.b[1]) / hh];
                    *p = rot([b[0] + u[0] * (b[2] - b[0]), b[1] + u[1] * (b[3] - b[1])], self.rot);
                }
            }
        }
        s
    }

    /// Longitud de la medida, ya escrita («4,25 cm»).
    pub fn measure_label(&self) -> String {
        let l = self.strokes.first().filter(|v| v.len() == 2).map(|v| dist(v[0], v[1])).unwrap_or(0.0);
        format!("{:.2} cm", l * 2.54 / 72.0)
    }
}

/// Líneas rectas equivalentes a un contorno (para dibujarlo en pantalla y para los clics).
pub fn flatten(segs: &[Seg]) -> Vec<Vec<P>> {
    let mut out: Vec<Vec<P>> = Vec::new();
    for s in segs {
        match *s {
            Seg::M(p) => out.push(vec![p]),
            Seg::L(p) => {
                if let Some(v) = out.last_mut() {
                    v.push(p);
                }
            }
            Seg::C(a, b, c) => {
                if let Some(v) = out.last_mut() {
                    let o = *v.last().unwrap_or(&a);
                    let n = ((dist(o, a) + dist(a, b) + dist(b, c)) / 3.0).clamp(4.0, 24.0) as usize;
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let u = 1.0 - t;
                        let f = |k: usize| u * u * u * o[k] + 3.0 * u * u * t * a[k] + 3.0 * u * t * t * b[k] + t * t * t * c[k];
                        v.push([f(0), f(1)]);
                    }
                }
            }
            Seg::Z => {
                if let Some(v) = out.last_mut() {
                    if let Some(f) = v.first().copied() {
                        v.push(f);
                    }
                }
            }
        }
    }
    out
}

fn inside(l: &[P], p: P) -> bool {
    let mut c = false;
    for s in l.windows(2) {
        let (a, b) = (s[0], s[1]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
    }
    c
}

/// Quita los puntos que casi no cambian el trazo (Ramer-Douglas-Peucker).
pub fn simplify(p: &[P], eps: f32) -> Vec<P> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut todo = vec![(0, p.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let far = (a + 1..b).map(|i| (i, seg_dist(p[i], p[a], p[b]))).max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, d)) = far {
            if d > eps {
                keep[i] = true;
                todo.push((a, i));
                todo.push((i, b));
            }
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Borra de un dibujo a mano lo que queda a menos de `r` del recorrido del borrador. Devuelve
/// `None` si no lo toca.
pub fn rub_out(strokes: &[Vec<P>], path: &[P], r: f32) -> Option<Vec<Vec<P>>> {
    let near = |p: P| path.iter().any(|q| dist(*q, p) <= r) || path.windows(2).any(|s| seg_dist(p, s[0], s[1]) <= r);
    let mut out = Vec::new();
    let mut touched = false;
    for s in strokes {
        // se añaden puntos intermedios para poder cortar entre dos lejanos
        let mut dense: Vec<P> = Vec::new();
        for l in flatten(&smooth(s)) {
            for w in l.windows(2) {
                let n = (dist(w[0], w[1]) / 1.5).ceil().max(1.0) as usize;
                for k in 0..n {
                    let t = k as f32 / n as f32;
                    dense.push([w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t]);
                }
            }
            dense.extend(l.last().copied());
        }
        if !dense.iter().any(|p| near(*p)) {
            out.push(s.clone());
            continue;
        }
        touched = true;
        for part in dense.split(|p| near(*p)) {
            if part.len() >= 3 {
                out.push(simplify(part, 0.2));
            }
        }
    }
    touched.then_some(out)
}

// ---------------------------------------------------------------- lectura

fn floats(doc: &Document, d: &Dictionary, key: &[u8]) -> Vec<f32> {
    match d.get(key).map(|o| resolve(doc, o)) {
        Ok(Object::Array(a)) => a.iter().filter_map(|o| num(resolve(doc, o))).collect(),
        _ => Vec::new(),
    }
}

fn nested(doc: &Document, d: &Dictionary, key: &[u8]) -> Vec<Vec<f32>> {
    match d.get(key).map(|o| resolve(doc, o)) {
        Ok(Object::Array(a)) => a
            .iter()
            .filter_map(|o| match resolve(doc, o) {
                Object::Array(v) => Some(v.iter().filter_map(num).collect()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Color de una lista de 1, 3 o 4 componentes (gris, RGB o CMYK).
fn color_of(v: &[f32]) -> Option<[u8; 3]> {
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    match v.len() {
        1 => Some([c(v[0]); 3]),
        3 => Some([c(v[0]), c(v[1]), c(v[2])]),
        4 => Some([c((1.0 - v[0]) * (1.0 - v[3])), c((1.0 - v[1]) * (1.0 - v[3])), c((1.0 - v[2]) * (1.0 - v[3]))]),
        _ => None,
    }
}

/// Formas de una página, en coordenadas de pantalla.
pub fn list(ed: &Editor, page: usize, info: &PageInfo) -> Vec<Item> {
    let doc = ed.lo_ref();
    let Ok(pid) = ed.page_ref(page) else { return Vec::new() };
    let disp = |x: f32, y: f32| { let p = info.to_disp(x, y); [p.0, p.1] };
    let pairs = |v: &[f32]| -> Vec<P> { v.chunks_exact(2).map(|c| disp(c[0], c[1])).collect() };
    let mut out = Vec::new();
    for (index, o) in annots(doc, pid).iter().enumerate() {
        let Some(d) = dict(doc, o) else { continue };
        // ocultas (2) o que no se ven en pantalla (32)
        if d.get(b"F").ok().and_then(num).map(|f| f as i64 & 0x22 != 0).unwrap_or(false) {
            continue;
        }
        let base = match name(d, b"Subtype") {
            b"Square" => Kind::Rect,
            b"Circle" => Kind::Oval,
            b"Line" => Kind::Line,
            b"PolyLine" => Kind::PolyLine,
            b"Polygon" => Kind::Polygon,
            b"Ink" => Kind::Ink,
            b"FreeText" => Kind::TextBox,
            b"Stamp" => Kind::Stamp,
            _ => continue,
        };
        let own = Kind::from_tag(name(d, b"SlimeKind"));
        let r = floats(doc, d, b"Rect");
        if r.len() != 4 {
            continue;
        }
        let q = info.rect_to_disp(&pdfium_render::prelude::PdfRect::new_from_values(r[1].min(r[3]), r[0].min(r[2]), r[1].max(r[3]), r[0].max(r[2])));
        let mut kind = own.unwrap_or(base);
        let bs = d.get(b"BS").ok().and_then(|o| dict(doc, o));
        let border = floats(doc, d, b"Border");
        let width = bs.and_then(|b| b.get(b"W").ok()).and_then(num).or_else(|| border.get(2).copied()).unwrap_or(1.0);
        let box_pts = |m: f32| vec![[q[0] + m, q[1] + m], [q[2] - m, q[1] + m], [q[2] - m, q[3] - m], [q[0] + m, q[3] - m]];
        let saved: Vec<Vec<P>> = if own.is_some() { nested(doc, d, b"SlimePts").iter().map(|v| pairs(v)).collect() } else { Vec::new() };
        let mut ends = (0, 0);
        if let Ok(Object::Array(a)) = d.get(b"LE").map(|o| resolve(doc, o)) {
            let ix = |i: usize| a.get(i).and_then(|o| o.as_name().ok()).and_then(|n| ENDS.iter().position(|e| e.as_bytes() == n)).unwrap_or(0);
            ends = (ix(0), ix(1));
        }
        let strokes = if !saved.is_empty() && saved.iter().all(|s| !s.is_empty()) {
            saved
        } else {
            match base {
                Kind::Line => {
                    let l = pairs(&floats(doc, d, b"L"));
                    if own.is_none() && ends != (0, 0) {
                        kind = Kind::Arrow;
                    }
                    vec![l]
                }
                Kind::PolyLine | Kind::Polygon => {
                    if d.get(b"BE").ok().and_then(|o| dict(doc, o)).map(|b| name(b, b"S") == b"C").unwrap_or(false) {
                        kind = Kind::Cloud;
                    }
                    vec![pairs(&floats(doc, d, b"Vertices"))]
                }
                Kind::Ink => nested(doc, d, b"InkList").iter().map(|v| pairs(v)).collect(),
                Kind::Rect | Kind::Oval => vec![box_pts((width / 2.0).min((q[2] - q[0]).min(q[3] - q[1]) / 3.0))],
                _ => vec![box_pts(0.0)],
            }
        };
        if strokes.is_empty() || strokes.iter().any(|s| s.is_empty()) || (kind.by_vertex() && strokes[0].len() < 2) {
            continue;
        }
        let dash = bs
            .filter(|b| name(b, b"S") == b"D")
            .map(|b| {
                let v = floats(doc, b, b"D");
                // el patrón más parecido de los que se ofrecen
                let w = width.max(0.1);
                (1..DASHES.len()).min_by(|a, b| {
                    let score = |i: usize| (DASHES[i].len() as f32 - v.len() as f32).abs() * 10.0 + DASHES[i].iter().zip(&v).map(|(x, y)| (x * w - y).abs()).sum::<f32>();
                    score(*a).total_cmp(&score(*b))
                }).unwrap_or(3)
            })
            .unwrap_or(0);
        let mut style = Style {
            stroke: if width <= 0.0 { None } else { color_of(&floats(doc, d, b"C")) },
            fill: color_of(&floats(doc, d, b"IC")),
            width,
            opacity: d.get(b"CA").ok().and_then(num).unwrap_or(1.0),
            dash,
            start: ends.0,
            end: ends.1,
            ..Default::default()
        };
        if kind.has_text() && own.is_some() {
            // en los cuadros de texto `/C` es el fondo: el borde se guarda aparte
            style.fill = color_of(&floats(doc, d, b"C"));
            style.stroke = color_of(&floats(doc, d, b"SlimeStroke"));
            style.text_color = color_of(&floats(doc, d, b"SlimeText")).unwrap_or(style.text_color);
            style.text_size = d.get(b"SlimeSize").ok().and_then(num).unwrap_or(12.0);
        }
        let get = |k: &[u8]| d.get(k).map(|o| text_of(resolve(doc, o))).unwrap_or_default();
        let date = { let m = get(b"M"); if m.is_empty() { get(b"CreationDate") } else { m } };
        out.push(Item {
            index,
            shape: Shape {
                kind,
                strokes,
                rot: d.get(b"SlimeRot").ok().and_then(num).unwrap_or(0.0),
                style,
                text: if kind.has_text() { get(b"Contents") } else { String::new() },
                external: own.is_none() && matches!(kind, Kind::TextBox | Kind::Stamp),
            },
            author: get(b"T"),
            date: show_date(&date),
        });
    }
    out
}

// ---------------------------------------------------------------- escritura

fn nums(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|x| Object::Real(*x)).collect())
}

fn rgb(c: [u8; 3]) -> Object {
    nums(&c.map(|v| v as f32 / 255.0))
}

fn rgb_op(c: [u8; 3], op: &str) -> String {
    format!("{:.3} {:.3} {:.3} {op}\n", c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0)
}

fn name_obj(s: &str) -> Object {
    Object::Name(s.as_bytes().to_vec())
}

fn font_res(doc: &mut Document, bold: bool) -> ObjectId {
    let mut f = Dictionary::new();
    f.set("Type", name_obj("Font"));
    f.set("Subtype", name_obj("Type1"));
    f.set("BaseFont", name_obj(if bold { "Helvetica-Bold" } else { "Helvetica" }));
    f.set("Encoding", name_obj("WinAnsiEncoding"));
    doc.add_object(Object::Dictionary(f))
}

/// Dibujo de una anotación como formulario, con la opacidad en `/GS0`.
fn form(doc: &mut Document, bbox: [f32; 4], matrix: Option<[f32; 6]>, content: String, opacity: f32, extra: Dictionary) -> ObjectId {
    let mut gs = Dictionary::new();
    gs.set("Type", name_obj("ExtGState"));
    gs.set("CA", Object::Real(opacity));
    gs.set("ca", Object::Real(opacity));
    let mut egs = Dictionary::new();
    egs.set("GS0", Object::Dictionary(gs));
    let mut res = extra;
    res.set("ExtGState", Object::Dictionary(egs));
    let mut d = Dictionary::new();
    d.set("Type", name_obj("XObject"));
    d.set("Subtype", name_obj("Form"));
    d.set("BBox", nums(&bbox));
    if let Some(m) = matrix {
        d.set("Matrix", nums(&m));
    }
    d.set("Resources", Object::Dictionary(res));
    doc.add_object(Stream::new(d, format!("/GS0 gs\n{content}").into_bytes()))
}

/// Cadena PDF con el texto en WinAnsi. Lo que no se puede escribir sale como «?».
pub fn pdf_text(s: &str) -> String {
    let mut out = String::from("<");
    for c in s.chars() {
        let _ = write!(out, "{:02X}", winansi_byte(c).unwrap_or(b'?'));
    }
    out.push('>');
    out
}

pub fn text_width(s: &str, widths: &[f32], size: f32) -> f32 {
    s.chars().map(|c| widths.get(winansi_byte(c).unwrap_or(b'?') as usize).copied().unwrap_or(500.0)).sum::<f32>() / 1000.0 * size
}

/// Reparte un texto en líneas que quepan en `w` puntos.
pub fn wrap(text: &str, widths: &[f32], size: f32, w: f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if text_width(&cand, widths, size) <= w || line.is_empty() {
                line = cand;
            } else {
                out.push(std::mem::replace(&mut line, word.to_string()));
            }
            // una palabra más ancha que el cuadro se parte
            while text_width(&line, widths, size) > w && line.chars().count() > 1 {
                let mut cut = String::new();
                for c in line.chars() {
                    cut.push(c);
                    if text_width(&cut, widths, size) > w {
                        cut.pop();
                        break;
                    }
                }
                if cut.is_empty() {
                    break;
                }
                line = line[cut.len()..].to_string();
                out.push(cut);
            }
        }
        out.push(line);
    }
    out
}

pub const TEXT_PAD: f32 = 4.0;
pub const LINE_H: f32 = 1.2;

/// Alto que necesita el texto de un cuadro de ese ancho.
pub fn text_height(text: &str, widths: &[f32], size: f32, w: f32) -> f32 {
    wrap(text, widths, size, (w - 2.0 * TEXT_PAD).max(8.0)).len() as f32 * size * LINE_H + 2.0 * TEXT_PAD
}

/// Matriz que lleva la caja [0 0 w h] a las cuatro esquinas de pantalla dadas.
fn box_matrix(info: &PageInfo, c: &[P], w: f32, h: f32) -> [f32; 6] {
    let pdf = |p: P| { let q = info.to_pdf(p[0], p[1]); [q.0, q.1] };
    let (tl, br, bl) = (pdf(c[0]), pdf(c[2]), pdf(c[3]));
    let (w, h) = (w.max(0.01), h.max(0.01));
    [(br[0] - bl[0]) / w, (br[1] - bl[1]) / w, (tl[0] - bl[0]) / h, (tl[1] - bl[1]) / h, bl[0], bl[1]]
}

fn bounds(pts: impl Iterator<Item = P>, m: f32) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in pts {
        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    }
    [b[0] - m, b[1] - m, b[2] + m, b[3] + m]
}

/// Operadores que dibujan los contornos de la forma en coordenadas PDF.
fn draw_ops(s: &Shape, info: &PageInfo) -> String {
    let st = &s.style;
    let pdf = |p: P| { let q = info.to_pdf(p[0], p[1]); format!("{:.2} {:.2}", q.0, q.1) };
    let mut c = String::from("1 J 1 j\n");
    if let Some(k) = st.stroke {
        c += &rgb_op(k, "RG");
        let _ = writeln!(c, "{:.2} w", st.width);
    }
    if let Some(k) = st.fill {
        c += &rgb_op(k, "rg");
    }
    let dash = DASHES.get(st.dash).copied().unwrap_or(&[]);
    for p in s.paths() {
        let fill = p.fill && st.fill.is_some();
        if st.stroke.is_none() && !fill {
            continue;
        }
        let arr = if p.solid || dash.is_empty() { String::new() } else { dash.iter().map(|d| format!("{:.2}", d * st.width.max(0.6))).collect::<Vec<_>>().join(" ") };
        let _ = writeln!(c, "[{arr}] 0 d {} J", if arr.is_empty() { 1 } else { 0 });
        for g in &p.segs {
            match g {
                Seg::M(a) => { let _ = writeln!(c, "{} m", pdf(*a)); }
                Seg::L(a) => { let _ = writeln!(c, "{} l", pdf(*a)); }
                Seg::C(a, b, d) => { let _ = writeln!(c, "{} {} {} c", pdf(*a), pdf(*b), pdf(*d)); }
                Seg::Z => c += "h\n",
            }
        }
        c += match (st.stroke.is_some(), fill) {
            (true, true) => "B\n",
            (true, false) => "S\n",
            _ => "f\n",
        };
    }
    c
}

/// Escribe la forma como anotación: nueva (`index` = `None`) o en el lugar de una que ya hay.
/// Devuelve su índice.
pub fn put(ed: &mut Editor, page: usize, index: Option<usize>, s: &Shape, info: &PageInfo, std: StdWidths) -> Res<usize> {
    let (pid, old) = match index {
        Some(i) => {
            let (pid, id) = annot_id(ed, page, i)?;
            (pid, Some(id))
        }
        None => (ed.page_ref(page)?, None),
    };
    let widths = std("Helvetica").ok_or("stdfont")?;
    let doc = ed.lo();
    let mut d = match old {
        Some(id) => doc.get_dictionary(id).map_err(|e| e.to_string())?.clone(),
        None => {
            let mut d = Dictionary::new();
            d.set("Type", name_obj("Annot"));
            d.set("T", string(&crate::notes::author()));
            d.set("CreationDate", string(&pdf_date()));
            d.set("P", Object::Reference(pid));
            d.set("F", 4);
            d
        }
    };
    d.set("M", string(&pdf_date()));
    let to = |p: P| { let q = info.to_pdf(p[0], p[1]); [q.0, q.1] };
    let flat = |v: &[P]| -> Vec<f32> { v.iter().flat_map(|p| to(*p)).collect() };
    let st = &s.style;
    if s.external {
        // el dibujo es de otro programa: el lector lo ajusta solo a la caja nueva
        d.set("Rect", nums(&bounds(s.strokes[0].iter().map(|p| to(*p)), 0.0)));
    } else {
        d.set("SlimeKind", name_obj(s.kind.tag()));
        d.set("SlimePts", Object::Array(s.strokes.iter().map(|v| nums(&flat(v))).collect()));
        d.set("SlimeRot", Object::Real(s.rot));
        d.set("CA", Object::Real(st.opacity));
        let sub = match s.kind {
            Kind::Rect => "Square",
            Kind::Oval => "Circle",
            Kind::Line | Kind::Arrow | Kind::Measure => "Line",
            Kind::PolyLine => "PolyLine",
            Kind::Ink => "Ink",
            Kind::TextBox | Kind::Callout => "FreeText",
            Kind::Stamp => "Stamp",
            _ => "Polygon",
        };
        d.set("Subtype", name_obj(sub));
        for k in ["C", "IC", "L", "LE", "Vertices", "InkList", "BE", "BS", "Border", "RD", "CL"] {
            d.remove(k.as_bytes());
        }
        if s.kind != Kind::Stamp {
            let mut bs = Dictionary::new();
            bs.set("W", Object::Real(if st.stroke.is_some() { st.width } else { 0.0 }));
            let dash = DASHES.get(st.dash).copied().unwrap_or(&[]);
            bs.set("S", name_obj(if dash.is_empty() { "S" } else { "D" }));
            if !dash.is_empty() {
                bs.set("D", nums(&dash.iter().map(|x| x * st.width.max(0.6)).collect::<Vec<_>>()));
            }
            d.set("BS", Object::Dictionary(bs));
        }
        if s.kind.has_text() {
            if let Some(c) = st.fill {
                d.set("C", rgb(c));
            }
            d.remove(b"SlimeStroke");
            if let Some(c) = st.stroke {
                d.set("SlimeStroke", rgb(c));
            }
            d.set("SlimeText", rgb(st.text_color));
            d.set("SlimeSize", Object::Real(st.text_size));
            d.set("DA", string(&format!("/Helv {:.1} Tf {}", st.text_size, rgb_op(st.text_color, "rg").trim())));
            d.set("Contents", string(&s.text));
        } else {
            if let Some(c) = st.stroke {
                d.set("C", rgb(c));
            }
            if let Some(c) = st.fill {
                d.set("IC", rgb(c));
            }
        }
        match sub {
            "Line" => d.set("L", nums(&flat(&s.strokes[0]))),
            "PolyLine" | "Polygon" => d.set("Vertices", nums(&flat(&s.strokes[0]))),
            "Ink" => d.set("InkList", Object::Array(s.strokes.iter().map(|v| nums(&flat(v))).collect())),
            _ => {}
        }
        if matches!(sub, "Line" | "PolyLine") {
            d.set("LE", Object::Array([st.start, st.end].iter().map(|i| name_obj(ENDS.get(*i).copied().unwrap_or("None"))).collect()));
        }
        if s.kind == Kind::Cloud {
            let mut be = Dictionary::new();
            be.set("S", name_obj("C"));
            be.set("I", 1);
            d.set("BE", Object::Dictionary(be));
        }
        if s.kind == Kind::Stamp {
            // el dibujo del sello no cambia: solo dónde y cómo se coloca
            let ap = dict(doc, d.get(b"AP").map_err(|_| "ap")?).and_then(|a| a.get(b"N").ok()).cloned().ok_or("ap")?;
            let Object::Reference(ap) = ap else { return Err("ap".into()) };
            let b = match doc.get_object(ap) {
                Ok(Object::Stream(f)) => floats(doc, &f.dict, b"BBox"),
                _ => return Err("ap".into()),
            };
            if b.len() != 4 {
                return Err("ap".into());
            }
            let m = box_matrix(info, &s.strokes[0], b[2] - b[0], b[3] - b[1]);
            if let Ok(Object::Stream(f)) = doc.get_object_mut(ap) {
                f.dict.set("Matrix", nums(&m));
                if let Ok(r) = f.dict.get_mut(b"Resources").and_then(|o| o.as_dict_mut()) {
                    let mut gs = Dictionary::new();
                    gs.set("CA", Object::Real(st.opacity));
                    gs.set("ca", Object::Real(st.opacity));
                    let mut egs = Dictionary::new();
                    egs.set("GS0", Object::Dictionary(gs));
                    r.set("ExtGState", Object::Dictionary(egs));
                }
            }
            d.set("Rect", nums(&bounds(s.strokes[0].iter().map(|p| to(*p)), 0.0)));
        } else {
            let mut content = draw_ops(s, info);
            let mut extra = Dictionary::new();
            // lo que sobresale del contorno: el grosor, las puntas y los bultos de la nube
            let mut margin = st.width / 2.0 + 1.0;
            if s.kind.is_line() || matches!(s.kind, Kind::PolyLine | Kind::Callout) {
                margin += 8.0 + 3.0 * st.width;
            }
            if s.kind == Kind::Cloud {
                margin += 12.0 + 2.0 * st.width;
            }
            if s.kind.has_text() || s.kind == Kind::Measure {
                let f = font_res(doc, false);
                let mut fonts = Dictionary::new();
                fonts.set("Helv", Object::Reference(f));
                extra.set("Font", Object::Dictionary(fonts));
            }
            if s.kind.has_text() {
                let c = &s.strokes[0];
                let (w, h) = (dist(c[0], c[1]), dist(c[0], c[3]));
                let m = box_matrix(info, c, w, h);
                let _ = write!(content, "q {:.5} {:.5} {:.5} {:.5} {:.3} {:.3} cm 0 0 {w:.2} {h:.2} re W n BT /Helv {:.2} Tf {}", m[0], m[1], m[2], m[3], m[4], m[5], st.text_size, rgb_op(st.text_color, "rg"));
                let mut y = h - TEXT_PAD - st.text_size * 0.92;
                for l in wrap(&s.text, &widths, st.text_size, (w - 2.0 * TEXT_PAD).max(8.0)) {
                    let _ = writeln!(content, "1 0 0 1 {TEXT_PAD:.2} {y:.2} Tm {} Tj", pdf_text(&l));
                    y -= st.text_size * LINE_H;
                }
                content += "ET Q\n";
            }
            if s.kind == Kind::Measure {
                let (mut a, mut b) = (s.strokes[0][0], s.strokes[0][1]);
                // el texto se lee siempre de izquierda a derecha
                if b[0] < a[0] {
                    std::mem::swap(&mut a, &mut b);
                }
                let l = dist(a, b).max(0.01);
                let (dx, up) = ([(b[0] - a[0]) / l, (b[1] - a[1]) / l], [(b[1] - a[1]) / l, -(b[0] - a[0]) / l]);
                let label = s.measure_label();
                let size = 9.0;
                let tw = text_width(&label, &widths, size);
                let o = [(a[0] + b[0]) / 2.0 - dx[0] * tw / 2.0 + up[0] * 4.0, (a[1] + b[1]) / 2.0 - dx[1] * tw / 2.0 + up[1] * 4.0];
                let (p0, px, py) = (to(o), to([o[0] + dx[0], o[1] + dx[1]]), to([o[0] + up[0], o[1] + up[1]]));
                let _ = write!(content, "BT /Helv {size} Tf {}{:.5} {:.5} {:.5} {:.5} {:.2} {:.2} Tm {} Tj ET\n", rgb_op(st.stroke.unwrap_or([0; 3]), "rg"), px[0] - p0[0], px[1] - p0[1], py[0] - p0[0], py[1] - p0[1], p0[0], p0[1], pdf_text(&label));
                margin += size + tw / 2.0;
            }
            let bb = bounds(s.strokes.iter().flatten().map(|p| to(*p)), margin);
            let ap = form(doc, bb, None, content, st.opacity, extra);
            let mut a = Dictionary::new();
            a.set("N", Object::Reference(ap));
            d.set("AP", Object::Dictionary(a));
            d.set("Rect", nums(&bb));
        }
    }
    match old {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(d));
            Ok(index.unwrap_or(0))
        }
        None => {
            let id = doc.add_object(Object::Dictionary(d));
            let mut l = annots(doc, pid);
            l.push(Object::Reference(id));
            let i = l.len() - 1;
            set_annots(doc, pid, l)?;
            Ok(i)
        }
    }
}

// ---------------------------------------------------------------- sellos

/// Lo que se va a estampar con el próximo clic.
#[derive(Clone)]
pub enum Spec {
    /// Texto en un recuadro redondeado, con una línea pequeña debajo.
    Text { label: String, sub: String, color: [u8; 3] },
    Image(image::DynamicImage),
    /// Firma dibujada a mano: trazos en puntos, con el origen arriba a la izquierda.
    Ink { strokes: Vec<Vec<P>>, color: [u8; 3], width: f32 },
}

impl Spec {
    /// Tamaño natural en puntos.
    pub fn size(&self, std: StdWidths) -> (f32, f32) {
        match self {
            Spec::Text { label, sub, .. } => {
                let bold = std("Helvetica-Bold").unwrap_or_default();
                let reg = std("Helvetica").unwrap_or_default();
                let w = text_width(label, &bold, 20.0).max(text_width(sub, &reg, 8.0)) + 24.0;
                (w, if sub.is_empty() { 34.0 } else { 44.0 })
            }
            Spec::Image(i) => {
                let (w, h) = (i.width().max(1) as f32, i.height().max(1) as f32);
                let k = (200.0 / w).min(200.0 / h);
                (w * k, h * k)
            }
            Spec::Ink { strokes, width, .. } => {
                let b = bounds(strokes.iter().flatten().copied(), width / 2.0 + 1.0);
                let (w, h) = ((b[2] - b[0]).max(4.0), (b[3] - b[1]).max(4.0));
                let k = (170.0 / w).min(70.0 / h);
                (w * k, h * k)
            }
        }
    }
}

/// Imagen como objeto PDF: JPEG si no tiene transparencia y viene bien comprimida así;
/// si no, sin pérdida y con su máscara.
pub fn image_object(doc: &mut Document, img: &image::DynamicImage, photo: bool) -> Res<ObjectId> {
    let (w, h) = (img.width(), img.height());
    let mut d = Dictionary::new();
    d.set("Type", name_obj("XObject"));
    d.set("Subtype", name_obj("Image"));
    d.set("Width", w as i64);
    d.set("Height", h as i64);
    d.set("BitsPerComponent", 8);
    d.set("ColorSpace", name_obj("DeviceRGB"));
    let rgba = img.to_rgba8();
    let clear = rgba.pixels().any(|p| p[3] < 255);
    if clear {
        let mask: Vec<u8> = rgba.pixels().map(|p| p[3]).collect();
        let mut m = Dictionary::new();
        m.set("Type", name_obj("XObject"));
        m.set("Subtype", name_obj("Image"));
        m.set("Width", w as i64);
        m.set("Height", h as i64);
        m.set("BitsPerComponent", 8);
        m.set("ColorSpace", name_obj("DeviceGray"));
        let mut s = Stream::new(m, mask);
        let _ = s.compress();
        let id = doc.add_object(s);
        d.set("SMask", Object::Reference(id));
    }
    let rgb: Vec<u8> = rgba.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
    if photo && !clear {
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90).encode(&rgb, w, h, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
        d.set("Filter", name_obj("DCTDecode"));
        return Ok(doc.add_object(Stream::new(d, jpg).with_compression(false)));
    }
    let mut s = Stream::new(d, rgb);
    let _ = s.compress();
    Ok(doc.add_object(s))
}

/// Estampa un sello con su centro en `at` (pantalla). Devuelve su índice.
pub fn stamp(ed: &mut Editor, page: usize, at: P, spec: &Spec, info: &PageInfo, std: StdWidths) -> Res<usize> {
    let pid = ed.page_ref(page)?;
    let (w, h) = spec.size(std);
    let doc = ed.lo();
    let mut extra = Dictionary::new();
    let mut c = String::new();
    match spec {
        Spec::Text { label, sub, color } => {
            let bold = std("Helvetica-Bold").ok_or("stdfont")?;
            let reg = std("Helvetica").ok_or("stdfont")?;
            let mut fonts = Dictionary::new();
            fonts.set("HB", Object::Reference(font_res(doc, true)));
            fonts.set("Helv", Object::Reference(font_res(doc, false)));
            extra.set("Font", Object::Dictionary(fonts));
            let (x0, y0, x1, y1, r) = (1.5, 1.5, w - 1.5, h - 1.5, 7.0);
            let k = r * 0.4477;
            c += &rgb_op(*color, "RG");
            let _ = writeln!(
                c,
                "2.4 w {:.2} {y0} m {:.2} {y0} l {:.2} {y0} {x1:.2} {:.2} {x1:.2} {:.2} c {x1:.2} {:.2} l {x1:.2} {:.2} {:.2} {y1:.2} {:.2} {y1:.2} c {:.2} {y1:.2} l {:.2} {y1:.2} {x0} {:.2} {x0} {:.2} c {x0} {:.2} l {x0} {:.2} {:.2} {y0} {:.2} {y0} c h S",
                x0 + r, x1 - r, x1 - k, y0 + k, y0 + r, y1 - r, y1 - k, x1 - k, x1 - r, x0 + r, x0 + k, y1 - k, y1 - r, y0 + r, y0 + k, x0 + k, x0 + r
            );
            c += &rgb_op(*color, "rg");
            let base = if sub.is_empty() { h / 2.0 - 7.0 } else { h - 24.0 };
            let _ = writeln!(c, "BT /HB 20 Tf {:.2} {base:.2} Td {} Tj ET", (w - text_width(label, &bold, 20.0)) / 2.0, pdf_text(label));
            if !sub.is_empty() {
                let _ = writeln!(c, "BT /Helv 8 Tf {:.2} 7.5 Td {} Tj ET", (w - text_width(sub, &reg, 8.0)) / 2.0, pdf_text(sub));
            }
        }
        Spec::Image(i) => {
            let id = image_object(doc, i, i.width() * i.height() > 160_000)?;
            let mut x = Dictionary::new();
            x.set("Im0", Object::Reference(id));
            extra.set("XObject", Object::Dictionary(x));
            let _ = writeln!(c, "q {w:.3} 0 0 {h:.3} 0 0 cm /Im0 Do Q");
        }
        Spec::Ink { strokes, color, width } => {
            let b = bounds(strokes.iter().flatten().copied(), width / 2.0 + 1.0);
            let k = w / (b[2] - b[0]).max(4.0);
            c += &rgb_op(*color, "RG");
            let _ = writeln!(c, "1 J 1 j {:.2} w", width * k);
            let f = |p: P| format!("{:.2} {:.2}", (p[0] - b[0]) * k, h - (p[1] - b[1]) * k);
            for s in strokes {
                for g in smooth(&simplify(s, 0.3)) {
                    match g {
                        Seg::M(a) => { let _ = writeln!(c, "{} m", f(a)); }
                        Seg::L(a) => { let _ = writeln!(c, "{} l", f(a)); }
                        Seg::C(a, b, d) => { let _ = writeln!(c, "{} {} {} c", f(a), f(b), f(d)); }
                        Seg::Z => {}
                    }
                }
                c += "S\n";
            }
        }
    }
    let quad = vec![[at[0] - w / 2.0, at[1] - h / 2.0], [at[0] + w / 2.0, at[1] - h / 2.0], [at[0] + w / 2.0, at[1] + h / 2.0], [at[0] - w / 2.0, at[1] + h / 2.0]];
    let ap = form(doc, [0.0, 0.0, w, h], Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), c, 1.0, extra);
    let mut a = Dictionary::new();
    a.set("N", Object::Reference(ap));
    let mut d = Dictionary::new();
    d.set("Type", name_obj("Annot"));
    d.set("Subtype", name_obj("Stamp"));
    d.set("AP", Object::Dictionary(a));
    d.set("T", string(&crate::notes::author()));
    d.set("CreationDate", string(&pdf_date()));
    d.set("P", Object::Reference(pid));
    d.set("F", 4);
    let id = doc.add_object(Object::Dictionary(d));
    let mut l = annots(doc, pid);
    l.push(Object::Reference(id));
    let i = l.len() - 1;
    set_annots(doc, pid, l)?;
    let s = Shape { kind: Kind::Stamp, strokes: vec![quad], rot: 0.0, style: Style::default(), text: String::new(), external: false };
    put(ed, page, Some(i), &s, info, std)
}
