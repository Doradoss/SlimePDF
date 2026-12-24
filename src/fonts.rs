//! Fuentes instaladas en el sistema, para escribir texto nuevo con ellas.
//!
//! La lista se lee una vez en segundo plano al arrancar. Al usar una fuente se incrusta en el
//! PDF una versión reducida: solo los glifos de los caracteres WinAnsi (lo que se puede
//! escribir) y las tablas que hacen falta para dibujarla. Una Arial de 1 MB queda en ~50 KB.

use crate::pdfedit::{winansi, EmbedFont};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;

struct Face {
    family: String,
    bold: bool,
    italic: bool,
    path: PathBuf,
    index: u32,
}

static FACES: OnceLock<Vec<Face>> = OnceLock::new();
static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();

/// Empieza a leer la lista de fuentes del sistema sin bloquear el arranque.
pub fn start_scan() {
    std::thread::spawn(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut out = Vec::new();
        for f in db.faces() {
            let path = match &f.source {
                fontdb::Source::File(p) => p.clone(),
                fontdb::Source::SharedFile(p, _) => p.clone(),
                _ => continue,
            };
            // solo contornos TrueType (los .otf con CFF no se pueden incrustar igual)
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if ext != "ttf" && ext != "ttc" {
                continue;
            }
            let Some((family, _)) = f.families.first() else { continue };
            out.push(Face {
                family: family.clone(),
                bold: f.weight.0 >= 600,
                italic: f.style != fontdb::Style::Normal,
                path,
                index: f.index,
            });
        }
        let _ = FACES.set(out);
    });
}

/// Familias instaladas, en orden alfabético. Vacío mientras se está leyendo la lista.
pub fn families() -> &'static [String] {
    if let Some(f) = FAMILIES.get() {
        return f;
    }
    let Some(faces) = FACES.get() else { return &[] };
    let mut set: BTreeMap<String, String> = BTreeMap::new();
    for f in faces {
        set.entry(f.family.to_lowercase()).or_insert_with(|| f.family.clone());
    }
    FAMILIES.get_or_init(|| set.into_values().collect())
}

pub fn has_family(name: &str) -> bool {
    families().iter().any(|f| f.eq_ignore_ascii_case(name))
}

thread_local! {
    static CACHE: std::cell::RefCell<HashMap<(String, bool, bool), Rc<EmbedFont>>> = std::cell::RefCell::new(HashMap::new());
}

/// Prepara una fuente del sistema para incrustarla. Si la familia no tiene la variante
/// pedida (negrita, cursiva) se usa la más parecida.
pub fn load(family: &str, bold: bool, italic: bool) -> Result<Rc<EmbedFont>, String> {
    let key = (family.to_lowercase(), bold, italic);
    if let Some(f) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Ok(f);
    }
    let faces = FACES.get().ok_or("nofont")?;
    let face = faces
        .iter()
        .filter(|f| f.family.eq_ignore_ascii_case(family))
        .min_by_key(|f| (f.bold != bold) as u8 * 2 + (f.italic != italic) as u8)
        .ok_or("nofont")?;
    let data = std::fs::read(&face.path).map_err(|_| "nofont".to_string())?;
    let font = Rc::new(build(&data, face.index, &face.family, face.bold, face.italic).ok_or("nofont")?);
    CACHE.with(|c| c.borrow_mut().insert(key, font.clone()));
    Ok(font)
}

/// Archivo de una fuente instalada, solo si existe con ese grosor e inclinación exactos.
pub fn file(family: &str, bold: bool, italic: bool) -> Option<(Vec<u8>, u32)> {
    // la lista se lee en segundo plano: al empezar puede faltar un momento
    for _ in 0..100 {
        if FACES.get().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let f = FACES.get()?.iter().find(|f| f.family.eq_ignore_ascii_case(family) && f.bold == bold && f.italic == italic)?;
    Some((std::fs::read(&f.path).ok()?, f.index))
}

fn build(data: &[u8], index: u32, family: &str, bold: bool, italic: bool) -> Option<EmbedFont> {
    let face = ttf_parser::Face::parse(data, index).ok()?;
    let raw = ttf_parser::RawFace::parse(data, index).ok()?;
    // fuentes de símbolos (sin letras normales): no sirven para escribir texto
    face.glyph_index('a')?;
    let upem = face.units_per_em() as f32;
    if upem <= 0.0 {
        return None;
    }
    let k = 1000.0 / upem;
    let mut widths = vec![0.0f32; 256];
    let mut keep: BTreeSet<u16> = BTreeSet::new();
    let mut cmap: BTreeMap<u16, u16> = BTreeMap::new();
    keep.insert(0);
    for code in 32u32..256 {
        let Some(ch) = winansi(code as u8) else { continue };
        let Some(g) = face.glyph_index(ch) else { continue };
        widths[code as usize] = face.glyph_hor_advance(g).unwrap_or(0) as f32 * k;
        keep.insert(g.0);
        if (ch as u32) < 0xffff {
            cmap.insert(ch as u32 as u16, g.0);
        }
    }
    let file = subset(&raw, keep, &cmap)?;
    let bb = face.global_bounding_box();
    let ps = face
        .names()
        .into_iter()
        .find(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && n.is_unicode())
        .and_then(|n| n.to_string())
        .unwrap_or_else(|| format!("{family}{}{}", if bold { "-Bold" } else { "" }, if italic { "-Italic" } else { "" }));
    let mut ps: String = ps.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if ps.is_empty() {
        ps = "SlimeFont".into();
    }
    Some(EmbedFont {
        ps_name: ps,
        widths,
        data: file,
        bbox: [bb.x_min as f64 * k as f64, bb.y_min as f64 * k as f64, bb.x_max as f64 * k as f64, bb.y_max as f64 * k as f64],
        ascent: (face.ascender() as f32 * k) as f64,
        descent: (face.descender() as f32 * k) as f64,
        cap_height: (face.capital_height().unwrap_or((face.ascender() as f32 * 0.7) as i16) as f32 * k) as f64,
        italic_angle: face.italic_angle() as f64,
        flags: 32 + if italic { 64 } else { 0 } + if face.is_monospaced() { 1 } else { 0 },
        bold,
    })
}

fn be16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?]))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*d.get(at)?, *d.get(at + 1)?, *d.get(at + 2)?, *d.get(at + 3)?]))
}

fn checksum(d: &[u8]) -> u32 {
    let mut sum = 0u32;
    for c in d.chunks(4) {
        let mut b = [0u8; 4];
        b[..c.len()].copy_from_slice(c);
        sum = sum.wrapping_add(u32::from_be_bytes(b));
    }
    sum
}

/// Fuente TrueType independiente con solo los glifos de `keep` (y los que estos componen).
fn subset(raw: &ttf_parser::RawFace, mut keep: BTreeSet<u16>, chars: &BTreeMap<u16, u16>) -> Option<Vec<u8>> {
    let tag = |t: &[u8; 4]| raw.table(ttf_parser::Tag::from_bytes(t));
    let head = tag(b"head")?;
    let maxp = tag(b"maxp")?;
    let loca = tag(b"loca")?;
    let glyf = tag(b"glyf")?;
    let n = be16(maxp, 4)? as usize;
    let long = be16(head, 50)? != 0;
    let off = |g: usize| -> Option<usize> {
        if long {
            be32(loca, g * 4).map(|v| v as usize)
        } else {
            be16(loca, g * 2).map(|v| v as usize * 2)
        }
    };
    let glyph = |g: usize| -> &[u8] {
        match (off(g), off(g + 1)) {
            (Some(a), Some(b)) if a < b && b <= glyf.len() => &glyf[a..b],
            _ => &[],
        }
    };
    // glifos compuestos: también hacen falta sus piezas
    let mut todo: Vec<u16> = keep.iter().copied().collect();
    while let Some(g) = todo.pop() {
        let d = glyph(g as usize);
        if d.len() < 10 || (be16(d, 0)? as i16) >= 0 {
            continue;
        }
        let mut at = 10;
        loop {
            let (Some(flags), Some(comp)) = (be16(d, at), be16(d, at + 2)) else { break };
            if keep.insert(comp) {
                todo.push(comp);
            }
            at += 4 + if flags & 1 != 0 { 4 } else { 2 };
            at += if flags & 0x08 != 0 {
                2
            } else if flags & 0x40 != 0 {
                4
            } else if flags & 0x80 != 0 {
                8
            } else {
                0
            };
            if flags & 0x20 == 0 {
                break;
            }
        }
    }
    let mut new_glyf: Vec<u8> = Vec::new();
    let mut new_loca: Vec<u8> = Vec::with_capacity((n + 1) * 4);
    for g in 0..n {
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        if keep.contains(&(g as u16)) {
            new_glyf.extend_from_slice(glyph(g));
            while new_glyf.len() % 4 != 0 {
                new_glyf.push(0);
            }
        }
    }
    new_loca.extend((new_glyf.len() as u32).to_be_bytes());
    let mut new_head = head.to_vec();
    new_head[8..12].copy_from_slice(&[0; 4]);
    new_head[50..52].copy_from_slice(&1u16.to_be_bytes());
    // tabla de caracteres mínima (formato 4, un segmento por carácter)
    let mut segs: Vec<(u16, u16)> = chars.iter().map(|(c, g)| (*c, *g)).collect();
    segs.push((0xffff, 0));
    let sc = segs.len() as u16;
    let pow = 1u16 << (15 - sc.leading_zeros() as u16);
    let mut sub: Vec<u8> = Vec::new();
    for v in [4u16, 16 + sc * 8, 0, sc * 2, pow * 2, pow.trailing_zeros() as u16, sc * 2 - pow * 2] {
        sub.extend(v.to_be_bytes());
    }
    for s in &segs {
        sub.extend(s.0.to_be_bytes());
    }
    sub.extend(0u16.to_be_bytes());
    for s in &segs {
        sub.extend(s.0.to_be_bytes());
    }
    for s in &segs {
        let delta = if s.0 == 0xffff { 1 } else { s.1.wrapping_sub(s.0) };
        sub.extend(delta.to_be_bytes());
    }
    for _ in &segs {
        sub.extend(0u16.to_be_bytes());
    }
    let mut new_cmap: Vec<u8> = Vec::new();
    for v in [0u16, 1, 3, 1] {
        new_cmap.extend(v.to_be_bytes());
    }
    new_cmap.extend(12u32.to_be_bytes());
    new_cmap.extend(sub);
    let mut post = vec![0u8; 32];
    if let Some(p) = tag(b"post") {
        if p.len() >= 32 {
            post.copy_from_slice(&p[..32]);
        }
    }
    post[..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"head", new_head),
        (*b"maxp", maxp.to_vec()),
        (*b"loca", new_loca),
        (*b"glyf", new_glyf),
        (*b"cmap", new_cmap),
        (*b"post", post),
        (*b"hhea", tag(b"hhea")?.to_vec()),
        (*b"hmtx", tag(b"hmtx")?.to_vec()),
    ];
    for t in [b"cvt ", b"fpgm", b"prep", b"OS/2"] {
        if let Some(d) = tag(t) {
            tables.push((*t, d.to_vec()));
        }
    }
    tables.sort_by(|a, b| a.0.cmp(&b.0));
    let nt = tables.len() as u16;
    let pow = 1u16 << (15 - nt.leading_zeros() as u16);
    let mut out: Vec<u8> = Vec::new();
    out.extend(0x0001_0000u32.to_be_bytes());
    for v in [nt, pow * 16, pow.trailing_zeros() as u16, nt * 16 - pow * 16] {
        out.extend(v.to_be_bytes());
    }
    let mut at = 12 + tables.len() * 16;
    let mut head_at = 0;
    for (t, d) in &tables {
        out.extend_from_slice(t);
        out.extend(checksum(d).to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((d.len() as u32).to_be_bytes());
        if t == b"head" {
            head_at = at;
        }
        at += d.len().div_ceil(4) * 4;
    }
    for (_, d) in &tables {
        out.extend_from_slice(d);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adj.to_be_bytes());
    Some(out)
}
