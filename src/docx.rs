//! PDF → Word (DOCX) con el aspecto del PDF.
//!
//! Cada página se reconstruye de arriba abajo, con las medidas del PDF:
//! - Párrafos con su letra, tamaño, color, negrita, cursiva, subrayado, sangrías, alineación
//!   (izquierda, centrada, derecha o justificada), interlineado y espacio antes, y tabuladores
//!   donde el texto está en columnas.
//! - Ecuaciones como ecuaciones de Word (fracciones, superíndices y subíndices), tanto las que
//!   van aparte como las que están dentro de un párrafo (ver `math.rs`).
//! - Tablas con su cuadrícula: anchos de columna, altos de fila, celdas combinadas, bordes,
//!   colores de fondo y alineación (las mismas que se reconstruyen para Excel).
//! - Imágenes en su sitio y con su tamaño.
//! - Las líneas largas sueltas (separadores) como borde inferior del párrafo de encima.
//!
//! Los márgenes salen del propio PDF (dónde empieza y acaba el texto), para que las líneas se
//! partan en el mismo sitio. Cada página del PDF empieza una página nueva en Word.

use crate::convert::{chars_of, docx_run, hex, images_at, lines_of, starts_item, write_zip, Line, Run};
use crate::engine::Res;
use crate::math::{self, Part, Piece, M};
use crate::xlsx::{graphics, ocr_chars, tables_of, Options, Seg, Table};
use pdfium_render::prelude::*;
use std::path::Path;

const EMU: f32 = 12700.0;

fn tw(pt: f32) -> i32 {
    (pt * 20.0).round() as i32
}

enum Block {
    /// Párrafo de texto: sus líneas y si es una línea con columnas (tabuladores).
    Para { lines: Vec<Line>, tabs: bool, rule: Option<f32> },
    /// Ecuación aparte.
    Math { m: Vec<M>, size: f32, x0: f32, x1: f32, top: f32, bottom: f32, rule: Option<f32> },
    Image { x0: f32, top: f32, png: Vec<u8>, w: f32, h: f32 },
    Table(Table),
}

impl Block {
    fn top(&self) -> f32 {
        match self {
            Block::Para { lines, .. } => lines[0].y + 0.8 * line_h(lines),
            Block::Math { top, .. } => *top,
            Block::Image { top, .. } => *top,
            Block::Table(t) => t.ys[0],
        }
    }
    fn bottom(&self) -> f32 {
        match self {
            Block::Para { lines, .. } => lines[lines.len() - 1].y - 0.2 * line_h(lines),
            Block::Math { bottom, .. } => *bottom,
            Block::Image { top, h, .. } => top - h,
            Block::Table(t) => *t.ys.last().unwrap(),
        }
    }
    fn x0(&self) -> f32 {
        match self {
            Block::Para { lines, .. } => lines.iter().map(|l| l.x0()).fold(f32::MAX, f32::min),
            Block::Math { x0, .. } | Block::Image { x0, .. } => *x0,
            Block::Table(t) => t.xs[0],
        }
    }
}

/// Alto de línea del párrafo: la distancia entre líneas, o 1,2 veces la letra si es una sola.
fn line_h(lines: &[Line]) -> f32 {
    if lines.len() >= 2 {
        ((lines[0].y - lines[lines.len() - 1].y) / (lines.len() - 1) as f32).max(lines[0].size)
    } else {
        lines[0].size * 1.2
    }
}

struct PageOut {
    blocks: Vec<Block>,
    bars: Vec<Seg>,
}

/// Línea con huecos grandes: el texto está en columnas.
fn columns(l: &Line) -> bool {
    l.cells.len() >= 2
}

/// Junta las líneas de texto seguidas en párrafos.
fn paragraphs(parts: Vec<Part>, bars: &[Seg], right: f32) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for p in parts {
        match p {
            Part::Math(chars) => {
                let top = chars.iter().map(|c| c.y + 0.8 * c.size).fold(f32::MIN, f32::max);
                let bottom = chars.iter().map(|c| c.y - 0.25 * c.size).fold(f32::MAX, f32::min);
                let x0 = chars.iter().map(|c| c.x0).fold(f32::MAX, f32::min);
                let x1 = chars.iter().map(|c| c.x1).fold(f32::MIN, f32::max);
                // tamaño de la letra normal de la ecuación (los índices y límites son más pequeños)
                let size = {
                    let mut v: Vec<f32> = chars.iter().filter(|c| !"∑∏∫".contains(c.c)).map(|c| c.size).collect();
                    v.sort_by(|a, b| a.total_cmp(b));
                    v.get(v.len() * 7 / 10).copied().unwrap_or(11.0)
                };
                let m = math::tree(chars, bars);
                if std::env::var("SLIME_CONVERT_DEBUG").is_ok() {
                    eprintln!("ecuación: {}", math::linear(&m));
                }
                out.push(Block::Math { m, size, x0, x1, top, bottom, rule: None });
            }
            Part::Text(l) => {
                if let Some(Block::Para { lines, tabs: false, .. }) = out.last_mut() {
                    let p = lines.last().unwrap();
                    let left = if lines.len() >= 2 { lines[1].x0() } else { p.x0() };
                    let width = (right - left).max(1.0);
                    let aligned = if lines.len() >= 2 { (l.x0() - left).abs() < 3.0 } else { (l.x0() - p.x0()).abs() < 40.0 };
                    let join = !columns(&l)
                        && (l.size - p.size).abs() < 0.12 * p.size
                        && p.y - l.y < 1.75 * p.size
                        && p.y - l.y > 0.7 * p.size
                        && aligned
                        && p.x1() > right - (0.12 * width).max(3.0 * p.size)
                        && !starts_item(&l.text());
                    if join {
                        lines.push(l);
                        continue;
                    }
                }
                let tabs = columns(&l);
                out.push(Block::Para { lines: vec![l], tabs, rule: None });
            }
        }
    }
    out
}

pub fn to_docx(pdfium: &'static Pdfium, bytes: &[u8], password: Option<&str>, opts: Options, out: &Path) -> Res<()> {
    let doc = pdfium.load_pdf_from_byte_slice(bytes, password).map_err(crate::engine::err)?;
    let mut ocr = if opts.ocr { ocr_chars(pdfium, bytes, password, &doc)? } else { Default::default() };
    let first = doc.pages().get(0).map_err(crate::engine::err)?;
    let (pw, ph) = (first.width().value, first.height().value);
    drop(first);

    // ----- análisis de las páginas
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
        let (tables, free) = tables_of(&g, chars);
        let inside = |s: &Seg| tables.iter().any(|t| s.at <= t.ys[0] + 2.0 && s.at >= t.ys[t.ys.len() - 1] - 2.0 && s.a >= t.xs[0] - 2.0 && s.b <= t.xs[t.xs.len() - 1] + 2.0);
        let mut free_h: Vec<Seg> = g.h.iter().filter(|s| !inside(s)).copied().collect();
        let mut lines = lines_of(free);
        // subrayados: una raya justo debajo del texto
        let mut used = vec![false; free_h.len()];
        let below: Vec<(f32, f32, f32, f32)> = lines.iter().map(|l| (l.y, l.size, l.x0(), l.x1())).collect();
        for l in &mut lines {
            for (k, s) in free_h.iter().enumerate() {
                // con texto justo debajo es una raya de fracción, no un subrayado
                let frac = below.iter().any(|&(y, size, x0, x1)| y < s.at && s.at - y < 1.6 * size && x1 > s.a && x0 < s.b);
                if !frac && s.at <= l.y + 0.05 * l.size && s.at >= l.y - 0.45 * l.size {
                    let mut hit = false;
                    for c in l.chars.iter_mut().filter(|c| !c.math && (c.x0 + c.x1) / 2.0 >= s.a - 1.0 && (c.x0 + c.x1) / 2.0 <= s.b + 1.0) {
                        c.underline = true;
                        hit = true;
                    }
                    if hit {
                        used[k] = true;
                    }
                }
            }
        }
        let mut k = 0;
        free_h.retain(|_| {
            k += 1;
            !used[k - 1]
        });
        let right = lines.iter().map(|l| l.x1()).fold(f32::MIN, f32::max);
        let parts = math::split(lines, &free_h);
        let mut blocks = paragraphs(parts, &free_h, right);
        blocks.extend(tables.into_iter().map(Block::Table));
        let (ppw, pph) = (page.width().value, page.height().value);
        for (x, top, png, w, h) in images_at(&doc, &page) {
            if scanned && w * h > 0.6 * ppw * pph {
                continue;
            }
            blocks.push(Block::Image { x0: x, top, png, w, h });
        }
        blocks.sort_by(|a, b| b.top().total_cmp(&a.top()));
        // separadores: rayas largas sueltas que no son de fracción
        let all_math: Vec<(f32, f32, f32)> = blocks.iter().filter_map(|b| if let Block::Math { x0, top, bottom, .. } = b { Some((*x0, *top, *bottom)) } else { None }).collect();
        for s in &free_h {
            if s.b - s.a < 100.0 || all_math.iter().any(|(_, t, b)| s.at < *t && s.at > *b) {
                continue;
            }
            if let Some(b) = blocks.iter_mut().filter(|b| b.bottom() >= s.at - 2.0).min_by(|a, b| a.bottom().total_cmp(&b.bottom())) {
                let space = (b.bottom() - s.at).max(0.0);
                match b {
                    Block::Para { rule, .. } | Block::Math { rule, .. } => *rule = Some(space),
                    _ => {}
                }
            }
        }
        pages.push(PageOut { blocks, bars: free_h });
    }

    // ----- márgenes: donde empieza y acaba el contenido
    let mut ml = f32::MAX;
    let mut right = f32::MIN;
    let mut mt = f32::MAX;
    let mut low = f32::MAX;
    for p in &pages {
        for b in &p.blocks {
            ml = ml.min(b.x0());
            if let Block::Para { lines, .. } = b {
                right = right.max(lines.iter().map(|l| l.x1()).fold(f32::MIN, f32::max));
            }
            low = low.min(b.bottom());
        }
        if let Some(b) = p.blocks.first() {
            mt = mt.min(ph - b.top());
        }
    }
    if ml == f32::MAX {
        ml = 72.0;
        right = pw - 72.0;
        mt = 72.0;
        low = 72.0;
    }
    let ml = ml.clamp(10.0, 144.0);
    let mr = (pw - right - 1.5).clamp(10.0, 144.0);
    let mt = mt.clamp(10.0, 144.0);
    let mb = (low - 12.0).clamp(10.0, 36.0);
    let content_r = pw - mr;
    let center = (ml + content_r) / 2.0;

    // ----- escritura
    let mut body = String::new();
    let mut media: Vec<(String, Vec<u8>)> = Vec::new();
    let mut rels = String::new();
    for (pi, p) in pages.iter().enumerate() {
        let mut prev_bottom = ph - mt;
        if p.blocks.is_empty() && pi > 0 {
            body.push_str("<w:p><w:pPr><w:pageBreakBefore/></w:pPr></w:p>");
        }
        for (bi, b) in p.blocks.iter().enumerate() {
            let brk = pi > 0 && bi == 0;
            let before = (prev_bottom - b.top()).max(0.0);
            prev_bottom = b.bottom();
            let ppr_head = |rule: Option<f32>| {
                let mut s = String::new();
                if brk {
                    s.push_str("<w:pageBreakBefore/>");
                }
                s.push_str("<w:widowControl w:val=\"0\"/>");
                if let Some(sp) = rule {
                    s.push_str(&format!("<w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"{}\" w:color=\"000000\"/></w:pBdr>", sp.round().clamp(0.0, 31.0) as i32));
                }
                s
            };
            match b {
                Block::Para { lines, tabs, rule } => {
                    let h = line_h(lines);
                    let pieces: Vec<Vec<Piece>> = lines.iter().map(|l| math::pieces(l, &p.bars)).collect();
                    let tall = pieces.iter().flatten().any(|x| matches!(x, Piece::Math(m, _) if math::has_frac(m)));
                    let first = &lines[0];
                    let rest_x = if lines.len() >= 2 { lines[1].x0() } else { first.x0() };
                    // alineación
                    let centered = lines.iter().all(|l| ((l.x0() + l.x1()) / 2.0 - center).abs() < 4.0) && first.x0() > ml + 20.0 && !*tabs;
                    let justified = lines.len() >= 2 && lines[..lines.len() - 1].iter().all(|l| l.x1() > content_r - 4.0);
                    let right_al = !centered && lines.len() == 1 && (first.x1() - content_r).abs() < 4.0 && first.x0() > center && !*tabs;
                    let jc = if centered {
                        "center"
                    } else if right_al {
                        "right"
                    } else if justified {
                        "both"
                    } else {
                        "left"
                    };
                    let ind = if centered || right_al {
                        String::new()
                    } else {
                        let left = rest_x - ml;
                        let fl = first.x0() - rest_x;
                        let fl_attr = if fl.abs() < 1.0 {
                            String::new()
                        } else if fl > 0.0 {
                            format!(" w:firstLine=\"{}\"", tw(fl))
                        } else {
                            format!(" w:hanging=\"{}\"", tw(-fl))
                        };
                        format!("<w:ind w:left=\"{}\"{fl_attr}/>", tw(left))
                    };
                    // tabuladores en las x donde empieza el texto después de un hueco grande
                    let mut stops: Vec<i32> = pieces.iter().flatten().filter_map(|p| if let Piece::Tab(x) = p { Some(tw(x - ml)) } else { None }).collect();
                    stops.sort();
                    stops.dedup_by(|a, b| (*a - *b).abs() < 20);
                    let tabs_xml = if stops.is_empty() || centered || right_al {
                        String::new()
                    } else {
                        format!("<w:tabs>{}</w:tabs>", stops.iter().map(|p| format!("<w:tab w:val=\"left\" w:pos=\"{p}\"/>")).collect::<String>())
                    };
                    let spacing = if lines.len() >= 2 {
                        format!("<w:spacing w:before=\"{}\" w:after=\"0\" w:line=\"{}\" w:lineRule=\"{}\"/>", tw(before), tw(h), if tall { "atLeast" } else { "exact" })
                    } else {
                        format!("<w:spacing w:before=\"{}\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/>", tw(before))
                    };
                    body.push_str(&format!("<w:p><w:pPr>{}{tabs_xml}{spacing}{ind}<w:jc w:val=\"{jc}\"/></w:pPr>", ppr_head(*rule)));
                    for (li, ps) in pieces.iter().enumerate() {
                        if li > 0 {
                            // une la línea con la anterior: sin el guion de corte, o con un espacio
                            let prev = lines[li - 1].text();
                            let next = lines[li].text();
                            let hyphen = prev.trim_end().ends_with('-') && next.starts_with(|c: char| c.is_lowercase());
                            if !hyphen {
                                body.push_str(&docx_run(&Run { text: " ".into(), ..first_run(ps).unwrap_or_else(|| plain(first.size)) }));
                            }
                        }
                        let last_line = li + 1 == pieces.len();
                        for (k, piece) in ps.iter().enumerate() {
                            match piece {
                                Piece::Text(r) => {
                                    let mut r = r.clone();
                                    // guion de corte al final de una línea que sigue
                                    if !last_line && k + 1 == ps.len() && r.text.ends_with('-') && lines[li + 1].text().starts_with(|c: char| c.is_lowercase()) {
                                        r.text.pop();
                                    }
                                    body.push_str(&docx_run(&r));
                                }
                                Piece::Math(m, s) => body.push_str(&format!("<m:oMath>{}</m:oMath>", math::omml(m, *s))),
                                Piece::Tab(_) => body.push_str("<w:r><w:tab/></w:r>"),
                            }
                        }
                    }
                    body.push_str("</w:p>");
                }
                Block::Math { m, size, x0, x1, rule, .. } => {
                    // una ecuación más ancha que el texto puede pasar del margen, como en el PDF
                    let right = (content_r - x1 - 8.0).min(0.0);
                    body.push_str(&format!(
                        "<w:p><w:pPr>{}<w:spacing w:before=\"{}\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:left=\"{}\" w:right=\"{}\"/><w:jc w:val=\"left\"/></w:pPr><m:oMathPara><m:oMathParaPr><m:jc m:val=\"left\"/></m:oMathParaPr><m:oMath>{}</m:oMath></m:oMathPara></w:p>",
                        ppr_head(*rule),
                        tw(before),
                        tw(x0 - ml),
                        tw(right),
                        math::omml(m, *size)
                    ));
                }
                Block::Image { x0, png, w, h, .. } => {
                    let n = media.len() + 1;
                    let rid = format!("rIdImg{n}");
                    let (cx, cy) = ((w * EMU) as i64, (h * EMU) as i64);
                    rels.push_str(&format!("<Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image{n}.png\"/>"));
                    media.push((format!("word/media/image{n}.png"), png.clone()));
                    body.push_str(&format!(
                        "<w:p><w:pPr>{}<w:spacing w:before=\"{}\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:left=\"{}\"/></w:pPr><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Imagen {n}\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"image{n}.png\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>",
                        ppr_head(None),
                        tw(before),
                        tw(x0 - ml)
                    ));
                }
                Block::Table(t) => {
                    // espacio antes de la tabla: un párrafo vacío de ese alto
                    if before > 1.0 || brk {
                        body.push_str(&format!(
                            "<w:p><w:pPr>{}<w:spacing w:before=\"0\" w:after=\"0\" w:line=\"{}\" w:lineRule=\"exact\"/><w:rPr><w:sz w:val=\"2\"/></w:rPr></w:pPr></w:p>",
                            ppr_head(None),
                            tw(before.max(1.0))
                        ));
                    }
                    body.push_str(&table_xml(t, ml));
                }
            }
        }
    }

    let (tw_w, tw_h) = (tw(pw), tw(ph));
    let orient = if pw > ph { " w:orient=\"landscape\"" } else { "" };
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"><w:body>{body}<w:sectPr><w:pgSz w:w=\"{tw_w}\" w:h=\"{tw_h}\"{orient}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"0\" w:footer=\"0\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>",
        tw(mt),
        tw(mr),
        tw(mb),
        tw(ml)
    );
    let styles = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:cs=\"Calibri\"/><w:sz w:val=\"22\"/><w:lang w:val=\"es-ES\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style><w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"57\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"57\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style></w:styles>";
    // Cambria Math para las ecuaciones
    let settings = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"><m:mathPr><m:mathFont m:val=\"Cambria Math\"/><m:dispDef/><m:lMargin m:val=\"0\"/><m:rMargin m:val=\"0\"/><m:defJc m:val=\"left\"/><m:wrapIndent m:val=\"1440\"/><m:intLim m:val=\"subSup\"/><m:naryLim m:val=\"undOvr\"/></m:mathPr><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>";
    let parts = vec![
        ("[Content_Types].xml".to_string(), b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/></Types>".to_vec()),
        ("_rels/.rels".to_string(), b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>".to_vec()),
        (
            "word/_rels/document.xml.rels".to_string(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/><Relationship Id=\"rIdSettings\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>{rels}</Relationships>").into_bytes(),
        ),
        ("word/document.xml".to_string(), document.into_bytes()),
        ("word/styles.xml".to_string(), styles.as_bytes().to_vec()),
        ("word/settings.xml".to_string(), settings.as_bytes().to_vec()),
    ];
    write_zip(out, parts.into_iter().chain(media).collect())
}

fn plain(size: f32) -> Run {
    Run { text: String::new(), size, bold: false, italic: false, font: String::new(), color: [0, 0, 0], script: 0, underline: false }
}

fn first_run(ps: &[Piece]) -> Option<Run> {
    ps.iter().find_map(|p| if let Piece::Text(r) = p { Some(Run { underline: false, script: 0, ..r.clone() }) } else { None })
}

/// Una tabla con su cuadrícula, celdas combinadas, bordes y colores.
fn table_xml(t: &Table, ml: f32) -> String {
    let nr = t.ys.len() - 1;
    let nc = t.xs.len() - 1;
    let widths: Vec<i32> = t.xs.windows(2).map(|w| tw(w[1] - w[0]).max(20)).collect();
    let mut owner = vec![vec![usize::MAX; nc]; nr];
    for (k, c) in t.cells.iter().enumerate() {
        for row in owner.iter_mut().take(c.r1 + 1).skip(c.r0) {
            for o in row.iter_mut().take(c.c1 + 1).skip(c.c0) {
                *o = k;
            }
        }
    }
    let total: i32 = widths.iter().sum();
    let table_size = {
        let mut v: Vec<f32> = t.cells.iter().filter_map(|c| c.runs.first().map(|r| r.size)).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v.get(v.len() / 2).copied().unwrap_or(11.0)
    };
    let mut s = format!(
        "<w:tbl><w:tblPr><w:tblW w:w=\"{total}\" w:type=\"dxa\"/><w:tblInd w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"57\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"57\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>",
        tw(t.xs[0] - ml)
    );
    for w in &widths {
        s.push_str(&format!("<w:gridCol w:w=\"{w}\"/>"));
    }
    s.push_str("</w:tblGrid>");
    for r in 0..nr {
        s.push_str(&format!("<w:tr><w:trPr><w:trHeight w:val=\"{}\" w:hRule=\"atLeast\"/></w:trPr>", tw(t.ys[r] - t.ys[r + 1])));
        let mut c = 0;
        while c < nc {
            let k = owner[r][c];
            if k == usize::MAX {
                s.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/></w:tcPr><w:p/></w:tc>", widths[c]));
                c += 1;
                continue;
            }
            let cell = &t.cells[k];
            let span = cell.c1 - cell.c0 + 1;
            let w: i32 = widths[cell.c0..=cell.c1].iter().sum();
            let mut pr = format!("<w:tcW w:w=\"{w}\" w:type=\"dxa\"/>");
            if span > 1 {
                pr.push_str(&format!("<w:gridSpan w:val=\"{span}\"/>"));
            }
            if cell.r1 > cell.r0 {
                pr.push_str(if r == cell.r0 { "<w:vMerge w:val=\"restart\"/>" } else { "<w:vMerge/>" });
            }
            pr.push_str("<w:tcBorders>");
            for (on, side) in [(cell.borders[2], "top"), (cell.borders[0], "left"), (cell.borders[3], "bottom"), (cell.borders[1], "right")] {
                if on {
                    pr.push_str(&format!("<w:{side} w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"000000\"/>"));
                } else {
                    pr.push_str(&format!("<w:{side} w:val=\"nil\"/>"));
                }
            }
            pr.push_str("</w:tcBorders>");
            if let Some(f) = cell.fill {
                pr.push_str(&format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(f)));
            }
            // en Word la fila suele quedar algo más alta que el texto: lo de abajo va centrado
            pr.push_str(&format!("<w:vAlign w:val=\"{}\"/>", ["center", "top", "center"][cell.v as usize]));
            let jc = ["left", "left", "center", "right"][cell.h as usize];
            let mut content = String::new();
            if r == cell.r0 {
                for run in &cell.runs {
                    for (i, part) in run.text.split('\n').enumerate() {
                        if i > 0 {
                            content.push_str("<w:r><w:br/></w:r>");
                        }
                        if !part.is_empty() {
                            content.push_str(&docx_run(&Run { text: part.to_string(), ..run.clone() }));
                        }
                    }
                }
            }
            // celdas vacías: la letra de la tabla (si no, Word las haría más altas)
            let size = cell.runs.first().map(|r| r.size).unwrap_or(table_size);
            s.push_str(&format!(
                "<w:tc><w:tcPr>{pr}</w:tcPr><w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/><w:jc w:val=\"{jc}\"/><w:rPr><w:sz w:val=\"{}\"/></w:rPr></w:pPr>{content}</w:p></w:tc>",
                (size * 2.0).round() as i32
            ));
            c += span;
        }
        s.push_str("</w:tr>");
    }
    s.push_str("</w:tbl>");
    s
}
