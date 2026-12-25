//! Conversión de PDF a otros formatos y de otros formatos a PDF.
//!
//! **Desde PDF** todo se hace aquí, sin programas externos:
//! - Word (DOCX), HTML y Markdown: el texto se reconstruye en párrafos, títulos y tablas a
//!   partir de la posición, el tamaño y el estilo de cada carácter (ver `analyze`), con las
//!   imágenes en su sitio. El resultado es texto editable, no una copia exacta del diseño.
//! - Excel (XLSX): las tablas se rehacen con las líneas que las dibujan, con celdas
//!   combinadas, bordes, rellenos y números de verdad (ver `xlsx.rs`).
//! - PowerPoint (PPTX): una diapositiva por página, con la página como imagen (se ve igual
//!   que el PDF).
//!
//! Los documentos de Office son archivos ZIP con XML dentro; se escriben a mano con lo
//! mínimo que Word, Excel y PowerPoint necesitan para abrirlos.
//!
//! **Hacia PDF** se usan los programas que haya en el equipo: Microsoft Office (Word, Excel,
//! PowerPoint, a través de PowerShell y COM), LibreOffice si está instalado, y Microsoft Edge
//! para las páginas web.

use crate::engine::Res;
use pdfium_render::prelude::*;
use std::io::Write;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- análisis de la página

/// Un carácter con lo que hace falta para reconstruir el texto. Coordenadas PDF.
#[derive(Clone, Debug)]
pub(crate) struct Ch {
    pub(crate) c: char,
    pub(crate) x0: f32,
    pub(crate) x1: f32,
    /// Línea base.
    pub(crate) y: f32,
    pub(crate) size: f32,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) font: String,
    pub(crate) color: [u8; 3],
    /// En el PDF hay un espacio justo antes (aunque el hueco sea pequeño).
    pub(crate) space: bool,
    /// Carácter de una ecuación (fuente matemática o letra matemática de Unicode).
    pub(crate) math: bool,
    /// Subrayado (una línea dibujada justo debajo).
    pub(crate) underline: bool,
}

/// Un trozo de texto con el mismo estilo.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub font: String,
    pub color: [u8; 3],
    /// 1 = superíndice, −1 = subíndice.
    pub script: i8,
    pub underline: bool,
}

/// Una celda de una línea: texto separado del siguiente por un hueco grande.
#[derive(Clone, Debug)]
pub(crate) struct Cell {
    pub(crate) x0: f32,
    pub(crate) x1: f32,
    pub(crate) runs: Vec<Run>,
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub(crate) y: f32,
    pub(crate) size: f32,
    pub(crate) cells: Vec<Cell>,
    /// Los caracteres de la línea, de izquierda a derecha.
    pub(crate) chars: Vec<Ch>,
}

impl Line {
    pub(crate) fn x0(&self) -> f32 {
        self.cells.first().map(|c| c.x0).unwrap_or(0.0)
    }
    pub(crate) fn x1(&self) -> f32 {
        self.cells.last().map(|c| c.x1).unwrap_or(0.0)
    }
    /// Toda la línea como una lista de trozos (las celdas, separadas por espacios).
    pub(crate) fn runs(&self) -> Vec<Run> {
        let mut out: Vec<Run> = Vec::new();
        for (i, c) in self.cells.iter().enumerate() {
            if i > 0 {
                push_text(&mut out, " ", c.runs.first());
            }
            for r in &c.runs {
                push_run(&mut out, r.clone());
            }
        }
        out
    }
    pub(crate) fn text(&self) -> String {
        self.runs().iter().map(|r| r.text.as_str()).collect()
    }
}

/// Bloque de contenido de una página, en orden de lectura.
#[derive(Clone, Debug)]
pub enum Block {
    /// Párrafo; `level` 1–3 si es un título.
    Para { runs: Vec<Run>, level: u8 },
    /// Tabla: filas de celdas (cada celda, sus trozos de texto).
    Table { rows: Vec<Vec<Vec<Run>>> },
    /// Imagen en PNG con su tamaño en puntos.
    Image {
        png: Vec<u8>,
        w: f32,
        #[allow(dead_code)]
        h: f32,
    },
}

pub struct Page {
    #[allow(dead_code)]
    pub w: f32,
    #[allow(dead_code)]
    pub h: f32,
    pub blocks: Vec<Block>,
}

/// Añade un trozo juntándolo con el anterior si tiene el mismo estilo.
pub(crate) fn push_run(out: &mut Vec<Run>, r: Run) {
    if let Some(last) = out.last_mut() {
        if last.bold == r.bold && last.italic == r.italic && (last.size - r.size).abs() < 0.6 && last.font == r.font && last.color == r.color && last.script == r.script && last.underline == r.underline {
            last.text.push_str(&r.text);
            return;
        }
    }
    out.push(r);
}

/// Añade texto con el estilo de `like` (o con el del último trozo).
pub(crate) fn push_text(out: &mut Vec<Run>, t: &str, like: Option<&Run>) {
    match out.last_mut() {
        Some(last) => last.text.push_str(t),
        None => {
            if let Some(l) = like {
                out.push(Run { text: t.to_string(), ..l.clone() });
            }
        }
    }
}

/// Nombre de la familia de la fuente: sin el prefijo de subconjunto («ABCDEF+») ni el estilo.
pub(crate) fn family(name: &str) -> String {
    let n = match name.split_once('+') {
        Some((pre, rest)) if pre.len() == 6 => rest,
        _ => name,
    };
    let n = n.split([',', '-']).next().unwrap_or(n);
    // fuentes sin nombre de verdad («CIDFont+F4», «F1», «T1_0»): se usa una corriente
    let anon = n.starts_with("CIDFont") || n.contains('+') || n.len() <= 3 || n.starts_with("T1_") || n.starts_with("TT") && n.get(2..).map(|d| d.chars().all(|c| c.is_ascii_digit())).unwrap_or(false);
    if anon {
        return "Arial".to_string();
    }
    let mut n = n.to_string();
    for suffix in ["MT", "PS", "Std", "Pro"] {
        if n.len() > suffix.len() + 2 && n.ends_with(suffix) {
            n.truncate(n.len() - suffix.len());
        }
    }
    // «TimesNewRoman» → «Times New Roman»
    let mut out = String::new();
    let chars: Vec<char> = n.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && c.is_uppercase() && chars[i - 1].is_lowercase() {
            out.push(' ');
        }
        out.push(*c);
    }
    out
}

/// Letras matemáticas de Unicode (𝑃, 𝜆, 𝐱, 𝟐…) → la letra normal y si es cursiva.
pub(crate) fn plain_math(cp: u32) -> Option<(char, bool)> {
    const GREEK: [u32; 58] = [
        0x391, 0x392, 0x393, 0x394, 0x395, 0x396, 0x397, 0x398, 0x399, 0x39A, 0x39B, 0x39C, 0x39D, 0x39E, 0x39F, 0x3A0, 0x3A1, 0x3F4, 0x3A3, 0x3A4, 0x3A5, 0x3A6, 0x3A7, 0x3A8, 0x3A9, 0x2207, 0x3B1, 0x3B2, 0x3B3, 0x3B4, 0x3B5, 0x3B6, 0x3B7, 0x3B8,
        0x3B9, 0x3BA, 0x3BB, 0x3BC, 0x3BD, 0x3BE, 0x3BF, 0x3C0, 0x3C1, 0x3C2, 0x3C3, 0x3C4, 0x3C5, 0x3C6, 0x3C7, 0x3C8, 0x3C9, 0x2202, 0x3F5, 0x3D1, 0x3F0, 0x3D5, 0x3F1, 0x3D6,
    ];
    match cp {
        0x210E => Some(('h', true)),
        0x1D400..=0x1D6A3 => {
            let style = (cp - 0x1D400) / 52;
            let k = (cp - 0x1D400) % 52;
            let c = if k < 26 { b'A' + k as u8 } else { b'a' + (k - 26) as u8 } as char;
            // estilos: negrita, cursiva, negrita cursiva, …
            Some((c, style == 1 || style == 2))
        }
        0x1D6A4 => Some(('ı', true)),
        0x1D6A5 => Some(('ȷ', true)),
        0x1D6A8..=0x1D7C9 => {
            let style = (cp - 0x1D6A8) / 58;
            let k = ((cp - 0x1D6A8) % 58) as usize;
            Some((char::from_u32(GREEK[k])?, style == 1 || style == 2 || style == 4))
        }
        0x1D7CE..=0x1D7FF => Some(((b'0' + ((cp - 0x1D7CE) % 10) as u8) as char, false)),
        _ => None,
    }
}

pub(crate) fn chars_of(page: &PdfPage) -> Vec<Ch> {
    let mut out = Vec::new();
    let Ok(text) = page.text() else { return out };
    let mut space = false;
    let mut open_delim = false;
    // PDFium da los caracteres fuera del plano básico (𝑃, 𝜆…) como dos mitades UTF-16
    let mut high: Option<u32> = None;
    for c in text.chars().iter() {
        let v = c.unicode_value();
        let cp = if (0xD800..0xDC00).contains(&v) {
            high = Some(v);
            continue;
        } else if (0xDC00..0xE000).contains(&v) {
            match high.take() {
                Some(h) => 0x10000 + ((h - 0xD800) << 10) + (v - 0xDC00),
                None => continue,
            }
        } else {
            high = None;
            v
        };
        let Some(mut ch) = char::from_u32(cp) else { continue };
        // paréntesis grandes de LaTeX: en la fuente de signos grandes (CMEX, «Extension») van
        // con códigos de control; se alternan apertura y cierre
        let big_delim = ch.is_control() && !ch.is_whitespace() && {
            let n = c.font_name().to_uppercase();
            n.contains("EXTENSION") || n.contains("CMEX")
        };
        if big_delim {
            ch = if open_delim { ')' } else { '(' };
            open_delim = !open_delim;
        }
        if !big_delim && (ch.is_whitespace() || ch.is_control()) {
            space = true;
            continue;
        }
        let (ch, math_italic) = match plain_math(cp) {
            Some((p, it)) => (p, Some(it)),
            None => (ch, None),
        };
        let Ok(b) = c.loose_bounds() else { continue };
        let mut y = c.origin_y().map(|v| v.value).unwrap_or(b.bottom().value);
        // signos grandes de LaTeX (∑, paréntesis): su origen está arriba del dibujo; se usa
        // su centro, que va a la altura del eje de la fila (un cuarto de letra sobre la base)
        let ext_font = {
            let n = c.font_name().to_uppercase();
            n.contains("EXTENSION") || n.contains("CMEX")
        };
        if ext_font {
            if let Ok(t) = c.tight_bounds() {
                y = (t.top().value + t.bottom().value) / 2.0 - 0.25 * c.scaled_font_size().value;
            }
        }
        // (más grandes que la letra, para que en Word crezcan con lo que encierran)
        let size = c.scaled_font_size().value.max(1.0) * if big_delim { 1.3 } else { 1.0 };
        let name = c.font_name();
        let lower = name.to_lowercase();
        let bold = matches!(c.font_weight(), Some(PdfFontWeight::Weight600 | PdfFontWeight::Weight700Bold | PdfFontWeight::Weight800 | PdfFontWeight::Weight900))
            || lower.contains("bold")
            || lower.contains("black")
            || lower.contains("heavy")
            || lower.contains("semibold")
            || lower.contains("demi");
        let italic = math_italic.unwrap_or(false) || c.font_is_italic() || lower.contains("italic") || lower.contains("oblique");
        let color = c.fill_color().map(|k| [k.red(), k.green(), k.blue()]).unwrap_or([0, 0, 0]);
        let font = family(&name);
        if std::env::var("SLIME_FONTS_DEBUG").is_ok() {
            eprintln!("fuente {name} «{ch}»");
        }
        // fuentes de ecuaciones de LaTeX: CMMI (letras), CMSY (símbolos), CMEX (signos grandes)
        let base = name.split_once('+').map(|(_, r)| r).unwrap_or(&name).to_uppercase();
        let tex = ["CMMI", "CMSY", "CMEX", "MSAM", "MSBM", "LMMATH", "STIXMATH", "XITSMATH", "EUSM", "RSFS"].iter().any(|p| base.starts_with(p));
        // en CMEX las letras son signos grandes: X/P sumatorio, Y/Q productorio, Z/R integral
        let ch = if base.starts_with("CMEX") || base.contains("EXTENSION") {
            match ch {
                'X' | 'P' => '∑',
                'Y' | 'Q' => '∏',
                'Z' | 'R' => '∫',
                c => c,
            }
        } else {
            ch
        };
        let italic = italic || base.starts_with("CMMI");
        let math = math_italic.is_some() || font.contains("Math") || tex;
        out.push(Ch { c: ch, x0: b.left().value, x1: b.right().value, y, size, bold, italic, font, color, space, math, underline: false });
        space = false;
    }
    out
}

/// Agrupa los caracteres en líneas (misma línea base) y celdas (separadas por huecos grandes).
pub(crate) fn lines_of(chars: Vec<Ch>) -> Vec<Line> {
    // las letras pequeñas (índices, exponentes) se agrupan aparte: un exponente puede quedar
    // a la altura de otra línea de la ecuación y no es de esa línea
    let median = {
        let mut v: Vec<f32> = chars.iter().map(|c| c.size).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v.get(v.len() / 2).copied().unwrap_or(10.0)
    };
    let (mut normal, mut small): (Vec<Ch>, Vec<Ch>) = chars.into_iter().partition(|c| c.size >= 0.8 * median);
    let by_baseline = |list: &mut Vec<Ch>| -> Vec<Vec<Ch>> {
        list.sort_by(|a, b| b.y.total_cmp(&a.y));
        let mut groups: Vec<Vec<Ch>> = Vec::new();
        for c in list.drain(..) {
            match groups.last_mut() {
                Some(g) if (g[0].y - c.y).abs() < 0.4 * g[0].size.max(c.size) => g.push(c),
                _ => groups.push(vec![c]),
            }
        }
        groups
    };
    let mut groups = by_baseline(&mut normal);
    // cada trozo de letras pequeñas separado por un hueco va con su propia base
    for mut g in by_baseline(&mut small) {
        g.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut cur: Vec<Ch> = Vec::new();
        for c in g {
            if let Some(last) = cur.last() {
                if c.x0 - last.x1 > 0.8 * last.size {
                    groups.push(std::mem::take(&mut cur));
                }
            }
            cur.push(c);
        }
        if !cur.is_empty() {
            groups.push(cur);
        }
    }
    groups.sort_by(|a, b| b[0].y.total_cmp(&a[0].y));
    // una letra pequeña algo por encima o por debajo de una línea (superíndice, subíndice)
    // es parte de esa línea, no una línea aparte
    let big = |g: &Vec<Ch>| g.iter().map(|c| c.size).fold(0.0f32, f32::max);
    let mut i = 0;
    while i < groups.len() {
        let (s, y) = (big(&groups[i]), groups[i][0].y);
        let a0 = groups[i].iter().map(|c| c.x0).fold(f32::MAX, f32::min);
        let a1 = groups[i].iter().map(|c| c.x1).fold(f32::MIN, f32::max);
        let mut ok: Vec<usize> = (0..groups.len())
            .filter(|&j| j != i)
            .filter(|&j| {
                let (sj, yj) = (big(&groups[j]), groups[j][0].y);
                // tiene que estar al lado del texto de esa línea, no en otra columna
                s < 0.85 * sj && (y - yj).abs() < 0.7 * sj && groups[j].iter().any(|c| c.x0 - 2.0 * sj < a1 && c.x1 + 2.0 * sj > a0)
            })
            .collect();
        ok.sort_by(|&a, &b| (groups[a][0].y - y).abs().total_cmp(&(groups[b][0].y - y).abs()));
        // si vale para varias, la que tiene la base del índice justo a su izquierda
        let based = |j: usize| groups[j].iter().any(|c| c.x1 > a0 - 0.8 * c.size && c.x1 < a0 + 0.3 * c.size);
        let near = ok.iter().copied().find(|&j| based(j)).or(ok.first().copied());
        match near {
            Some(j) => {
                let g = groups.remove(i);
                let j = if j > i { j - 1 } else { j };
                groups[j].extend(g);
                i = i.min(j);
            }
            None => i += 1,
        }
    }
    groups.into_iter().map(make_line).collect()
}

/// Una línea con sus caracteres (de cualquier orden): tamaño, línea base y celdas.
pub(crate) fn make_line(mut g: Vec<Ch>) -> Line {
    {
        g.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let size = {
            let mut s: Vec<f32> = g.iter().map(|c| c.size).collect();
            s.sort_by(|a, b| a.total_cmp(b));
            s[s.len() / 2]
        };
        // línea base: la de los caracteres del tamaño normal de la línea
        let y = {
            let normal: Vec<f32> = g.iter().filter(|c| (c.size - size).abs() < 0.1 * size).map(|c| c.y).collect();
            if normal.is_empty() { g.iter().map(|c| c.y).sum::<f32>() / g.len() as f32 } else { normal.iter().sum::<f32>() / normal.len() as f32 }
        };
        let mut cells: Vec<Cell> = Vec::new();
        let mut prev_x1 = f32::MIN;
        let all = g.clone();
        for c in g {
            let gap = c.x0 - prev_x1;
            // letra más pequeña y desplazada de la línea base: sub o superíndice
            let script = if c.size < 0.85 * size && c.y - y > 0.18 * size {
                1
            } else if c.size < 0.85 * size && y - c.y > 0.1 * size {
                -1
            } else {
                0
            };
            let run = Run { text: c.c.to_string(), size: c.size, bold: c.bold, italic: c.italic, font: c.font.clone(), color: c.color, script, underline: c.underline };
            if cells.is_empty() || gap > 1.8 * size {
                cells.push(Cell { x0: c.x0, x1: c.x1, runs: vec![run] });
            } else {
                let cell = cells.last_mut().unwrap();
                if gap > 0.18 * size || (c.space && gap > -0.2 * size) {
                    push_text(&mut cell.runs, " ", None);
                }
                push_run(&mut cell.runs, run);
                cell.x1 = cell.x1.max(c.x1);
            }
            prev_x1 = prev_x1.max(c.x1);
        }
        Line { y, size, cells, chars: all }
    }
}

/// Tamaño de letra del texto normal del documento (el más frecuente, por caracteres).
fn body_size(pages: &[Vec<Line>]) -> f32 {
    let mut count: std::collections::HashMap<i32, usize> = std::collections::HashMap::new();
    for l in pages.iter().flatten() {
        let n: usize = l.cells.iter().flat_map(|c| &c.runs).map(|r| r.text.chars().count()).sum();
        *count.entry((l.size * 2.0).round() as i32).or_default() += n;
    }
    count.into_iter().max_by_key(|(_, n)| *n).map(|(s, _)| s as f32 / 2.0).unwrap_or(11.0)
}

/// Imágenes de la página: (parte de arriba en coordenadas PDF, PNG, ancho, alto).
fn images_of(doc: &PdfDocument, page: &PdfPage) -> Vec<(f32, Vec<u8>, f32, f32)> {
    images_at(doc, page).into_iter().map(|(_, top, png, w, h)| (top, png, w, h)).collect()
}

/// Quita el texto que no se ve porque una imagen está dibujada encima.
pub(crate) fn drop_hidden(page: &PdfPage, chars: &mut Vec<Ch>) {
    let mut texts: Vec<[f32; 4]> = Vec::new();
    let mut hidden: Vec<[f32; 4]> = Vec::new();
    for obj in page.objects().iter() {
        let Ok(q) = obj.bounds() else { continue };
        let r = [q.left().value, q.bottom().value, q.right().value, q.top().value];
        if obj.as_text_object().is_some() {
            texts.push(r);
        } else if obj.as_image_object().is_some() {
            for t in &texts {
                if t[0] >= r[0] - 1.0 && t[2] <= r[2] + 1.0 && t[1] >= r[1] - 1.0 && t[3] <= r[3] + 1.0 {
                    hidden.push(*t);
                }
            }
        }
    }
    if !hidden.is_empty() {
        chars.retain(|c| {
            let (x, y) = ((c.x0 + c.x1) / 2.0, c.y + 0.3 * c.size);
            !hidden.iter().any(|r| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3])
        });
    }
}

/// Imágenes de la página: (izquierda, arriba, PNG, ancho, alto), en coordenadas PDF.
pub(crate) fn images_at(doc: &PdfDocument, page: &PdfPage) -> Vec<(f32, f32, Vec<u8>, f32, f32)> {
    let mut out = Vec::new();
    for obj in page.objects().iter() {
        let Some(img) = obj.as_image_object() else { continue };
        let Ok(q) = obj.bounds() else { continue };
        let (w, h) = (q.width().value, q.height().value);
        if w < 16.0 || h < 16.0 {
            continue;
        }
        let Ok(pix) = img.get_processed_image(doc).or_else(|_| img.get_raw_image()) else { continue };
        let mut png = Vec::new();
        if pix.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).is_ok() {
            out.push((q.left().value, q.top().value, png, w, h));
        }
    }
    out
}

/// Ordena el contenido de una página en párrafos, títulos, tablas e imágenes.
fn blocks_of(lines: Vec<Line>, images: Vec<(f32, Vec<u8>, f32, f32)>, body: f32) -> Vec<Block> {
    // (arriba, bloque) para mezclar texto e imágenes por su altura en la página
    let mut out: Vec<(f32, Block)> = images.into_iter().map(|(top, png, w, h)| (top, Block::Image { png, w, h })).collect();
    let n = lines.len();
    let mut i = 0;
    let level_of = |l: &Line| -> u8 {
        let all_bold = l.cells.iter().flat_map(|c| &c.runs).filter(|r| !r.text.trim().is_empty()).all(|r| r.bold);
        if l.size >= body * 1.6 {
            1
        } else if l.size >= body * 1.25 {
            2
        } else if all_bold && l.text().chars().count() < 80 && l.size >= body * 0.95 {
            3
        } else {
            0
        }
    };
    while i < n {
        let l = &lines[i];
        // tabla: varias líneas seguidas con dos o más celdas
        // (también las filas sueltas de una celda que haya en medio: títulos de sección o
        // texto de una celda partido en dos líneas)
        if l.cells.len() >= 2 {
            let near = |k: usize| lines[k - 1].y - lines[k].y < 3.0 * lines[k].size.max(body);
            let (mut j, mut last, mut multi) = (i + 1, i, 1);
            while j < n && near(j) {
                if lines[j].cells.len() >= 2 {
                    last = j;
                    multi += 1;
                } else if !(j + 1..(j + 3).min(n)).any(|k| lines[k].cells.len() >= 2 && near(k)) {
                    break;
                }
                j += 1;
            }
            if multi >= 2 {
                let rows = table_rows(&lines[i..=last]);
                out.push((l.y + l.size, Block::Table { rows }));
                i = last + 1;
                continue;
            }
        }
        // párrafo: líneas seguidas con el mismo tamaño, a poca distancia y alineadas
        let level = level_of(l);
        let mut runs = l.runs();
        let (mut left, mut right) = (l.x0(), l.x1());
        let mut j = i + 1;
        while j < n {
            let (p, q) = (&lines[j - 1], &lines[j]);
            let same_size = (q.size - p.size).abs() < 0.12 * p.size;
            let close = p.y - q.y < 1.75 * p.size;
            // alineada con el margen del párrafo, con una sangría corta, o con el texto que
            // sigue a un rótulo («Problem 1.  Texto…» y la línea siguiente bajo «Texto»)
            let aligned = (q.x0() - left).abs() < 2.5 * p.size
                || q.x0() > left && q.x0() < left + 8.0 * p.size
                || lines[i].cells.iter().any(|c| (c.x0 - q.x0()).abs() < 1.5 * p.size);
            // una línea que empieza como elemento de lista abre párrafo nuevo
            let item = starts_item(&q.text());
            // una línea anterior corta que acaba en punto suele cerrar el párrafo
            let ended = p.x1() < right - 0.2 * (right - left).max(1.0) && p.text().trim_end().ends_with(['.', ':', '!', '?']);
            if !(same_size && close && aligned) || ended || item || q.cells.len() >= 2 || level_of(q) != level {
                break;
            }
            // palabra partida con guion al final de la línea
            match runs.last_mut() {
                Some(r) if r.text.ends_with('-') && r.text.len() > 1 => {
                    r.text.pop();
                }
                _ => push_text(&mut runs, " ", None),
            }
            for r in q.runs() {
                push_run(&mut runs, r);
            }
            left = left.min(q.x0());
            right = right.max(q.x1());
            j += 1;
        }
        out.push((l.y + l.size, Block::Para { runs, level }));
        i = j;
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, b)| b).collect()
}

/// ¿Empieza el texto como un elemento de lista? («•», «-», «1.», «a)», «(b)»)
pub(crate) fn starts_item(t: &str) -> bool {
    let t = t.trim_start();
    if t.starts_with(['•', '▪', '◦', '●', '–', '-', '*']) {
        return true;
    }
    let head: String = t.chars().take(5).collect();
    let mut cs = head.chars().peekable();
    let paren = cs.peek() == Some(&'(');
    if paren {
        cs.next();
    }
    let mut n = 0;
    while let Some(c) = cs.peek() {
        if c.is_ascii_alphanumeric() && n < 3 {
            cs.next();
            n += 1;
        } else {
            break;
        }
    }
    n > 0 && match cs.next() {
        Some(')') => true,
        Some('.') => !paren && head.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false),
        _ => false,
    }
}

/// Filas de una tabla con las celdas alineadas en columnas comunes.
fn table_rows(lines: &[Line]) -> Vec<Vec<Vec<Run>>> {
    let cols = bands(lines);
    lines
        .iter()
        .map(|l| {
            let mut row: Vec<Vec<Run>> = vec![Vec::new(); cols.len().max(1)];
            for c in &l.cells {
                let k = band_of(&cols, c);
                if !row[k].is_empty() {
                    push_text(&mut row[k], " ", None);
                }
                for r in &c.runs {
                    push_run(&mut row[k], r.clone());
                }
            }
            row
        })
        .collect()
}

/// Columnas de una tabla como franjas horizontales [izq, der]. Se calculan con las filas que
/// tienen más celdas (las de cabecera que abarcan varias columnas juntarían columnas): las
/// celdas que se solapan en horizontal son de la misma columna, aunque el texto esté
/// centrado o alineado a la derecha.
pub(crate) fn bands(lines: &[Line]) -> Vec<[f32; 2]> {
    let most = lines.iter().map(|l| l.cells.len()).max().unwrap_or(0);
    let mut spans: Vec<[f32; 2]> = lines
        .iter()
        .filter(|l| l.cells.len() >= 2 && l.cells.len() as f32 >= most as f32 * 0.6)
        .flat_map(|l| l.cells.iter().map(|c| [c.x0, c.x1]))
        .collect();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f32; 2]> = Vec::new();
    for s in spans {
        match out.last_mut() {
            Some(b) if s[0] <= b[1] + 1.0 => b[1] = b[1].max(s[1]),
            _ => out.push(s),
        }
    }
    out
}

/// Columna de una celda: la franja que contiene su centro (o la más cercana).
pub(crate) fn band_of(cols: &[[f32; 2]], c: &Cell) -> usize {
    let mid = (c.x0 + c.x1) / 2.0;
    let dist = |b: &[f32; 2]| if mid < b[0] { b[0] - mid } else if mid > b[1] { mid - b[1] } else { 0.0 };
    cols.iter().enumerate().min_by(|a, b| dist(a.1).total_cmp(&dist(b.1))).map(|(i, _)| i).unwrap_or(0)
}

/// Lee el PDF y lo reconstruye en bloques.
pub fn analyze(pdfium: &'static Pdfium, bytes: &[u8], password: Option<&str>, with_images: bool, ocr: bool) -> Res<Vec<Page>> {
    let doc = pdfium.load_pdf_from_byte_slice(bytes, password).map_err(crate::engine::err)?;
    // páginas escaneadas: el texto sale del OCR
    let mut recognized = if ocr { crate::xlsx::ocr_chars(pdfium, bytes, password, &doc)? } else { Default::default() };
    let mut raw = Vec::new();
    for (pi, page) in doc.pages().iter().enumerate() {
        let mut chars = chars_of(&page);
        chars.extend(recognized.remove(&pi).unwrap_or_default());
        let lines = lines_of(chars);
        if std::env::var("SLIME_CONVERT_DEBUG").is_ok() {
            for l in &lines {
                eprintln!("y {:.1} tam {:.1} x {:.1}..{:.1} celdas {} «{}»", l.y, l.size, l.x0(), l.x1(), l.cells.len(), l.text().chars().take(60).collect::<String>());
            }
        }
        let imgs = if with_images { images_of(&doc, &page) } else { Vec::new() };
        raw.push((page.width().value, page.height().value, lines, imgs));
    }
    let body = body_size(&raw.iter().map(|r| r.2.clone()).collect::<Vec<_>>());
    Ok(raw.into_iter().map(|(w, h, lines, imgs)| Page { w, h, blocks: blocks_of(lines, imgs, body) }).collect())
}

// ---------------------------------------------------------------- utilidades de escritura

pub(crate) fn xml(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            // caracteres que XML no admite
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' => {}
            c => o.push(c),
        }
    }
    o
}

/// Escribe un ZIP con las partes dadas (nombre, contenido).
pub(crate) fn write_zip(path: &Path, parts: Vec<(String, Vec<u8>)>) -> Res<()> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in parts {
        z.start_file(name, opt).map_err(|e| e.to_string())?;
        z.write_all(&data).map_err(|e| e.to_string())?;
    }
    z.finish().map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

const EMU: f32 = 12700.0;

// ---------------------------------------------------------------- Word (DOCX)

pub(crate) fn docx_run(r: &Run) -> String {
    let mut pr = String::new();
    if !r.font.is_empty() {
        let f = xml(&r.font);
        pr.push_str(&format!("<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\"/>"));
    }
    if r.bold {
        pr.push_str("<w:b/>");
    }
    if r.italic {
        pr.push_str("<w:i/>");
    }
    if r.underline {
        pr.push_str("<w:u w:val=\"single\"/>");
    }
    match r.script {
        1 => pr.push_str("<w:vertAlign w:val=\"superscript\"/>"),
        -1 => pr.push_str("<w:vertAlign w:val=\"subscript\"/>"),
        _ => {}
    }
    if r.color != [0, 0, 0] {
        pr.push_str(&format!("<w:color w:val=\"{}\"/>", hex(r.color)));
    }
        // en sub/superíndice Word ya reduce la letra: se usa el tamaño de la línea
    let size = if r.script != 0 { r.size / 0.7 } else { r.size };
    let half = (size * 2.0).round().clamp(2.0, 3276.0) as i32;
    pr.push_str(&format!("<w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/>"));
    format!("<w:r><w:rPr>{pr}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>", xml(&r.text))
}

// ---------------------------------------------------------------- Excel (XLSX)



// ---------------------------------------------------------------- PowerPoint (PPTX)

pub fn to_pptx(pdfium: &'static Pdfium, bytes: &[u8], password: Option<&str>, out: &Path) -> Res<()> {
    let doc = pdfium.load_pdf_from_byte_slice(bytes, password).map_err(crate::engine::err)?;
    let pages: Vec<PdfPage> = doc.pages().iter().collect();
    let first = pages.first().ok_or("nopages")?;
    let (sw, sh) = (first.width().value, first.height().value);
    // PowerPoint admite diapositivas de 1 a 56 pulgadas: se escala si hace falta
    let k = (4032.0 / sw.max(sh)).min(1.0).max(72.0 / sw.min(sh));
    let (cx, cy) = ((sw * k * EMU) as i64, (sh * k * EMU) as i64);
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    let mut ct = String::new();
    let mut sld_ids = String::new();
    let mut pres_rels = String::from("<Relationship Id=\"rIdMaster\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/><Relationship Id=\"rIdTheme\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/>");
    for (i, page) in pages.iter().enumerate() {
        let n = i + 1;
        // la página como imagen, a unos 200 ppp
        let px = ((page.width().value * 200.0 / 72.0) as i32).clamp(200, 4000);
        let cfg = PdfRenderConfig::new().set_target_width(px).render_form_data(true).render_annotations(true);
        let img = page.render_with_config(&cfg).map_err(crate::engine::err)?.as_image().map_err(crate::engine::err)?;
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
        // ajustada y centrada en la diapositiva
        let (pw, ph) = (page.width().value, page.height().value);
        let f = (sw / pw).min(sh / ph);
        let (iw, ih) = ((pw * f * k * EMU) as i64, (ph * f * k * EMU) as i64);
        let (ox, oy) = ((cx - iw) / 2, (cy - ih) / 2);
        parts.push((format!("ppt/media/image{n}.png"), png));
        parts.push((
            format!("ppt/slides/slide{n}.xml"),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:pic><p:nvPicPr><p:cNvPr id=\"2\" name=\"Página {n}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rIdImg\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"{ox}\" y=\"{oy}\"/><a:ext cx=\"{iw}\" cy=\"{ih}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>").into_bytes(),
        ));
        parts.push((
            format!("ppt/slides/_rels/slide{n}.xml.rels"),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdLayout\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/><Relationship Id=\"rIdImg\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/image{n}.png\"/></Relationships>").into_bytes(),
        ));
        ct.push_str(&format!("<Override PartName=\"/ppt/slides/slide{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"));
        sld_ids.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rIdS{n}\"/>", 255 + n));
        pres_rels.push_str(&format!("<Relationship Id=\"rIdS{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{n}.xml\"/>"));
    }
    let ns = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
    let tree = "<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>";
    parts.extend([
        (
            "[Content_Types].xml".to_string(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/><Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/><Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>{ct}</Types>").into_bytes(),
        ),
        ("_rels/.rels".to_string(), b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/></Relationships>".to_vec()),
        (
            "ppt/presentation.xml".to_string(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:presentation {ns}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rIdMaster\"/></p:sldMasterIdLst><p:sldIdLst>{sld_ids}</p:sldIdLst><p:sldSz cx=\"{cx}\" cy=\"{cy}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>").into_bytes(),
        ),
        ("ppt/_rels/presentation.xml.rels".to_string(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{pres_rels}</Relationships>").into_bytes()),
        (
            "ppt/slideMasters/slideMaster1.xml".to_string(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:sldMaster {ns}>{tree}<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rIdLayout\"/></p:sldLayoutIdLst></p:sldMaster>").into_bytes(),
        ),
        ("ppt/slideMasters/_rels/slideMaster1.xml.rels".to_string(), b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdLayout\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/><Relationship Id=\"rIdTheme\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/></Relationships>".to_vec()),
        ("ppt/slideLayouts/slideLayout1.xml".to_string(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:sldLayout {ns} type=\"blank\" preserve=\"1\">{tree}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>").into_bytes()),
        ("ppt/slideLayouts/_rels/slideLayout1.xml.rels".to_string(), b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdMaster\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/></Relationships>".to_vec()),
        ("ppt/theme/theme1.xml".to_string(), theme_xml().into_bytes()),
    ]);
    write_zip(out, parts)
}

/// Tema mínimo de Office (colores, fuentes y efectos), obligatorio en una presentación.
fn theme_xml() -> String {
    let clr = |name: &str, v: &str| format!("<a:{name}><a:srgbClr val=\"{v}\"/></a:{name}>");
    let colors = [("dk1", "000000"), ("lt1", "FFFFFF"), ("dk2", "44546A"), ("lt2", "E7E6E6"), ("accent1", "4472C4"), ("accent2", "ED7D31"), ("accent3", "A5A5A5"), ("accent4", "FFC000"), ("accent5", "5B9BD5"), ("accent6", "70AD47"), ("hlink", "0563C1"), ("folHlink", "954F72")]
        .iter()
        .map(|(n, v)| clr(n, v))
        .collect::<String>();
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
    let line = "<a:ln w=\"6350\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>";
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"SlimePDF\"><a:themeElements><a:clrScheme name=\"SlimePDF\">{colors}</a:clrScheme><a:fontScheme name=\"SlimePDF\"><a:majorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont><a:minorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme><a:fmtScheme name=\"SlimePDF\"><a:fillStyleLst>{fill}{fill}{fill}</a:fillStyleLst><a:lnStyleLst>{line}{line}{line}</a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst>{fill}{fill}{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"
    )
}

// ---------------------------------------------------------------- HTML y Markdown

fn html_runs(runs: &[Run], body: f32) -> String {
    let mut o = String::new();
    for r in runs {
        let mut t = xml(&r.text);
        match r.script {
            1 => t = format!("<sup>{t}</sup>"),
            -1 => t = format!("<sub>{t}</sub>"),
            _ => {}
        }
        if r.italic {
            t = format!("<em>{t}</em>");
        }
        if r.bold {
            t = format!("<strong>{t}</strong>");
        }
        let mut style = String::new();
        if r.color != [0, 0, 0] {
            style.push_str(&format!("color:#{};", hex(r.color)));
        }
        if (r.size - body).abs() > body * 0.15 && r.script == 0 {
            style.push_str(&format!("font-size:{:.1}pt;", r.size));
        }
        if style.is_empty() {
            o.push_str(&t);
        } else {
            o.push_str(&format!("<span style=\"{style}\">{t}</span>"));
        }
    }
    o
}

pub fn to_html(pages: &[Page], title: &str, out: &Path) -> Res<()> {
    use base64::Engine;
    let body_sz = body_of(pages);
    let mut h = format!(
        "<!DOCTYPE html>\n<html lang=\"es\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>\nbody{{font-family:'Segoe UI',Calibri,Arial,sans-serif;font-size:{:.1}pt;line-height:1.45;max-width:860px;margin:2rem auto;padding:0 1rem;color:#222}}\nsection{{border-bottom:1px solid #ddd;padding-bottom:1.5rem;margin-bottom:1.5rem}}\ntable{{border-collapse:collapse;margin:1rem 0}}td{{border:1px solid #bbb;padding:.25rem .5rem;vertical-align:top}}\nimg{{max-width:100%;height:auto}}\n</style>\n</head>\n<body>\n",
        xml(title),
        body_sz
    );
    for (i, p) in pages.iter().enumerate() {
        h.push_str(&format!("<section id=\"pagina-{}\">\n", i + 1));
        for b in &p.blocks {
            match b {
                Block::Para { runs, level } if *level > 0 => h.push_str(&format!("<h{level}>{}</h{level}>\n", html_runs(runs, body_sz))),
                Block::Para { runs, .. } => h.push_str(&format!("<p>{}</p>\n", html_runs(runs, body_sz))),
                Block::Table { rows } => {
                    h.push_str("<table>\n");
                    for row in rows {
                        h.push_str("<tr>");
                        for c in row {
                            h.push_str(&format!("<td>{}</td>", html_runs(c, body_sz)));
                        }
                        h.push_str("</tr>\n");
                    }
                    h.push_str("</table>\n");
                }
                Block::Image { png, w, .. } => {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
                    h.push_str(&format!("<p><img src=\"data:image/png;base64,{b64}\" style=\"width:{:.0}pt\" alt=\"\"></p>\n", w));
                }
            }
        }
        h.push_str("</section>\n");
    }
    h.push_str("</body>\n</html>\n");
    std::fs::write(out, h).map_err(|e| e.to_string())
}

fn body_of(pages: &[Page]) -> f32 {
    let mut count: std::collections::HashMap<i32, usize> = std::collections::HashMap::new();
    for b in pages.iter().flat_map(|p| &p.blocks) {
        if let Block::Para { runs, level: 0 } = b {
            for r in runs {
                *count.entry((r.size * 2.0).round() as i32).or_default() += r.text.len();
            }
        }
    }
    count.into_iter().max_by_key(|(_, n)| *n).map(|(s, _)| s as f32 / 2.0).unwrap_or(11.0)
}

fn md_runs(runs: &[Run]) -> String {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('*', "\\*").replace('_', "\\_").replace('|', "\\|");
    // en Markdown solo cuentan negrita y cursiva: se juntan los trozos que coinciden en eso
    let mut merged: Vec<Run> = Vec::new();
    for r in runs {
        match merged.last_mut() {
            Some(m) if m.bold == r.bold && m.italic == r.italic => m.text.push_str(&r.text),
            _ => merged.push(r.clone()),
        }
    }
    let mut o = String::new();
    for r in &merged {
        let t = esc(&r.text);
        // las marcas van pegadas al texto, con los espacios fuera
        let (lead, core, trail) = {
            let core = t.trim();
            let lead = &t[..t.len() - t.trim_start().len()];
            let trail = &t[t.trim_end().len()..];
            (lead.to_string(), core.to_string(), trail.to_string())
        };
        if core.is_empty() {
            o.push_str(&t);
            continue;
        }
        let mark = match (r.bold, r.italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            _ => "",
        };
        o.push_str(&format!("{lead}{mark}{core}{mark}{trail}"));
    }
    o.replace("****", "").replace("**  **", " ")
}

/// Markdown; las imágenes se guardan en una carpeta junto al archivo («nombre_imagenes»).
pub fn to_markdown(pages: &[Page], out: &Path) -> Res<()> {
    let stem = out.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "documento".into());
    let img_dir_name = format!("{stem}_imagenes");
    let img_dir = out.with_file_name(&img_dir_name);
    let mut md = String::new();
    let mut n_img = 0;
    for (i, p) in pages.iter().enumerate() {
        if i > 0 {
            md.push_str("\n---\n\n");
        }
        for b in &p.blocks {
            match b {
                Block::Para { runs, level } if *level > 0 => {
                    let plain: String = runs.iter().map(|r| r.text.as_str()).collect();
                    md.push_str(&format!("{} {}\n\n", "#".repeat(*level as usize), plain.trim()));
                }
                Block::Para { runs, .. } => {
                    let t = md_runs(runs);
                    // listas: «• texto», «- texto», «1. texto»
                    let trimmed = t.trim_start();
                    if let Some(rest) = trimmed.strip_prefix('•').or_else(|| trimmed.strip_prefix('▪')).or_else(|| trimmed.strip_prefix('◦')) {
                        md.push_str(&format!("- {}\n\n", rest.trim()));
                    } else {
                        md.push_str(&format!("{}\n\n", t.trim()));
                    }
                }
                Block::Table { rows } => {
                    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(1);
                    for (ri, row) in rows.iter().enumerate() {
                        let cells: Vec<String> = (0..cols).map(|k| row.get(k).map(|c| md_runs(c).trim().to_string()).unwrap_or_default()).collect();
                        md.push_str(&format!("| {} |\n", cells.join(" | ")));
                        if ri == 0 {
                            md.push_str(&format!("|{}\n", " --- |".repeat(cols)));
                        }
                    }
                    md.push('\n');
                }
                Block::Image { png, .. } => {
                    n_img += 1;
                    std::fs::create_dir_all(&img_dir).map_err(|e| e.to_string())?;
                    let name = format!("imagen{n_img}.png");
                    std::fs::write(img_dir.join(&name), png).map_err(|e| e.to_string())?;
                    md.push_str(&format!("![]({}/{})\n\n", img_dir_name.replace(' ', "%20"), name));
                }
            }
        }
    }
    std::fs::write(out, md).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- desde PDF: punto de entrada

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Word,
    Excel,
    PowerPoint,
    Html,
    Markdown,
}

impl Target {
    pub fn ext(self) -> &'static str {
        match self {
            Target::Word => "docx",
            Target::Excel => "xlsx",
            Target::PowerPoint => "pptx",
            Target::Html => "html",
            Target::Markdown => "md",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Target::Word => "Word",
            Target::Excel => "Excel",
            Target::PowerPoint => "PowerPoint",
            Target::Html => "HTML",
            Target::Markdown => "Markdown",
        }
    }
}

/// Convierte un PDF al formato pedido y lo guarda en `out`.
pub fn from_pdf(pdfium: &'static Pdfium, bytes: &[u8], password: Option<&str>, target: Target, opts: crate::xlsx::Options, out: &Path) -> Res<()> {
    let title = out.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    match target {
        Target::Word => crate::docx::to_docx(pdfium, bytes, password, opts, out),
        Target::Excel => crate::xlsx::to_xlsx(pdfium, bytes, password, opts, out),
        Target::PowerPoint => to_pptx(pdfium, bytes, password, out),
        Target::Html => to_html(&analyze(pdfium, bytes, password, true, opts.ocr)?, &title, out),
        Target::Markdown => to_markdown(&analyze(pdfium, bytes, password, true, opts.ocr)?, out),
    }
}

// ---------------------------------------------------------------- hacia PDF

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Word,
    Excel,
    PowerPoint,
    /// Página web (dirección) o archivo HTML.
    Web,
}

impl Source {
    /// Extensiones que se ofrecen al elegir el archivo.
    pub fn exts(self) -> &'static [&'static str] {
        match self {
            Source::Word => &["docx", "doc", "rtf", "odt", "txt"],
            Source::Excel => &["xlsx", "xls", "csv", "ods"],
            Source::PowerPoint => &["pptx", "ppt", "odp"],
            Source::Web => &["html", "htm", "mht", "mhtml"],
        }
    }
}

fn edge() -> Option<PathBuf> {
    let mut v = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(var) {
            v.push(PathBuf::from(base).join("Microsoft\\Edge\\Application\\msedge.exe"));
        }
    }
    v.into_iter().find(|p| p.exists())
}

fn libreoffice() -> Option<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|b| PathBuf::from(b).join("LibreOffice\\program\\soffice.exe"))
        .find(|p| p.exists())
}

/// Ejecuta un programa sin ventana de consola y espera a que termine.
fn run_hidden(exe: &Path, args: &[std::ffi::OsString]) -> Res<std::process::Output> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(exe).args(args).creation_flags(0x0800_0000).output().map_err(|e| e.to_string())
}

/// Convierte con Microsoft Office (Word, Excel o PowerPoint) usando PowerShell y COM.
fn with_office(src: Source, input: &Path, out: &Path) -> Res<()> {
    let script = match src {
        Source::Word => "$a=New-Object -ComObject Word.Application;$a.Visible=$false;$a.DisplayAlerts=0;try{$d=$a.Documents.Open($args[0],$false,$true);$d.ExportAsFixedFormat($args[1],17);$d.Close(0)}finally{$a.Quit()}",
        Source::Excel => "$a=New-Object -ComObject Excel.Application;$a.Visible=$false;$a.DisplayAlerts=$false;try{$w=$a.Workbooks.Open($args[0],0,$true);$w.ExportAsFixedFormat(0,$args[1]);$w.Close($false)}finally{$a.Quit()}",
        Source::PowerPoint => "$a=New-Object -ComObject PowerPoint.Application;try{$p=$a.Presentations.Open($args[0],-1,0,0);$p.SaveAs($args[1],32);$p.Close()}finally{$a.Quit()}",
        Source::Web => return Err("web".into()),
    };
    let ps = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let args: Vec<std::ffi::OsString> = vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), format!("& {{{script}}}").into(), input.into(), out.into()];
    let o = run_hidden(&ps, &args)?;
    if out.exists() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("office").trim().to_string())
}

/// Convierte un documento de Office (o compatible) a PDF. Devuelve los bytes del PDF.
pub fn office_to_pdf(src: Source, input: &Path) -> Res<Vec<u8>> {
    let tmp = std::env::temp_dir().join("SlimePDF").join(format!("conv-{}-{}", std::process::id(), chrono::Local::now().format("%H%M%S%3f")));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let stem = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "documento".into());
    let out = tmp.join(format!("{stem}.pdf"));
    let office = with_office(src, input, &out);
    let res = match office {
        Ok(()) => std::fs::read(&out).map_err(|e| e.to_string()),
        Err(office_err) => match libreoffice() {
            Some(lo) => {
                let args: Vec<std::ffi::OsString> = vec!["--headless".into(), "--convert-to".into(), "pdf".into(), "--outdir".into(), tmp.clone().into(), input.into()];
                run_hidden(&lo, &args)?;
                std::fs::read(&out).map_err(|_| "libreoffice".to_string())
            }
            None => Err(format!("office: {office_err}")),
        },
    };
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

/// Guarda una página web (dirección o archivo HTML) como PDF con Microsoft Edge.
pub fn web_to_pdf(url_or_file: &str) -> Res<Vec<u8>> {
    let edge = edge().ok_or("edge")?;
    let tmp = std::env::temp_dir().join("SlimePDF").join(format!("web-{}-{}", std::process::id(), chrono::Local::now().format("%H%M%S%3f")));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let out = tmp.join("pagina.pdf");
    let target = if Path::new(url_or_file).exists() {
        format!("file:///{}", url_or_file.replace('\\', "/"))
    } else if url_or_file.contains("://") {
        url_or_file.to_string()
    } else {
        format!("https://{url_or_file}")
    };
    let args: Vec<std::ffi::OsString> = vec![
        "--headless=new".into(),
        "--disable-gpu".into(),
        "--no-pdf-header-footer".into(),
        format!("--user-data-dir={}", tmp.join("perfil").display()).into(),
        format!("--print-to-pdf={}", out.display()).into(),
        target.into(),
    ];
    run_hidden(&edge, &args)?;
    let res = std::fs::read(&out).map_err(|_| "edge".to_string());
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

#[cfg(test)]
mod tests {
    use super::starts_item;

    #[test]
    fn listas() {
        assert!(starts_item("(a) Display"));
        assert!(starts_item("1. Primero"));
        assert!(starts_item("b) otro"));
        assert!(starts_item("• punto"));
        assert!(!starts_item("Problem 1. You"));
        assert!(!starts_item("a. Dioxin"));
    }
}

// ---------------------------------------------------------------- interfaz

/// Resultado de una conversión hecha en segundo plano.
pub enum Done {
    /// Se guardó el archivo convertido.
    Saved(PathBuf),
    /// Se creó un PDF (se abre en una pestaña nueva con ese nombre).
    Pdf(Vec<u8>, String),
    Failed(String),
}

/// Mensaje de error comprensible para lo que devuelven las conversiones.
fn explain(e: &str) -> String {
    use crate::i18n::tr;
    if e.starts_with("office") {
        format!(
            "{} ({e})",
            tr(
                "Para convertir documentos de Office a PDF hace falta Microsoft Office o LibreOffice instalado",
                "Converting Office documents to PDF needs Microsoft Office or LibreOffice installed"
            )
        )
    } else if e.starts_with("ocr") {
        tr(
            "Para el OCR hace falta tener instalado en Windows algún idioma con reconocimiento óptico de caracteres",
            "OCR needs a Windows language with optical character recognition installed"
        )
        .to_string()
    } else if e == "edge" {
        tr("Para guardar páginas web como PDF hace falta Microsoft Edge", "Saving web pages as PDF needs Microsoft Edge").to_string()
    } else {
        e.to_string()
    }
}

impl crate::app::App {
    /// PDF → `target`, en segundo plano; el resultado se guarda en `out` y se abre.
    #[allow(clippy::too_many_arguments)]
    pub fn convert_pdf(&mut self, ctx: &egui::Context, pdfium: &'static Pdfium, bytes: Vec<u8>, password: Option<String>, target: Target, opts: crate::xlsx::Options, out: PathBuf) {
        use crate::i18n::tr;
        let what = if opts.ocr { tr("Reconociendo el texto y convirtiendo a", "Recognizing text and converting to") } else { tr("Convirtiendo a", "Converting to") };
        self.run_convert(ctx, format!("{what} {}…", target.name()), move || match from_pdf(pdfium, &bytes, password.as_deref(), target, opts, &out) {
            Ok(()) => Done::Saved(out),
            Err(e) => Done::Failed(e),
        });
    }

    /// `source` → PDF, abierto después en una pestaña nueva. Para la web pide la dirección.
    pub fn convert_from(&mut self, ctx: &egui::Context, source: Source) {
        use crate::i18n::tr;
        if source == Source::Web {
            self.dialog = Some(crate::app::Dialog::WebUrl(String::new()));
            return;
        }
        let label = match source {
            Source::Word => "Word",
            Source::Excel => "Excel",
            _ => "PowerPoint",
        };
        let Some(path) = self.file_dialog().add_filter(label, source.exts()).pick_file() else { return };
        let name = format!("{}.pdf", path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
        self.run_convert(ctx, format!("{} {label} {}…", tr("Convirtiendo", "Converting"), tr("a PDF", "to PDF")), move || match office_to_pdf(source, &path) {
            Ok(b) => Done::Pdf(b, name),
            Err(e) => Done::Failed(e),
        });
    }

    /// Página web (dirección, o archivo HTML si `target` es una ruta) → PDF.
    pub fn convert_web(&mut self, ctx: &egui::Context, target: String) {
        use crate::i18n::tr;
        let t = target.trim().to_string();
        if t.is_empty() {
            return;
        }
        let host = t.trim_start_matches("https://").trim_start_matches("http://").split(['/', '?']).next().unwrap_or("pagina").to_string();
        let name = if Path::new(&t).exists() { format!("{}.pdf", Path::new(&t).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()) } else { format!("{host}.pdf") };
        self.run_convert(ctx, tr("Guardando la página web como PDF…", "Saving the web page as PDF…").to_string(), move || match web_to_pdf(&t) {
            Ok(b) => Done::Pdf(b, name),
            Err(e) => Done::Failed(e),
        });
    }

    fn run_convert(&mut self, ctx: &egui::Context, what: String, job: impl FnOnce() -> Done + Send + 'static) {
        use crate::i18n::tr;
        if self.convert_rx.is_some() {
            self.say(ctx, tr("Ya hay una conversión en marcha", "A conversion is already running"));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx2.request_repaint();
        });
        self.convert_rx = Some(rx);
        // aviso que dura mientras se convierte
        self.toast = Some(crate::app::Toast { text: what, error: false, until: f64::MAX });
    }

    /// Recoge el resultado de la conversión en marcha.
    pub fn poll_convert(&mut self, ctx: &egui::Context) {
        use crate::i18n::tr;
        let Some(rx) = &self.convert_rx else { return };
        let Ok(done) = rx.try_recv() else { return };
        self.convert_rx = None;
        match done {
            Done::Saved(path) => {
                self.say(ctx, format!("{}: {}", tr("Convertido y guardado", "Converted and saved"), crate::engine::file_name(&path)));
                // se abre con el programa que corresponda (Word, Excel…)
                crate::update::open_url(&path.display().to_string());
            }
            Done::Pdf(bytes, name) => {
                self.toast = None;
                self.open_new_pdf(ctx, bytes, name);
            }
            Done::Failed(e) => self.fail(ctx, format!("{} ({})", tr("No se pudo convertir", "Conversion failed"), explain(&e))),
        }
    }
}
