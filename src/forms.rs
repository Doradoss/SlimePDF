//! Formularios: leer los campos de un PDF, rellenarlos y crear campos nuevos.
//!
//! Cada campo se maneja por su «widget» (la anotación que se ve en la página). Al cambiar un
//! valor se vuelve a dibujar su aspecto (`/AP`), porque no todos los lectores lo hacen solos.
//! `layer` es la parte del visor: con la pestaña Formulario abierta los campos se seleccionan,
//! se mueven y se cambian de tamaño; en las demás, se rellenan.

use crate::app::{Cmd, DocView, Drag};
use crate::engine::{PageInfo, Res};
use crate::i18n::tr;
use crate::notes::{annot_id, annots, dict, name, num, resolve, set_annots, string, text_of};
use crate::pdfedit::{Editor, StdWidths};
use crate::shapes::{pdf_text, text_width, wrap};
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Stroke, StrokeKind};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::fmt::Write as _;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Check,
    Radio,
    Combo,
    List,
    Date,
    Sign,
}

impl FieldKind {
    pub fn label(self) -> &'static str {
        match self {
            FieldKind::Text => tr("Campo de texto", "Text field"),
            FieldKind::Check => tr("Casilla", "Check box"),
            FieldKind::Radio => tr("Botón de opción", "Radio button"),
            FieldKind::Combo => tr("Desplegable", "Dropdown"),
            FieldKind::List => tr("Lista", "List box"),
            FieldKind::Date => tr("Fecha", "Date"),
            FieldKind::Sign => tr("Campo de firma", "Signature field"),
        }
    }

    pub fn default_size(self) -> (f32, f32) {
        match self {
            FieldKind::Check | FieldKind::Radio => (16.0, 16.0),
            FieldKind::List => (150.0, 64.0),
            FieldKind::Sign => (170.0, 48.0),
            _ => (150.0, 22.0),
        }
    }

    fn stem(self) -> &'static str {
        match self {
            FieldKind::Text => tr("Texto", "Text"),
            FieldKind::Check => tr("Casilla", "Check"),
            FieldKind::Radio => tr("Grupo", "Group"),
            FieldKind::Combo => tr("Desplegable", "Dropdown"),
            FieldKind::List => tr("Lista", "List"),
            FieldKind::Date => tr("Fecha", "Date"),
            FieldKind::Sign => tr("Firma", "Signature"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// Posición en `/Annots`.
    pub index: usize,
    pub kind: FieldKind,
    pub name: String,
    /// Texto, u opción elegida; en casillas y opciones, el estado activo («Off» = sin marcar).
    pub value: String,
    pub options: Vec<String>,
    pub multiline: bool,
    pub required: bool,
    pub readonly: bool,
    pub size: f32,
    /// Estado que corresponde a «marcado» en una casilla u opción.
    pub on: String,
    pub rect: [f32; 4],
}

impl Field {
    pub fn checked(&self) -> bool {
        self.value == self.on
    }
}

fn nobj(s: &str) -> Object {
    Object::Name(s.as_bytes().to_vec())
}

fn nums(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|x| Object::Real(*x)).collect())
}

/// Valor de una clave del campo, propia o heredada de sus padres.
fn inherited(doc: &Document, d: &Dictionary, key: &[u8]) -> Option<Object> {
    let mut cur = d.clone();
    for _ in 0..12 {
        if let Ok(o) = cur.get(key) {
            return Some(resolve(doc, o).clone());
        }
        cur = dict(doc, cur.get(b"Parent").ok()?)?.clone();
    }
    None
}

fn full_name(doc: &Document, d: &Dictionary) -> String {
    let mut parts = Vec::new();
    let mut cur = d.clone();
    for _ in 0..12 {
        if let Ok(o) = cur.get(b"T") {
            parts.push(text_of(resolve(doc, o)));
        }
        match cur.get(b"Parent").ok().and_then(|o| dict(doc, o)) {
            Some(p) => cur = p.clone(),
            None => break,
        }
    }
    parts.reverse();
    parts.join(".")
}

fn as_text(o: &Object) -> String {
    match o {
        Object::Name(n) => String::from_utf8_lossy(n).to_string(),
        Object::Array(a) => a.first().map(as_text).unwrap_or_default(),
        other => text_of(other),
    }
}

/// Estado «marcado» de una casilla: el nombre de su dibujo que no es «Off».
fn on_state(doc: &Document, d: &Dictionary) -> String {
    d.get(b"AP")
        .ok()
        .and_then(|o| dict(doc, o))
        .and_then(|a| a.get(b"N").ok())
        .and_then(|o| dict(doc, o))
        .and_then(|n| n.iter().map(|(k, _)| k.clone()).find(|k| k != b"Off"))
        .map(|k| String::from_utf8_lossy(&k).to_string())
        .unwrap_or_else(|| "Yes".into())
}

/// Campos de una página.
pub fn list(ed: &Editor, page: usize, info: &PageInfo) -> Vec<Field> {
    let doc = ed.lo_ref();
    let Ok(pid) = ed.page_ref(page) else { return Vec::new() };
    let mut out = Vec::new();
    for (index, o) in annots(doc, pid).iter().enumerate() {
        let Some(d) = dict(doc, o).filter(|d| name(d, b"Subtype") == b"Widget") else { continue };
        if d.get(b"F").ok().and_then(num).map(|f| f as i64 & 2 != 0).unwrap_or(false) {
            continue;
        }
        let ff = inherited(doc, d, b"Ff").as_ref().and_then(num).unwrap_or(0.0) as i64;
        let ft = inherited(doc, d, b"FT");
        let kind = match ft.as_ref().and_then(|o| o.as_name().ok()) {
            Some(b"Tx") if d.has(b"SlimeDate") => FieldKind::Date,
            Some(b"Tx") => FieldKind::Text,
            // botón de acción (bit 17): no se rellena
            Some(b"Btn") if ff & (1 << 16) != 0 => continue,
            Some(b"Btn") if ff & (1 << 15) != 0 => FieldKind::Radio,
            Some(b"Btn") => FieldKind::Check,
            Some(b"Ch") if ff & (1 << 17) != 0 => FieldKind::Combo,
            Some(b"Ch") => FieldKind::List,
            Some(b"Sig") => FieldKind::Sign,
            _ => continue,
        };
        let r: Vec<f32> = match d.get(b"Rect").map(|o| resolve(doc, o)) {
            Ok(Object::Array(a)) => a.iter().filter_map(num).collect(),
            _ => continue,
        };
        if r.len() != 4 {
            continue;
        }
        let (a, b) = (info.to_disp(r[0], r[1]), info.to_disp(r[2], r[3]));
        let options = match inherited(doc, d, b"Opt") {
            Some(Object::Array(v)) => v
                .iter()
                .map(|o| match resolve(doc, o) {
                    // [valor, texto que se ve]
                    Object::Array(p) => p.last().map(|x| as_text(resolve(doc, x))).unwrap_or_default(),
                    x => as_text(x),
                })
                .collect(),
            _ => Vec::new(),
        };
        let da = inherited(doc, d, b"DA").map(|o| text_of(&o)).unwrap_or_default();
        let toks: Vec<&str> = da.split_whitespace().collect();
        let size = toks.iter().position(|t| *t == "Tf").filter(|i| *i > 0).and_then(|i| toks[i - 1].parse().ok()).unwrap_or(0.0);
        let value = if matches!(kind, FieldKind::Check | FieldKind::Radio) {
            d.get(b"AS").ok().map(as_text).unwrap_or_else(|| "Off".into())
        } else {
            inherited(doc, d, b"V").as_ref().map(as_text).unwrap_or_default()
        };
        out.push(Field {
            index,
            kind,
            name: full_name(doc, d),
            value,
            options,
            multiline: ff & (1 << 12) != 0,
            required: ff & 2 != 0,
            readonly: ff & 1 != 0,
            size,
            on: on_state(doc, d),
            rect: [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)],
        });
    }
    out
}

// ---------------------------------------------------------------- escritura

/// Formulario del documento, creándolo si no hay. Devuelve el objeto y si está suelto.
fn acroform(doc: &mut Document) -> Res<ObjectId> {
    let root = doc.trailer.get(b"Root").and_then(|o| o.as_reference()).map_err(|e| e.to_string())?;
    let cur = doc.get_dictionary(root).map_err(|e| e.to_string())?.get(b"AcroForm").ok().cloned();
    if let Some(Object::Reference(id)) = cur {
        return Ok(id);
    }
    let mut d = match cur {
        Some(Object::Dictionary(d)) => d,
        _ => {
            let mut d = Dictionary::new();
            d.set("Fields", Object::Array(Vec::new()));
            d
        }
    };
    if !d.has(b"DR") {
        let mut f = Dictionary::new();
        f.set("Type", nobj("Font"));
        f.set("Subtype", nobj("Type1"));
        f.set("BaseFont", nobj("Helvetica"));
        f.set("Encoding", nobj("WinAnsiEncoding"));
        let mut fonts = Dictionary::new();
        fonts.set("Helv", Object::Dictionary(f));
        let mut dr = Dictionary::new();
        dr.set("Font", Object::Dictionary(fonts));
        d.set("DR", Object::Dictionary(dr));
        d.set("DA", string("/Helv 0 Tf 0 g"));
    }
    let id = doc.add_object(Object::Dictionary(d));
    doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.set("AcroForm", Object::Reference(id));
    Ok(id)
}

fn helv() -> Dictionary {
    let mut f = Dictionary::new();
    f.set("Type", nobj("Font"));
    f.set("Subtype", nobj("Type1"));
    f.set("BaseFont", nobj("Helvetica"));
    f.set("Encoding", nobj("WinAnsiEncoding"));
    let mut fonts = Dictionary::new();
    fonts.set("Helv", Object::Dictionary(f));
    let mut res = Dictionary::new();
    res.set("Font", Object::Dictionary(fonts));
    res
}

fn ap_form(doc: &mut Document, w: f32, h: f32, rot: u8, content: String) -> ObjectId {
    let mut d = Dictionary::new();
    d.set("Type", nobj("XObject"));
    d.set("Subtype", nobj("Form"));
    d.set("BBox", nums(&[0.0, 0.0, w, h]));
    // en una página girada el dibujo se gira para que se lea derecho
    let m = match rot {
        1 => [0.0, 1.0, -1.0, 0.0, h, 0.0],
        2 => [-1.0, 0.0, 0.0, -1.0, w, h],
        3 => [0.0, -1.0, 1.0, 0.0, 0.0, w],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    d.set("Matrix", nums(&m));
    d.set("Resources", Object::Dictionary(helv()));
    doc.add_object(Stream::new(d, content.into_bytes()))
}

/// Fondo y borde de un campo hecho aquí. En los de otros programas se respeta lo que digan
/// sus colores (`/MK`).
fn backdrop(doc: &Document, d: &Dictionary, w: f32, h: f32) -> String {
    let mk = d.get(b"MK").ok().and_then(|o| dict(doc, o));
    let color = |k: &[u8], op: [&str; 3]| -> Option<String> {
        let Ok(Object::Array(a)) = mk?.get(k).map(|o| resolve(doc, o)) else { return None };
        let v: Vec<f32> = a.iter().filter_map(num).collect();
        let op = match v.len() {
            1 => op[0],
            3 => op[1],
            4 => op[2],
            _ => return None,
        };
        Some(format!("{} {op}\n", v.iter().map(|x| format!("{x:.3}")).collect::<Vec<_>>().join(" ")))
    };
    let mut c = String::new();
    if let Some(bg) = color(b"BG", ["g", "rg", "k"]) {
        let _ = write!(c, "q {bg}0 0 {w:.2} {h:.2} re f Q\n");
    }
    if let Some(bc) = color(b"BC", ["G", "RG", "K"]) {
        let _ = write!(c, "q {bc}1 w 0.5 0.5 {:.2} {:.2} re S Q\n", w - 1.0, h - 1.0);
    }
    c
}

/// Vuelve a dibujar un campo según su valor.
fn redraw(doc: &mut Document, id: ObjectId, f: &Field, info: &PageInfo, widths: &[f32]) -> Res<()> {
    let d = doc.get_dictionary(id).map_err(|e| e.to_string())?.clone();
    let (w, h) = ((f.rect[2] - f.rect[0]).max(1.0), (f.rect[3] - f.rect[1]).max(1.0));
    let back = backdrop(doc, &d, w, h);
    let mut ap = Dictionary::new();
    match f.kind {
        FieldKind::Check | FieldKind::Radio => {
            let round = f.kind == FieldKind::Radio;
            let r = (w.min(h) / 2.0 - 1.0).max(1.0);
            let (cx, cy) = (w / 2.0, h / 2.0);
            let ring = |r: f32, op: &str| {
                let k = r * 0.5523;
                format!(
                    "{:.2} {cy:.2} m {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c {op}\n",
                    cx + r, cx + r, cy + k, cx + k, cy + r, cy + r, cx - k, cy + r, cx - r, cy + k, cx - r, cx - r, cy - k, cx - k, cy - r, cy - r, cx + k, cy - r, cx + r, cy - k, cx + r
                )
            };
            let own = if round { format!("q 1 g 0.3 G 1 w {}Q\n", ring(r, "B")) } else if back.is_empty() { format!("q 1 g 0.3 G 1 w 0.5 0.5 {:.2} {:.2} re B Q\n", w - 1.0, h - 1.0) } else { back };
            let mark = if round {
                format!("q 0.1 g {}Q\n", ring(r * 0.5, "f"))
            } else {
                format!("q 0.1 G {:.2} w 1 J 1 j {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n", (w.min(h) * 0.12).max(1.0), w * 0.22, h * 0.52, w * 0.42, h * 0.28, w * 0.78, h * 0.74)
            };
            let on = ap_form(doc, w, h, info.rot, format!("{own}{mark}"));
            let off = ap_form(doc, w, h, info.rot, own);
            let mut n = Dictionary::new();
            n.set(f.on.as_bytes().to_vec(), Object::Reference(on));
            n.set("Off", Object::Reference(off));
            ap.set("N", Object::Dictionary(n));
        }
        FieldKind::Sign => {
            let line = format!("{back}q 0.4 G 0.7 w 6 {:.2} m {:.2} {:.2} l S BT 0.45 g /Helv 7 Tf 6 {:.2} Td {} Tj ET Q\n", h * 0.28, w - 6.0, h * 0.28, h * 0.1, pdf_text(tr("Firma", "Signature")));
            ap.set("N", Object::Reference(ap_form(doc, w, h, info.rot, line)));
        }
        _ => {
            let list = f.kind == FieldKind::List;
            let size = if f.size > 0.0 { f.size } else if f.multiline || list { 11.0 } else { (h * 0.62).clamp(4.0, 12.0) };
            let mut c = format!("{back}/Tx BMC\nq 1 1 {:.2} {:.2} re W n BT 0 g /Helv {size:.2} Tf\n", (w - 2.0).max(0.0), (h - 2.0).max(0.0));
            if list {
                c = back.clone();
                let mut y = h - size * 1.15 - 1.0;
                for o in &f.options {
                    if y < -size {
                        break;
                    }
                    if *o == f.value {
                        let _ = write!(c, "q 0.72 0.82 1 rg 1 {:.2} {:.2} {:.2} re f Q\n", y - size * 0.25, w - 2.0, size * 1.15);
                    }
                    let _ = write!(c, "BT 0 g /Helv {size:.2} Tf 3 {y:.2} Td {} Tj ET\n", pdf_text(o));
                    y -= size * 1.15;
                }
            } else {
                if f.multiline {
                    let mut y = h - size - 1.0;
                    for l in wrap(&f.value.replace('\r', ""), widths, size, (w - 6.0).max(4.0)) {
                        let _ = write!(c, "1 0 0 1 3 {y:.2} Tm {} Tj\n", pdf_text(&l));
                        y -= size * 1.15;
                    }
                } else {
                    // un texto largo se encoge antes que cortarse
                    let tw = text_width(&f.value, widths, size);
                    let k = if f.size <= 0.0 && tw > w - 6.0 { ((w - 6.0) / tw).max(0.4) } else { 1.0 };
                    let _ = write!(c, "/Helv {:.2} Tf 1 0 0 1 3 {:.2} Tm {} Tj\n", size * k, (h - size * k * 0.72) / 2.0, pdf_text(&f.value));
                }
                c += "ET Q\nEMC\n";
            }
            ap.set("N", Object::Reference(ap_form(doc, w, h, info.rot, c)));
        }
    }
    let d = doc.get_dictionary_mut(id).map_err(|e| e.to_string())?;
    d.set("AP", Object::Dictionary(ap));
    Ok(())
}

/// Crea un campo en esa zona de la página. Devuelve su índice.
pub fn add(ed: &mut Editor, page: usize, rect: [f32; 4], kind: FieldKind, info: &PageInfo, std: StdWidths) -> Res<usize> {
    let widths = std("Helvetica").ok_or("stdfont")?;
    // nombre libre: «Texto 1», «Texto 2»…
    let mut used: Vec<String> = Vec::new();
    for p in 0..ed.page_count() {
        used.extend(list(ed, p, info).into_iter().map(|f| f.name));
    }
    let mut n = 1;
    let title = loop {
        let c = format!("{} {n}", kind.stem());
        if !used.iter().any(|u| *u == c) {
            break c;
        }
        n += 1;
    };
    let pid = ed.page_ref(page)?;
    let doc = ed.lo();
    let form = acroform(doc)?;
    let min = kind.default_size();
    let mut rect = rect;
    if rect[2] - rect[0] < 6.0 || rect[3] - rect[1] < 6.0 {
        rect = [rect[0], rect[1], rect[0] + min.0, rect[1] + min.1];
    }
    let mut d = Dictionary::new();
    d.set("Type", nobj("Annot"));
    d.set("Subtype", nobj("Widget"));
    d.set("Rect", nums(&info.rect_to_pdf(rect)));
    d.set("P", Object::Reference(pid));
    d.set("F", 4);
    let mut mk = Dictionary::new();
    mk.set("BC", nums(&[0.45, 0.45, 0.5]));
    mk.set("BG", nums(&[1.0, 1.0, 1.0]));
    if info.rot != 0 {
        mk.set("R", info.rot as i64 * 90);
    }
    d.set("MK", Object::Dictionary(mk));
    let multi = kind == FieldKind::Text && rect[3] - rect[1] > 34.0;
    let mut f = Field { index: 0, kind, name: title.clone(), value: String::new(), options: Vec::new(), multiline: multi, required: false, readonly: false, size: 0.0, on: "Yes".into(), rect };
    let mut parent: Option<ObjectId> = None;
    match kind {
        FieldKind::Text | FieldKind::Date => {
            d.set("FT", nobj("Tx"));
            d.set("Ff", if multi { 1 << 12 } else { 0 });
            d.set("V", string(""));
            if kind == FieldKind::Date {
                d.set("SlimeDate", Object::Boolean(true));
            }
        }
        FieldKind::Check => {
            d.set("FT", nobj("Btn"));
            d.set("V", nobj("Off"));
            d.set("AS", nobj("Off"));
            f.value = "Off".into();
        }
        FieldKind::Radio => {
            // las opciones nuevas se unen al último grupo creado aquí, para que solo se pueda marcar una
            let last = match doc.get_dictionary(form).ok().and_then(|x| x.get(b"Fields").ok()).map(|o| resolve(doc, o)) {
                Some(Object::Array(a)) => a.iter().rev().filter_map(|o| o.as_reference().ok()).find(|id| doc.get_dictionary(*id).map(|g| g.has(b"SlimeGroup")).unwrap_or(false)),
                _ => None,
            };
            let gid = match last {
                Some(id) => id,
                None => {
                    let mut g = Dictionary::new();
                    g.set("FT", nobj("Btn"));
                    // bits 15 (siempre una marcada) y 16 (opciones)
                    g.set("Ff", (1i64 << 15) | (1 << 14));
                    g.set("T", string(&title));
                    g.set("V", nobj("Off"));
                    g.set("Kids", Object::Array(Vec::new()));
                    g.set("SlimeGroup", Object::Boolean(true));
                    let id = doc.add_object(Object::Dictionary(g));
                    push_field(doc, form, id)?;
                    id
                }
            };
            let k = match doc.get_dictionary(gid).ok().and_then(|g| g.get(b"Kids").ok()) {
                Some(Object::Array(a)) => a.len() + 1,
                _ => 1,
            };
            f.on = format!("Op{k}");
            f.value = "Off".into();
            d.set("AS", nobj("Off"));
            d.set("Parent", Object::Reference(gid));
            parent = Some(gid);
        }
        FieldKind::Combo | FieldKind::List => {
            d.set("FT", nobj("Ch"));
            d.set("Ff", if kind == FieldKind::Combo { 1 << 17 } else { 0 });
            f.options = (1..=3).map(|i| format!("{} {i}", tr("Opción", "Option"))).collect();
            d.set("Opt", Object::Array(f.options.iter().map(|o| string(o)).collect()));
            d.set("V", string(""));
        }
        FieldKind::Sign => d.set("FT", nobj("Sig")),
    }
    if parent.is_none() {
        d.set("T", string(&title));
    }
    d.set("DA", string("/Helv 0 Tf 0 g"));
    let id = doc.add_object(Object::Dictionary(d));
    match parent {
        Some(g) => {
            if let Ok(Object::Array(a)) = doc.get_dictionary_mut(g).map_err(|e| e.to_string())?.get_mut(b"Kids") {
                a.push(Object::Reference(id));
            }
        }
        None => push_field(doc, form, id)?,
    }
    redraw(doc, id, &f, info, &widths)?;
    let mut l = annots(doc, pid);
    l.push(Object::Reference(id));
    let i = l.len() - 1;
    set_annots(doc, pid, l)?;
    Ok(i)
}

fn push_field(doc: &mut Document, form: ObjectId, id: ObjectId) -> Res<()> {
    let mut l = match doc.get_dictionary(form).ok().and_then(|x| x.get(b"Fields").ok()).map(|o| resolve(doc, o)) {
        Some(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    l.push(Object::Reference(id));
    doc.get_dictionary_mut(form).map_err(|e| e.to_string())?.set("Fields", Object::Array(l));
    Ok(())
}

/// Objeto que guarda el valor del campo: el propio widget o su padre.
fn owner(doc: &Document, id: ObjectId) -> ObjectId {
    let mut cur = id;
    for _ in 0..12 {
        let Ok(d) = doc.get_dictionary(cur) else { break };
        if d.has(b"T") {
            break;
        }
        match d.get(b"Parent").and_then(|o| o.as_reference()) {
            Ok(p) => cur = p,
            Err(_) => break,
        }
    }
    cur
}

/// Cambia el valor de un campo y lo vuelve a dibujar (con sus copias en otras páginas).
pub fn set_value(ed: &mut Editor, page: usize, f: &Field, value: &str, infos: &[PageInfo], std: StdWidths) -> Res<()> {
    let widths = std("Helvetica").ok_or("stdfont")?;
    let (_, id) = annot_id(ed, page, f.index)?;
    let own = owner(ed.lo_ref(), id);
    // todos los widgets del mismo campo
    let mut same: Vec<(usize, Field, ObjectId)> = Vec::new();
    for p in 0..ed.page_count() {
        let info = *infos.get(p).ok_or("page")?;
        for x in list(ed, p, &info).into_iter().filter(|x| x.name == f.name && x.kind == f.kind) {
            let (_, wid) = annot_id(ed, p, x.index)?;
            if owner(ed.lo_ref(), wid) == own {
                same.push((p, x, wid));
            }
        }
    }
    let doc = ed.lo();
    match f.kind {
        FieldKind::Check | FieldKind::Radio => {
            doc.get_dictionary_mut(own).map_err(|e| e.to_string())?.set("V", nobj(value));
            for (_, x, wid) in same {
                // cada opción solo se marca si es la elegida
                let st = if x.on == value { value } else { "Off" };
                doc.get_dictionary_mut(wid).map_err(|e| e.to_string())?.set("AS", nobj(st));
            }
        }
        FieldKind::Sign => return Err("sign".into()),
        _ => {
            let d = doc.get_dictionary_mut(own).map_err(|e| e.to_string())?;
            d.set("V", string(value));
            d.remove(b"I");
            for (p, mut x, wid) in same {
                x.value = value.to_string();
                redraw(doc, wid, &x, &infos[p], &widths)?;
            }
        }
    }
    Ok(())
}

/// Cambia el nombre, las opciones, la caja y las marcas de un campo.
pub fn update(ed: &mut Editor, page: usize, f: &Field, info: &PageInfo, std: StdWidths) -> Res<()> {
    let widths = std("Helvetica").ok_or("stdfont")?;
    let (_, id) = annot_id(ed, page, f.index)?;
    let doc = ed.lo();
    let own = owner(doc, id);
    let ff = inherited(doc, doc.get_dictionary(id).map_err(|e| e.to_string())?, b"Ff").as_ref().and_then(num).unwrap_or(0.0) as i64;
    let bit = |v: i64, b: i64, on: bool| if on { v | b } else { v & !b };
    let mut ff = bit(bit(ff, 1, f.readonly), 2, f.required);
    if f.kind == FieldKind::Text {
        ff = bit(ff, 1 << 12, f.multiline);
    }
    let d = doc.get_dictionary_mut(own).map_err(|e| e.to_string())?;
    // en un campo con padres solo se cambia la última parte del nombre
    d.set("T", string(f.name.rsplit('.').next().unwrap_or(&f.name)));
    d.set("Ff", ff);
    if matches!(f.kind, FieldKind::Combo | FieldKind::List) {
        d.set("Opt", Object::Array(f.options.iter().map(|o| string(o)).collect()));
    }
    let d = doc.get_dictionary_mut(id).map_err(|e| e.to_string())?;
    d.set("Rect", nums(&info.rect_to_pdf(f.rect)));
    if !matches!(f.kind, FieldKind::Check | FieldKind::Radio | FieldKind::Sign) {
        d.set("DA", string(&format!("/Helv {:.1} Tf 0 g", f.size)));
    }
    redraw(doc, id, f, info, &widths)
}

/// Elimina un campo de la página y del formulario.
pub fn delete(ed: &mut Editor, page: usize, index: usize) -> Res<()> {
    let (_, id) = annot_id(ed, page, index)?;
    crate::notes::delete(ed, page, index)?;
    let doc = ed.lo();
    let form = acroform(doc)?;
    let parent = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Parent").ok()).and_then(|o| o.as_reference().ok());
    let mut gone = vec![id];
    if let Some(p) = parent {
        let mut empty = false;
        if let Ok(Object::Array(a)) = doc.get_dictionary_mut(p).map_err(|e| e.to_string())?.get_mut(b"Kids") {
            a.retain(|o| o.as_reference().ok() != Some(id));
            empty = a.is_empty();
        }
        if empty {
            gone.push(p);
        }
    }
    let l = match doc.get_dictionary(form).ok().and_then(|x| x.get(b"Fields").ok()).map(|o| resolve(doc, o)) {
        Some(Object::Array(a)) => a.iter().filter(|o| !o.as_reference().map(|r| gone.contains(&r)).unwrap_or(false)).cloned().collect(),
        _ => Vec::new(),
    };
    doc.get_dictionary_mut(form).map_err(|e| e.to_string())?.set("Fields", Object::Array(l));
    Ok(())
}

/// Vacía todos los campos.
pub fn clear(ed: &mut Editor, infos: &[PageInfo], std: StdWidths) -> Res<usize> {
    let mut n = 0;
    for p in 0..ed.page_count() {
        let info = *infos.get(p).ok_or("page")?;
        for f in list(ed, p, &info) {
            let empty = if matches!(f.kind, FieldKind::Check | FieldKind::Radio) { "Off" } else { "" };
            if f.kind != FieldKind::Sign && f.value != empty {
                set_value(ed, p, &f, empty, infos, std)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------- visor

/// Campo en el que se está escribiendo.
#[derive(Clone, Debug)]
pub struct FieldEdit {
    pub page: usize,
    pub field: Field,
    pub text: String,
    pub focus: bool,
}

impl DocView {
    pub fn fields(&mut self) -> Rc<Vec<Vec<Field>>> {
        if let Some((rev, v)) = &self.fields_cache {
            if *rev == self.doc.revision {
                return v.clone();
            }
        }
        let v = Rc::new(self.doc.fields().unwrap_or_default());
        self.fields_cache = Some((self.doc.revision, v.clone()));
        v
    }

    #[allow(dead_code)]
    pub fn selected_field(&mut self) -> Option<(usize, Field)> {
        let (p, i) = self.sel_field?;
        self.fields().get(p)?.iter().find(|f| f.index == i).cloned().map(|f| (p, f))
    }
}

fn handles(r: Rect) -> [Pos2; 8] {
    [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom(), r.center_top(), r.center_bottom(), r.left_center(), r.right_center()]
}

fn resized(r: [f32; 4], h: u8, d: (f32, f32)) -> [f32; 4] {
    if h == 8 {
        return [r[0] + d.0, r[1] + d.1, r[2] + d.0, r[3] + d.1];
    }
    let m = 6.0;
    let mut r = r;
    if matches!(h, 0 | 2 | 6) { r[0] = (r[0] + d.0).min(r[2] - m); }
    if matches!(h, 1 | 3 | 7) { r[2] = (r[2] + d.0).max(r[0] + m); }
    if matches!(h, 0 | 1 | 4) { r[1] = (r[1] + d.1).min(r[3] - m); }
    if matches!(h, 2 | 3 | 5) { r[3] = (r[3] + d.1).max(r[1] + m); }
    r
}

/// Campos en el visor. `design`: se está editando el formulario (no rellenándolo).
#[allow(clippy::too_many_arguments)]
pub fn layer(ctx: &egui::Context, ui: &egui::Ui, dv: &mut DocView, shown: &[(usize, Rect)], scale: f32, view: Rect, resp: &egui::Response, cmds: &mut Vec<Cmd>, design: bool) -> bool {
    let all = dv.fields();
    if all.iter().all(|v| v.is_empty()) {
        dv.sel_field = None;
        return false;
    }
    let painter = ui.painter().with_clip_rect(view);
    let page_rect = |k: usize| shown.iter().find(|(p, _)| *p == k).map(|(_, r)| *r);
    let sc = |pr: Rect, r: [f32; 4]| Rect::from_min_max(pr.min + vec2(r[0], r[1]) * scale, pr.min + vec2(r[2], r[3]) * scale);
    let under = |pos: Pos2| -> Option<(usize, Field, Rect)> {
        let (k, pr) = shown.iter().find(|(_, r)| r.contains(pos))?;
        all.get(*k)?.iter().rev().map(|f| (*k, f.clone(), sc(*pr, f.rect))).find(|(_, _, r)| r.expand(1.0).contains(pos))
    };
    let blue = Color32::from_rgb(70, 130, 255);
    let hover = resp.hover_pos();

    // --- escribiendo en un campo
    if let Some(mut fe) = dv.field_edit.take() {
        let mut done = resp.clicked() || resp.drag_started();
        if let Some(pr) = page_rect(fe.page) {
            let r = sc(pr, fe.field.rect);
            let size = if fe.field.size > 0.0 { fe.field.size } else if fe.field.multiline { 11.0 } else { ((fe.field.rect[3] - fe.field.rect[1]) * 0.62).clamp(4.0, 12.0) };
            egui::Area::new(egui::Id::unique("field_edit")).order(egui::Order::Foreground).fixed_pos(r.min).constrain(false).show(ctx, |ui| {
                ui.set_clip_rect(view);
                ui.visuals_mut().override_text_color = Some(Color32::from_gray(20));
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(0xb9, 0xd3, 0xff);
                ui.visuals_mut().text_cursor.stroke = Stroke::new(1.5, Color32::from_gray(20));
                let font = theme::reg((size * scale * 0.96).clamp(6.0, 120.0));
                let frame = egui::Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.5, blue)).inner_margin(egui::Margin::symmetric(3, 0));
                let e = if fe.field.multiline { egui::TextEdit::multiline(&mut fe.text) } else { egui::TextEdit::singleline(&mut fe.text) };
                let e = ui.add(e.font(font).min_size(r.size()).desired_width(r.width() - 6.0).align(if fe.field.multiline { egui::Align2::LEFT_TOP } else { egui::Align2::LEFT_CENTER }).frame(frame));
                if std::mem::take(&mut fe.focus) {
                    e.request_focus();
                    // la fecha propuesta queda seleccionada: al teclear se sustituye
                    if fe.field.kind == FieldKind::Date {
                        let c = egui::text::CCursor::new;
                        let mut st = egui::text_edit::TextEditState::load(ui.ctx(), e.id).unwrap_or_default();
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(c(0), c(fe.text.chars().count()))));
                        st.store(ui.ctx(), e.id);
                    }
                } else if e.lost_focus() {
                    done = true;
                }
            });
        }
        if done {
            // Esc deja el campo como estaba
            if fe.text != fe.field.value && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                cmds.push(Cmd::FieldValue(fe.page, fe.field.index, fe.text.clone()));
            }
        } else {
            dv.field_edit = Some(fe);
        }
        return true;
    }

    // --- diseño: seleccionar, mover y cambiar de tamaño
    if design {
        for (k, pr) in shown {
            for f in all.get(*k).into_iter().flatten() {
                let r = sc(*pr, f.rect);
                if r.intersects(view) {
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(0x6a, 0x8f, 0xd8)), StrokeKind::Outside);
                    if r.height() > 11.0 && r.width() > 40.0 && f.value.is_empty() {
                        painter.with_clip_rect(r.intersect(view)).text(r.left_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, &f.name, theme::reg(11.0), Color32::from_rgb(90, 115, 170));
                    }
                }
            }
        }
        let sel = dv.sel_field.and_then(|(p, i)| all.get(p).and_then(|v| v.iter().find(|f| f.index == i)).map(|f| (p, f.clone())));
        if sel.is_none() {
            dv.sel_field = None;
        }
        let grab = |pos: Pos2| -> Option<(usize, usize, u8)> {
            let (p, f) = sel.as_ref()?;
            let r = sc(page_rect(*p)?, f.rect);
            handles(r).iter().position(|h| h.distance(pos) < 7.0).map(|h| (*p, f.index, h as u8))
        };
        if let Some(Drag::Field { page, index, handle, from, .. }) = dv.drag {
            let Some(pr) = page_rect(page) else { return true };
            let to = resp.interact_pointer_pos().map(|p| ((p.x - pr.min.x) / scale, (p.y - pr.min.y) / scale)).unwrap_or(from);
            if let Some(f) = all.get(page).and_then(|v| v.iter().find(|f| f.index == index)) {
                let r = resized(f.rect, handle, (to.0 - from.0, to.1 - from.1));
                let q = sc(pr, r);
                painter.rect_filled(q, 0.0, Color32::from_rgba_unmultiplied(60, 120, 255, 40));
                painter.rect_stroke(q, 0.0, Stroke::new(1.5, blue), StrokeKind::Outside);
                if resp.drag_stopped() {
                    dv.drag = None;
                    if r != f.rect {
                        cmds.push(Cmd::FieldSet(page, Box::new(Field { rect: r, ..f.clone() })));
                    }
                }
            } else {
                dv.drag = None;
            }
            return true;
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let o = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some(o) = o {
                if let Some((page, index, handle)) = grab(o).or_else(|| under(o).map(|(p, f, _)| (p, f.index, 8))) {
                    if let Some(pr) = page_rect(page) {
                        let pt = ((o.x - pr.min.x) / scale, (o.y - pr.min.y) / scale);
                        dv.sel_field = Some((page, index));
                        dv.drag = Some(Drag::Field { page, index, handle, from: pt, to: pt });
                        return true;
                    }
                }
            }
        }
        if let Some((p, f)) = &sel {
            if let Some(pr) = page_rect(*p) {
                let r = sc(pr, f.rect);
                painter.rect_stroke(r, 0.0, Stroke::new(1.5, blue), StrokeKind::Outside);
                for h in handles(r) {
                    painter.circle_filled(h, 4.0, Color32::WHITE);
                    painter.circle_stroke(h, 4.0, Stroke::new(1.5, blue));
                }
            }
        }
        if let Some(pos) = hover {
            if let Some((_, _, h)) = grab(pos) {
                use egui::CursorIcon as C;
                ctx.set_cursor_icon([C::ResizeNwSe, C::ResizeNeSw, C::ResizeNeSw, C::ResizeNwSe, C::ResizeVertical, C::ResizeVertical, C::ResizeHorizontal, C::ResizeHorizontal][h as usize]);
            } else if under(pos).is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::Move);
            }
        }
        if resp.clicked() {
            match resp.interact_pointer_pos().and_then(under) {
                Some((p, f, _)) => {
                    dv.sel_field = Some((p, f.index));
                    dv.show_props = true;
                    return true;
                }
                None => dv.sel_field = None,
            }
        }
        return false;
    }
    dv.sel_field = None;

    // --- rellenar
    if let Some((_, f, r)) = hover.and_then(under).filter(|x| !x.1.readonly) {
        ctx.set_cursor_icon(if matches!(f.kind, FieldKind::Text | FieldKind::Date) { egui::CursorIcon::Text } else { egui::CursorIcon::PointingHand });
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, blue), StrokeKind::Outside);
    }
    if resp.clicked() {
        if let Some((p, f, _)) = resp.interact_pointer_pos().and_then(under).filter(|x| !x.1.readonly) {
            match f.kind {
                FieldKind::Text | FieldKind::Date => {
                    // una fecha vacía propone la de hoy
                    let text = if f.kind == FieldKind::Date && f.value.is_empty() { chrono::Local::now().format("%d/%m/%Y").to_string() } else { f.value.clone() };
                    dv.field_edit = Some(FieldEdit { page: p, text, field: f, focus: true });
                }
                FieldKind::Check => cmds.push(Cmd::FieldValue(p, f.index, if f.checked() { "Off".into() } else { f.on.clone() })),
                FieldKind::Radio => {
                    if !f.checked() {
                        cmds.push(Cmd::FieldValue(p, f.index, f.on.clone()));
                    }
                }
                FieldKind::Combo | FieldKind::List => dv.field_menu = Some((p, f)),
                FieldKind::Sign => cmds.push(Cmd::SignField(p, f.rect)),
            }
            return true;
        }
    }
    // --- opciones de un desplegable
    if let Some((p, f)) = dv.field_menu.clone() {
        let Some(pr) = page_rect(p) else {
            dv.field_menu = None;
            return false;
        };
        let r = sc(pr, f.rect);
        let area = egui::Area::new(egui::Id::unique("field_menu")).order(egui::Order::Foreground).fixed_pos(pos2(r.min.x, r.max.y + 2.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(r.width().max(120.0));
                egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                    for o in &f.options {
                        if ui.selectable_label(*o == f.value, o).clicked() {
                            cmds.push(Cmd::FieldValue(p, f.index, o.clone()));
                            dv.field_menu = None;
                        }
                    }
                    if f.options.is_empty() {
                        ui.label(tr("Sin opciones", "No options"));
                    }
                });
            });
        });
        let out = ctx.input(|i| i.pointer.any_pressed()) && !hover.map(|h| area.response.rect.contains(h)).unwrap_or(false) && !resp.clicked();
        if (out && !area.response.contains_pointer()) || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            dv.field_menu = None;
        }
        return true;
    }
    false
}
