//! Herramientas que trabajan sobre el documento entero, con lopdf y sin interfaz: enlaces,
//! marcadores, etiquetas y tamaño de página, aplanar, comprimir, quitar datos ocultos,
//! censurar y cifrar. Los diálogos que las usan están en `toolsui.rs`.

use crate::engine::{PageInfo, Res};
use crate::notes::{annots, dict, name, num, resolve, set_annots, string, text_of};
use crate::pagedecor::{add_ops, add_xobject, contents};
use crate::pdfedit::{Editor, OcrLine, OcrWord, StdWidths};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{HashMap, HashSet};

fn nobj(s: &str) -> Object {
    Object::Name(s.as_bytes().to_vec())
}

fn nums(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|x| Object::Real(*x)).collect())
}

fn floats(doc: &Document, d: &Dictionary, key: &[u8]) -> Vec<f32> {
    match d.get(key).map(|o| resolve(doc, o)) {
        Ok(Object::Array(a)) => a.iter().filter_map(|o| num(resolve(doc, o))).collect(),
        _ => Vec::new(),
    }
}

fn catalog(doc: &Document) -> Res<ObjectId> {
    doc.trailer.get(b"Root").and_then(|o| o.as_reference()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- destinos

/// Página y altura a la que lleva un destino (directo, con nombre o en una acción GoTo).
fn dest_page(doc: &Document, pages: &HashMap<ObjectId, usize>, o: &Object, depth: usize) -> Option<(usize, Option<f32>)> {
    if depth > 6 {
        return None;
    }
    match resolve(doc, o) {
        Object::Array(a) => {
            let p = match a.first()? {
                Object::Reference(id) => *pages.get(id)?,
                other => num(other)? as usize,
            };
            // [página /XYZ x y zoom], [página /FitH y]
            let y = match a.get(1).and_then(|o| o.as_name().ok()) {
                Some(b"XYZ") => a.get(3).and_then(num),
                Some(b"FitH" | b"FitBH") => a.get(2).and_then(num),
                _ => None,
            };
            Some((p, y))
        }
        Object::Dictionary(d) => match d.get(b"D") {
            Ok(x) => dest_page(doc, pages, x, depth + 1),
            _ => None,
        },
        Object::Name(n) | Object::String(n, _) => {
            let root = doc.get_dictionary(catalog(doc).ok()?).ok()?;
            if let Some(x) = root.get(b"Dests").ok().and_then(|o| dict(doc, o)).and_then(|d| d.get(n).ok()) {
                return dest_page(doc, pages, x, depth + 1);
            }
            let tree = root.get(b"Names").ok().and_then(|o| dict(doc, o))?.get(b"Dests").ok()?;
            let x = name_tree(doc, tree, n, 0)?;
            dest_page(doc, pages, &x, depth + 1)
        }
        _ => None,
    }
}

fn name_tree(doc: &Document, node: &Object, key: &[u8], depth: usize) -> Option<Object> {
    if depth > 20 {
        return None;
    }
    let d = dict(doc, node)?;
    if let Ok(Object::Array(a)) = d.get(b"Names").map(|o| resolve(doc, o)) {
        for c in a.chunks_exact(2) {
            if matches!(resolve(doc, &c[0]), Object::String(s, _) if s == key) {
                return Some(c[1].clone());
            }
        }
    }
    if let Ok(Object::Array(a)) = d.get(b"Kids").map(|o| resolve(doc, o)) {
        return a.iter().find_map(|k| name_tree(doc, k, key, depth + 1));
    }
    None
}

fn page_map(ed: &Editor) -> HashMap<ObjectId, usize> {
    (0..ed.page_count()).filter_map(|i| ed.page_ref(i).ok().map(|id| (id, i))).collect()
}

// ---------------------------------------------------------------- enlaces

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(String),
    Page(usize),
    /// Otra cosa (abrir un archivo, un guion…): se muestra pero no se sigue.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub index: usize,
    /// Caja en pantalla de la página.
    pub rect: [f32; 4],
    pub target: Target,
}

fn disp(info: &PageInfo, r: &[f32]) -> [f32; 4] {
    let (a, b) = (info.to_disp(r[0], r[1]), info.to_disp(r[2], r[3]));
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

pub fn links(ed: &Editor, page: usize, info: &PageInfo) -> Vec<Link> {
    let doc = ed.lo_ref();
    let Ok(pid) = ed.page_ref(page) else { return Vec::new() };
    let map = page_map(ed);
    let mut out = Vec::new();
    for (index, o) in annots(doc, pid).iter().enumerate() {
        let Some(d) = dict(doc, o).filter(|d| name(d, b"Subtype") == b"Link") else { continue };
        let r = floats(doc, d, b"Rect");
        if r.len() != 4 {
            continue;
        }
        let act = d.get(b"A").ok().and_then(|o| dict(doc, o));
        let target = match act.map(|a| (name(a, b"S").to_vec(), a)) {
            Some((s, a)) if s == b"URI" => Target::Url(a.get(b"URI").map(|o| text_of(resolve(doc, o))).unwrap_or_default()),
            Some((s, a)) if s == b"GoTo" => a.get(b"D").ok().and_then(|x| dest_page(doc, &map, x, 0)).map(|p| Target::Page(p.0)).unwrap_or(Target::Other),
            Some(_) => Target::Other,
            None => d.get(b"Dest").ok().and_then(|x| dest_page(doc, &map, x, 0)).map(|p| Target::Page(p.0)).unwrap_or(Target::Other),
        };
        out.push(Link { index, rect: disp(info, &r), target });
    }
    out
}

/// Pone un enlace en una zona de la página, o cambia el que ya hay (`index`).
pub fn put_link(ed: &mut Editor, page: usize, index: Option<usize>, rect: [f32; 4], target: &Target) -> Res<()> {
    let pid = ed.page_ref(page)?;
    let dest = match target {
        Target::Page(p) => Some(ed.page_ref(*p)?),
        _ => None,
    };
    let existing = match index {
        Some(i) => Some(crate::notes::annot_id(ed, page, i)?.1),
        None => None,
    };
    let doc = ed.lo();
    let mut a = Dictionary::new();
    match (target, dest) {
        (Target::Url(u), _) => {
            a.set("S", nobj("URI"));
            a.set("URI", string(u));
        }
        (_, Some(id)) => {
            a.set("S", nobj("GoTo"));
            a.set("D", Object::Array(vec![Object::Reference(id), nobj("Fit")]));
        }
        _ => return Err("link".into()),
    }
    if let Some(id) = existing {
        let d = doc.get_dictionary_mut(id).map_err(|e| e.to_string())?;
        d.remove(b"Dest");
        d.set("A", Object::Dictionary(a));
        return Ok(());
    }
    let mut d = Dictionary::new();
    d.set("Type", nobj("Annot"));
    d.set("Subtype", nobj("Link"));
    d.set("Rect", nums(&rect));
    d.set("Border", Object::Array(vec![0.into(), 0.into(), 0.into()]));
    d.set("A", Object::Dictionary(a));
    d.set("P", Object::Reference(pid));
    d.set("F", 4);
    let id = doc.add_object(Object::Dictionary(d));
    let mut l = annots(doc, pid);
    l.push(Object::Reference(id));
    set_annots(doc, pid, l)
}

// ---------------------------------------------------------------- marcadores

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub title: String,
    pub level: usize,
    pub page: Option<usize>,
    /// Destino o acción original: se conserva tal cual mientras no se cambie.
    raw: Option<(Vec<u8>, Object)>,
}

impl Bookmark {
    pub fn new(title: String, level: usize, page: usize) -> Self {
        Bookmark { title, level, page: Some(page), raw: None }
    }

    pub fn aim(&mut self, page: usize) {
        self.page = Some(page);
        self.raw = None;
    }
}

pub fn bookmarks(ed: &Editor) -> Vec<Bookmark> {
    let doc = ed.lo_ref();
    let map = page_map(ed);
    let mut out = Vec::new();
    let Some(root) = catalog(doc).ok().and_then(|id| doc.get_dictionary(id).ok()) else { return out };
    let Some(top) = root.get(b"Outlines").ok().and_then(|o| dict(doc, o)) else { return out };
    let mut seen: HashSet<ObjectId> = HashSet::new();
    // recorrido en profundidad con una pila propia: (elemento, nivel)
    let mut stack: Vec<(ObjectId, usize)> = top.get(b"First").ok().and_then(|o| o.as_reference().ok()).map(|id| (id, 0)).into_iter().collect();
    while let Some((id, level)) = stack.pop() {
        if !seen.insert(id) || out.len() > 20_000 {
            continue;
        }
        let Ok(d) = doc.get_dictionary(id) else { continue };
        if let Ok(n) = d.get(b"Next").and_then(|o| o.as_reference()) {
            stack.push((n, level));
        }
        if let Ok(c) = d.get(b"First").and_then(|o| o.as_reference()) {
            stack.push((c, level + 1));
        }
        let raw = [b"Dest".as_slice(), b"A"].into_iter().find_map(|k| d.get(k).ok().map(|o| (k.to_vec(), o.clone())));
        let page = raw.as_ref().and_then(|(_, o)| dest_page(doc, &map, o, 0)).map(|p| p.0);
        out.push(Bookmark { title: d.get(b"Title").map(|o| text_of(resolve(doc, o))).unwrap_or_default(), level, page, raw });
    }
    out
}

/// Reescribe todos los marcadores del documento.
pub fn set_bookmarks(ed: &mut Editor, list: &[Bookmark]) -> Res<()> {
    let refs: Vec<Option<ObjectId>> = list.iter().map(|b| b.page.and_then(|p| ed.page_ref(p).ok())).collect();
    let doc = ed.lo();
    let root = catalog(doc)?;
    if list.is_empty() {
        doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.remove(b"Outlines");
        return Ok(());
    }
    let top = doc.add_object(Object::Dictionary(Dictionary::new()));
    let ids: Vec<ObjectId> = list.iter().map(|_| doc.add_object(Object::Dictionary(Dictionary::new()))).collect();
    // el padre de cada uno: el anterior de nivel inferior
    let mut parent: Vec<Option<usize>> = Vec::new();
    for (i, b) in list.iter().enumerate() {
        parent.push((0..i).rev().find(|j| list[*j].level < b.level));
    }
    let kids = |p: Option<usize>| -> Vec<usize> { (0..list.len()).filter(|i| parent[*i] == p).collect() };
    for (i, b) in list.iter().enumerate() {
        let mut d = Dictionary::new();
        d.set("Title", string(&b.title));
        d.set("Parent", Object::Reference(parent[i].map(|p| ids[p]).unwrap_or(top)));
        let sib = kids(parent[i]);
        let at = sib.iter().position(|k| *k == i).unwrap_or(0);
        if at > 0 {
            d.set("Prev", Object::Reference(ids[sib[at - 1]]));
        }
        if at + 1 < sib.len() {
            d.set("Next", Object::Reference(ids[sib[at + 1]]));
        }
        let c = kids(Some(i));
        if let (Some(a), Some(z)) = (c.first(), c.last()) {
            d.set("First", Object::Reference(ids[*a]));
            d.set("Last", Object::Reference(ids[*z]));
            d.set("Count", c.len() as i64);
        }
        match (&b.raw, refs[i]) {
            (Some((k, o)), _) => d.set(k.clone(), o.clone()),
            (None, Some(id)) => d.set("Dest", Object::Array(vec![Object::Reference(id), nobj("Fit")])),
            _ => {}
        }
        doc.objects.insert(ids[i], Object::Dictionary(d));
    }
    let c = kids(None);
    let mut t = Dictionary::new();
    t.set("Type", nobj("Outlines"));
    t.set("First", Object::Reference(ids[c[0]]));
    t.set("Last", Object::Reference(ids[*c.last().unwrap_or(&0)]));
    t.set("Count", c.len() as i64);
    doc.objects.insert(top, Object::Dictionary(t));
    doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.set("Outlines", Object::Reference(top));
    Ok(())
}

// ---------------------------------------------------------------- etiquetas y tamaño de página

/// Numeración que se ve: a partir de `from`, con ese estilo («D», «r», «R», «a», «A» o vacío),
/// prefijo y primer número. Las páginas anteriores conservan la suya.
pub fn set_labels(ed: &mut Editor, from: usize, style: &str, prefix: &str, start: usize) -> Res<()> {
    let doc = ed.lo();
    let root = catalog(doc)?;
    // se leen las secciones que ya hay (solo si están en una lista sencilla)
    let mut sections: Vec<(i64, Object)> = Vec::new();
    if let Some(Object::Array(a)) = doc.get_dictionary(root).ok().and_then(|r| r.get(b"PageLabels").ok()).and_then(|o| dict(doc, o)).and_then(|d| d.get(b"Nums").ok()).map(|o| resolve(doc, o)) {
        for c in a.chunks_exact(2) {
            if let Some(k) = num(&c[0]) {
                sections.push((k as i64, c[1].clone()));
            }
        }
    }
    sections.retain(|s| s.0 < from as i64);
    if sections.is_empty() && from > 0 {
        let mut d = Dictionary::new();
        d.set("S", nobj("D"));
        sections.push((0, Object::Dictionary(d)));
    }
    let mut d = Dictionary::new();
    if !style.is_empty() {
        d.set("S", nobj(style));
    }
    if !prefix.is_empty() {
        d.set("P", string(prefix));
    }
    d.set("St", start.max(1) as i64);
    sections.push((from as i64, Object::Dictionary(d)));
    let mut l = Dictionary::new();
    l.set("Nums", Object::Array(sections.into_iter().flat_map(|(k, o)| [Object::Integer(k), o]).collect()));
    doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.set("PageLabels", Object::Dictionary(l));
    Ok(())
}

/// Aplica `p → p·s + t` a las coordenadas de una anotación.
fn shift_annot(doc: &mut Document, id: ObjectId, s: f32, t: (f32, f32)) {
    let Ok(d) = doc.get_dictionary(id) else { return };
    let mut d = d.clone();
    let map = |o: &Object| -> Object {
        let conv = |a: &Vec<Object>| Object::Array(a.iter().enumerate().map(|(i, v)| num(v).map(|v| Object::Real(v * s + if i % 2 == 0 { t.0 } else { t.1 })).unwrap_or(v.clone())).collect());
        match o {
            Object::Array(a) if a.iter().any(|x| matches!(x, Object::Array(_))) => Object::Array(a.iter().map(|x| if let Object::Array(v) = x { conv(v) } else { x.clone() }).collect()),
            Object::Array(a) => conv(a),
            other => other.clone(),
        }
    };
    for k in ["Rect", "QuadPoints", "L", "Vertices", "InkList", "SlimePts", "CL"] {
        if let Ok(o) = d.get(k.as_bytes()).map(|o| resolve(doc, o).clone()) {
            d.set(k, map(&o));
        }
    }
    doc.objects.insert(id, Object::Dictionary(d));
}

/// Cambia el papel de varias páginas a `w` × `h` puntos (tal como se ven). Con `scale` el
/// contenido se ajusta al papel nuevo; si no, se deja a su tamaño, centrado.
pub fn resize_pages(ed: &mut Editor, pages: &[usize], infos: &[PageInfo], w: f32, h: f32, scale: bool) -> Res<()> {
    for &p in pages {
        let info = *infos.get(p).ok_or("page")?;
        let pid = ed.page_ref(p)?;
        // medidas de la página sin su giro
        let odd = info.rot % 2 == 1;
        let (nw, nh) = if odd { (h, w) } else { (w, h) };
        let (ow, oh) = if odd { (info.h, info.w) } else { (info.w, info.h) };
        let s = if scale { (nw / ow).min(nh / oh) } else { 1.0 };
        let t = ((nw - ow * s) / 2.0 - info.ox * s, (nh - oh * s) / 2.0 - info.oy * s);
        let ids: Vec<ObjectId> = (0..annots(ed.lo_ref(), pid).len()).filter_map(|i| crate::notes::annot_id(ed, p, i).ok()).map(|x| x.1).collect();
        let doc = ed.lo();
        for id in ids {
            shift_annot(doc, id, s, t);
        }
        // el contenido se envuelve con la escala y el desplazamiento
        let mut list = contents(doc, pid);
        let a = doc.add_object(Stream::new(Dictionary::new(), format!("q {s:.6} 0 0 {s:.6} {:.3} {:.3} cm\n", t.0, t.1).into_bytes()));
        let z = doc.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec()));
        list.insert(0, Object::Reference(a));
        list.push(Object::Reference(z));
        let d = doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?;
        d.set("Contents", Object::Array(list));
        d.set("MediaBox", nums(&[0.0, 0.0, nw, nh]));
        for k in ["CropBox", "TrimBox", "BleedBox", "ArtBox"] {
            d.remove(k.as_bytes());
        }
        // una caja de recorte heredada seguiría mandando
        d.set("CropBox", nums(&[0.0, 0.0, nw, nh]));
    }
    Ok(())
}

// ---------------------------------------------------------------- aplanar

/// Dibujo normal de una anotación: el formulario, o el del estado activo.
fn appearance(doc: &Document, d: &Dictionary) -> Option<ObjectId> {
    let n = dict(doc, d.get(b"AP").ok()?)?.get(b"N").ok()?;
    if let Object::Reference(id) = n {
        if matches!(doc.get_object(*id), Ok(Object::Stream(_))) {
            return Some(*id);
        }
    }
    dict(doc, n)?.get(name(d, b"AS")).ok()?.as_reference().ok()
}

/// Pasa al contenido de la página los comentarios y los campos de formulario: quedan
/// dibujados y ya no se pueden cambiar. Las notas y los enlaces siguen como estaban.
pub fn flatten(ed: &mut Editor) -> Res<usize> {
    let mut n = 0;
    for p in 0..ed.page_count() {
        let pid = ed.page_ref(p)?;
        let doc = ed.lo();
        let list = annots(doc, pid);
        let mut keep = Vec::new();
        for o in &list {
            let Some(d) = dict(doc, o).cloned() else { continue };
            let sub = name(&d, b"Subtype").to_vec();
            if matches!(sub.as_slice(), b"Link" | b"Text" | b"Popup") {
                keep.push(o.clone());
                continue;
            }
            let flags = d.get(b"F").ok().and_then(num).unwrap_or(0.0) as i64;
            let r = floats(doc, &d, b"Rect");
            let Some(ap) = appearance(doc, &d).filter(|_| flags & 0x22 == 0 && r.len() == 4) else {
                // oculta o sin dibujo: un campo vacío desaparece; lo demás se conserva
                if sub != b"Widget" {
                    keep.push(o.clone());
                }
                continue;
            };
            let Ok(Object::Stream(f)) = doc.get_object(ap) else { continue };
            let (b, m) = (floats(doc, &f.dict, b"BBox"), floats(doc, &f.dict, b"Matrix"));
            if b.len() != 4 {
                continue;
            }
            let m = if m.len() == 6 { m } else { vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
            // la caja del dibujo, ya transformada, se lleva al rectángulo de la anotación
            let pts: Vec<(f32, f32)> = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].iter().map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])).collect();
            let lo = pts.iter().fold((f32::MAX, f32::MAX), |a, q| (a.0.min(q.0), a.1.min(q.1)));
            let hi = pts.iter().fold((f32::MIN, f32::MIN), |a, q| (a.0.max(q.0), a.1.max(q.1)));
            let (sx, sy) = ((r[2] - r[0]).abs() / (hi.0 - lo.0).max(0.001), (r[3] - r[1]).abs() / (hi.1 - lo.1).max(0.001));
            let (tx, ty) = (r[0].min(r[2]) - lo.0 * sx, r[1].min(r[3]) - lo.1 * sy);
            if let Ok(Object::Stream(f)) = doc.get_object_mut(ap) {
                f.dict.set("Type", nobj("XObject"));
                f.dict.set("Subtype", nobj("Form"));
            }
            let name = add_xobject(doc, pid, ap)?;
            add_ops(doc, pid, format!("q {sx:.6} 0 0 {sy:.6} {tx:.3} {ty:.3} cm /{name} Do Q"), true, None)?;
            n += 1;
        }
        if keep.len() != list.len() {
            set_annots(doc, pid, keep)?;
        }
    }
    let doc = ed.lo();
    let root = catalog(doc)?;
    doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.remove(b"AcroForm");
    Ok(n)
}

// ---------------------------------------------------------------- comprimir

/// Reduce las imágenes a `max` píxeles de lado y las vuelve a comprimir como JPEG, y guarda
/// el documento con los objetos agrupados. Devuelve los bytes nuevos.
pub fn compress(bytes: &[u8], max: u32, quality: u8) -> Res<Vec<u8>> {
    let mut doc = Document::load_mem(bytes).map_err(|e| e.to_string())?;
    if doc.is_encrypted() {
        return Err("encrypted".into());
    }
    let ids: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| matches!(o, Object::Stream(s) if name(&s.dict, b"Subtype") == b"Image" && !s.dict.has(b"ImageMask"))).map(|(id, _)| *id).collect();
    // las máscaras se dejan como están: con JPEG les saldrían bordes sucios
    let masks: HashSet<ObjectId> = doc.objects.values().filter_map(|o| if let Object::Stream(s) = o { s.dict.get(b"SMask").ok().and_then(|m| m.as_reference().ok()) } else { None }).collect();
    for id in ids.into_iter().filter(|i| !masks.contains(i)) {
        let Ok(Object::Stream(s)) = doc.get_object(id) else { continue };
        let old = s.content.len();
        if old < 8_000 || s.dict.has(b"Mask") || s.dict.has(b"Decode") {
            continue;
        }
        let (w, h) = (s.dict.get(b"Width").ok().and_then(num).unwrap_or(0.0) as u32, s.dict.get(b"Height").ok().and_then(num).unwrap_or(0.0) as u32);
        let filters: Vec<Vec<u8>> = match s.dict.get(b"Filter").map(|o| resolve(&doc, o)) {
            Ok(Object::Name(n)) => vec![n.clone()],
            Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_name().ok().map(|n| n.to_vec())).collect(),
            _ => Vec::new(),
        };
        let comps = match s.dict.get(b"ColorSpace").map(|o| resolve(&doc, o)) {
            Ok(Object::Name(n)) if n == b"DeviceRGB" => 3,
            Ok(Object::Name(n)) if n == b"DeviceGray" => 1,
            Ok(Object::Array(a)) if a.first().and_then(|o| o.as_name().ok()) == Some(b"ICCBased") => match a.get(1).map(|o| resolve(&doc, o)) {
                Some(Object::Stream(p)) => p.dict.get(b"N").ok().and_then(num).unwrap_or(0.0) as u32,
                _ => 0,
            },
            _ => 0,
        };
        if comps != 1 && comps != 3 {
            continue;
        }
        let img = if filters.len() == 1 && filters[0] == b"DCTDecode" {
            image::load_from_memory_with_format(&s.content, image::ImageFormat::Jpeg).ok()
        } else if filters.iter().all(|f| f == b"FlateDecode") && s.dict.get(b"BitsPerComponent").ok().and_then(num) == Some(8.0) {
            let raw = if filters.is_empty() { Some(s.content.clone()) } else { s.decompressed_content().ok() };
            raw.filter(|r| r.len() >= (w * h * comps) as usize).and_then(|mut r| {
                r.truncate((w * h * comps) as usize);
                if comps == 3 { image::RgbImage::from_raw(w, h, r).map(image::DynamicImage::ImageRgb8) } else { image::GrayImage::from_raw(w, h, r).map(image::DynamicImage::ImageLuma8) }
            })
        } else {
            None
        };
        let Some(mut img) = img else { continue };
        if img.color().channel_count() as u32 != comps {
            continue;
        }
        if img.width().max(img.height()) > max {
            img = img.resize(max, max, image::imageops::FilterType::Triangle);
        }
        let (nw, nh) = (img.width(), img.height());
        let mut jpg = Vec::new();
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, quality);
        if img.write_with_encoder(enc).is_err() || jpg.len() as f32 > old as f32 * 0.92 {
            continue;
        }
        if let Ok(Object::Stream(s)) = doc.get_object_mut(id) {
            s.dict.set("Width", nw as i64);
            s.dict.set("Height", nh as i64);
            s.dict.set("BitsPerComponent", 8);
            s.dict.set("Filter", nobj("DCTDecode"));
            s.dict.remove(b"DecodeParms");
            s.set_content(jpg);
            s.allows_compression = false;
        }
    }
    doc.prune_objects();
    doc.compress();
    let mut out = Vec::new();
    doc.save_modern(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

// ---------------------------------------------------------------- datos ocultos

#[derive(Clone, Copy, Debug)]
pub struct Clean {
    pub meta: bool,
    pub files: bool,
    pub scripts: bool,
    pub comments: bool,
    pub marks: bool,
}

/// Quita datos que no se ven al leer el documento.
pub fn clean(ed: &mut Editor, c: Clean) -> Res<()> {
    let pids: Vec<ObjectId> = (0..ed.page_count()).filter_map(|p| ed.page_ref(p).ok()).collect();
    let doc = ed.lo();
    let root = catalog(doc)?;
    let mut names = doc.get_dictionary(root).ok().and_then(|r| r.get(b"Names").ok()).and_then(|o| dict(doc, o)).cloned();
    if c.meta {
        doc.trailer.remove(b"Info");
        let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
        for id in ids {
            match doc.get_object_mut(id) {
                Ok(Object::Dictionary(d)) => {
                    d.remove(b"Metadata");
                    d.remove(b"PieceInfo");
                    d.remove(b"LastModified");
                    d.remove(b"Thumb");
                }
                Ok(Object::Stream(s)) => {
                    s.dict.remove(b"Metadata");
                    s.dict.remove(b"PieceInfo");
                }
                _ => {}
            }
        }
    }
    if c.scripts {
        if let Some(n) = names.as_mut() {
            n.remove(b"JavaScript");
        }
        let r = doc.get_dictionary_mut(root).map_err(|e| e.to_string())?;
        r.remove(b"OpenAction");
        r.remove(b"AA");
        for p in &pids {
            if let Ok(d) = doc.get_dictionary_mut(*p) {
                d.remove(b"AA");
            }
        }
    }
    if c.files {
        if let Some(n) = names.as_mut() {
            n.remove(b"EmbeddedFiles");
        }
        doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.remove(b"AF");
    }
    if c.marks {
        doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.remove(b"Outlines");
    }
    if let Some(n) = names {
        doc.get_dictionary_mut(root).map_err(|e| e.to_string())?.set("Names", Object::Dictionary(n));
    }
    if c.comments || c.files {
        for p in pids {
            let l = annots(doc, p);
            let keep: Vec<Object> = l
                .iter()
                .filter(|o| {
                    let s = dict(doc, o).map(|d| name(d, b"Subtype").to_vec()).unwrap_or_default();
                    let file = s == b"FileAttachment";
                    let comment = !matches!(s.as_slice(), b"Link" | b"Widget" | b"FileAttachment");
                    !((c.files && file) || (c.comments && comment))
                })
                .cloned()
                .collect();
            if keep.len() != l.len() {
                set_annots(doc, p, keep)?;
            }
        }
    }
    doc.prune_objects();
    Ok(())
}

// ---------------------------------------------------------------- censura

/// Página convertida en imagen, con las zonas `rects` (pantalla) tapadas en negro. El texto
/// que queda fuera de ellas se vuelve a poner como capa invisible, para seguir buscando.
pub struct Raster {
    pub page: usize,
    pub image: image::RgbaImage,
    pub rects: Vec<[f32; 4]>,
    pub chars: std::rc::Rc<Vec<crate::engine::CharBox>>,
}

/// Sustituye cada página por su imagen. De lo que había dentro no queda nada en el archivo.
pub fn rasterize(ed: &mut Editor, pages: Vec<Raster>, infos: &[PageInfo], std: StdWidths) -> Res<()> {
    for mut r in pages {
        let info = *infos.get(r.page).ok_or("page")?;
        let (kx, ky) = (r.image.width() as f32 / info.w, r.image.height() as f32 / info.h);
        for q in &r.rects {
            let (x0, y0) = ((q[0] * kx).floor().max(0.0) as u32, (q[1] * ky).floor().max(0.0) as u32);
            let (x1, y1) = (((q[2] * kx).ceil() as u32).min(r.image.width()), ((q[3] * ky).ceil() as u32).min(r.image.height()));
            for y in y0..y1 {
                for x in x0..x1 {
                    r.image.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
                }
            }
        }
        let touches = |c: &[f32; 4]| r.rects.iter().any(|q| c[0] < q[2] && c[2] > q[0] && c[1] < q[3] && c[3] > q[1]);
        let pid = ed.page_ref(r.page)?;
        let doc = ed.lo();
        // fuera el contenido, sus recursos y todo lo que pudiera guardar el texto original
        let keep: Vec<Object> = annots(doc, pid)
            .into_iter()
            .filter(|o| {
                let Some(d) = dict(doc, o) else { return false };
                let q = floats(doc, d, b"Rect");
                // los comentarios y campos ya están en la imagen; se conservan los enlaces limpios
                name(d, b"Subtype") == b"Link" && q.len() == 4 && !touches(&disp(&info, &q))
            })
            .collect();
        set_annots(doc, pid, keep)?;
        let d = doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?;
        d.set("Contents", Object::Array(Vec::new()));
        d.set("Resources", Object::Dictionary(Dictionary::new()));
        for k in ["Thumb", "PieceInfo", "Metadata", "StructParents", "AA"] {
            d.remove(k.as_bytes());
        }
        crate::pagedecor::add_image(ed, r.page, [0.0, 0.0, info.w, info.h], &image::DynamicImage::ImageRgba8(r.image), &info)?;
        let lines = text_layer(&info, &r.chars, &touches);
        if !lines.is_empty() {
            ed.add_ocr(r.page, &lines, 1, info.rot, std)?;
        }
    }
    let doc = ed.lo();
    let root = catalog(doc)?;
    if let Ok(d) = doc.get_dictionary_mut(root) {
        // la estructura accesible puede repetir el texto de la página
        d.remove(b"StructTreeRoot");
        d.remove(b"MarkInfo");
    }
    doc.prune_objects();
    Ok(())
}

/// Palabras de la página que no tocan las zonas censuradas.
fn text_layer(info: &PageInfo, chars: &[crate::engine::CharBox], touches: &dyn Fn(&[f32; 4]) -> bool) -> Vec<OcrLine> {
    let mut words: Vec<(String, [f32; 4])> = Vec::new();
    let mut cur: Option<(String, [f32; 4])> = None;
    for c in chars {
        let blank = c.s.trim().is_empty() || c.r[2] - c.r[0] <= 0.01;
        let far = cur.as_ref().map(|w| (c.r[1] - w.1[1]).abs() > (w.1[3] - w.1[1]) || c.r[0] < w.1[0]).unwrap_or(false);
        if blank || far {
            words.extend(cur.take());
        }
        if !blank {
            cur = Some(match cur.take() {
                Some((s, r)) => (s + &c.s, [r[0].min(c.r[0]), r[1].min(c.r[1]), r[2].max(c.r[2]), r[3].max(c.r[3])]),
                None => (c.s.clone(), c.r),
            });
        }
    }
    words.extend(cur);
    words
        .into_iter()
        .filter(|(_, r)| !touches(r))
        .map(|(text, r)| {
            let h = (r[3] - r[1]).max(1.0);
            let (x, y) = info.to_pdf(r[0], r[3] - 0.2 * h);
            OcrLine {
                words: vec![OcrWord { text: text + " ", x: x as f64, y: y as f64, width: (r[2] - r[0]).max(0.5) as f64, size: h as f64 }],
                cover: [0.0; 4],
                bg: [1.0; 3],
                fg: [0.0; 3],
            }
        })
        .collect()
}

// ---------------------------------------------------------------- contraseña

#[derive(Clone, Debug, PartialEq)]
pub struct Protect {
    /// Hace falta para abrirlo (vacía: se abre sin ella).
    pub user: String,
    /// Da permiso para todo. Vacía: la misma que la de abrir.
    pub owner: String,
    pub print: bool,
    pub copy: bool,
    pub edit: bool,
}

/// Cifra el documento con AES de 256 bits.
pub fn protect(bytes: &[u8], p: &Protect) -> Res<Vec<u8>> {
    use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
    use lopdf::{EncryptionState, EncryptionVersion, Permissions};
    let mut doc = Document::load_mem(bytes).map_err(|e| e.to_string())?;
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| e.to_string())?;
    let mut perm = Permissions::COPYABLE_FOR_ACCESSIBILITY;
    if p.print {
        perm |= Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY;
    }
    if p.copy {
        perm |= Permissions::COPYABLE;
    }
    if p.edit {
        perm |= Permissions::MODIFIABLE | Permissions::ANNOTABLE | Permissions::FILLABLE | Permissions::ASSEMBLABLE;
    }
    let filter: std::sync::Arc<dyn CryptFilter> = std::sync::Arc::new(Aes256CryptFilter);
    let v = EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: std::collections::BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: if p.owner.is_empty() { &p.user } else { &p.owner },
        user_password: &p.user,
        permissions: perm,
    };
    let st = EncryptionState::try_from(v).map_err(|e| e.to_string())?;
    doc.encrypt(&st).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// ¿Está cifrado?
pub fn is_protected(bytes: &[u8]) -> bool {
    // el diccionario /Encrypt está en el tráiler: se busca sin analizar todo el archivo
    bytes.windows(8).any(|w| w == b"/Encrypt")
}

/// Documento sin cifrar. La contraseña debe ser la de propietario, o la de abrir si el
/// documento la pide: las restricciones de otro no se quitan sin ella.
pub fn unprotect(bytes: &[u8], password: &str) -> Res<Vec<u8>> {
    use lopdf::LoadOptions;
    if let Ok(d) = Document::load_mem(bytes) {
        if !d.is_encrypted() && !d.was_encrypted() {
            return Err("plain".into());
        }
    }
    // se abre sin contraseña, pero con restricciones: hay que saber la de propietario
    if password.is_empty() {
        return Err("password".into());
    }
    let mut doc = Document::load_mem_with_options(bytes, LoadOptions::with_password(password)).map_err(|_| "password".to_string())?;
    if doc.is_encrypted() {
        return Err("password".into());
    }
    doc.encryption_state = None;
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}
