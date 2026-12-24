//! Lo que se añade al contenido de las páginas sin tocar lo que ya hay: imágenes, marca de
//! agua, fondo, encabezado y pie (y numeración Bates).
//!
//! Cada añadido va en su propio trozo de `/Contents`, con una clave `/SlimeDecor` que dice qué
//! es: así se puede quitar o sustituir más tarde. El contenido original queda entre `q` y `Q`
//! (trozos con `/SlimeWrap`) para que su estado gráfico no afecte a lo añadido.

use crate::engine::{PageInfo, Res};
use crate::notes::{dict, resolve};
use crate::pdfedit::{Editor, StdWidths};
use crate::shapes::{pdf_text, text_width};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::fmt::Write as _;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecorKind {
    Watermark,
    Background,
    Header,
}

impl DecorKind {
    fn tag(self) -> &'static str {
        match self {
            DecorKind::Watermark => "Watermark",
            DecorKind::Background => "Background",
            DecorKind::Header => "Header",
        }
    }
}

#[derive(Clone)]
pub struct Decor {
    pub kind: DecorKind,
    pub text: String,
    pub image: Option<Rc<image::DynamicImage>>,
    pub size: f32,
    pub color: [u8; 3],
    pub opacity: f32,
    /// Giro en grados (sentido antihorario).
    pub angle: f32,
    /// Ancho de la imagen respecto al de la página.
    pub scale: f32,
    /// Repetida por toda la página.
    pub tile: bool,
    /// Por encima del contenido (si no, por debajo).
    pub above: bool,
    /// Encabezado izq, centro, der; pie izq, centro, der.
    pub slots: [String; 6],
    pub margin: f32,
    /// Número de la primera página y cifras mínimas.
    pub start: usize,
    pub digits: usize,
}

impl Decor {
    pub fn new(kind: DecorKind) -> Self {
        Decor {
            kind,
            text: crate::i18n::tr("CONFIDENCIAL", "CONFIDENTIAL").into(),
            image: None,
            size: if kind == DecorKind::Header { 10.0 } else { 60.0 },
            color: match kind {
                DecorKind::Watermark => [200, 40, 60],
                DecorKind::Background => [255, 248, 225],
                DecorKind::Header => [60, 60, 60],
            },
            opacity: if kind == DecorKind::Watermark { 0.25 } else { 1.0 },
            angle: 45.0,
            scale: 0.6,
            tile: false,
            above: true,
            slots: Default::default(),
            margin: 28.0,
            start: 1,
            digits: 1,
        }
    }
}

fn nobj(s: &str) -> Object {
    Object::Name(s.as_bytes().to_vec())
}

fn nums(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|x| Object::Real(*x)).collect())
}

/// Trozos del contenido de una página.
pub fn contents(doc: &Document, pid: ObjectId) -> Vec<Object> {
    let Ok(page) = doc.get_dictionary(pid) else { return Vec::new() };
    match page.get(b"Contents") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(id)) => match doc.get_object(*id) {
            Ok(Object::Array(a)) => a.clone(),
            Ok(_) => vec![Object::Reference(*id)],
            Err(_) => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Recursos de la página (propios y heredados) reunidos en un diccionario suyo.
pub fn own_resources(doc: &mut Document, pid: ObjectId) -> Dictionary {
    let mut res = Dictionary::new();
    if let Ok((inline, ids)) = doc.get_page_resources(pid) {
        for id in ids.iter().rev() {
            if let Ok(d) = doc.get_dictionary(*id) {
                for (k, v) in d.iter() {
                    res.set(k.clone(), v.clone());
                }
            }
        }
        if let Some(d) = inline {
            for (k, v) in d.iter() {
                res.set(k.clone(), v.clone());
            }
        }
    }
    res
}

/// Añade un XObject a los recursos de la página y devuelve su nombre.
pub fn add_xobject(doc: &mut Document, pid: ObjectId, id: ObjectId) -> Res<String> {
    let mut res = own_resources(doc, pid);
    let mut x = res.get(b"XObject").ok().and_then(|o| dict(doc, o)).cloned().unwrap_or_default();
    let mut n = 1;
    let name = loop {
        let c = format!("SlimeX{n}");
        if !x.has(c.as_bytes()) {
            break c;
        }
        n += 1;
    };
    x.set(name.as_bytes().to_vec(), Object::Reference(id));
    res.set("XObject", Object::Dictionary(x));
    doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(res));
    Ok(name)
}

/// Añade operadores al contenido, por encima o por debajo de lo que hay.
pub fn add_ops(doc: &mut Document, pid: ObjectId, ops: String, above: bool, tag: Option<&str>) -> Res<()> {
    let mut list = contents(doc, pid);
    let piece = |doc: &mut Document, key: &str, val: Object, body: String| {
        let mut d = Dictionary::new();
        if !key.is_empty() {
            d.set(key, val);
        }
        Object::Reference(doc.add_object(Stream::new(d, body.into_bytes())))
    };
    let wrapped = list.iter().any(|o| matches!(resolve(doc, o), Object::Stream(s) if s.dict.has(b"SlimeWrap")));
    if !wrapped {
        let q = piece(doc, "SlimeWrap", Object::Boolean(true), "q\n".into());
        let e = piece(doc, "SlimeWrap", Object::Boolean(true), "\nQ\n".into());
        list.insert(0, q);
        list.push(e);
    }
    let new = match tag {
        Some(t) => piece(doc, "SlimeDecor", nobj(t), format!("\n{ops}\n")),
        None => piece(doc, "", Object::Null, format!("\n{ops}\n")),
    };
    if above {
        list.push(new);
    } else {
        list.insert(0, new);
    }
    doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?.set("Contents", Object::Array(list));
    Ok(())
}

/// Matriz que lleva la caja unidad a un rectángulo de pantalla de la página (derecho aunque la
/// página esté girada).
fn rect_matrix(info: &PageInfo, r: [f32; 4], w: f32, h: f32) -> [f32; 6] {
    let (tl, bl, br) = (info.to_pdf(r[0], r[1]), info.to_pdf(r[0], r[3]), info.to_pdf(r[2], r[3]));
    [(br.0 - bl.0) / w, (br.1 - bl.1) / w, (tl.0 - bl.0) / h, (tl.1 - bl.1) / h, bl.0, bl.1]
}

fn cm(m: [f32; 6]) -> String {
    format!("{:.5} {:.5} {:.5} {:.5} {:.3} {:.3} cm", m[0], m[1], m[2], m[3], m[4], m[5])
}

/// Pone una imagen en la página, en ese rectángulo de pantalla.
pub fn add_image(ed: &mut Editor, page: usize, r: [f32; 4], img: &image::DynamicImage, info: &PageInfo) -> Res<()> {
    let pid = ed.page_ref(page)?;
    let doc = ed.lo();
    let id = crate::shapes::image_object(doc, img, img.width() * img.height() > 160_000)?;
    let name = add_xobject(doc, pid, id)?;
    add_ops(doc, pid, format!("q {} /{name} Do Q", cm(rect_matrix(info, r, 1.0, 1.0))), true, None)
}

/// Como `add_image`, con una imagen ya comprimida.
pub fn add_jpeg(ed: &mut Editor, page: usize, r: [f32; 4], img: crate::scan::Jpeg, info: &PageInfo) -> Res<()> {
    let pid = ed.page_ref(page)?;
    let doc = ed.lo();
    let mut d = Dictionary::new();
    d.set("Type", nobj("XObject"));
    d.set("Subtype", nobj("Image"));
    d.set("Width", img.w as i64);
    d.set("Height", img.h as i64);
    d.set("BitsPerComponent", 8);
    d.set("ColorSpace", nobj("DeviceRGB"));
    d.set("Filter", nobj("DCTDecode"));
    let id = doc.add_object(Stream::new(d, img.data).with_compression(false));
    let name = add_xobject(doc, pid, id)?;
    add_ops(doc, pid, format!("q {} /{name} Do Q", cm(rect_matrix(info, r, 1.0, 1.0))), true, None)
}

/// Gira todo el contenido de una página `deg` grados (en sentido contrario al reloj) sobre el
/// punto `c` (coordenadas del PDF).
pub fn turn_content(ed: &mut Editor, page: usize, deg: f32, c: (f32, f32)) -> Res<()> {
    let pid = ed.page_ref(page)?;
    let doc = ed.lo();
    let (s, k) = deg.to_radians().sin_cos();
    let mut list = contents(doc, pid);
    let m = format!("q {k:.6} {s:.6} {:.6} {k:.6} {:.3} {:.3} cm q\n", -s, c.0 - c.0 * k + c.1 * s, c.1 - c.0 * s - c.1 * k);
    let (a, b) = (doc.add_object(Stream::new(Dictionary::new(), m.into_bytes())), doc.add_object(Stream::new(Dictionary::new(), b"\nQ Q\n".to_vec())));
    list.insert(0, Object::Reference(a));
    list.push(Object::Reference(b));
    doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?.set("Contents", Object::Array(list));
    Ok(())
}

/// Quita un tipo de añadido de las páginas indicadas. Devuelve de cuántas se quitó.
pub fn remove(ed: &mut Editor, pages: &[usize], kind: DecorKind) -> Res<usize> {
    let mut n = 0;
    for &p in pages {
        let pid = ed.page_ref(p)?;
        let doc = ed.lo();
        let list = contents(doc, pid);
        let keep: Vec<Object> = list
            .iter()
            .filter(|o| !matches!(resolve(doc, o), Object::Stream(s) if s.dict.get(b"SlimeDecor").ok().and_then(|o| o.as_name().ok()) == Some(kind.tag().as_bytes())))
            .cloned()
            .collect();
        if keep.len() != list.len() {
            n += 1;
            doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?.set("Contents", Object::Array(keep));
        }
    }
    Ok(n)
}

/// Pone (o sustituye) una marca de agua, un fondo o un encabezado en varias páginas.
/// `total` es el número de páginas del documento y `file` su nombre.
pub fn apply(ed: &mut Editor, pages: &[usize], infos: &[PageInfo], d: &Decor, file: &str, total: usize, std: StdWidths) -> Res<()> {
    remove(ed, pages, d.kind)?;
    let bold = std("Helvetica-Bold").ok_or("stdfont")?;
    let reg = std("Helvetica").ok_or("stdfont")?;
    // la imagen se guarda una sola vez aunque salga en todas las páginas
    let image = match (&d.image, d.kind) {
        (Some(i), DecorKind::Watermark | DecorKind::Background) => Some((crate::shapes::image_object(ed.lo(), i, true)?, i.width().max(1) as f32, i.height().max(1) as f32)),
        _ => None,
    };
    let today = chrono::Local::now().format("%d/%m/%Y").to_string();
    for (n, &p) in pages.iter().enumerate() {
        let info = *infos.get(p).ok_or("page")?;
        let (w, h) = (info.w, info.h);
        let rgb = format!("{:.3} {:.3} {:.3} rg\n", d.color[0] as f32 / 255.0, d.color[1] as f32 / 255.0, d.color[2] as f32 / 255.0);
        let mut c = String::from("/GS0 gs\n");
        let mut above = d.above;
        match d.kind {
            DecorKind::Background => {
                above = false;
                match image {
                    Some((_, iw, ih)) => {
                        // cubre la página entera sin deformarse
                        let k = (w / iw).max(h / ih);
                        let (a, b) = (iw * k, ih * k);
                        let _ = writeln!(c, "q {a:.2} 0 0 {b:.2} {:.2} {:.2} cm /Im0 Do Q", (w - a) / 2.0, (h - b) / 2.0);
                    }
                    None => {
                        let _ = writeln!(c, "{rgb}0 0 {w:.2} {h:.2} re f");
                    }
                }
            }
            DecorKind::Watermark => {
                let lines: Vec<&str> = d.text.lines().collect();
                let (bw, bh) = match image {
                    Some((_, iw, ih)) => (w * d.scale, w * d.scale * ih / iw),
                    None => (lines.iter().map(|l| text_width(l, &bold, d.size)).fold(1.0, f32::max), lines.len().max(1) as f32 * d.size * 1.15),
                };
                let (s, co) = d.angle.to_radians().sin_cos();
                let mut spots = vec![(w / 2.0, h / 2.0)];
                if d.tile {
                    spots.clear();
                    let (sx, sy) = ((bw * co.abs() + bh * s.abs()) * 1.25 + 20.0, (bw * s.abs() + bh * co.abs()) * 1.15 + 20.0);
                    let (nx, ny) = ((w / sx).ceil() as i32 + 1, (h / sy).ceil() as i32 + 1);
                    for j in -ny / 2..=ny / 2 {
                        for i in -nx / 2..=nx / 2 {
                            spots.push((w / 2.0 + i as f32 * sx + if j % 2 != 0 { sx / 2.0 } else { 0.0 }, h / 2.0 + j as f32 * sy));
                        }
                    }
                }
                for (x, y) in spots {
                    let _ = writeln!(c, "q {co:.5} {s:.5} {:.5} {co:.5} {x:.2} {y:.2} cm", -s);
                    match image {
                        Some(_) => {
                            let _ = writeln!(c, "{bw:.2} 0 0 {bh:.2} {:.2} {:.2} cm /Im0 Do", -bw / 2.0, -bh / 2.0);
                        }
                        None => {
                            let _ = write!(c, "{rgb}BT /HB {:.2} Tf\n", d.size);
                            for (i, l) in lines.iter().enumerate() {
                                let ty = bh / 2.0 - d.size * (0.9 + 1.15 * i as f32);
                                let _ = writeln!(c, "1 0 0 1 {:.2} {ty:.2} Tm {} Tj", -text_width(l, &bold, d.size) / 2.0, pdf_text(l));
                            }
                            c += "ET\n";
                        }
                    }
                    c += "Q\n";
                }
            }
            DecorKind::Header => {
                above = true;
                let num = format!("{:0width$}", d.start + n, width = d.digits.max(1));
                let _ = write!(c, "{rgb}BT /Helv {:.2} Tf\n", d.size);
                for (i, slot) in d.slots.iter().enumerate() {
                    if slot.trim().is_empty() {
                        continue;
                    }
                    let t = slot.replace("{n}", &num).replace("{total}", &total.to_string()).replace("{fecha}", &today).replace("{date}", &today).replace("{archivo}", file).replace("{file}", file);
                    let tw = text_width(&t, &reg, d.size);
                    let x = match i % 3 {
                        0 => d.margin,
                        1 => (w - tw) / 2.0,
                        _ => w - d.margin - tw,
                    };
                    let y = if i < 3 { h - d.margin * 0.75 - d.size * 0.75 } else { d.margin * 0.75 };
                    let _ = writeln!(c, "1 0 0 1 {x:.2} {y:.2} Tm {} Tj", pdf_text(&t));
                }
                c += "ET\n";
            }
        }
        let pid = ed.page_ref(p)?;
        let doc = ed.lo();
        let mut res = Dictionary::new();
        let mut gs = Dictionary::new();
        gs.set("CA", Object::Real(d.opacity));
        gs.set("ca", Object::Real(d.opacity));
        let mut egs = Dictionary::new();
        egs.set("GS0", Object::Dictionary(gs));
        res.set("ExtGState", Object::Dictionary(egs));
        let mut fonts = Dictionary::new();
        for (k, b) in [("HB", "Helvetica-Bold"), ("Helv", "Helvetica")] {
            let mut f = Dictionary::new();
            f.set("Type", nobj("Font"));
            f.set("Subtype", nobj("Type1"));
            f.set("BaseFont", nobj(b));
            f.set("Encoding", nobj("WinAnsiEncoding"));
            fonts.set(k, Object::Dictionary(f));
        }
        res.set("Font", Object::Dictionary(fonts));
        if let Some((id, ..)) = image {
            let mut x = Dictionary::new();
            x.set("Im0", Object::Reference(id));
            res.set("XObject", Object::Dictionary(x));
        }
        let mut f = Dictionary::new();
        f.set("Type", nobj("XObject"));
        f.set("Subtype", nobj("Form"));
        f.set("BBox", nums(&[0.0, 0.0, w, h]));
        f.set("Resources", Object::Dictionary(res));
        let id = doc.add_object(Stream::new(f, c.into_bytes()));
        let name = add_xobject(doc, pid, id)?;
        add_ops(doc, pid, format!("q {} /{name} Do Q", cm(rect_matrix(&info, [0.0, 0.0, w, h], w, h))), above, Some(d.kind.tag()))?;
    }
    Ok(())
}
