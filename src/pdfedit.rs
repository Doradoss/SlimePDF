//! Edición «quirúrgica» del contenido de una página.
//!
//! PDFium, al regenerar una página, reescribe todo su contenido y puede perder el espaciado
//! entre palabras (en muchos PDF los espacios no son caracteres, sino desplazamientos).
//! Por eso aquí se interpreta el contenido operador a operador y solo se modifica el
//! operador de texto afectado: todo lo demás se conserva tal cual. Tras cada cambio se
//! vuelve a leer la página y se comprueba que el texto resultante es el esperado.

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use std::collections::HashMap;

pub type Res<T> = Result<T, String>;
type M = [f64; 6];

const IDENT: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
/// Un desplazamiento TJ mayor que esto (milésimas de em) se considera un espacio entre palabras.
const SPACE_KERN: f64 = 160.0;
/// Hueco (en milésimas de em, o en em × 1000 entre tramos) a partir del cual dos textos de
/// la misma altura se tratan como columnas distintas y no como palabras de una línea.
const COLUMN_KERN: f64 = 2000.0;
/// Marcador de un glifo cuyo carácter no se conoce.
pub const UNKNOWN: char = '▯';

/// m1 y después m2.
fn mul(m1: &M, m2: &M) -> M {
    [
        m1[0] * m2[0] + m1[1] * m2[2],
        m1[0] * m2[1] + m1[1] * m2[3],
        m1[2] * m2[0] + m1[3] * m2[2],
        m1[2] * m2[1] + m1[3] * m2[3],
        m1[4] * m2[0] + m1[5] * m2[2] + m2[4],
        m1[4] * m2[1] + m1[5] * m2[3] + m2[5],
    ]
}

fn apply(m: &M, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

/// Resuelve v = t × L (solo la parte lineal de `m`): devuelve t.
fn solve_linear(m: &M, v: (f64, f64)) -> Option<(f64, f64)> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    Some(((v.0 * m[3] - v.1 * m[2]) / det, (v.1 * m[0] - v.0 * m[1]) / det))
}

fn invert(m: &M) -> Option<M> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

fn num(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(*r as f64),
        _ => None,
    }
}

fn real(v: f64) -> Object {
    // Los enteros se escriben como tales para no alterar el aspecto del contenido.
    if (v - v.round()).abs() < 1e-6 && v.abs() < 1e9 {
        Object::Integer(v.round() as i64)
    } else {
        Object::Real(v as f32)
    }
}

fn resolve<'a>(doc: &'a Document, mut o: &'a Object) -> &'a Object {
    for _ in 0..16 {
        match o {
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(x) => o = x,
                Err(_) => return o,
            },
            _ => return o,
        }
    }
    o
}

fn dict_of<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    match resolve(doc, o) {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

// ---------------------------------------------------------------- fuentes

#[derive(Clone, Debug)]
pub struct FontInfo {
    /// Códigos de 2 bytes (fuentes compuestas) o de 1 byte.
    pub two_byte: bool,
    widths: HashMap<u32, f64>,
    default_w: f64,
    to_uni: HashMap<u32, String>,
    from_uni: HashMap<char, u32>,
    pub base: String,
    pub flags: i64,
    /// Se conocen los anchos y la codificación: se puede medir y editar con seguridad.
    pub ok: bool,
    /// La fuente incrustada es un subconjunto: solo contiene los glifos que el documento ya
    /// usa. Escribir un carácter nuevo con ella lo dejaría en blanco.
    pub subset: bool,
}

impl FontInfo {
    fn width(&self, code: u32) -> f64 {
        self.widths.get(&code).copied().unwrap_or(self.default_w)
    }

    fn finish(mut self) -> Self {
        let mut pairs: Vec<(u32, char)> = self
            .to_uni
            .iter()
            .filter_map(|(c, s)| {
                let mut it = s.chars();
                match (it.next(), it.next()) {
                    (Some(ch), None) => Some((*c, ch)),
                    _ => None,
                }
            })
            .collect();
        pairs.sort();
        for (code, ch) in pairs {
            self.from_uni.entry(ch).or_insert(code);
        }
        self
    }

    /// Fuente estándar (Helvetica, Times o Courier) con codificación WinAnsi.
    fn standard(base: &str, widths: &[f32]) -> Self {
        let mut f = FontInfo {
            two_byte: false,
            widths: HashMap::new(),
            default_w: 500.0,
            to_uni: HashMap::new(),
            from_uni: HashMap::new(),
            base: base.to_string(),
            flags: 32,
            ok: true,
            subset: false,
        };
        for code in 32u32..256 {
            if let Some(ch) = winansi(code as u8) {
                f.to_uni.insert(code, ch.to_string());
                if let Some(w) = widths.get(code as usize) {
                    f.widths.insert(code, *w as f64);
                }
            }
        }
        f.finish()
    }
}

pub fn winansi(code: u8) -> Option<char> {
    const HIGH: [char; 32] = [
        '€', '\u{0}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{0}', 'Ž', '\u{0}', '\u{0}', '‘', '’', '“', '”', '•',
        '–', '—', '˜', '™', 'š', '›', 'œ', '\u{0}', 'ž', 'Ÿ',
    ];
    match code {
        0x20..=0x7e => Some(code as char),
        0x80..=0x9f => Some(HIGH[(code - 0x80) as usize]).filter(|c| *c != '\u{0}'),
        0xa0..=0xff => char::from_u32(code as u32),
        _ => None,
    }
}

fn glyph_name(name: &str) -> Option<String> {
    if name.chars().count() == 1 {
        return Some(name.to_string());
    }
    if let Some(hex) = name.strip_prefix("uni") {
        if let Ok(v) = u32::from_str_radix(hex.get(..4)?, 16) {
            return char::from_u32(v).map(|c| c.to_string());
        }
    }
    let s = match name {
        "space" => " ",
        "exclam" => "!",
        "quotedbl" => "\"",
        "numbersign" => "#",
        "dollar" => "$",
        "percent" => "%",
        "ampersand" => "&",
        "quotesingle" => "'",
        "parenleft" => "(",
        "parenright" => ")",
        "asterisk" => "*",
        "plus" => "+",
        "comma" => ",",
        "hyphen" | "minus" => "-",
        "period" => ".",
        "slash" => "/",
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "colon" => ":",
        "semicolon" => ";",
        "less" => "<",
        "equal" => "=",
        "greater" => ">",
        "question" => "?",
        "at" => "@",
        "bracketleft" => "[",
        "backslash" => "\\",
        "bracketright" => "]",
        "asciicircum" => "^",
        "underscore" => "_",
        "grave" => "`",
        "braceleft" => "{",
        "bar" => "|",
        "braceright" => "}",
        "asciitilde" => "~",
        "quoteleft" => "‘",
        "quoteright" => "’",
        "quotedblleft" => "“",
        "quotedblright" => "”",
        "endash" => "–",
        "emdash" => "—",
        "bullet" => "•",
        "ellipsis" => "…",
        "fi" => "fi",
        "fl" => "fl",
        "ff" => "ff",
        "ffi" => "ffi",
        "ffl" => "ffl",
        "aacute" => "á",
        "eacute" => "é",
        "iacute" => "í",
        "oacute" => "ó",
        "uacute" => "ú",
        "ntilde" => "ñ",
        "udieresis" => "ü",
        "Aacute" => "Á",
        "Eacute" => "É",
        "Iacute" => "Í",
        "Oacute" => "Ó",
        "Uacute" => "Ú",
        "Ntilde" => "Ñ",
        "Udieresis" => "Ü",
        "questiondown" => "¿",
        "exclamdown" => "¡",
        "agrave" => "à",
        "egrave" => "è",
        "igrave" => "ì",
        "ograve" => "ò",
        "ugrave" => "ù",
        "ccedilla" => "ç",
        "Ccedilla" => "Ç",
        "adieresis" => "ä",
        "edieresis" => "ë",
        "idieresis" => "ï",
        "odieresis" => "ö",
        "acircumflex" => "â",
        "ecircumflex" => "ê",
        "ocircumflex" => "ô",
        "degree" => "°",
        "multiply" => "×",
        "guillemotleft" => "«",
        "guillemotright" => "»",
        "section" => "§",
        "copyright" => "©",
        "registered" => "®",
        "germandbls" => "ß",
        _ => return None,
    };
    Some(s.to_string())
}

/// Lee un CMap ToUnicode: devuelve código → texto y si los códigos son de 2 bytes.
fn parse_tounicode(data: &[u8]) -> (HashMap<u32, String>, bool) {
    #[derive(Debug)]
    enum Tok {
        Hex(Vec<u8>),
        Open,
        Close,
        Word(Vec<u8>),
    }
    let mut toks = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'%' {
            while i < data.len() && data[i] != b'\n' {
                i += 1;
            }
        } else if c == b'<' && data.get(i + 1) != Some(&b'<') {
            let mut hex = Vec::new();
            i += 1;
            while i < data.len() && data[i] != b'>' {
                if data[i].is_ascii_hexdigit() {
                    hex.push(data[i]);
                }
                i += 1;
            }
            i += 1;
            if hex.len() % 2 == 1 {
                hex.push(b'0');
            }
            let bytes: Vec<u8> = hex
                .chunks(2)
                .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap_or("0"), 16).unwrap_or(0))
                .collect();
            toks.push(Tok::Hex(bytes));
        } else if c == b'[' {
            toks.push(Tok::Open);
            i += 1;
        } else if c == b']' {
            toks.push(Tok::Close);
            i += 1;
        } else {
            let start = i;
            while i < data.len() && !data[i].is_ascii_whitespace() && !matches!(data[i], b'<' | b'[' | b']') {
                i += 1;
            }
            if i == start {
                i += 1;
            } else {
                toks.push(Tok::Word(data[start..i].to_vec()));
            }
        }
    }
    let utf16 = |b: &[u8]| -> String {
        let units: Vec<u16> = b.chunks(2).map(|p| ((p[0] as u16) << 8) | *p.get(1).unwrap_or(&0) as u16).collect();
        String::from_utf16_lossy(&units)
    };
    let code = |b: &[u8]| -> u32 { b.iter().fold(0u32, |a, x| (a << 8) | *x as u32) };
    let mut map = HashMap::new();
    let mut two = false;
    let mut mode = 0; // 1 = bfchar, 2 = bfrange
    let mut k = 0;
    while k < toks.len() {
        match &toks[k] {
            Tok::Word(w) if w == b"beginbfchar" => mode = 1,
            Tok::Word(w) if w == b"beginbfrange" => mode = 2,
            Tok::Word(w) if w == b"endbfchar" || w == b"endbfrange" => mode = 0,
            Tok::Hex(src) if mode == 1 => {
                if let Some(Tok::Hex(dst)) = toks.get(k + 1) {
                    two |= src.len() >= 2;
                    map.insert(code(src), utf16(dst));
                    k += 1;
                }
            }
            Tok::Hex(lo) if mode == 2 => {
                if let Some(Tok::Hex(hi)) = toks.get(k + 1) {
                    two |= lo.len() >= 2;
                    let (lo, hi) = (code(lo), code(hi));
                    match toks.get(k + 2) {
                        Some(Tok::Hex(dst)) => {
                            let mut units: Vec<u16> =
                                dst.chunks(2).map(|p| ((p[0] as u16) << 8) | *p.get(1).unwrap_or(&0) as u16).collect();
                            for c in lo..=hi.min(lo + 65535) {
                                map.insert(c, String::from_utf16_lossy(&units));
                                if let Some(last) = units.last_mut() {
                                    *last = last.wrapping_add(1);
                                }
                            }
                            k += 2;
                        }
                        Some(Tok::Open) => {
                            let mut j = k + 3;
                            let mut c = lo;
                            while let Some(Tok::Hex(dst)) = toks.get(j) {
                                if c <= hi {
                                    map.insert(c, utf16(dst));
                                }
                                c += 1;
                                j += 1;
                            }
                            k = j;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        k += 1;
    }
    (map, two)
}

/// Nombre de fuente estándar equivalente (para anchos y para sustituciones).
pub fn standard_name(base: &str, flags: i64) -> &'static str {
    let n = base.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
    let bold = has(&["bold", "black", "heavy", "demi", "-bd", "cmbx", "semib"]) || (flags & (1 << 18)) != 0;
    let italic = has(&["ital", "obli", "cmti", "cmsl", "slant"]) || (flags & 64) != 0;
    let mono = has(&["courier", "mono", "consol", "cmtt", "typewriter"]) || (flags & 1) != 0;
    let sans = has(&["helvet", "arial", "sans", "calibri", "verdana", "cmss", "gothic", "tahoma", "segoe", "roboto", "futura", "avant"]);
    let serif = !sans
        && (has(&["times", "roman", "serif", "georgia", "cmr", "charter", "garamond", "palatino", "bookman", "century", "cambria", "minion", "utopia", "libertine", "baskerville", "caslon", "didot"])
            || (flags & 2) != 0);
    match (mono, sans || !serif, bold, italic) {
        (true, _, false, false) => "Courier",
        (true, _, true, false) => "Courier-Bold",
        (true, _, false, true) => "Courier-Oblique",
        (true, _, true, true) => "Courier-BoldOblique",
        (false, true, false, false) => "Helvetica",
        (false, true, true, false) => "Helvetica-Bold",
        (false, true, false, true) => "Helvetica-Oblique",
        (false, true, true, true) => "Helvetica-BoldOblique",
        (false, false, false, false) => "Times-Roman",
        (false, false, true, false) => "Times-Bold",
        (false, false, false, true) => "Times-Italic",
        (false, false, true, true) => "Times-BoldItalic",
    }
}

/// Proveedor de anchos de las fuentes estándar (lo implementa el motor con PDFium).
pub type StdWidths<'a> = &'a dyn Fn(&str) -> Option<Vec<f32>>;

fn font_info(doc: &Document, font: &Dictionary, std: StdWidths) -> FontInfo {
    let name = |d: &Dictionary, k: &[u8]| -> String {
        d.get(k).ok().map(|o| resolve(doc, o)).and_then(|o| o.as_name().ok()).map(|n| String::from_utf8_lossy(n).to_string()).unwrap_or_default()
    };
    let subtype = name(font, b"Subtype");
    let mut base = name(font, b"BaseFont");
    let mut tagged = false;
    if let Some(pos) = base.find('+') {
        if pos == 6 {
            base = base[7..].to_string();
            tagged = true;
        }
    }
    // ¿Lleva el programa de la fuente incrustado? Si no, el visor usa una fuente completa.
    let embedded = |d: &Dictionary| {
        d.get(b"FontDescriptor")
            .ok()
            .and_then(|o| dict_of(doc, o))
            .map(|fd| fd.has(b"FontFile") || fd.has(b"FontFile2") || fd.has(b"FontFile3"))
            .unwrap_or(false)
    };
    let mut info = FontInfo {
        two_byte: false,
        widths: HashMap::new(),
        // en las fuentes simples, un código sin ancho declarado mide 0 (valor por defecto del PDF)
        default_w: 0.0,
        to_uni: HashMap::new(),
        from_uni: HashMap::new(),
        base,
        flags: 0,
        ok: true,
        // Por prudencia toda fuente incrustada se trata como subconjunto, lleve o no la marca.
        subset: tagged || embedded(font),
    };
    let tounicode = font.get(b"ToUnicode").ok().map(|o| resolve(doc, o)).and_then(|o| match o {
        Object::Stream(s) => s.decompressed_content().ok().or_else(|| Some(s.content.clone())),
        _ => None,
    });
    let has_tounicode = tounicode.is_some();
    if let Some(data) = &tounicode {
        let (map, _) = parse_tounicode(data);
        info.to_uni = map;
    }

    if subtype == "Type0" {
        info.two_byte = true;
        let enc = name(font, b"Encoding");
        if !enc.starts_with("Identity") {
            info.ok = false;
        }
        let desc = font
            .get(b"DescendantFonts")
            .ok()
            .map(|o| resolve(doc, o))
            .and_then(|o| o.as_array().ok())
            .and_then(|a| a.first())
            .and_then(|o| dict_of(doc, o));
        match desc {
            Some(d) => {
                info.subset = tagged || embedded(d);
                info.default_w = d.get(b"DW").ok().map(|o| resolve(doc, o)).and_then(num).unwrap_or(1000.0);
                if let Some(fd) = d.get(b"FontDescriptor").ok().and_then(|o| dict_of(doc, o)) {
                    info.flags = fd.get(b"Flags").ok().map(|o| resolve(doc, o)).and_then(|o| o.as_i64().ok()).unwrap_or(0);
                }
                if let Some(w) = d.get(b"W").ok().map(|o| resolve(doc, o)).and_then(|o| o.as_array().ok()) {
                    let mut i = 0;
                    while i < w.len() {
                        let Some(first) = num(resolve(doc, &w[i])) else { break };
                        match w.get(i + 1).map(|o| resolve(doc, o)) {
                            Some(Object::Array(list)) => {
                                for (k, o) in list.iter().enumerate() {
                                    if let Some(v) = num(resolve(doc, o)) {
                                        info.widths.insert(first as u32 + k as u32, v);
                                    }
                                }
                                i += 2;
                            }
                            Some(o) => {
                                let (Some(last), Some(v)) = (num(o), w.get(i + 2).and_then(|o| num(resolve(doc, o)))) else { break };
                                for c in (first as u32)..=(last as u32).min(first as u32 + 70000) {
                                    info.widths.insert(c, v);
                                }
                                i += 3;
                            }
                            None => break,
                        }
                    }
                }
            }
            None => info.ok = false,
        }
        let _ = has_tounicode;
        return info.finish();
    }

    if subtype == "Type3" {
        info.ok = false;
        return info.finish();
    }

    // fuente simple
    let fd = font.get(b"FontDescriptor").ok().and_then(|o| dict_of(doc, o));
    if let Some(fd) = fd {
        info.flags = fd.get(b"Flags").ok().map(|o| resolve(doc, o)).and_then(|o| o.as_i64().ok()).unwrap_or(0);
        if let Some(mw) = fd.get(b"MissingWidth").ok().map(|o| resolve(doc, o)).and_then(num) {
            info.default_w = mw;
        }
    }
    let first = font.get(b"FirstChar").ok().map(|o| resolve(doc, o)).and_then(num);
    let widths = font.get(b"Widths").ok().map(|o| resolve(doc, o)).and_then(|o| o.as_array().ok());
    match (first, widths) {
        (Some(first), Some(ws)) => {
            for (k, o) in ws.iter().enumerate() {
                if let Some(v) = num(resolve(doc, o)) {
                    info.widths.insert(first as u32 + k as u32, v);
                }
            }
        }
        _ => match std(standard_name(&info.base, info.flags)) {
            // Fuente estándar sin tabla de anchos: se usan las métricas oficiales.
            Some(ws) if is_standard_base(&info.base) => {
                for (code, w) in ws.iter().enumerate() {
                    info.widths.insert(code as u32, *w as f64);
                }
            }
            _ => info.ok = false,
        },
    }

    // codificación (solo hace falta si no hay ToUnicode)
    let symbolic = (info.flags & 4) != 0 && (info.flags & 32) == 0;
    let enc = font.get(b"Encoding").ok().map(|o| resolve(doc, o));
    let mut table: HashMap<u32, String> = HashMap::new();
    let base_enc = match enc {
        Some(Object::Name(n)) => Some(String::from_utf8_lossy(n).to_string()),
        Some(Object::Dictionary(d)) => Some(name(d, b"BaseEncoding")),
        _ => None,
    };
    let use_std = match base_enc.as_deref() {
        Some("WinAnsiEncoding") => 1,
        Some("MacRomanEncoding") => 2,
        Some(_) => 3,
        None if !symbolic => 3,
        None => 0,
    };
    if use_std > 0 {
        for code in 32u32..256 {
            let ch = match use_std {
                1 => winansi(code as u8),
                // MacRoman y Standard coinciden con ASCII en la parte baja
                _ if code < 127 => match (use_std, code) {
                    (3, 0x27) => Some('’'),
                    (3, 0x60) => Some('‘'),
                    _ => Some(code as u8 as char),
                },
                _ => None,
            };
            if let Some(ch) = ch {
                table.insert(code, ch.to_string());
            }
        }
    }
    if let Some(Object::Dictionary(d)) = enc {
        if let Some(diff) = d.get(b"Differences").ok().map(|o| resolve(doc, o)).and_then(|o| o.as_array().ok()) {
            let mut code = 0u32;
            for o in diff {
                match resolve(doc, o) {
                    Object::Integer(i) => code = *i as u32,
                    Object::Name(n) => {
                        let gname = String::from_utf8_lossy(n).to_string();
                        match glyph_name(&gname) {
                            Some(s) => {
                                table.insert(code, s);
                            }
                            None => {
                                table.remove(&code);
                            }
                        }
                        code += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    for (c, s) in table {
        info.to_uni.entry(c).or_insert(s);
    }
    // Sin tabla de caracteres (fuentes de símbolos matemáticos, p. ej.) el texto no se puede
    // leer, pero como se conocen los anchos sí se puede medir, mover y borrar.
    info.finish()
}

fn is_standard_base(base: &str) -> bool {
    let n = base.to_lowercase();
    ["helvetica", "arial", "times", "courier"].iter().any(|k| n.contains(k))
}

// ---------------------------------------------------------------- intérprete

#[derive(Clone, Debug)]
pub enum Item {
    /// Glifo: código, ancho (milésimas de em), texto y si es el código 32 de un byte.
    G { code: u32, w: f64, s: String, sp: bool },
    /// Desplazamiento de un operador TJ.
    K(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Show {
    Tj,
    TJ,
    Quote,
    DQuote,
}

#[derive(Clone, Debug)]
pub struct Run {
    pub op: usize,
    pub font: String,
    pub size: f64,
    tc: f64,
    tw: f64,
    th: f64,
    rise: f64,
    /// Espacio de texto → página, al empezar el tramo.
    pub m: M,
    /// Matriz de la página (CTM) y matriz de línea de texto vigentes en el tramo.
    ctm: M,
    tlm: M,
    pub items: Vec<Item>,
    kind: Show,
    hex: bool,
    /// La fuente usa 2 bytes por glifo.
    two_byte: bool,
    pub ok: bool,
    /// Operadores que fijaron el color de relleno vigente (vacío = negro por defecto).
    fill: Vec<Operation>,
    /// Párrafo marcado por nosotros (`TAG`) al que pertenece; 0 = sin marca.
    tag: u32,
}

/// Marca de contenido que rodea el texto de un párrafo al que se le cambió el formato. Con
/// tamaños mezclados o muy pequeños ya no se podría reconocer solo por las distancias.
const TAG: &str = "SlimeBlock";

impl Run {
    fn item_adv(&self, it: &Item) -> f64 {
        match it {
            Item::G { w, sp, .. } => (w / 1000.0 * self.size + self.tc + if *sp { self.tw } else { 0.0 }) * self.th,
            Item::K(k) => -k / 1000.0 * self.size * self.th,
        }
    }

    fn advance(&self) -> f64 {
        self.items.iter().map(|i| self.item_adv(i)).sum()
    }

    /// Caracteres visibles del tramo: (carácter, índice de elemento).
    fn chars(&self) -> Vec<(char, usize)> {
        let mut out: Vec<(char, usize)> = Vec::new();
        for (i, it) in self.items.iter().enumerate() {
            match it {
                Item::G { s, .. } => {
                    for ch in s.chars() {
                        out.push((ch, i));
                    }
                }
                Item::K(k) => {
                    if *k <= -SPACE_KERN && out.last().map(|c| c.0 != ' ').unwrap_or(true) {
                        out.push((' ', i));
                    }
                }
            }
        }
        out
    }

    /// Inicio y fin (en espacio de texto) de cada carácter que devuelve `chars()`.
    fn char_spans(&self) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        let mut last_space = false;
        let mut any = false;
        let mut x = 0.0;
        for it in &self.items {
            let adv = self.item_adv(it);
            match it {
                Item::G { s, .. } => {
                    let n = s.chars().count().max(1) as f64;
                    for (k, ch) in s.chars().enumerate() {
                        out.push((x + adv * k as f64 / n, x + adv * (k + 1) as f64 / n));
                        last_space = ch == ' ';
                        any = true;
                    }
                }
                Item::K(k) => {
                    if *k <= -SPACE_KERN && (!any || !last_space) {
                        out.push((x, x + adv));
                        last_space = true;
                        any = true;
                    }
                }
            }
            x += adv;
        }
        out
    }

    fn scale(&self) -> f64 {
        (self.m[0] * self.m[0] + self.m[1] * self.m[1]).sqrt()
    }

    fn origin(&self) -> (f64, f64) {
        apply(&self.m, 0.0, self.rise)
    }

    /// Caja del tramo en la página: [izq, abajo, der, arriba].
    fn bbox(&self) -> [f64; 4] {
        let adv = self.advance();
        let pts = [
            apply(&self.m, 0.0, self.rise - 0.25 * self.size),
            apply(&self.m, adv, self.rise - 0.25 * self.size),
            apply(&self.m, 0.0, self.rise + 0.8 * self.size),
            apply(&self.m, adv, self.rise + 0.8 * self.size),
        ];
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in pts {
            b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
        }
        b
    }
}

#[derive(Clone, Debug)]
struct State {
    ctm: M,
    tm: M,
    tlm: M,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    rise: f64,
    font: String,
    size: f64,
    fill: Vec<Operation>,
}

impl State {
    fn new() -> Self {
        State { ctm: IDENT, tm: IDENT, tlm: IDENT, tc: 0.0, tw: 0.0, th: 1.0, tl: 0.0, rise: 0.0, font: String::new(), size: 0.0, fill: Vec::new() }
    }
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub op: usize,
    pub bbox: [f64; 4],
    pub image: bool,
}

fn decode_items(font: Option<&FontInfo>, bytes: &[u8]) -> Vec<Item> {
    let two = font.map(|f| f.two_byte).unwrap_or(false);
    let mut out = Vec::new();
    let mut push = |code: u32, single: bool| {
        // Un glifo que no se sabe leer (símbolos sin tabla de caracteres) se muestra como «▯».
        let (w, s) = match font {
            Some(f) => (f.width(code), f.to_uni.get(&code).cloned().unwrap_or_else(|| UNKNOWN.to_string())),
            None => (500.0, UNKNOWN.to_string()),
        };
        out.push(Item::G { code, w, s, sp: single && code == 32 });
    };
    if two {
        for p in bytes.chunks(2) {
            if p.len() == 2 {
                push(((p[0] as u32) << 8) | p[1] as u32, false);
            }
        }
    } else {
        for b in bytes {
            push(*b as u32, true);
        }
    }
    out
}

struct Interp<'a> {
    st: State,
    stack: Vec<State>,
    fonts: &'a HashMap<String, FontInfo>,
    path: Vec<(f64, f64)>,
    /// Marcas de contenido abiertas: el párrafo marcado vigente en cada nivel.
    marks: Vec<u32>,
}

impl<'a> Interp<'a> {
    fn new(fonts: &'a HashMap<String, FontInfo>) -> Self {
        Interp { st: State::new(), stack: Vec::new(), fonts, path: Vec::new(), marks: Vec::new() }
    }

    fn make_run(&self, idx: usize, kind: Show, items: Vec<Item>, hex: bool) -> Run {
        let font = self.fonts.get(&self.st.font);
        Run {
            op: idx,
            font: self.st.font.clone(),
            size: self.st.size,
            tc: self.st.tc,
            tw: self.st.tw,
            th: self.st.th,
            rise: self.st.rise,
            m: mul(&self.st.tm, &self.st.ctm),
            ctm: self.st.ctm,
            tlm: self.st.tlm,
            items,
            kind,
            hex,
            two_byte: font.map(|f| f.two_byte).unwrap_or(false),
            ok: font.map(|f| f.ok).unwrap_or(false) && self.st.size != 0.0,
            fill: self.st.fill.clone(),
            tag: self.marks.last().copied().unwrap_or(0),
        }
    }

    fn next_line(&mut self, tx: f64, ty: f64) {
        self.st.tlm = mul(&[1.0, 0.0, 0.0, 1.0, tx, ty], &self.st.tlm);
        self.st.tm = self.st.tlm;
    }

    /// Ejecuta un operador. Devuelve el tramo de texto si lo pinta, o la forma si pinta
    /// un trazado o una imagen.
    fn step(&mut self, idx: usize, op: &Operation, xobj_is_image: &dyn Fn(&[u8]) -> bool) -> (Option<Run>, Option<Shape>) {
        let n = |i: usize| op.operands.get(i).and_then(num).unwrap_or(0.0);
        let font = self.fonts.get(&self.st.font);
        match op.operator.as_str() {
            "BMC" => self.marks.push(self.marks.last().copied().unwrap_or(0)),
            "BDC" => {
                let ours = matches!(op.operands.first(), Some(Object::Name(t)) if t.as_slice() == TAG.as_bytes());
                let id = match op.operands.get(1) {
                    Some(Object::Dictionary(d)) if ours => d.get(b"N").ok().and_then(num).unwrap_or(0.0) as u32,
                    _ => self.marks.last().copied().unwrap_or(0),
                };
                self.marks.push(id);
            }
            "EMC" => {
                self.marks.pop();
            }
            "q" => self.stack.push(self.st.clone()),
            "Q" => {
                if let Some(s) = self.stack.pop() {
                    self.st = s;
                }
            }
            "cm" => {
                let m = [n(0), n(1), n(2), n(3), n(4), n(5)];
                self.st.ctm = mul(&m, &self.st.ctm);
            }
            "BT" => {
                self.st.tm = IDENT;
                self.st.tlm = IDENT;
            }
            "Tc" => self.st.tc = n(0),
            "Tw" => self.st.tw = n(0),
            "Tz" => self.st.th = n(0) / 100.0,
            "TL" => self.st.tl = n(0),
            "Ts" => self.st.rise = n(0),
            "g" | "rg" | "k" => self.st.fill = vec![op.clone()],
            "cs" => self.st.fill = vec![op.clone()],
            "sc" | "scn" => {
                self.st.fill.retain(|o| o.operator == "cs");
                self.st.fill.push(op.clone());
            }
            "Tf" => {
                if let Some(Object::Name(name)) = op.operands.first() {
                    self.st.font = String::from_utf8_lossy(name).to_string();
                }
                self.st.size = n(1);
            }
            "Td" => self.next_line(n(0), n(1)),
            "TD" => {
                self.st.tl = -n(1);
                self.next_line(n(0), n(1));
            }
            "Tm" => {
                self.st.tm = [n(0), n(1), n(2), n(3), n(4), n(5)];
                self.st.tlm = self.st.tm;
            }
            "T*" => self.next_line(0.0, -self.st.tl),
            "Tj" | "'" | "\"" | "TJ" => {
                let kind = match op.operator.as_str() {
                    "Tj" => Show::Tj,
                    "TJ" => Show::TJ,
                    "'" => Show::Quote,
                    _ => Show::DQuote,
                };
                if kind == Show::DQuote {
                    self.st.tw = n(0);
                    self.st.tc = n(1);
                }
                if matches!(kind, Show::Quote | Show::DQuote) {
                    self.next_line(0.0, -self.st.tl);
                }
                let mut items = Vec::new();
                let mut hex = false;
                let arg = match kind {
                    Show::DQuote => op.operands.get(2),
                    _ => op.operands.first(),
                };
                match arg {
                    Some(Object::String(b, f)) => {
                        hex = *f == StringFormat::Hexadecimal;
                        items = decode_items(font, b);
                    }
                    Some(Object::Array(a)) => {
                        for o in a {
                            match o {
                                Object::String(b, f) => {
                                    hex |= *f == StringFormat::Hexadecimal;
                                    items.extend(decode_items(font, b));
                                }
                                other => {
                                    if let Some(k) = num(other) {
                                        items.push(Item::K(k));
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
                let run = self.make_run(idx, kind, items, hex);
                let adv = run.advance();
                self.st.tm = mul(&[1.0, 0.0, 0.0, 1.0, adv, 0.0], &self.st.tm);
                return (Some(run), None);
            }
            // trazados
            "m" | "l" => self.path.push(apply(&self.st.ctm, n(0), n(1))),
            "c" => {
                for k in 0..3 {
                    self.path.push(apply(&self.st.ctm, n(k * 2), n(k * 2 + 1)));
                }
            }
            "v" | "y" => {
                for k in 0..2 {
                    self.path.push(apply(&self.st.ctm, n(k * 2), n(k * 2 + 1)));
                }
            }
            "re" => {
                let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                for (px, py) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                    self.path.push(apply(&self.st.ctm, px, py));
                }
            }
            "n" => self.path.clear(),
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                let pts = std::mem::take(&mut self.path);
                if !pts.is_empty() {
                    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                    for p in pts {
                        b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
                    }
                    return (None, Some(Shape { op: idx, bbox: b, image: false }));
                }
            }
            "Do" => {
                if let Some(Object::Name(name)) = op.operands.first() {
                    if xobj_is_image(name) {
                        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                            let p = apply(&self.st.ctm, x, y);
                            b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
                        }
                        return (None, Some(Shape { op: idx, bbox: b, image: true }));
                    }
                }
            }
            _ => {}
        }
        (None, None)
    }
}

// ---------------------------------------------------------------- modelo de página

/// Posición de un carácter de la línea: (tramo dentro de la línea, carácter dentro del tramo).
/// `None` es un espacio «virtual» entre dos tramos.
type Pos = Option<(usize, usize)>;

#[derive(Clone, Debug)]
pub struct Line {
    /// Índices en `PageModel::runs`, de izquierda a derecha.
    pub runs: Vec<usize>,
    /// [izq, abajo, der, arriba] en coordenadas de la página.
    pub bbox: [f64; 4],
    pub text: String,
    map: Vec<Pos>,
    /// Tamaño de letra aproximado en puntos de página.
    pub size: f64,
    /// Dirección de escritura (vector unitario) y posición de la línea base medida en
    /// perpendicular a ella.
    pub dir: (f64, f64),
    pub base: f64,
    /// Para cada carácter de `text`: inicio y fin medidos a lo largo de la línea base.
    pub spans: Vec<(f64, f64)>,
    /// Párrafo al que pertenece (índice en `PageModel::blocks`).
    pub block: usize,
    tag: u32,
}

impl Line {
    pub fn start(&self) -> f64 {
        self.spans.first().map(|s| s.0).unwrap_or(0.0)
    }

    pub fn end(&self) -> f64 {
        self.spans.last().map(|s| s.1).unwrap_or(0.0)
    }

    /// Posición a lo largo de la línea del hueco anterior al carácter `pos`.
    pub fn caret_at(&self, pos: usize) -> f64 {
        match self.spans.get(pos) {
            Some(s) => s.0,
            None => self.end(),
        }
    }
}

/// Párrafo: líneas consecutivas con el mismo interlineado.
#[derive(Clone, Debug)]
pub struct Block {
    /// De arriba abajo.
    pub lines: Vec<usize>,
    pub leading: Option<f64>,
}

pub struct PageModel {
    ops: Vec<Operation>,
    pub runs: Vec<Run>,
    pub shapes: Vec<Shape>,
    fonts: HashMap<String, FontInfo>,
    pub lines: Vec<Line>,
    pub blocks: Vec<Block>,
}

impl PageModel {
    /// Interlineado del párrafo (o uno razonable si solo tiene una línea).
    pub fn leading(&self, block: usize, size: f64) -> f64 {
        self.blocks.get(block).and_then(|b| b.leading).unwrap_or(size * 1.25)
    }

    /// Margen izquierdo del párrafo: donde empiezan sus líneas (sin contar la primera,
    /// que puede llevar sangría o un rótulo).
    /// Nombre de la fuente del primer tramo de una línea, sin el prefijo de subconjunto.
    pub fn line_font(&self, line: &Line) -> String {
        let base = line.runs.first().and_then(|ri| self.fonts.get(&self.runs[*ri].font)).map(|f| f.base.clone()).unwrap_or_default();
        match base.split_once('+') {
            Some((pre, rest)) if pre.len() == 6 => rest.to_string(),
            _ => base,
        }
    }

    /// Cajas (en la página: [izq, abajo, der, arriba]) de los tramos de letra pequeña que van
    /// dentro de una línea de letra mayor: subíndices, superíndices y límites de fórmulas.
    pub fn small_runs(&self) -> Vec<[f64; 4]> {
        let mut out = Vec::new();
        for l in &self.lines {
            for &ri in &l.runs {
                let r = &self.runs[ri];
                let size = (r.size * r.scale()).abs();
                if size < 0.86 * l.size && r.chars().iter().any(|c| c.0 != ' ') {
                    out.push(r.bbox());
                }
            }
        }
        out
    }

    /// Resumen de un tramo para depurar: operador, tamaño, posición, texto y huecos grandes.
    pub fn debug_run(&self, ri: usize) -> String {
        let r = &self.runs[ri];
        let o = r.origin();
        let text: String = r.chars().iter().map(|c| c.0).collect();
        let kerns: Vec<i64> = r.items.iter().filter_map(|i| if let Item::K(k) = i { Some(*k as i64) } else { None }).filter(|k| k.abs() > 400).collect();
        format!("op {} tam {:.1} x {:.1}..{:.1} y {:.1} sube {:.1} «{}» huecos {:?}", r.op, r.size * r.scale(), o.0, o.0 + r.advance() * r.scale(), o.1, r.rise, text, kerns)
    }

    pub fn block_start(&self, block: usize) -> f64 {
        let Some(b) = self.blocks.get(block) else { return 0.0 };
        let rest = if b.lines.len() > 1 { &b.lines[1..] } else { &b.lines[..] };
        rest.iter().map(|&l| self.lines[l].start()).fold(f64::MAX, f64::min)
    }
}

fn build_blocks(lines: &mut [Line]) -> Vec<Block> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|a, b| lines[*b].base.total_cmp(&lines[*a].base).then(lines[*a].start().total_cmp(&lines[*b].start())));
    let mut blocks: Vec<Block> = Vec::new();
    for li in order {
        let l = &lines[li];
        let mut found = None;
        let reach = if l.tag != 0 { usize::MAX } else { 12 };
        for (bi, b) in blocks.iter().enumerate().rev().take(reach) {
            let p = &lines[*b.lines.last().unwrap()];
            if p.tag != l.tag {
                continue;
            }
            if l.tag != 0 {
                found = Some((bi, p.base - l.base));
                break;
            }
            let sz = p.size.max(l.size);
            let gap = p.base - l.base;
            let same_dir = (p.dir.0 - l.dir.0).abs() < 0.02 && (p.dir.1 - l.dir.1).abs() < 0.02;
            let similar = sz < 1.35 * p.size.min(l.size);
            let regular = match b.leading {
                Some(lead) => (gap - lead).abs() < 0.2 * lead,
                None => gap > 0.5 * sz && gap < 2.0 * sz,
            };
            let overlap = l.start() < p.end() && l.end() > p.start();
            if same_dir && similar && regular && overlap {
                found = Some((bi, gap));
                break;
            }
        }
        match found {
            Some((bi, gap)) => {
                blocks[bi].lines.push(li);
                blocks[bi].leading.get_or_insert(gap);
                lines[li].block = bi;
            }
            None => {
                lines[li].block = blocks.len();
                blocks.push(Block { lines: vec![li], leading: None });
            }
        }
    }
    blocks
}

fn build_lines(runs: &[Run]) -> Vec<Line> {
    struct Tmp {
        idx: Vec<usize>,
        dir: (f64, f64),
        perp: f64,
        lo: f64,
        hi: f64,
        size: f64,
        tag: u32,
    }
    let mut tmp: Vec<Tmp> = Vec::new();
    for (ri, r) in runs.iter().enumerate() {
        if !r.ok || r.chars().is_empty() {
            continue;
        }
        let sc = r.scale();
        if sc < 1e-9 {
            continue;
        }
        let dir = (r.m[0] / sc, r.m[1] / sc);
        let o = r.origin();
        let along = o.0 * dir.0 + o.1 * dir.1;
        let perp = -o.0 * dir.1 + o.1 * dir.0;
        // la altura respecto a la línea se mide sin el desplazamiento de sub/superíndice
        let base = apply(&r.m, 0.0, 0.0);
        let perp_base = -base.0 * dir.1 + base.1 * dir.0;
        let size = (r.size * sc).abs();
        let end = along + r.advance() * sc;
        let _ = perp;
        let found = tmp.iter_mut().find(|t| {
            t.tag == r.tag
                && (t.dir.0 - dir.0).abs() < 0.02
                && (t.dir.1 - dir.1).abs() < 0.02
                && (t.perp - perp_base).abs() < 0.45 * t.size.max(size)
                && (r.tag != 0 || (along < t.hi + COLUMN_KERN / 1000.0 * t.size.max(size) && end > t.lo - COLUMN_KERN / 1000.0 * t.size.max(size)))
        });
        match found {
            Some(t) => {
                t.idx.push(ri);
                t.lo = t.lo.min(along);
                t.hi = t.hi.max(end);
                if size > t.size {
                    t.size = size;
                    t.perp = perp_base;
                }
            }
            None => tmp.push(Tmp { idx: vec![ri], dir, perp: perp_base, lo: along, hi: end, size, tag: r.tag }),
        }
    }
    let mut lines = Vec::new();
    for t in tmp {
        let mut idx = t.idx;
        let key = |ri: usize| {
            let o = runs[ri].origin();
            o.0 * t.dir.0 + o.1 * t.dir.1
        };
        idx.sort_by(|a, b| key(*a).total_cmp(&key(*b)));
        let mut text = String::new();
        let mut map: Vec<Pos> = Vec::new();
        let mut spans: Vec<(f64, f64)> = Vec::new();
        let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let mut prev_end: Option<f64> = None;
        for (li, &ri) in idx.iter().enumerate() {
            let r = &runs[ri];
            let chars = r.chars();
            let cs = r.char_spans();
            let start = key(ri);
            let sc = r.scale();
            if let Some(pe) = prev_end {
                let gap = start - pe;
                let starts_space = chars.first().map(|c| c.0 == ' ').unwrap_or(false);
                if gap > 0.15 * t.size && !text.ends_with(' ') && !starts_space {
                    text.push(' ');
                    map.push(None);
                    spans.push((pe, start));
                }
            }
            for (ci, (ch, _)) in chars.iter().enumerate() {
                text.push(*ch);
                map.push(Some((li, ci)));
                let (x0, x1) = cs.get(ci).copied().unwrap_or((0.0, 0.0));
                spans.push((start + x0 * sc, start + x1 * sc));
            }
            prev_end = Some(start + r.advance() * r.scale());
            let b = r.bbox();
            bbox = [bbox[0].min(b[0]), bbox[1].min(b[1]), bbox[2].max(b[2]), bbox[3].max(b[3])];
        }
        lines.push(Line { runs: idx, bbox, text, map, size: t.size, dir: t.dir, base: t.perp, spans, block: 0, tag: t.tag });
    }
    lines
}

// ---------------------------------------------------------------- editor

pub struct Editor {
    doc: Document,
    pages: Vec<ObjectId>,
}

/// Fuente del sistema preparada para incrustarla (ver `fonts.rs`).
#[derive(Debug)]
pub struct EmbedFont {
    pub ps_name: String,
    /// Avance de cada código WinAnsi en milésimas de em.
    pub widths: Vec<f32>,
    /// Archivo TrueType reducido.
    pub data: Vec<u8>,
    pub bbox: [f64; 4],
    pub ascent: f64,
    pub descent: f64,
    pub cap_height: f64,
    pub italic_angle: f64,
    pub flags: i64,
    pub bold: bool,
}

/// Fuente para texto nuevo: una de las 14 estándar (por nombre) o una del sistema.
#[derive(Clone, Debug)]
pub struct FontSpec {
    /// «Helvetica», «Times-Bold»… o el nombre PostScript de la fuente incrustada.
    pub base: String,
    pub embed: Option<std::rc::Rc<EmbedFont>>,
}

impl FontSpec {
    pub fn standard(base: &str) -> Self {
        FontSpec { base: base.to_string(), embed: None }
    }

    fn widths(&self, std: StdWidths) -> Option<Vec<f32>> {
        match &self.embed {
            Some(e) => Some(e.widths.clone()),
            None => std(&self.base),
        }
    }
}

/// Palabra reconocida por OCR: comienzo de su línea base y anchura, en la página.
pub struct OcrWord {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub size: f64,
}

/// Línea reconocida por OCR, con la zona que ocupa y sus colores de papel y tinta.
pub struct OcrLine {
    pub words: Vec<OcrWord>,
    /// [izq, abajo, der, arriba]
    pub cover: [f64; 4],
    pub bg: [f64; 3],
    pub fg: [f64; 3],
}

/// Línea que se escribe con su propia fuente, tamaño y color (OCR a texto editable).
pub struct StyledLine {
    /// Dirección del texto (vector unitario, en la página).
    pub dir: (f64, f64),
    pub size: f64,
    /// Estirado horizontal (1 = normal).
    pub stretch: f64,
    pub fg: [f64; 3],
    /// Tramos: fuente y palabras con el comienzo de su línea base.
    pub runs: Vec<(FontSpec, Vec<(String, (f64, f64))>)>,
    /// Subrayados: las cuatro esquinas de cada uno.
    pub rules: Vec<[(f64, f64); 4]>,
}

/// Formato elegido por el usuario para el texto que escribe. Lo que queda en `None` se
/// hereda del texto de al lado.
#[derive(Clone, Debug, Default)]
pub struct TextStyle {
    pub font: Option<FontSpec>,
    /// Tamaño en puntos.
    pub size: Option<f64>,
    pub color: Option<[f64; 3]>,
    /// Espacio extra entre caracteres, en puntos.
    pub spacing: Option<f64>,
    /// 1 = superíndice, −1 = subíndice.
    pub script: i8,
    pub underline: bool,
    pub strike: bool,
}

impl TextStyle {
    /// No cambia nada respecto al texto de al lado.
    pub fn plain(&self) -> bool {
        self.font.is_none() && self.size.is_none() && self.color.is_none() && self.spacing.is_none() && self.script == 0 && !self.underline && !self.strike
    }
}

/// Qué pasó al editar, para avisar al usuario.
#[derive(Default, Debug)]
pub struct Report {
    /// Fuente estándar usada porque la original no tenía algún carácter.
    pub substituted: Option<String>,
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Editor {
    pub fn open(bytes: &[u8]) -> Res<Self> {
        let doc = Document::load_mem(bytes).map_err(|e| e.to_string())?;
        if doc.is_encrypted() {
            return Err("encrypted".into());
        }
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        Ok(Editor { doc, pages })
    }

    pub fn save(&mut self) -> Res<Vec<u8>> {
        let mut out = Vec::new();
        self.doc.save_to(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// Acceso directo al documento de lopdf (para las notas, ver `notes.rs`).
    pub fn lo(&mut self) -> &mut Document {
        &mut self.doc
    }

    pub fn lo_ref(&self) -> &Document {
        &self.doc
    }

    pub fn page_ref(&self, page: usize) -> Res<ObjectId> {
        self.page_id(page)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Imágenes de una página: (operador `Do` que la pinta, caja [izq, abajo, der, arriba]).
    pub fn images(&self, page: usize, std: StdWidths) -> Res<Vec<(usize, [f64; 4])>> {
        let m = self.model(page, std)?;
        Ok(m.shapes.iter().filter(|s| s.image).map(|s| (s.op, s.bbox)).collect())
    }

    /// Lleva la imagen que pinta el operador `op` de la caja `from` a la caja `to` (las dos en
    /// coordenadas de página): moverla y cambiarle el tamaño. Se envuelve el operador en
    /// `q … cm … Q` con la matriz que, aplicada antes de la vigente, equivale a ese cambio en
    /// la página; el resto del contenido no se toca.
    pub fn transform_image(&mut self, page: usize, op: usize, from: [f64; 4], to: [f64; 4], std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        if model.ops.get(op).map(|o| o.operator.as_str()) != Some("Do") {
            return Err("image".into());
        }
        // Muchas imágenes van recortadas a su propia caja (`re W n` dentro de un `q … Q`). Si se
        // moviera solo la imagen, quedaría fuera de su recorte y no se vería: se transforma el
        // grupo más amplio que contiene la imagen y nada más que recortes y matrices.
        let ops0 = &model.ops;
        let mut closing: HashMap<usize, usize> = HashMap::new();
        let mut stack: Vec<usize> = Vec::new();
        for (k, o) in ops0.iter().enumerate() {
            match o.operator.as_str() {
                "q" => stack.push(k),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        closing.insert(s, k);
                    }
                }
                _ => {}
            }
        }
        let only_clip = |a: usize, b: usize| {
            (a..=b).all(|k| k == op || matches!(ops0[k].operator.as_str(), "q" | "Q" | "cm" | "re" | "m" | "l" | "c" | "v" | "y" | "h" | "W" | "W*" | "n" | "gs" | "w" | "J" | "j" | "M" | "d" | "ri" | "i"))
        };
        let mut wrap: Option<(usize, usize)> = None;
        let mut enclosing: Vec<(usize, usize)> = closing.iter().filter(|(s, e)| **s < op && **e > op).map(|(s, e)| (*s, *e)).collect();
        enclosing.sort_by_key(|g| std::cmp::Reverse(g.0));
        for (s, e) in enclosing {
            if only_clip(s, e) {
                wrap = Some((s, e));
            } else {
                break;
            }
        }
        let no_images = |_: &[u8]| false;
        let mut it = Interp::new(&model.fonts);
        // matriz vigente donde se va a insertar el cambio
        let at = wrap.map(|w| w.0 + 1).unwrap_or(op);
        for (k, o) in model.ops.iter().enumerate().take(at) {
            it.step(k, o, &no_images);
        }
        let ctm = it.st.ctm;
        let sx = (to[2] - to[0]) / (from[2] - from[0]).max(1e-6);
        let sy = (to[3] - to[1]) / (from[3] - from[1]).max(1e-6);
        let t: M = [sx, 0.0, 0.0, sy, to[0] - from[0] * sx, to[1] - from[1] * sy];
        let m = mul(&mul(&ctm, &t), &invert(&ctm).ok_or("matrix")?);
        let mut ops = model.ops.clone();
        let cm = Operation::new("cm", m.iter().map(|v| real(*v)).collect());
        match wrap {
            // justo después del `q` del grupo: afecta al recorte y a la imagen
            Some((s, _)) => ops.insert(s + 1, cm),
            None => {
                let target = ops[op].clone();
                ops.splice(op..=op, [Operation::new("q", vec![]), cm, target, Operation::new("Q", vec![])]);
            }
        }
        self.write(page, ops)
    }

    /// Quita de la página la imagen que pinta el operador `op`.
    pub fn delete_image(&mut self, page: usize, op: usize, std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        if model.ops.get(op).map(|o| o.operator.as_str()) != Some("Do") {
            return Err("image".into());
        }
        let mut ops = model.ops.clone();
        ops.remove(op);
        self.write(page, ops)
    }

    fn page_id(&self, page: usize) -> Res<ObjectId> {
        self.pages.get(page).copied().ok_or_else(|| "page".to_string())
    }

    fn fonts(&self, pid: ObjectId, std: StdWidths) -> HashMap<String, FontInfo> {
        let mut out = HashMap::new();
        if let Ok(fonts) = self.doc.get_page_fonts(pid) {
            for (name, dict) in fonts {
                out.insert(String::from_utf8_lossy(&name).to_string(), font_info(&self.doc, dict, std));
            }
        }
        out
    }

    fn image_names(&self, pid: ObjectId) -> Vec<Vec<u8>> {
        let mut names = Vec::new();
        let mut scan = |res: &Dictionary| {
            if let Some(x) = res.get(b"XObject").ok().and_then(|o| dict_of(&self.doc, o)) {
                for (k, v) in x.iter() {
                    if let Some(d) = dict_of(&self.doc, v) {
                        let is_img = d.get(b"Subtype").ok().map(|o| resolve(&self.doc, o)).and_then(|o| o.as_name().ok()) == Some(b"Image".as_slice());
                        if is_img {
                            names.push(k.clone());
                        }
                    }
                }
            }
        };
        if let Ok((inline, ids)) = self.doc.get_page_resources(pid) {
            if let Some(d) = inline {
                scan(d);
            }
            for id in ids {
                if let Ok(d) = self.doc.get_dictionary(id) {
                    scan(d);
                }
            }
        }
        names
    }

    fn model_from(&self, pid: ObjectId, ops: Vec<Operation>, fonts: HashMap<String, FontInfo>) -> PageModel {
        let images = self.image_names(pid);
        let is_image = |n: &[u8]| images.iter().any(|x| x.as_slice() == n);
        let mut runs = Vec::new();
        let mut shapes = Vec::new();
        {
            let mut it = Interp::new(&fonts);
            for (i, op) in ops.iter().enumerate() {
                let (r, s) = it.step(i, op, &is_image);
                if let Some(r) = r {
                    runs.push(r);
                }
                if let Some(s) = s {
                    shapes.push(s);
                }
            }
        }
        let mut lines = build_lines(&runs);
        let blocks = build_blocks(&mut lines);
        PageModel { ops, runs, shapes, fonts, lines, blocks }
    }

    /// Lee y analiza el contenido de una página.
    pub fn model(&self, page: usize, std: StdWidths) -> Res<PageModel> {
        let pid = self.page_id(page)?;
        let data = self.doc.get_page_content(pid);
        let content = Content::decode(&data).map_err(|e| e.to_string())?;
        let fonts = self.fonts(pid, std);
        let ops = split_columns(content.operations, &fonts);
        Ok(self.model_from(pid, ops, fonts))
    }

    /// Resumen de las fuentes de una página (para diagnóstico).
    pub fn debug_fonts(&self, page: usize, std: StdWidths) -> Vec<String> {
        let Ok(pid) = self.page_id(page) else { return Vec::new() };
        let mut v: Vec<String> = self
            .fonts(pid, std)
            .iter()
            .map(|(n, f)| format!("{n}: {} 2bytes={} ok={} unicode={} anchos={} flags={}", f.base, f.two_byte, f.ok, f.to_uni.len(), f.widths.len(), f.flags))
            .collect();
        v.sort();
        v
    }

    fn write(&mut self, page: usize, ops: Vec<Operation>) -> Res<()> {
        let pid = self.page_id(page)?;
        let data = Content { operations: ops }.encode().map_err(|e| e.to_string())?;
        self.doc.change_page_content(pid, data).map_err(|e| e.to_string())
    }

    /// Añade una fuente a los recursos de la página y devuelve su nombre de recurso.
    fn add_font(&mut self, page: usize, spec: &FontSpec) -> Res<String> {
        self.add_font_as(page, &spec.base, None, |doc| font_object(doc, spec))
    }

    /// Como `add_font`, con el nombre de recurso impuesto (`forced`) si se da.
    fn add_font_as(&mut self, page: usize, base: &str, forced: Option<&str>, make: impl FnOnce(&mut Document) -> ObjectId) -> Res<String> {
        let pid = self.page_id(page)?;
        // copia completa de los recursos (propios o heredados) para no tocar otras páginas
        let mut res = Dictionary::new();
        if let Ok((inline, ids)) = self.doc.get_page_resources(pid) {
            for id in ids.iter().rev() {
                if let Ok(d) = self.doc.get_dictionary(*id) {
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
        let mut fonts = match res.get(b"Font").ok().and_then(|o| dict_of(&self.doc, o)) {
            Some(d) => d.clone(),
            None => Dictionary::new(),
        };
        // ¿ya existe una entrada nuestra para esta fuente?
        for (k, v) in fonts.iter() {
            if k.starts_with(b"SlimeF") {
                if let Some(d) = dict_of(&self.doc, v) {
                    if d.get(b"BaseFont").ok().and_then(|o| o.as_name().ok()) == Some(base.as_bytes()) {
                        return Ok(String::from_utf8_lossy(k).to_string());
                    }
                }
            }
        }
        let mut n = 1;
        let name = loop {
            if let Some(f) = forced {
                break f.to_string();
            }
            let cand = format!("SlimeF{n}");
            if !fonts.has(cand.as_bytes()) {
                break cand;
            }
            n += 1;
        };
        let fid = make(&mut self.doc);
        fonts.set(name.as_bytes().to_vec(), Object::Reference(fid));
        res.set("Font", Object::Dictionary(fonts));
        let page_dict = self.doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?;
        page_dict.set("Resources", Object::Dictionary(res));
        Ok(name)
    }

    // ------------------------------------------------------------ editar una línea

    /// Sustituye el texto de una línea. `old` debe coincidir con el texto actual de la línea.
    pub fn edit_line(&mut self, page: usize, line_idx: usize, old: &str, new: &str, style: Option<&TextStyle>, std: StdWidths) -> Res<Report> {
        self.edit_line_impl(page, line_idx, old, new, None, style, std)
    }

    /// Marca el párrafo de una línea para que siga siendo uno solo aunque cambien sus tamaños.
    pub fn tag_block(&mut self, page: usize, line_idx: usize, std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        let line = model.lines.get(line_idx).ok_or("line")?;
        if line.tag != 0 {
            return Ok(());
        }
        let id = model.runs.iter().map(|r| r.tag).max().unwrap_or(0) + 1;
        let block = model.blocks.get(line.block).ok_or("block")?;
        let mine: std::collections::HashSet<usize> = block.lines.iter().flat_map(|l| &model.lines[*l].runs).map(|r| model.runs[*r].op).collect();
        let mut ops = Vec::with_capacity(model.ops.len() + mine.len() * 2);
        for (i, op) in model.ops.iter().enumerate() {
            if mine.contains(&i) {
                ops.extend([tag_op(id), op.clone(), Operation::new("EMC", vec![])]);
            } else {
                ops.push(op.clone());
            }
        }
        self.write(page, ops)
    }

    /// Cambia el formato de los caracteres `from..to` de una línea sin cambiar su texto.
    pub fn restyle_line(&mut self, page: usize, line_idx: usize, from: usize, to: usize, style: &TextStyle, std: StdWidths) -> Res<Report> {
        let model = self.model(page, std)?;
        let text = model.lines.get(line_idx).ok_or("line")?.text.clone();
        let n = text.chars().count();
        let (from, to) = (from.min(n), to.min(n));
        if from >= to || style.plain() {
            return Ok(Report::default());
        }
        self.edit_line_impl(page, line_idx, &text, &text, Some((from, to)), Some(style), std)
    }

    #[allow(clippy::too_many_arguments)]
    fn edit_line_impl(&mut self, page: usize, line_idx: usize, old: &str, new: &str, range: Option<(usize, usize)>, style: Option<&TextStyle>, std: StdWidths) -> Res<Report> {
        let model = self.model(page, std)?;
        let line = model.lines.get(line_idx).ok_or("line")?.clone();
        if line.text != old {
            return Err("stale".into());
        }
        let restyle = range.is_some();
        let new_clean: String = new.chars().map(|c| if c == '\n' || c == '\t' || c == '\r' { ' ' } else { c }).collect();
        let s: Vec<char> = line.text.chars().collect();
        let n: Vec<char> = new_clean.chars().collect();
        if s == n && !restyle {
            return Ok(Report::default());
        }
        let mut p = 0;
        let mut suf = 0;
        match range {
            Some((a, b)) => {
                p = a;
                suf = s.len() - b;
            }
            None => {
                while p < s.len() && p < n.len() && s[p] == n[p] {
                    p += 1;
                }
                while suf < s.len() - p && suf < n.len() - p && s[s.len() - 1 - suf] == n[n.len() - 1 - suf] {
                    suf += 1;
                }
            }
        }
        let removed: Vec<usize> = (p..s.len() - suf).collect();
        let inserted: String = n[p..n.len() - suf].iter().collect();
        // subrayados y tachados que hay que dibujar: (tramo de la línea, datos)
        let mut decors: Vec<(usize, Decor)> = Vec::new();

        // tramo donde se inserta
        let at = |i: usize| line.map.get(i).copied().flatten();
        let target: (usize, usize) = if let Some(pos) = removed.iter().find_map(|&i| at(i)) {
            pos
        } else if p > 0 && at(p - 1).is_some() {
            let (li, ci) = at(p - 1).unwrap();
            (li, ci + 1)
        } else if let Some(pos) = at(p) {
            pos
        } else if p > 0 {
            // tras un espacio virtual: al principio del tramo siguiente o al final del anterior
            match (p..s.len()).find_map(at) {
                Some(pos) => pos,
                None => (0..p).rev().find_map(at).map(|(li, ci)| (li, ci + 1)).ok_or("empty")?,
            }
        } else {
            return Err("empty".into());
        };

        // caracteres eliminados por tramo
        let mut rm: HashMap<usize, Vec<usize>> = HashMap::new();
        for &i in &removed {
            if let Some((li, ci)) = at(i) {
                rm.entry(li).or_default().push(ci);
            }
        }
        rm.entry(target.0).or_default();

        let mut report = Report::default();
        // nuevas operaciones por índice de operador original
        let mut replace: HashMap<usize, Vec<Operation>> = HashMap::new();
        let mut extra_fonts: HashMap<String, FontInfo> = HashMap::new();
        // (posición del tramo en la línea, variación de avance en la página)
        let mut deltas: Vec<(usize, (f64, f64))> = Vec::new();

        // interlineado de espacios típico de la línea (para espacios nuevos sin glifo de espacio)
        let mut space_ks: Vec<f64> = Vec::new();
        for &ri in &line.runs {
            for it in &model.runs[ri].items {
                if let Item::K(k) = it {
                    if *k <= -SPACE_KERN && *k > -900.0 {
                        space_ks.push(-*k);
                    }
                }
            }
        }
        space_ks.sort_by(|a, b| a.total_cmp(b));
        let space_k = if space_ks.is_empty() { 300.0 } else { space_ks[space_ks.len() / 2] };

        // glifos que la página ya usa con cada fuente: carácter → código
        let mut used: HashMap<String, HashMap<char, u32>> = HashMap::new();
        for r in &model.runs {
            let m = used.entry(r.font.clone()).or_default();
            for it in &r.items {
                if let Item::G { code, s, .. } = it {
                    let mut cs = s.chars();
                    if let (Some(ch), None) = (cs.next(), cs.next()) {
                        if ch != UNKNOWN {
                            m.entry(ch).or_insert(*code);
                        }
                    }
                }
            }
        }

        let mut lis: Vec<usize> = rm.keys().copied().collect();
        lis.sort();
        for li in lis {
            let cis = &rm[&li];
            let ri = line.runs[li];
            let run = &model.runs[ri];
            let font = model.fonts.get(&run.font).ok_or("font")?;
            let chars = run.chars();
            // al cambiar el formato, cada tramo reescribe sus propios caracteres
            let own: String = if restyle { cis.iter().filter_map(|ci| chars.get(*ci).map(|c| c.0)).collect() } else { String::new() };
            let ins = if restyle {
                own.as_str()
            } else if li == target.0 {
                inserted.as_str()
            } else {
                ""
            };
            // rango de elementos tocados y texto que lo sustituye
            let (i0, i1, text): (usize, usize, String) = if cis.is_empty() {
                // inserción pura
                let ci = target.1;
                if ci >= chars.len() {
                    (run.items.len(), run.items.len(), ins.to_string())
                } else {
                    let item = chars[ci].1;
                    let first_of_item = chars.iter().position(|c| c.1 == item).unwrap_or(ci);
                    if first_of_item == ci {
                        (item, item, ins.to_string())
                    } else {
                        // en mitad de una ligadura: se parte
                        let all: Vec<char> = chars.iter().filter(|c| c.1 == item).map(|c| c.0).collect();
                        let k = ci - first_of_item;
                        let mut t: String = all[..k].iter().collect();
                        t.push_str(ins);
                        t.extend(all[k..].iter());
                        (item, item + 1, t)
                    }
                }
            } else {
                let (c0, c1) = (*cis.iter().min().unwrap(), *cis.iter().max().unwrap());
                let (a, b) = (chars[c0].1, chars[c1].1);
                let before: String = chars.iter().enumerate().filter(|(ci, c)| c.1 == a && *ci < c0).map(|(_, c)| c.0).collect();
                let after: String = chars.iter().enumerate().filter(|(ci, c)| c.1 == b && *ci > c1).map(|(_, c)| c.0).collect();
                (a, b + 1, format!("{before}{ins}{after}"))
            };

            // Codificar con la fuente original. Si la fuente es un subconjunto incrustado solo
            // se reutilizan glifos que la página ya dibuja con ella: así es seguro que existen.
            let code_for = |ch: char| -> Option<u32> {
                let code = if font.subset {
                    used.get(&run.font).and_then(|m| m.get(&ch)).copied()
                } else {
                    font.from_uni.get(&ch).copied()
                }?;
                (font.width(code) > 1.0).then_some(code)
            };
            let space_code = code_for(' ');
            let mut enc: Option<Vec<Item>> = Some(Vec::new());
            for ch in text.chars() {
                let Some(v) = enc.as_mut() else { break };
                if ch == ' ' && space_code.is_none() {
                    v.push(Item::K(-space_k));
                } else if let Some(code) = code_for(ch) {
                    v.push(Item::G { code, w: font.width(code), s: ch.to_string(), sp: !font.two_byte && code == 32 });
                } else {
                    enc = None;
                }
            }
            // con una fuente elegida por el usuario, el texto nuevo va siempre con ella
            let st = if ins.is_empty() { None } else { style.filter(|s| !s.plain()) };
            // subíndices y superíndices: conservan su proporción con el resto de la línea
            let own_size = (run.size * run.scale()).abs();
            let scaled: Option<TextStyle> = match st.and_then(|s| s.size) {
                Some(new) if restyle && own_size < 0.86 * line.size => st.map(|s| TextStyle { size: Some(new * own_size / line.size), ..s.clone() }),
                _ => None,
            };
            let st = scaled.as_ref().or(st);
            if st.map(|s| s.font.is_some()).unwrap_or(false) {
                enc = None;
            }

            let old_adv = run.advance();
            let new_ops: Vec<Operation>;
            let new_adv: f64;
            // Si más adelante hay un hueco grande (texto alineado a la derecha, tabulado), el
            // hueco absorbe el cambio de anchura para que lo que hay tras él no se mueva.
            let absorb = |tail: &mut [Item], d: f64| {
                if d.abs() > 1e-6 && run.size.abs() > 1e-6 {
                    let unit = run.size * run.th / 1000.0;
                    if let Some(Item::K(k)) = tail.iter_mut().find(|i| matches!(i, Item::K(k) if *k <= -1500.0)) {
                        let room = (-*k - 300.0).max(0.0) * unit;
                        let take = if d > 0.0 { d.min(room) } else { d };
                        *k += take / unit;
                    }
                }
            };
            if let (Some(items_new), None) = (enc.clone(), st) {
                let mut items = run.items[..i0].to_vec();
                items.extend(items_new);
                let tail_at = items.len();
                items.extend_from_slice(&run.items[i1.min(run.items.len())..]);
                let mut r2 = run.clone();
                r2.items = items;
                let d = r2.advance() - old_adv;
                absorb(&mut r2.items[tail_at..], d);
                new_adv = r2.advance();
                new_ops = show_ops(&r2, &model.ops[run.op]);
            } else {
                // El trozo nuevo va como tramo aparte: con otro formato, o con una fuente
                // estándar si la original no tiene algún carácter (nunca se dejan huecos).
                let mut left = run.clone();
                left.items = run.items[..i0].to_vec();
                let mut right = run.clone();
                right.items = run.items[i1.min(run.items.len())..].to_vec();
                let mut mid = run.clone();
                let keep_items = restyle && text == ins && st.map(|s| s.font.is_none()).unwrap_or(false);
                if keep_items {
                    // mismo texto y misma fuente: se conservan los glifos tal cual
                    mid.items = run.items[i0..i1.min(run.items.len())].to_vec();
                    mid.kind = Show::TJ;
                    apply_style(&mut mid, run, st);
                } else {
                    self.fill_mid(page, &mut mid, run, font, &text, enc, st, std, &mut extra_fonts, &mut report)?;
                }
                let d = left.advance() + mid.advance() + right.advance() - old_adv;
                absorb(&mut right.items, d);
                new_adv = left.advance() + mid.advance() + right.advance();
                let mut ops = Vec::new();
                ops.extend(show_ops(&left, &model.ops[run.op]));
                ops.extend(styled_ops(&mid, run, st.and_then(|s| s.color)));
                if !right.items.is_empty() {
                    let mut tail = right.clone();
                    tail.kind = Show::TJ;
                    ops.extend(show_ops(&tail, &Operation::new("TJ", vec![])));
                }
                new_ops = ops;
                if let Some(s) = st.filter(|s| s.underline || s.strike) {
                    let x0 = left.advance();
                    decors.push((li, Decor { m: run.m, x0, x1: x0 + mid.advance(), size: mid.size, rise: mid.rise, color: s.color.unwrap_or(fill_rgb(&run.fill)), underline: s.underline, strike: s.strike }));
                }
            }
            let d = new_adv - old_adv;
            deltas.push((li, (d * run.m[0], d * run.m[1])));
            replace.insert(run.op, new_ops);
        }

        // al cambiar el tamaño, los huecos entre tramos y la altura de los que van subidos o
        // bajados cambian en la misma proporción (si no, la línea se rompería en palabras sueltas)
        let mut raise: HashMap<usize, f64> = HashMap::new();
        if let Some(new) = style.and_then(|s| s.size).filter(|_| restyle && line.size > 0.01) {
            let k = new / line.size - 1.0;
            let along = |r: &Run| { let o = r.origin(); o.0 * line.dir.0 + o.1 * line.dir.1 };
            for (li, &ri) in line.runs.iter().enumerate() {
                if !rm.contains_key(&li) {
                    continue;
                }
                let r = &model.runs[ri];
                let o = apply(&r.m, 0.0, 0.0);
                let off = -o.0 * line.dir.1 + o.1 * line.dir.0 - line.base;
                if off.abs() > 0.01 {
                    raise.insert(li, off * k);
                }
                if let Some(&next) = line.runs.get(li + 1).filter(|_| rm.contains_key(&(li + 1))) {
                    let gap = along(&model.runs[next]) - along(r) - r.advance() * r.scale();
                    deltas.push((li, (gap * k * line.dir.0, gap * k * line.dir.1)));
                }
            }
        }

        // los huecos entre tramos que caen dentro de lo borrado también desaparecen
        if !restyle {
            for &i in &removed {
                if at(i).is_none() {
                    if let (Some(sp), Some((next, _))) = (line.spans.get(i), (i + 1..s.len()).find_map(at)) {
                        if next > 0 {
                            let w = sp.1 - sp.0;
                            deltas.push((next - 1, (-w * line.dir.0, -w * line.dir.1)));
                        }
                    }
                }
            }
        }

        // posiciones deseadas de cada tramo de la página
        let mut desired: HashMap<usize, (f64, f64)> = HashMap::new();
        for (ri, r) in model.runs.iter().enumerate() {
            let mut o = apply(&r.m, 0.0, 0.0);
            if let Some(li) = line.runs.iter().position(|x| *x == ri) {
                for (dl, v) in &deltas {
                    if *dl < li {
                        o.0 += v.0;
                        o.1 += v.1;
                    }
                }
                if let Some(h) = raise.get(&li) {
                    o.0 -= line.dir.1 * h;
                    o.1 += line.dir.0 * h;
                }
            }
            desired.insert(r.op, o);
        }

        // nueva lista de operadores, recordando de qué operador original viene cada uno
        let mut ops: Vec<Operation> = Vec::new();
        let mut origin_of: Vec<Option<usize>> = Vec::new();
        for (i, op) in model.ops.iter().enumerate() {
            match replace.remove(&i) {
                Some(list) => {
                    for (k, o) in list.into_iter().enumerate() {
                        ops.push(o);
                        // solo el primer operador de texto conserva la posición original
                        origin_of.push(if k == 0 { Some(i) } else { None });
                    }
                }
                None => {
                    ops.push(op.clone());
                    origin_of.push(Some(i));
                }
            }
        }

        let mut fonts = model.fonts.clone();
        fonts.extend(extra_fonts);
        let want: Vec<Option<(f64, f64)>> = origin_of.iter().map(|o| o.and_then(|i| desired.get(&i).copied())).collect();
        let mut ops = fix_positions(ops, want, &fonts)?;
        if !decors.is_empty() {
            let list: Vec<Decor> = decors
                .into_iter()
                .map(|(li, mut d)| {
                    for (dl, v) in &deltas {
                        if *dl < li {
                            d.m[4] += v.0;
                            d.m[5] += v.1;
                        }
                    }
                    d
                })
                .collect();
            append_decor(&mut ops, &list, &fonts);
        }

        // comprobación: se vuelve a interpretar y la línea debe decir exactamente lo pedido
        let pid = self.page_id(page)?;
        let check = self.model_from(pid, ops.clone(), fonts);
        // al cambiar solo el formato, un hueco puede pasar a contar (o no) como espacio
        let same = |t: &str| if restyle { t.chars().filter(|c| !c.is_whitespace()).collect() } else { norm(t) };
        let want = same(&new_clean);
        // con solo el formato cambiado, la línea puede juntarse con el texto que tiene al lado
        // en la misma altura (al agrandar un trozo de una ecuación, una celda…): basta con que
        // esté entera y en orden dentro de la línea que la contiene
        // (en una ecuación de varios pisos sus letras pueden quedar intercaladas con las del piso
        // de al lado: cuenta que estén todas y en su orden)
        let in_order = |t: &str| {
            let mut it = t.chars();
            want.chars().all(|w| it.any(|c| c == w))
        };
        let found = |l: &Line| {
            let t = same(&l.text);
            t == want || (restyle && !want.is_empty() && in_order(&t))
        };
        if !check.lines.iter().any(found) {
            return Err("verify".into());
        }
        self.write(page, ops)?;
        Ok(report)
    }

    // ------------------------------------------------------------ mover, partir y unir líneas

    /// Reescribe la página con algunos tramos recolocados. `moves` da el desplazamiento de
    /// cada tramo (índice en `model.runs`); `split` parte un tramo en dos y coloca la segunda
    /// mitad (desde el elemento indicado) en una posición nueva.
    fn relocate(&mut self, page: usize, model: &PageModel, moves: &HashMap<usize, (f64, f64)>, split: Option<(usize, usize, (f64, f64))>) -> Res<()> {
        let mut by_op: HashMap<usize, usize> = HashMap::new();
        for (ri, r) in model.runs.iter().enumerate() {
            by_op.insert(r.op, ri);
        }
        let mut ops: Vec<Operation> = Vec::new();
        let mut targets: Vec<Option<(f64, f64)>> = Vec::new();
        for (i, op) in model.ops.iter().enumerate() {
            let Some(&ri) = by_op.get(&i) else {
                ops.push(op.clone());
                targets.push(None);
                continue;
            };
            let run = &model.runs[ri];
            let origin = apply(&run.m, 0.0, 0.0);
            let mv = moves.get(&ri).copied().unwrap_or((0.0, 0.0));
            match split {
                Some((sri, item, to)) if sri == ri => {
                    if !matches!(run.kind, Show::Tj | Show::TJ) {
                        return Err("quote".into());
                    }
                    let mut left = run.clone();
                    left.items = run.items[..item].to_vec();
                    let mut right = run.clone();
                    right.items = run.items[item..].to_vec();
                    right.kind = Show::TJ;
                    ops.extend(show_ops(&left, op));
                    targets.push(Some(origin));
                    ops.extend(show_ops(&right, &Operation::new("TJ", vec![])));
                    targets.push(Some(to));
                }
                _ => {
                    ops.push(op.clone());
                    targets.push(Some((origin.0 + mv.0, origin.1 + mv.1)));
                }
            }
        }
        let ops = fix_positions(ops, targets, &model.fonts)?;
        self.write(page, ops)
    }

    /// Desplaza líneas enteras (p. ej. para abrir o cerrar hueco al añadir o quitar una línea).
    pub fn shift_lines(&mut self, page: usize, lines: &[usize], by: (f64, f64), std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        let mut moves = HashMap::new();
        for &l in lines {
            for &ri in &model.lines.get(l).ok_or("line")?.runs {
                moves.insert(ri, by);
            }
        }
        self.relocate(page, &model, &moves, None)
    }

    /// Parte una línea por el carácter `pos`: lo que queda a la derecha pasa a una línea nueva
    /// debajo y el resto del párrafo baja un interlineado.
    pub fn split_line(&mut self, page: usize, line_idx: usize, pos: usize, std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        let line = model.lines.get(line_idx).ok_or("line")?.clone();
        let d = line.dir;
        let nrm = (-d.1, d.0);
        let lead = model.leading(line.block, line.size);
        let down = (-nrm.0 * lead, -nrm.1 * lead);
        let mut moves: HashMap<usize, (f64, f64)> = HashMap::new();
        // las líneas siguientes del párrafo bajan
        if let Some(b) = model.blocks.get(line.block) {
            if let Some(at) = b.lines.iter().position(|l| *l == line_idx) {
                for &l in &b.lines[at + 1..] {
                    for &ri in &model.lines[l].runs {
                        moves.insert(ri, down);
                    }
                }
            }
        }
        let n = line.text.chars().count();
        let mut split = None;
        if pos < n {
            // primer carácter real desde `pos` (saltando espacios, que no deben abrir la línea nueva)
            let chars: Vec<char> = line.text.chars().collect();
            let mut p = pos;
            while p < n && (chars[p] == ' ' || line.map[p].is_none()) {
                p += 1;
            }
            if p < n {
                let (li, ci) = line.map[p].ok_or("map")?;
                let ri = line.runs[li];
                let run = &model.runs[ri];
                let item = run.chars().get(ci).map(|c| c.1).ok_or("char")?;
                let bs = model.block_start(line.block);
                let start = if bs.is_finite() && bs < 1e9 { bs } else { line.start() };
                let a_first = line.spans[p].0;
                let v = (d.0 * (start - a_first) + down.0, d.1 * (start - a_first) + down.1);
                // tramos completos a la derecha
                for &r2 in &line.runs[li + 1..] {
                    moves.insert(r2, v);
                }
                let first_item_of_run = run.chars().iter().position(|c| c.1 == item) == Some(0) && item == 0;
                if first_item_of_run || run.items[..item].iter().all(|i| matches!(i, Item::K(_))) {
                    moves.insert(ri, v);
                } else {
                    // punto de la página donde empieza hoy ese carácter, sobre la línea base del tramo
                    let x: f64 = run.items[..item].iter().map(|i| run.item_adv(i)).sum();
                    let o = apply(&run.m, x, 0.0);
                    split = Some((ri, item, (o.0 + v.0, o.1 + v.1)));
                }
            }
        }
        self.relocate(page, &model, &moves, split)
    }

    /// Reajusta las líneas de un párrafo a un ancho nuevo, como al estirar su cuadro: el borde
    /// izquierdo se mueve `d_left` y el derecho `d_right` (a lo largo del texto). El tamaño de
    /// letra no cambia: las palabras que ya no caben bajan a la línea siguiente y las que ahora
    /// caben suben. `line_idx` es cualquier línea del párrafo.
    ///
    /// Se respetan los saltos de línea «de verdad»: los que el documento hizo aunque la palabra
    /// siguiente cabía (fin de párrafo), los cambios de sangría y los huecos en blanco.
    pub fn reflow_block(&mut self, page: usize, line_idx: usize, d_left: f64, d_right: f64, std: StdWidths) -> Res<()> {
        self.reflow_block_ex(page, line_idx, d_left, d_right, true, std)
    }

    /// Como `reflow_block`. Con `keep_fitted` en false no se toma como fin de párrafo una
    /// línea solo porque la palabra siguiente cabía (tras cambiar el tamaño de la letra esa
    /// comparación ya no vale); siguen valiendo los cambios de sangría y los huecos.
    pub fn reflow_block_ex(&mut self, page: usize, line_idx: usize, d_left: f64, d_right: f64, keep_fitted: bool, std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        let block = model.lines.get(line_idx).ok_or("line")?.block;
        let ids = model.blocks.get(block).ok_or("block")?.lines.clone();
        let first = model.lines[*ids.first().ok_or("block")?].clone();
        let d = first.dir;
        let lead = model.leading(block, first.size);
        let old_left = ids.iter().map(|&l| model.lines[l].start()).fold(f64::MAX, f64::min);
        let old_right = ids.iter().map(|&l| model.lines[l].end()).fold(f64::MIN, f64::max);
        let (left, right) = (old_left + d_left, old_right + d_right);
        if right - left < 3.0 * first.size {
            return Err("narrow".into());
        }
        let count = |t: &str| t.chars().filter(|c| !c.is_whitespace()).count();
        // anchura de la primera palabra de una línea
        let first_word = |l: &Line| -> f64 {
            let chars: Vec<char> = l.text.chars().collect();
            let mut i = 0;
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            let s = i;
            while i < chars.len() && chars[i] != ' ' {
                i += 1;
            }
            if i > s {
                l.spans[i - 1].1 - l.spans[s].0
            } else {
                0.0
            }
        };
        // párrafos dentro del cuadro: (letras que tiene, sangría de sus líneas de continuación)
        let mut paras: Vec<(usize, f64)> = Vec::new();
        let (mut letters, mut cont, mut head) = (0usize, None::<f64>, first.start());
        for (i, &li) in ids.iter().enumerate() {
            let l = &model.lines[li];
            if letters == 0 {
                head = l.start();
                cont = None;
            } else if cont.is_none() {
                cont = Some(l.start());
            }
            letters += count(&l.text);
            let hard = match ids.get(i + 1) {
                None => true,
                Some(&ni) => {
                    let n = &model.lines[ni];
                    // la palabra siguiente cabía y aun así se cambió de línea
                    let fitted = keep_fitted && l.end() + 0.28 * l.size + first_word(n) <= old_right + 0.5;
                    // la línea siguiente no empieza donde las de continuación de este párrafo
                    let indent = cont.map(|c| (n.start() - c).abs() > 0.5 * l.size).unwrap_or(false);
                    let blank = l.base - n.base > 1.5 * lead;
                    fitted || indent || blank
                }
            };
            if hard {
                paras.push((letters, cont.unwrap_or(head) - old_left));
                letters = 0;
            }
        }
        // El reajuste se hace con el párrafo apartado muy lejos, fuera de la página: al crecer
        // hacia abajo pisaría el texto que tiene debajo, y dos textos a la misma altura se
        // leerían como una sola línea. Al terminar vuelve a su sitio.
        const FAR: f64 = 20000.0;
        {
            let off = d_left + FAR;
            let by: Vec<(usize, (f64, f64))> = ids.iter().map(|&l| (l, (d.0 * off, d.1 * off))).collect();
            self.move_lines(page, &by, std)?;
        }
        let (left, right) = (left + FAR, right + FAR);
        // la primera línea no se mueve más: sirve para volver a encontrar el párrafo tras cada cambio
        let top = (first.base, first.start() + d_left + FAR);
        let lines_now = |m: &PageModel| -> Vec<usize> {
            let near = m.lines.iter().enumerate().min_by(|a, b| {
                let key = |l: &Line| (l.base - top.0).abs() * 6.0 + (l.start() - top.1).abs();
                key(a.1).total_cmp(&key(b.1))
            });
            near.and_then(|(_, l)| m.blocks.get(l.block)).map(|b| b.lines.clone()).unwrap_or_default()
        };
        let (mut k, mut pi) = (0usize, 0usize);
        let mut remaining = paras.first().map(|p| p.0).unwrap_or(0);
        for _ in 0..4000 {
            if pi >= paras.len() {
                break;
            }
            let model = self.model(page, std)?;
            let now = lines_now(&model);
            let Some(&li) = now.get(k) else { break };
            let l = model.lines[li].clone();
            let n_letters = count(&l.text);
            if l.end() > right + 0.5 {
                // no cabe: se parte por el último espacio que queda dentro del cuadro
                let chars: Vec<char> = l.text.chars().collect();
                let mut cut = None;
                for p in 1..chars.len() {
                    if chars[p] == ' ' && l.spans[p].0 <= right + 0.01 && chars[..p].iter().any(|c| *c != ' ') && chars[p..].iter().any(|c| *c != ' ') {
                        cut = Some(p);
                    }
                }
                if let Some(p) = cut {
                    let kept = chars[..p].iter().filter(|c| !c.is_whitespace()).count();
                    self.split_line(page, li, p, std)?;
                    // la línea nueva empieza donde las de continuación de su párrafo
                    let model = self.model(page, std)?;
                    if let Some(&new) = lines_now(&model).get(k + 1) {
                        let dx = left + paras[pi].1 - model.lines[new].start();
                        if dx.abs() > 0.3 {
                            self.move_lines(page, &[(new, (d.0 * dx, d.1 * dx))], std)?;
                        }
                    }
                    remaining = remaining.saturating_sub(kept);
                    k += 1;
                    continue;
                }
                // una sola palabra más ancha que el cuadro: se queda como está
            } else if remaining > n_letters {
                // cabe: si además cabe la primera palabra de la línea de abajo, esa línea sube
                if let Some(&ni) = now.get(k + 1) {
                    let n = &model.lines[ni];
                    if l.end() + 0.28 * l.size + first_word(n) <= right + 0.01 && self.join_line(page, ni, std)? {
                        continue;
                    }
                }
            }
            remaining = remaining.saturating_sub(n_letters);
            k += 1;
            if remaining == 0 {
                pi += 1;
                remaining = paras.get(pi).map(|p| p.0).unwrap_or(0);
            }
        }
        let model = self.model(page, std)?;
        let back: Vec<(usize, (f64, f64))> = lines_now(&model).into_iter().map(|l| (l, (-d.0 * FAR, -d.1 * FAR))).collect();
        self.move_lines(page, &back, std)
    }

    /// Une una línea con la anterior de su párrafo: su texto sube al final de aquella y las
    /// líneas siguientes suben un interlineado. Devuelve false si no hay línea anterior.
    pub fn join_line(&mut self, page: usize, line_idx: usize, std: StdWidths) -> Res<bool> {
        let model = self.model(page, std)?;
        let line = model.lines.get(line_idx).ok_or("line")?.clone();
        let Some(b) = model.blocks.get(line.block) else { return Ok(false) };
        let Some(at) = b.lines.iter().position(|l| *l == line_idx) else { return Ok(false) };
        if at == 0 {
            return Ok(false);
        }
        let prev = &model.lines[b.lines[at - 1]];
        let d = line.dir;
        let nrm = (-d.1, d.0);
        let up = prev.base - line.base;
        let gap = if prev.text.ends_with(' ') || line.text.starts_with(' ') { 0.0 } else { 0.28 * line.size };
        let along = prev.end() + gap - line.start();
        let v = (d.0 * along + nrm.0 * up, d.1 * along + nrm.1 * up);
        let mut moves = HashMap::new();
        for &ri in &line.runs {
            moves.insert(ri, v);
        }
        for &l in &b.lines[at + 1..] {
            for &ri in &model.lines[l].runs {
                moves.insert(ri, (nrm.0 * up, nrm.1 * up));
            }
        }
        self.relocate(page, &model, &moves, None)?;
        Ok(true)
    }

    /// Escribe texto en una línea nueva y vacía situada bajo `after_line`, con su mismo estilo.
    /// `along` y `base` dan el inicio de la línea base (mismas medidas que en `Line`).
    #[allow(clippy::too_many_arguments)]
    pub fn new_line_text(&mut self, page: usize, after_line: usize, along: f64, base: f64, text: &str, style: Option<&TextStyle>, std: StdWidths) -> Res<Report> {
        let model = self.model(page, std)?;
        let line = model.lines.get(after_line).ok_or("line")?.clone();
        let d = line.dir;
        let nrm = (-d.1, d.0);
        let origin = (d.0 * along + nrm.0 * base, d.1 * along + nrm.1 * base);
        // estilo: el del último tramo legible de la línea de arriba
        let &ri = line.runs.iter().rev().find(|r| model.fonts.get(&model.runs[**r].font).map(|f| !f.from_uni.is_empty()).unwrap_or(false)).or(line.runs.last()).ok_or("empty")?;
        let run = &model.runs[ri];
        let font = model.fonts.get(&run.font).ok_or("font")?;
        if !matches!(run.kind, Show::Tj | Show::TJ) {
            return Err("quote".into());
        }
        let mut used: HashMap<char, u32> = HashMap::new();
        for r in model.runs.iter().filter(|r| r.font == run.font) {
            for it in &r.items {
                if let Item::G { code, s, .. } = it {
                    let mut cs = s.chars();
                    if let (Some(ch), None) = (cs.next(), cs.next()) {
                        if ch != UNKNOWN {
                            used.entry(ch).or_insert(*code);
                        }
                    }
                }
            }
        }
        let code_for = |ch: char| -> Option<u32> {
            let code = if font.subset { used.get(&ch).copied() } else { font.from_uni.get(&ch).copied() }?;
            (font.width(code) > 1.0).then_some(code)
        };
        let mut report = Report::default();
        let mut fonts = model.fonts.clone();
        let st = style.filter(|s| !s.plain());
        let mut enc: Option<Vec<Item>> = if st.map(|s| s.font.is_some()).unwrap_or(false) { None } else { Some(Vec::new()) };
        for ch in text.chars() {
            let Some(v) = enc.as_mut() else { break };
            match (ch, code_for(ch)) {
                (' ', None) => v.push(Item::K(-300.0)),
                (_, Some(code)) => v.push(Item::G { code, w: font.width(code), s: ch.to_string(), sp: !font.two_byte && code == 32 }),
                _ => enc = None,
            }
        }
        let mut mid = run.clone();
        let mut extra: HashMap<String, FontInfo> = HashMap::new();
        self.fill_mid(page, &mut mid, run, font, text, enc, st, std, &mut extra, &mut report)?;
        fonts.extend(extra);
        let mut new_ops: Vec<Operation> = styled_ops(&mid, run, st.and_then(|s| s.color));
        if run.tag != 0 {
            new_ops.insert(0, tag_op(run.tag));
            new_ops.push(Operation::new("EMC", vec![]));
        }
        let decor = st.filter(|s| s.underline || s.strike).map(|s| {
            let mut m = run.m;
            m[4] = origin.0;
            m[5] = origin.1;
            Decor { m, x0: 0.0, x1: mid.advance(), size: mid.size, rise: mid.rise, color: s.color.unwrap_or(fill_rgb(&run.fill)), underline: s.underline, strike: s.strike }
        });
        // se inserta justo después del tramo de referencia; el resto conserva su posición
        let mut ops: Vec<Operation> = Vec::new();
        let mut targets: Vec<Option<(f64, f64)>> = Vec::new();
        let run_ops: std::collections::HashSet<usize> = model.runs.iter().map(|r| r.op).collect();
        for (i, op) in model.ops.iter().enumerate() {
            ops.push(op.clone());
            targets.push(if run_ops.contains(&i) { model.runs.iter().find(|r| r.op == i).map(|r| apply(&r.m, 0.0, 0.0)) } else { None });
            if i == run.op {
                let mut first = true;
                for o in new_ops.drain(..) {
                    let show = matches!(o.operator.as_str(), "Tj" | "TJ");
                    ops.push(o);
                    targets.push(if show && first { Some(origin) } else { None });
                    if show {
                        first = false;
                    }
                }
            }
        }
        let mut ops = fix_positions(ops, targets, &fonts)?;
        if let Some(d) = decor {
            append_decor(&mut ops, &[d], &fonts);
        }
        self.write(page, ops)?;
        Ok(report)
    }

    // ------------------------------------------------------------ recorte y traspaso de páginas

    /// Fija la caja de recorte de una página: [izq, abajo, der, arriba].
    pub fn set_crop(&mut self, page: usize, rect: [f64; 4]) -> Res<()> {
        let pid = self.page_id(page)?;
        let d = self.doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?;
        d.set("CropBox", Object::Array(rect.iter().map(|v| real(*v)).collect()));
        Ok(())
    }

    /// Copia en la página `page` el contenido de la página 0 de `other` (una copia de esa
    /// misma página editada aparte) junto con las fuentes que se le añadieron.
    pub fn adopt_page(&mut self, page: usize, other: &Editor) -> Res<()> {
        let src = other.page_id(0)?;
        let dst = self.page_id(page)?;
        let mut added: Vec<(String, String, Dictionary)> = Vec::new();
        if let Ok(fonts) = other.doc.get_page_fonts(src) {
            for (name, dict) in fonts {
                let name = String::from_utf8_lossy(&name).to_string();
                if name.starts_with("SlimeF") {
                    if let Some(base) = dict.get(b"BaseFont").ok().and_then(|o| o.as_name().ok()) {
                        added.push((name, String::from_utf8_lossy(base).to_string(), dict.clone()));
                    }
                }
            }
        }
        added.sort_by(|a, b| a.0.cmp(&b.0));
        let have: Vec<String> = self.doc.get_page_fonts(dst).map(|f| f.keys().map(|k| String::from_utf8_lossy(k).to_string()).collect()).unwrap_or_default();
        for (name, base, dict) in added {
            if have.contains(&name) {
                continue;
            }
            // el contenido copiado la nombra así: el nombre de recurso debe ser el mismo
            let got = self.add_font_as(page, &base, Some(&name), |doc| {
                let copy = copy_object(&other.doc, doc, &Object::Dictionary(dict.clone()), 0);
                doc.add_object(copy)
            })?;
            if got != name {
                return Err("fontname".into());
            }
        }
        let data = other.doc.get_page_content(src);
        self.doc.change_page_content(dst, data).map_err(|e| e.to_string())
    }

    // ------------------------------------------------------------ borrador de contenido

    /// Borra lo que haya dentro del rectángulo [izq, abajo, der, arriba] (coordenadas de página).
    /// Los glifos y formas que caen enteros dentro se eliminan del contenido; lo que queda a
    /// medias se oculta con un recorte exacto del rectángulo. Devuelve cuántos elementos tocó.
    pub fn erase(&mut self, page: usize, rect: [f64; 4], std: StdWidths) -> Res<usize> {
        let model = self.model(page, std)?;
        let inside = |x: f64, y: f64| x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3];
        let touches = |b: [f64; 4]| b[0] < rect[2] && b[2] > rect[0] && b[1] < rect[3] && b[3] > rect[1];
        let mut ops = model.ops.clone();
        let mut count = 0;
        let mut partial = 0;
        let mut remove: Vec<usize> = Vec::new();
        for run in &model.runs {
            if !run.ok {
                partial += 1;
                continue;
            }
            let mut x = 0.0;
            let mut items = run.items.clone();
            let mut changed = false;
            for it in items.iter_mut() {
                let adv = run.item_adv(it);
                if let Item::G { w, sp, .. } = it {
                    // caja aproximada del glifo: solo se elimina si cae entera dentro
                    let (lo, hi) = (run.rise - 0.22 * run.size, run.rise + 0.75 * run.size);
                    let corners = [apply(&run.m, x, lo), apply(&run.m, x + adv, lo), apply(&run.m, x, hi), apply(&run.m, x + adv, hi)];
                    let all_in = corners.iter().all(|c| inside(c.0, c.1));
                    let any_in = {
                        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                        for c in corners {
                            b = [b[0].min(c.0), b[1].min(c.1), b[2].max(c.0), b[3].max(c.1)];
                        }
                        touches(b)
                    };
                    if any_in && !all_in {
                        partial += 1;
                    }
                    if all_in {
                        // el glifo se sustituye por un desplazamiento del mismo ancho:
                        // el resto del texto no se mueve ni un punto
                        let extra = (run.tc + if *sp { run.tw } else { 0.0 }) * 1000.0 / run.size;
                        *it = Item::K(-(*w + extra));
                        changed = true;
                        count += 1;
                    }
                }
                x += adv;
            }
            if changed {
                let mut r2 = run.clone();
                r2.items = items;
                let list = show_ops(&r2, &model.ops[run.op]);
                if list.len() == 1 {
                    ops[run.op] = list.into_iter().next().unwrap();
                } else {
                    return Err("quote".into());
                }
            }
        }
        for sh in &model.shapes {
            let b = sh.bbox;
            if b[0] >= rect[0] - 0.01 && b[2] <= rect[2] + 0.01 && b[1] >= rect[1] - 0.01 && b[3] <= rect[3] + 0.01 {
                if sh.image {
                    remove.push(sh.op);
                } else {
                    ops[sh.op] = Operation::new("n", vec![]);
                }
                count += 1;
            } else if touches(b) {
                partial += 1;
            }
        }
        if count == 0 && partial == 0 {
            return Ok(0);
        }
        remove.sort();
        for i in remove.into_iter().rev() {
            ops.remove(i);
        }
        if partial > 0 {
            // Lo que queda a medias (media letra, parte de una imagen o de un dibujo) se oculta
            // recortando todo el contenido anterior con un «agujero» del tamaño exacto de la zona.
            // Lo que se añada después (texto nuevo, por ejemplo) no queda afectado.
            let big = 20000.0;
            let mut wrapped = vec![
                Operation::new("q", vec![]),
                Operation::new("re", vec![real(-big), real(-big), real(2.0 * big), real(2.0 * big)]),
                Operation::new("re", vec![real(rect[0]), real(rect[1]), real(rect[2] - rect[0]), real(rect[3] - rect[1])]),
                Operation::new("W*", vec![]),
                Operation::new("n", vec![]),
            ];
            wrapped.extend(ops);
            wrapped.push(Operation::new("Q", vec![]));
            ops = wrapped;
        }
        self.write(page, ops)?;
        Ok(count + partial)
    }

    // ------------------------------------------------------------ añadir texto

    /// Escribe un texto nuevo. (x, y) es el inicio de la línea base en la página y
    /// `quarter_turns` el giro para que se lea derecho en páginas giradas.
    #[allow(clippy::too_many_arguments)]
    pub fn add_text(&mut self, page: usize, x: f64, y: f64, text: &str, size: f64, style: &TextStyle, std: StdWidths, quarter_turns: u8) -> Res<()> {
        let bytes: Option<Vec<u8>> = text.chars().map(winansi_byte).collect();
        let bytes = bytes.ok_or_else(|| format!("char:{text}"))?;
        let pid = self.page_id(page)?;
        let data = self.doc.get_page_content(pid);
        let content = Content::decode(&data).map_err(|e| e.to_string())?;
        let spec = style.font.clone().unwrap_or_else(|| FontSpec::standard("Helvetica"));
        let widths = spec.widths(std).ok_or("stdfont")?;
        let fname = self.add_font(page, &spec)?;
        let color = style.color.unwrap_or([0.0, 0.0, 0.0]);
        let tc = style.spacing.unwrap_or(0.0);
        let (c, s) = match quarter_turns % 4 {
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            3 => (0.0, -1.0),
            _ => (1.0, 0.0),
        };
        let mut ops = Vec::with_capacity(content.operations.len() + 16);
        // el contenido anterior se aísla para que su estado gráfico no afecte al texto nuevo
        ops.push(Operation::new("q", vec![]));
        ops.extend(content.operations);
        ops.push(Operation::new("Q", vec![]));
        ops.push(Operation::new("q", vec![]));
        ops.push(Operation::new("BT", vec![]));
        ops.push(Operation::new("rg", vec![real(color[0]), real(color[1]), real(color[2])]));
        ops.push(Operation::new("Tf", vec![Object::Name(fname.into_bytes()), real(size)]));
        if tc != 0.0 {
            ops.push(Operation::new("Tc", vec![real(tc)]));
        }
        ops.push(Operation::new("Tm", vec![real(c), real(s), real(-s), real(c), real(x), real(y)]));
        let adv: f64 = bytes.iter().map(|b| widths.get(*b as usize).copied().unwrap_or(500.0) as f64 / 1000.0 * size + tc).sum();
        ops.push(Operation::new("Tj", vec![Object::String(bytes, StringFormat::Literal)]));
        ops.push(Operation::new("ET", vec![]));
        if style.underline || style.strike {
            let d = Decor { m: [c, s, -s, c, x, y], x0: 0.0, x1: adv, size, rise: 0.0, color, underline: style.underline, strike: style.strike };
            ops.extend(decor_ops(&[d]));
        }
        ops.push(Operation::new("Q", vec![]));
        self.write(page, ops)
    }

    // ------------------------------------------------------------ texto reconocido (OCR)

    /// Escribe el texto reconocido en una página escaneada. `mode`: 0 = texto editable (tapa
    /// el original con su color de fondo y escribe encima), 1 = capa invisible para poder
    /// buscar y seleccionar, 2 = solo el texto (se quita la imagen).
    pub fn add_ocr(&mut self, page: usize, lines: &[OcrLine], mode: u8, quarter_turns: u8, std: StdWidths) -> Res<usize> {
        let pid = self.page_id(page)?;
        let data = self.doc.get_page_content(pid);
        let content = Content::decode(&data).map_err(|e| e.to_string())?;
        let spec = FontSpec::standard("Helvetica");
        let widths = spec.widths(std).ok_or("stdfont")?;
        let fname = self.add_font(page, &spec)?;
        let (c, s) = match quarter_turns % 4 {
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            3 => (0.0, -1.0),
            _ => (1.0, 0.0),
        };
        let mut ops: Vec<Operation> = Vec::with_capacity(content.operations.len() + lines.len() * 12);
        if mode != 2 {
            // el contenido anterior se aísla para que su estado gráfico no afecte al texto
            ops.push(Operation::new("q", vec![]));
            ops.extend(content.operations);
            ops.push(Operation::new("Q", vec![]));
        }
        ops.push(Operation::new("q", vec![]));
        if mode == 0 {
            for l in lines {
                let r = l.cover;
                ops.push(Operation::new("rg", l.bg.iter().map(|v| real(*v)).collect()));
                ops.push(Operation::new("re", vec![real(r[0]), real(r[1]), real(r[2] - r[0]), real(r[3] - r[1])]));
                ops.push(Operation::new("f", vec![]));
            }
        }
        ops.push(Operation::new("BT", vec![]));
        if mode == 1 {
            // 3 = ni relleno ni contorno: texto invisible
            ops.push(Operation::new("Tr", vec![Object::Integer(3)]));
        }
        let mut count = 0;
        for l in lines {
            if mode != 1 {
                let fg = if mode == 2 { [0.0; 3] } else { l.fg };
                ops.push(Operation::new("rg", fg.iter().map(|v| real(*v)).collect()));
            }
            for (i, w) in l.words.iter().enumerate() {
                // lo que no se puede escribir con la fuente se omite
                let mut bytes: Vec<u8> = w.text.chars().filter_map(winansi_byte).collect();
                if bytes.is_empty() || w.size <= 0.1 {
                    continue;
                }
                let natural: f64 = bytes.iter().map(|b| widths.get(*b as usize).copied().unwrap_or(500.0) as f64 / 1000.0 * w.size).sum();
                let tz = if natural > 0.01 { (w.width / natural * 100.0).clamp(25.0, 400.0) } else { 100.0 };
                if i + 1 < l.words.len() {
                    // el espacio va con la palabra para que al copiar no se peguen
                    bytes.push(b' ');
                }
                ops.push(Operation::new("Tf", vec![Object::Name(fname.as_bytes().to_vec()), real(w.size)]));
                ops.push(Operation::new("Tz", vec![real(tz)]));
                ops.push(Operation::new("Tm", vec![real(c), real(s), real(-s), real(c), real(w.x), real(w.y)]));
                ops.push(Operation::new("Tj", vec![Object::String(bytes, StringFormat::Literal)]));
                count += 1;
            }
        }
        ops.push(Operation::new("ET", vec![]));
        ops.push(Operation::new("Q", vec![]));
        self.write(page, ops)?;
        Ok(count)
    }

    /// Anchura en píxeles de la imagen más ancha de la página.
    pub fn image_width(&self, page: usize) -> Option<i64> {
        let pid = self.page_id(page).ok()?;
        let (inline, ids) = self.doc.get_page_resources(pid).ok()?;
        let mut best = None;
        for d in inline.into_iter().chain(ids.iter().filter_map(|i| self.doc.get_dictionary(*i).ok())) {
            let Some(x) = d.get(b"XObject").ok().and_then(|o| dict_of(&self.doc, o)) else { continue };
            for (_, v) in x.iter() {
                if let Object::Stream(s) = resolve(&self.doc, v) {
                    if s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Image") {
                        best = best.max(s.dict.get(b"Width").ok().map(|o| resolve(&self.doc, o)).and_then(num).map(|v| v as i64));
                    }
                }
            }
        }
        best
    }

    /// Escribe líneas de texto con su estilo encima del contenido, cubriendo antes las zonas
    /// `cover` con su color. Con `only` se quita todo lo que hubiera en la página.
    pub fn add_styled(&mut self, page: usize, lines: &[StyledLine], cover: &[([f64; 4], [f64; 3])], only: bool, std: StdWidths) -> Res<usize> {
        let pid = self.page_id(page)?;
        let data = self.doc.get_page_content(pid);
        let content = Content::decode(&data).map_err(|e| e.to_string())?;
        let mut ops: Vec<Operation> = Vec::new();
        if !only {
            ops.push(Operation::new("q", vec![]));
            ops.extend(content.operations);
            ops.push(Operation::new("Q", vec![]));
        }
        ops.push(Operation::new("q", vec![]));
        for (r, c) in cover {
            ops.push(Operation::new("rg", c.iter().map(|v| real(*v)).collect()));
            ops.push(Operation::new("re", vec![real(r[0]), real(r[1]), real(r[2] - r[0]), real(r[3] - r[1])]));
            ops.push(Operation::new("f", vec![]));
        }
        let mut count = 0;
        for l in lines {
            let (d, unit) = (l.dir, l.size * l.stretch / 1000.0);
            let color = Operation::new("rg", l.fg.iter().map(|v| real(*v)).collect());
            // palabras de la línea: (tramo, códigos, comienzo medido, anchura con esta fuente)
            let mut words: Vec<(usize, Vec<u8>, (f64, f64), f64)> = Vec::new();
            let mut fonts: Vec<(String, f64)> = Vec::new();
            for (ri, (spec, list)) in l.runs.iter().enumerate() {
                let w = spec.widths(std).ok_or("stdfont")?;
                fonts.push((self.add_font(page, spec)?, w[32] as f64 * unit));
                for (t, at) in list {
                    let b: Vec<u8> = t.chars().filter_map(winansi_byte).collect();
                    if !b.is_empty() {
                        let wide = b.iter().map(|c| w[*c as usize] as f64).sum::<f64>() * unit;
                        words.push((ri, b, *at, wide));
                    }
                }
            }
            let Some(first) = words.first().map(|w| w.2) else { continue };
            let along = |p: (f64, f64)| (p.0 - first.0) * d.0 + (p.1 - first.1) * d.1;
            let mut at: Vec<f64> = words.iter().map(|w| along(w.2)).collect();
            // El original reparte el espacio por igual: si cuadra con lo medido, se usa eso y no
            // la posición de cada palabra, que baila algún píxel. Los huecos grandes (columnas,
            // tabulados) separan grupos.
            let mut s = 0;
            while s < words.len() {
                let mut e = s;
                while e + 1 < words.len() && at[e + 1] - at[e] - words[e].3 < 1.6 * l.size {
                    e += 1;
                }
                if e > s {
                    let gap = (at[e] - at[s] - words[s..e].iter().map(|w| w.3).sum::<f64>()) / (e - s) as f64;
                    let mut x = at[s];
                    let mut even = Vec::new();
                    for w in &words[s..=e] {
                        even.push(x);
                        x += w.3 + gap;
                    }
                    if gap > 0.12 * l.size && even.iter().zip(&at[s..=e]).all(|(a, b)| (a - b).abs() < 0.3 * l.size) {
                        at[s..=e].copy_from_slice(&even);
                    }
                }
                // dos palabras nunca se pisan ni se pegan
                for k in s..e {
                    at[k + 1] = at[k + 1].max(at[k] + words[k].3 + 0.18 * l.size);
                }
                s = e + 1;
            }
            ops.push(Operation::new("BT", vec![]));
            ops.push(color.clone());
            if (l.stretch - 1.0).abs() > 1e-3 {
                ops.push(Operation::new("Tz", vec![real(l.stretch * 100.0)]));
            } else {
                ops.push(Operation::new("Tz", vec![real(100.0)]));
            }
            let mut i = 0;
            while i < words.len() {
                let ri = words[i].0;
                let mut arr: Vec<Object> = Vec::new();
                let start = at[i];
                let mut x = start;
                let mut buf: Vec<u8> = Vec::new();
                loop {
                    let w = &words[i];
                    buf.extend(&w.1);
                    x += w.3;
                    count += 1;
                    i += 1;
                    let Some(next) = words.get(i) else { break };
                    let gap = at[i] - x;
                    // el espacio va con la palabra aunque cambie la letra: así se copia bien
                    buf.push(b' ');
                    x += fonts[ri].1;
                    if next.0 != ri || gap > 1.6 * l.size {
                        break;
                    }
                    let fix = at[i] - x;
                    if fix.abs() > 0.004 * l.size {
                        arr.push(Object::String(std::mem::take(&mut buf), StringFormat::Literal));
                        arr.push(real(-fix / unit));
                        x += fix;
                    }
                }
                arr.push(Object::String(buf, StringFormat::Literal));
                ops.push(Operation::new("Tf", vec![Object::Name(fonts[ri].0.as_bytes().to_vec()), real(l.size)]));
                ops.push(Operation::new("Tm", vec![real(d.0), real(d.1), real(-d.1), real(d.0), real(first.0 + d.0 * start), real(first.1 + d.1 * start)]));
                ops.push(Operation::new("TJ", vec![Object::Array(arr)]));
            }
            ops.push(Operation::new("ET", vec![]));
            for q in &l.rules {
                ops.push(color.clone());
                for (k, p) in q.iter().enumerate() {
                    ops.push(Operation::new(if k == 0 { "m" } else { "l" }, vec![real(p.0), real(p.1)]));
                }
                ops.push(Operation::new("h", vec![]));
                ops.push(Operation::new("f", vec![]));
            }
        }
        ops.push(Operation::new("Q", vec![]));
        self.write(page, ops)?;
        Ok(count)
    }

    // ------------------------------------------------------------ líneas enteras

    /// Desplaza cada línea indicada con su propio vector (alinear, cambiar el interlineado,
    /// mover un párrafo).
    pub fn move_lines(&mut self, page: usize, by: &[(usize, (f64, f64))], std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        let mut moves = HashMap::new();
        for (l, v) in by {
            for &ri in &model.lines.get(*l).ok_or("line")?.runs {
                moves.insert(ri, *v);
            }
        }
        self.relocate(page, &model, &moves, None)
    }

    /// Gira líneas enteras `angle` radianes (sentido antihorario en la página) alrededor de
    /// `center`. Cada tramo girado lleva su propia matriz de texto y, tras él, se restaura la
    /// matriz de línea para que el texto que sigue no se vea afectado.
    pub fn rotate_lines(&mut self, page: usize, lines: &[usize], center: (f64, f64), angle: f64, std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        let mut turn: HashMap<usize, usize> = HashMap::new();
        for &l in lines {
            for &ri in &model.lines.get(l).ok_or("line")?.runs {
                turn.insert(model.runs[ri].op, ri);
            }
        }
        let mut origin: HashMap<usize, (f64, f64)> = HashMap::new();
        for r in &model.runs {
            origin.insert(r.op, apply(&r.m, 0.0, 0.0));
        }
        let (c, s) = (angle.cos(), angle.sin());
        let rot: M = [c, s, -s, c, center.0 - c * center.0 + s * center.1, center.1 - s * center.0 - c * center.1];
        let tm_op = |m: &M| Operation::new("Tm", m.iter().map(|v| real(*v)).collect());
        let mut ops: Vec<Operation> = Vec::new();
        let mut targets: Vec<Option<(f64, f64)>> = Vec::new();
        for (i, op) in model.ops.iter().enumerate() {
            match turn.get(&i) {
                Some(&ri) => {
                    let run = &model.runs[ri];
                    if !matches!(run.kind, Show::Tj | Show::TJ) {
                        return Err("quote".into());
                    }
                    let inv = invert(&run.ctm).ok_or("matrix")?;
                    let m2 = mul(&run.m, &rot);
                    ops.push(tm_op(&mul(&m2, &inv)));
                    targets.push(None);
                    ops.push(op.clone());
                    targets.push(Some(apply(&m2, 0.0, 0.0)));
                    ops.push(tm_op(&run.tlm));
                    targets.push(None);
                }
                None => {
                    ops.push(op.clone());
                    targets.push(origin.get(&i).copied());
                }
            }
        }
        let ops = fix_positions(ops, targets, &model.fonts)?;
        self.write(page, ops)
    }

    /// Quita todo el texto de una línea. Lo demás no se mueve.
    pub fn clear_line(&mut self, page: usize, line_idx: usize, std: StdWidths) -> Res<()> {
        let model = self.model(page, std)?;
        let line = model.lines.get(line_idx).ok_or("line")?;
        let drop: std::collections::HashSet<usize> = line.runs.iter().map(|ri| model.runs[*ri].op).collect();
        let mut origin: HashMap<usize, (f64, f64)> = HashMap::new();
        for r in &model.runs {
            origin.insert(r.op, apply(&r.m, 0.0, 0.0));
        }
        let mut ops: Vec<Operation> = Vec::new();
        let mut targets: Vec<Option<(f64, f64)>> = Vec::new();
        for (i, op) in model.ops.iter().enumerate() {
            if drop.contains(&i) {
                // los operadores de comilla además cambian de línea: eso se conserva
                if op.operator != "Tj" && op.operator != "TJ" {
                    ops.push(Operation::new("T*", vec![]));
                    targets.push(None);
                }
                continue;
            }
            ops.push(op.clone());
            targets.push(origin.get(&i).copied());
        }
        let ops = fix_positions(ops, targets, &model.fonts)?;
        self.write(page, ops)
    }

    /// Prepara el tramo `mid` (copia de `run`) para escribir `text` con el formato pedido:
    /// con la fuente original si se puede (`enc`), con la elegida, o con una estándar parecida.
    #[allow(clippy::too_many_arguments)]
    fn fill_mid(&mut self, page: usize, mid: &mut Run, run: &Run, font: &FontInfo, text: &str, enc: Option<Vec<Item>>, st: Option<&TextStyle>, std: StdWidths, extra: &mut HashMap<String, FontInfo>, report: &mut Report) -> Res<()> {
        let explicit = st.and_then(|s| s.font.clone());
        mid.kind = Show::TJ;
        match (enc, explicit) {
            (Some(items), None) => mid.items = items,
            (_, explicit) => {
                let spec = match explicit {
                    Some(f) => f,
                    None => {
                        let base = standard_name(&font.base, font.flags);
                        report.substituted = Some(base.to_string());
                        FontSpec::standard(base)
                    }
                };
                let bytes: Option<Vec<u8>> = text.chars().map(winansi_byte).collect();
                let bytes = bytes.ok_or_else(|| format!("char:{text}"))?;
                let widths = spec.widths(std).ok_or("stdfont")?;
                let fname = self.add_font(page, &spec)?;
                let finfo = FontInfo::standard(&spec.base, &widths);
                mid.font = fname.clone();
                mid.items = bytes
                    .iter()
                    .map(|b| Item::G { code: *b as u32, w: finfo.width(*b as u32), s: winansi(*b).map(|c| c.to_string()).unwrap_or_default(), sp: *b == 32 })
                    .collect();
                mid.hex = false;
                mid.two_byte = false;
                extra.insert(fname, finfo);
            }
        }
        apply_style(mid, run, st);
        Ok(())
    }
}

pub fn winansi_byte(ch: char) -> Option<u8> {
    (32u16..256).map(|c| c as u8).find(|c| winansi(*c) == Some(ch))
}

/// Parte los operadores de texto que llevan varias columnas en uno solo.
///
/// Muchas tablas (las que salen de una hoja de cálculo, por ejemplo) escriben cada fila con un
/// único `TJ` y saltan de celda en celda con un desplazamiento enorme. Así la fila entera
/// sería una sola línea editable. Aquí cada celda pasa a tener su propio operador, colocado
/// exactamente donde estaba: la página se ve igual, y cada celda es una línea aparte. Si algo
/// no se puede recolocar, se devuelven los operadores sin tocar.
fn split_columns(ops: Vec<Operation>, fonts: &HashMap<String, FontInfo>) -> Vec<Operation> {
    let wide = |op: &Operation| {
        op.operator == "TJ" && matches!(op.operands.first(), Some(Object::Array(a)) if a.iter().any(|x| num(x).map(|k| k <= -COLUMN_KERN).unwrap_or(false)))
    };
    if !ops.iter().any(wide) {
        return ops;
    }
    let no_images = |_: &[u8]| false;
    let mut it = Interp::new(fonts);
    let mut out: Vec<Operation> = Vec::new();
    let mut targets: Vec<Option<(f64, f64)>> = Vec::new();
    let mut changed = false;
    for (i, op) in ops.iter().enumerate() {
        let (run, _) = it.step(i, op, &no_images);
        let Some(run) = run else {
            out.push(op.clone());
            targets.push(None);
            continue;
        };
        // trozos del tramo: (dónde empieza, en espacio de texto; sus elementos)
        let mut pieces: Vec<(f64, Vec<Item>)> = Vec::new();
        if run.ok && matches!(run.kind, Show::Tj | Show::TJ) && wide(op) {
            let (mut cur, mut start, mut x) = (Vec::new(), 0.0, 0.0);
            for item in &run.items {
                let adv = run.item_adv(item);
                if matches!(item, Item::K(k) if *k <= -COLUMN_KERN) {
                    // el hueco no pertenece a ninguna celda: la siguiente empieza tras él
                    if cur.iter().any(|c| matches!(c, Item::G { .. })) {
                        pieces.push((start, std::mem::take(&mut cur)));
                    }
                    cur.clear();
                    start = x + adv;
                } else {
                    cur.push(item.clone());
                }
                x += adv;
            }
            if cur.iter().any(|c| matches!(c, Item::G { .. })) {
                pieces.push((start, cur));
            }
        }
        if pieces.len() < 2 && pieces.first().map(|p| p.0 == 0.0).unwrap_or(true) {
            // sin partir: se queda como está, pero fijado en su sitio
            out.push(op.clone());
            targets.push(Some(apply(&run.m, 0.0, 0.0)));
            continue;
        }
        changed = true;
        for (k, (start, items)) in pieces.into_iter().enumerate() {
            let mut piece = run.clone();
            piece.items = items;
            piece.kind = Show::TJ;
            let shown = if k == 0 { show_ops(&piece, op) } else { show_ops(&piece, &Operation::new("TJ", vec![])) };
            for o in shown {
                out.push(o);
                targets.push(Some(apply(&run.m, start, 0.0)));
            }
        }
    }
    if !changed {
        return ops;
    }
    fix_positions(out, targets, fonts).unwrap_or(ops)
}

fn tag_op(id: u32) -> Operation {
    let mut d = Dictionary::new();
    d.set("N", Object::Integer(id as i64));
    Operation::new("BDC", vec![Object::Name(TAG.as_bytes().to_vec()), Object::Dictionary(d)])
}

/// Operadores que pintan el tramo con sus elementos actuales.
fn show_ops(run: &Run, original: &Operation) -> Vec<Operation> {
    let mut arr: Vec<Object> = Vec::new();
    let mut buf: Vec<u8> = Vec::new();
    let fmt = if run.hex { StringFormat::Hexadecimal } else { StringFormat::Literal };
    let wide = run.two_byte;
    for it in &run.items {
        match it {
            Item::G { code, .. } => {
                if wide {
                    buf.push((*code >> 8) as u8);
                }
                buf.push(*code as u8);
            }
            Item::K(k) => {
                if !buf.is_empty() {
                    arr.push(Object::String(std::mem::take(&mut buf), fmt));
                }
                arr.push(real(*k));
            }
        }
    }
    if !buf.is_empty() {
        arr.push(Object::String(buf, fmt));
    }
    let mut out = Vec::new();
    match run.kind {
        Show::Quote => out.push(Operation::new("T*", vec![])),
        Show::DQuote => {
            out.push(Operation::new("Tw", vec![original.operands.first().cloned().unwrap_or(Object::Integer(0))]));
            out.push(Operation::new("Tc", vec![original.operands.get(1).cloned().unwrap_or(Object::Integer(0))]));
            out.push(Operation::new("T*", vec![]));
        }
        _ => {}
    }
    out.push(Operation::new("TJ", vec![Object::Array(arr)]));
    out
}

/// Recorre los operadores y corrige las posiciones para que cada tramo quede donde debe:
/// los que siguen en la misma línea se desplazan y los demás no se mueven.
///
/// `targets[i]` es la posición (en la página) donde debe empezar el texto del operador `i`,
/// o `None` si continúa desde donde acabó el anterior.
fn fix_positions(mut ops: Vec<Operation>, mut targets: Vec<Option<(f64, f64)>>, fonts: &HashMap<String, FontInfo>) -> Res<Vec<Operation>> {
    let no_images = |_: &[u8]| false;
    let mut it = Interp::new(fonts);
    // último operador de posición desde el último texto: (índice, estado anterior)
    let mut last_pos: Option<(usize, State, Vec<State>, Vec<u32>)> = None;
    let mut i = 0;
    let mut guard = 0;
    while i < ops.len() {
        let name = ops[i].operator.clone();
        let is_show = matches!(name.as_str(), "Tj" | "TJ" | "'" | "\"");
        if is_show {
            {
                if let Some(want) = targets.get(i).copied().flatten() {
                    if matches!(name.as_str(), "'" | "\"") {
                        // estos operadores cambian de línea por sí mismos: no se pueden recolocar
                        let mut probe = Interp { st: it.st.clone(), stack: Vec::new(), fonts, path: Vec::new(), marks: Vec::new() };
                        if let (Some(r), _) = probe.step(i, &ops[i], &no_images) {
                            let o = apply(&r.m, 0.0, 0.0);
                            if (o.0 - want.0).abs() > 0.05 || (o.1 - want.1).abs() > 0.05 {
                                return Err("quote".into());
                            }
                        }
                    } else {
                        let cur = apply(&mul(&it.st.tm, &it.st.ctm), 0.0, 0.0);
                        let d = (want.0 - cur.0, want.1 - cur.1);
                        if d.0.abs() > 0.02 || d.1.abs() > 0.02 {
                            guard += 1;
                            if guard > 20000 {
                                return Err("loop".into());
                            }
                            let mut fixed = false;
                            if let Some((j, st, stack, marks)) = last_pos.clone() {
                                let opn = ops[j].operator.clone();
                                if opn == "Td" || opn == "TD" {
                                    let lin = mul(&st.tlm, &st.ctm);
                                    if let Some(t) = solve_linear(&lin, d) {
                                        if opn == "Td" || t.1.abs() < 1e-6 {
                                            let tx = ops[j].operands.first().and_then(num).unwrap_or(0.0) + t.0;
                                            let ty = ops[j].operands.get(1).and_then(num).unwrap_or(0.0) + t.1;
                                            ops[j].operands = vec![real(tx), real(ty)];
                                            fixed = true;
                                        }
                                    }
                                } else if opn == "Tm" {
                                    if let Some(u) = solve_linear(&st.ctm, d) {
                                        let e = ops[j].operands.get(4).and_then(num).unwrap_or(0.0) + u.0;
                                        let f = ops[j].operands.get(5).and_then(num).unwrap_or(0.0) + u.1;
                                        ops[j].operands[4] = real(e);
                                        ops[j].operands[5] = real(f);
                                        fixed = true;
                                    }
                                }
                                if fixed {
                                    // se repite desde el operador de posición corregido
                                    it.st = st;
                                    it.stack = stack;
                                    it.marks = marks;
                                    for k in j..i {
                                        it.step(k, &ops[k], &no_images);
                                    }
                                }
                            }
                            if !fixed {
                                // el texto continuaba desde el anterior: se fija su posición exacta
                                let u = solve_linear(&it.st.ctm, d).ok_or("matrix")?;
                                let tm = it.st.tm;
                                let op = Operation::new("Tm", vec![real(tm[0]), real(tm[1]), real(tm[2]), real(tm[3]), real(tm[4] + u.0), real(tm[5] + u.1)]);
                                ops.insert(i, op);
                                targets.insert(i, None);
                                it.step(i, &ops[i], &no_images);
                                i += 1;
                            }
                        }
                    }
                }
            }
            it.step(i, &ops[i], &no_images);
            last_pos = None;
        } else {
            match name.as_str() {
                "Td" | "TD" | "Tm" => last_pos = Some((i, it.st.clone(), it.stack.clone(), it.marks.clone())),
                "T*" | "BT" | "ET" | "q" | "Q" | "cm" => last_pos = None,
                _ => {}
            }
            it.step(i, &ops[i], &no_images);
        }
        i += 1;
    }
    Ok(ops)
}

/// Subrayado o tachado de un trozo de texto: se dibuja como un rectángulo fino.
struct Decor {
    /// Espacio de texto → página del tramo.
    m: M,
    x0: f64,
    x1: f64,
    size: f64,
    rise: f64,
    color: [f64; 3],
    underline: bool,
    strike: bool,
}

fn decor_ops(list: &[Decor]) -> Vec<Operation> {
    let mut ops = Vec::new();
    for d in list {
        let size = d.size.abs();
        let t = 0.055 * size;
        let mut ys = Vec::new();
        if d.underline {
            ys.push(d.rise - 0.13 * size);
        }
        if d.strike {
            ys.push(d.rise + 0.25 * size);
        }
        for y in ys {
            ops.push(Operation::new("q", vec![]));
            ops.push(Operation::new("rg", d.color.iter().map(|v| real(*v)).collect()));
            for (i, (x, yy)) in [(d.x0, y), (d.x1, y), (d.x1, y + t), (d.x0, y + t)].into_iter().enumerate() {
                let p = apply(&d.m, x, yy);
                ops.push(Operation::new(if i == 0 { "m" } else { "l" }, vec![real(p.0), real(p.1)]));
            }
            ops.push(Operation::new("h", vec![]));
            ops.push(Operation::new("f", vec![]));
            ops.push(Operation::new("Q", vec![]));
        }
    }
    ops
}

/// Añade los subrayados al final del contenido. Van en coordenadas de página, así que si el
/// contenido deja una transformación sin cerrar se aísla antes con q … Q.
fn append_decor(ops: &mut Vec<Operation>, list: &[Decor], fonts: &HashMap<String, FontInfo>) {
    let no_images = |_: &[u8]| false;
    let mut it = Interp::new(fonts);
    for (i, op) in ops.iter().enumerate() {
        it.step(i, op, &no_images);
    }
    let clean = it.stack.is_empty() && it.st.ctm.iter().zip(IDENT.iter()).all(|(a, b)| (a - b).abs() < 1e-9);
    if !clean {
        ops.insert(0, Operation::new("q", vec![]));
        ops.push(Operation::new("Q", vec![]));
    }
    ops.extend(decor_ops(list));
}

/// Color RGB que fijan los operadores de relleno dados (negro si no se sabe).
fn fill_rgb(fill: &[Operation]) -> [f64; 3] {
    let Some(op) = fill.last() else { return [0.0; 3] };
    let n = |i: usize| op.operands.get(i).and_then(num).unwrap_or(0.0);
    match op.operator.as_str() {
        "g" => [n(0); 3],
        "rg" => [n(0), n(1), n(2)],
        "k" => [(1.0 - n(0)) * (1.0 - n(3)), (1.0 - n(1)) * (1.0 - n(3)), (1.0 - n(2)) * (1.0 - n(3))],
        _ => [0.0; 3],
    }
}

/// Aplica tamaño, sub/superíndice y espaciado al tramo nuevo. Los valores del usuario van en
/// puntos de página; el tramo puede estar escalado por su matriz.
fn apply_style(mid: &mut Run, run: &Run, st: Option<&TextStyle>) {
    let Some(s) = st else { return };
    let sc = run.scale().max(1e-6);
    let base = s.size.map(|v| v / sc).unwrap_or(run.size);
    mid.size = base;
    if s.script != 0 {
        mid.size = base * 0.62;
        mid.rise = run.rise + if s.script > 0 { 0.36 } else { -0.14 } * base;
    }
    if let Some(sp) = s.spacing {
        mid.tc = sp / sc;
    }
}

/// Operadores que escriben `mid` con su formato propio y dejan el estado como lo tenía `run`.
fn styled_ops(mid: &Run, run: &Run, color: Option<[f64; 3]>) -> Vec<Operation> {
    let mut ops = Vec::new();
    let font = mid.font != run.font || mid.size != run.size;
    let (tc, rise) = (mid.tc != run.tc, mid.rise != run.rise);
    if let Some(c) = color {
        ops.push(Operation::new("rg", c.iter().map(|v| real(*v)).collect()));
    }
    if tc {
        ops.push(Operation::new("Tc", vec![real(mid.tc)]));
    }
    if rise {
        ops.push(Operation::new("Ts", vec![real(mid.rise)]));
    }
    if font {
        ops.push(Operation::new("Tf", vec![Object::Name(mid.font.as_bytes().to_vec()), real(mid.size)]));
    }
    let mut m = mid.clone();
    m.kind = Show::TJ;
    ops.extend(show_ops(&m, &Operation::new("TJ", vec![])));
    if font {
        ops.push(Operation::new("Tf", vec![Object::Name(run.font.as_bytes().to_vec()), real(run.size)]));
    }
    if rise {
        ops.push(Operation::new("Ts", vec![real(run.rise)]));
    }
    if tc {
        ops.push(Operation::new("Tc", vec![real(run.tc)]));
    }
    if color.is_some() {
        if run.fill.is_empty() {
            ops.push(Operation::new("g", vec![real(0.0)]));
        } else {
            ops.extend(run.fill.iter().cloned());
        }
    }
    ops
}

/// Objeto fuente del PDF para texto nuevo: estándar, o TrueType incrustada.
fn font_object(doc: &mut Document, spec: &FontSpec) -> ObjectId {
    let name = |s: &str| Object::Name(s.as_bytes().to_vec());
    let mut fd = Dictionary::new();
    fd.set("Type", name("Font"));
    fd.set("BaseFont", name(&spec.base));
    fd.set("Encoding", name("WinAnsiEncoding"));
    match &spec.embed {
        None => fd.set("Subtype", name("Type1")),
        Some(e) => {
            fd.set("Subtype", name("TrueType"));
            fd.set("FirstChar", Object::Integer(32));
            fd.set("LastChar", Object::Integer(255));
            fd.set("Widths", Object::Array((32..256usize).map(|c| real(e.widths.get(c).copied().unwrap_or(0.0) as f64)).collect()));
            let mut sd = Dictionary::new();
            sd.set("Length1", Object::Integer(e.data.len() as i64));
            let mut stream = lopdf::Stream::new(sd, e.data.clone());
            let _ = stream.compress();
            let file = doc.add_object(Object::Stream(stream));
            let mut d = Dictionary::new();
            d.set("Type", name("FontDescriptor"));
            d.set("FontName", name(&spec.base));
            d.set("Flags", Object::Integer(e.flags));
            d.set("FontBBox", Object::Array(e.bbox.iter().map(|v| real(v.round())).collect()));
            d.set("ItalicAngle", real(e.italic_angle));
            d.set("Ascent", real(e.ascent.round()));
            d.set("Descent", real(e.descent.round()));
            d.set("CapHeight", real(e.cap_height.round()));
            d.set("StemV", Object::Integer(if e.bold { 140 } else { 80 }));
            d.set("FontFile2", Object::Reference(file));
            let did = doc.add_object(Object::Dictionary(d));
            fd.set("FontDescriptor", Object::Reference(did));
        }
    }
    doc.add_object(Object::Dictionary(fd))
}

/// Copia un objeto (con todo lo que referencia) de un documento a otro.
fn copy_object(src: &Document, dst: &mut Document, o: &Object, depth: usize) -> Object {
    if depth > 12 {
        return Object::Null;
    }
    match o {
        Object::Reference(id) => match src.get_object(*id) {
            Ok(t) => {
                let c = copy_object(src, dst, t, depth + 1);
                Object::Reference(dst.add_object(c))
            }
            Err(_) => Object::Null,
        },
        Object::Dictionary(d) => Object::Dictionary(copy_dict(src, dst, d, depth)),
        Object::Array(a) => Object::Array(a.iter().map(|v| copy_object(src, dst, v, depth + 1)).collect()),
        Object::Stream(s) => {
            let mut n = s.clone();
            n.dict = copy_dict(src, dst, &s.dict, depth);
            Object::Stream(n)
        }
        other => other.clone(),
    }
}

fn copy_dict(src: &Document, dst: &mut Document, d: &Dictionary, depth: usize) -> Dictionary {
    let mut n = Dictionary::new();
    for (k, v) in d.iter() {
        n.set(k.clone(), copy_object(src, dst, v, depth + 1));
    }
    n
}
