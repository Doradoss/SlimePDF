//! Notas y comentarios: anotaciones de texto («notas adhesivas») y los comentarios de las
//! marcas, con sus respuestas.
//!
//! Se leen y escriben con lopdf (a través de `Editor`) porque PDFium no deja crear respuestas
//! (`/IRT`) ni dar a la nota un dibujo propio. Cada nota se identifica por su posición en la
//! lista `/Annots` de la página, que es también el índice que usa PDFium.

use crate::engine::Res;
use crate::pdfedit::Editor;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

/// Tamaño del icono de una nota, en puntos.
pub const ICON: (f32, f32) = (22.0, 20.0);

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub author: String,
    pub date: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Nota adhesiva (`/Text`).
    Note,
    /// Comentario de un resaltado, subrayado, tachado u ondulado.
    Mark,
    /// Comentario de una forma, un dibujo o un sello.
    Shape,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// Posición en `/Annots` (el índice de PDFium).
    pub index: usize,
    pub kind: Kind,
    /// [izq, abajo, der, arriba] en coordenadas PDF.
    pub rect: [f32; 4],
    pub author: String,
    /// Fecha ya preparada para mostrarla («2026/11/19 03:20»).
    pub date: String,
    pub text: String,
    pub color: [u8; 3],
    pub replies: Vec<Reply>,
}

/// Nombre elegido en Preferencias → Comentarios (vacío: el usuario de Windows).
static AUTHOR: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_author(name: &str) {
    if let Ok(mut a) = AUTHOR.write() {
        *a = name.trim().to_string();
    }
}

/// El usuario de Windows (lo que se pone si no se eligió otro nombre).
pub fn system_author() -> String {
    std::env::var("USERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "SlimePDF".into())
}

/// Quien escribe: el nombre elegido en Preferencias o, si no hay, el usuario de Windows.
/// Se guarda en cada comentario, marca y forma del PDF.
pub fn author() -> String {
    AUTHOR.read().ok().map(|a| a.clone()).filter(|a| !a.is_empty()).unwrap_or_else(system_author)
}

pub fn pdf_date() -> String {
    chrono::Local::now().format("D:%Y%m%d%H%M%S").to_string()
}

/// «D:20261119032000…» → «2026/11/19 03:20».
pub fn show_date(d: &str) -> String {
    let s = d.trim_start_matches("D:");
    let n: String = s.chars().take(12).collect();
    if n.len() < 12 || !n.chars().all(|c| c.is_ascii_digit()) {
        return String::new();
    }
    format!("{}/{}/{} {}:{}", &n[0..4], &n[4..6], &n[6..8], &n[8..10], &n[10..12])
}

/// Texto de una cadena PDF (UTF-16 con marca de orden, o PDFDocEncoding ≈ Latin-1).
pub fn text_of(o: &Object) -> String {
    let Object::String(b, _) = o else { return String::new() };
    if b.len() >= 2 && b[0] == 0xFE && b[1] == 0xFF {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    if b.len() >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF {
        return String::from_utf8_lossy(&b[3..]).to_string();
    }
    b.iter().map(|&c| c as char).collect()
}

/// Cadena PDF para un texto: tal cual si es ASCII; si no, UTF-16 con marca de orden.
pub fn string(s: &str) -> Object {
    if s.is_ascii() {
        return Object::String(s.as_bytes().to_vec(), StringFormat::Literal);
    }
    let mut b = vec![0xFE, 0xFF];
    for u in s.encode_utf16() {
        b.extend_from_slice(&u.to_be_bytes());
    }
    Object::String(b, StringFormat::Hexadecimal)
}

pub fn num(o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r),
        _ => None,
    }
}

pub fn resolve<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(o),
        _ => o,
    }
}

/// Elementos de `/Annots` de una página (tal cual: referencias o diccionarios).
pub fn annots(doc: &Document, pid: ObjectId) -> Vec<Object> {
    let Ok(page) = doc.get_dictionary(pid) else { return Vec::new() };
    match page.get(b"Annots").map(|o| resolve(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

pub fn set_annots(doc: &mut Document, pid: ObjectId, list: Vec<Object>) -> Res<()> {
    let page = doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?;
    page.set("Annots", Object::Array(list));
    Ok(())
}

pub fn dict<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    match resolve(doc, o) {
        Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

pub fn name<'a>(d: &'a Dictionary, key: &[u8]) -> &'a [u8] {
    d.get(key).ok().and_then(|o| o.as_name().ok()).unwrap_or(b"")
}

/// Notas y comentarios de una página, sin las respuestas sueltas (van dentro de su nota).
pub fn list(ed: &Editor, page: usize) -> Vec<Note> {
    let doc = ed.lo_ref();
    let Ok(pid) = ed.page_ref(page) else { return Vec::new() };
    let items = annots(doc, pid);
    let mut out: Vec<(Option<ObjectId>, Note)> = Vec::new();
    let mut replies: Vec<(ObjectId, Reply)> = Vec::new();
    for (index, o) in items.iter().enumerate() {
        let Some(d) = dict(doc, o) else { continue };
        let kind = match name(d, b"Subtype") {
            b"Text" => Kind::Note,
            b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly" => Kind::Mark,
            b"Square" | b"Circle" | b"Line" | b"PolyLine" | b"Polygon" | b"Ink" | b"Stamp" => Kind::Shape,
            _ => continue,
        };
        let get = |k: &[u8]| d.get(k).map(text_of).unwrap_or_default();
        if let Ok(Object::Reference(parent)) = d.get(b"IRT") {
            replies.push((*parent, Reply { author: get(b"T"), date: show_date(&get(b"M")), text: get(b"Contents") }));
            continue;
        }
        let rect = match d.get(b"Rect").map(|o| resolve(doc, o)) {
            Ok(Object::Array(a)) if a.len() == 4 => {
                let v: Vec<f32> = a.iter().filter_map(num).collect();
                if v.len() == 4 {
                    [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])]
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        let color = match d.get(b"C").map(|o| resolve(doc, o)) {
            Ok(Object::Array(a)) if a.len() == 3 => {
                let v: Vec<u8> = a.iter().filter_map(num).map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
                [v[0], v[1], v[2]]
            }
            _ => [255, 221, 51],
        };
        let date = { let m = get(b"M"); if m.is_empty() { get(b"CreationDate") } else { m } };
        let id = if let Object::Reference(id) = o { Some(*id) } else { None };
        out.push((id, Note { index, kind, rect, author: get(b"T"), date: show_date(&date), text: get(b"Contents"), color, replies: Vec::new() }));
    }
    for (parent, r) in replies {
        if let Some((_, n)) = out.iter_mut().find(|(id, _)| *id == Some(parent)) {
            n.replies.push(r);
        }
    }
    out.into_iter().map(|(_, n)| n).collect()
}

/// Notas de todas las páginas.
pub fn list_all(ed: &Editor) -> Vec<Vec<Note>> {
    (0..ed.page_count()).map(|p| list(ed, p)).collect()
}

/// Dibujo del icono de la nota: un bocadillo del color de la nota con tres renglones.
fn icon_stream(color: [u8; 3]) -> Stream {
    let c = |v: u8| v as f32 / 255.0;
    let (r, g, b) = (c(color[0]), c(color[1]), c(color[2]));
    // los renglones, del color de la nota pero mucho más oscuro
    let (dr, dg, db) = (r * 0.35, g * 0.35, b * 0.35);
    let content = format!(
        "q {r:.3} {g:.3} {b:.3} rg 0.2 0.2 0.2 RG 1 w 1 5 20 14 re B 4 5 m 4 0.8 l 9 5 l h B {dr:.3} {dg:.3} {db:.3} RG 1.4 w 5 15 m 17 15 l S 5 11.8 m 17 11.8 l S 5 8.6 m 13 8.6 l S Q"
    );
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XObject".to_vec()));
    d.set("Subtype", Object::Name(b"Form".to_vec()));
    d.set("BBox", Object::Array(vec![0.into(), 0.into(), Object::Real(ICON.0), Object::Real(ICON.1)]));
    Stream::new(d, content.into_bytes())
}

fn color_array(c: [u8; 3]) -> Object {
    Object::Array(c.iter().map(|v| Object::Real(*v as f32 / 255.0)).collect())
}

/// Añade una nota con su esquina superior izquierda en `at` (coordenadas PDF). Devuelve su
/// índice en `/Annots`.
pub fn add(ed: &mut Editor, page: usize, at: (f32, f32), color: [u8; 3], text: &str) -> Res<usize> {
    let pid = ed.page_ref(page)?;
    let doc = ed.lo();
    let ap = doc.add_object(icon_stream(color));
    let mut appearance = Dictionary::new();
    appearance.set("N", Object::Reference(ap));
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Annot".to_vec()));
    d.set("Subtype", Object::Name(b"Text".to_vec()));
    d.set("Rect", Object::Array(vec![Object::Real(at.0), Object::Real(at.1 - ICON.1), Object::Real(at.0 + ICON.0), Object::Real(at.1)]));
    d.set("Contents", string(text));
    d.set("T", string(&author()));
    d.set("M", string(&pdf_date()));
    d.set("CreationDate", string(&pdf_date()));
    d.set("C", color_array(color));
    d.set("Name", Object::Name(b"Comment".to_vec()));
    d.set("F", 4);
    d.set("P", Object::Reference(pid));
    d.set("AP", Object::Dictionary(appearance));
    let id = doc.add_object(Object::Dictionary(d));
    let mut list = annots(doc, pid);
    list.push(Object::Reference(id));
    let index = list.len() - 1;
    set_annots(doc, pid, list)?;
    Ok(index)
}

/// Referencia (y diccionario) de la anotación `index` de la página. Si estaba escrita dentro
/// de la lista, pasa a ser un objeto propio para poder enlazarle respuestas.
pub fn annot_id(ed: &mut Editor, page: usize, index: usize) -> Res<(ObjectId, ObjectId)> {
    let pid = ed.page_ref(page)?;
    let doc = ed.lo();
    let mut list = annots(doc, pid);
    let o = list.get(index).cloned().ok_or("annot")?;
    match o {
        Object::Reference(id) => Ok((pid, id)),
        Object::Dictionary(d) => {
            let id = doc.add_object(Object::Dictionary(d));
            list[index] = Object::Reference(id);
            set_annots(doc, pid, list)?;
            Ok((pid, id))
        }
        _ => Err("annot".into()),
    }
}

/// Cambia el texto de una nota o del comentario de una marca.
pub fn set_text(ed: &mut Editor, page: usize, index: usize, text: &str) -> Res<()> {
    let (_, id) = annot_id(ed, page, index)?;
    let d = ed.lo().get_dictionary_mut(id).map_err(|e| e.to_string())?;
    d.set("Contents", string(text));
    d.set("M", string(&pdf_date()));
    if !d.has(b"T") {
        d.set("T", string(&author()));
    }
    Ok(())
}

/// Añade una respuesta a una nota o marca. La respuesta es una nota oculta enlazada (`/IRT`),
/// como indica el estándar PDF.
pub fn add_reply(ed: &mut Editor, page: usize, index: usize, text: &str) -> Res<()> {
    let (pid, parent) = annot_id(ed, page, index)?;
    let doc = ed.lo();
    let rect = doc.get_dictionary(parent).ok().and_then(|d| d.get(b"Rect").ok().cloned()).unwrap_or(Object::Array(vec![0.into(), 0.into(), 0.into(), 0.into()]));
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Annot".to_vec()));
    d.set("Subtype", Object::Name(b"Text".to_vec()));
    d.set("Rect", rect);
    d.set("Contents", string(text));
    d.set("T", string(&author()));
    d.set("M", string(&pdf_date()));
    d.set("CreationDate", string(&pdf_date()));
    d.set("IRT", Object::Reference(parent));
    d.set("RT", Object::Name(b"R".to_vec()));
    // 2 = oculta: la respuesta solo se ve dentro de la conversación
    d.set("F", 2);
    d.set("P", Object::Reference(pid));
    let id = doc.add_object(Object::Dictionary(d));
    let mut list = annots(doc, pid);
    list.push(Object::Reference(id));
    set_annots(doc, pid, list)
}

/// Cambia el color de una nota (y su icono).
pub fn set_color(ed: &mut Editor, page: usize, index: usize, color: [u8; 3]) -> Res<()> {
    let (_, id) = annot_id(ed, page, index)?;
    let doc = ed.lo();
    let ap = doc.add_object(icon_stream(color));
    let d = doc.get_dictionary_mut(id).map_err(|e| e.to_string())?;
    d.set("C", color_array(color));
    let mut appearance = Dictionary::new();
    appearance.set("N", Object::Reference(ap));
    d.set("AP", Object::Dictionary(appearance));
    d.set("M", string(&pdf_date()));
    Ok(())
}

/// Lleva el icono de una nota a otro sitio (esquina superior izquierda, coordenadas PDF).
pub fn move_to(ed: &mut Editor, page: usize, index: usize, at: (f32, f32)) -> Res<()> {
    let (_, id) = annot_id(ed, page, index)?;
    let d = ed.lo().get_dictionary_mut(id).map_err(|e| e.to_string())?;
    d.set("Rect", Object::Array(vec![Object::Real(at.0), Object::Real(at.1 - ICON.1), Object::Real(at.0 + ICON.0), Object::Real(at.1)]));
    Ok(())
}

/// Elimina una nota (o una marca) junto con sus respuestas y su ventana emergente.
pub fn delete(ed: &mut Editor, page: usize, index: usize) -> Res<()> {
    let pid = ed.page_ref(page)?;
    let doc = ed.lo();
    let list = annots(doc, pid);
    let target = list.get(index).cloned().ok_or("annot")?;
    let target_id = if let Object::Reference(id) = target { Some(id) } else { None };
    let popup = dict(doc, &target).and_then(|d| d.get(b"Popup").ok()).and_then(|o| if let Object::Reference(id) = o { Some(*id) } else { None });
    let keep: Vec<Object> = list
        .into_iter()
        .enumerate()
        .filter(|(i, o)| {
            if *i == index {
                return false;
            }
            let id = if let Object::Reference(id) = o { Some(*id) } else { None };
            if id.is_some() && id == popup {
                return false;
            }
            // respuestas a la nota que se borra
            let reply_of = dict(doc, o).and_then(|d| d.get(b"IRT").ok()).and_then(|o| if let Object::Reference(id) = o { Some(*id) } else { None });
            !(target_id.is_some() && reply_of == target_id)
        })
        .map(|(_, o)| o)
        .collect();
    set_annots(doc, pid, keep)
}

#[cfg(test)]
mod author_tests {
    use super::{author, set_author, system_author};

    #[test]
    fn autor_elegido_o_de_windows() {
        set_author("Doradoss");
        assert_eq!(author(), "Doradoss");
        // vacío (o solo espacios): vuelve el usuario de Windows
        set_author("   ");
        assert_eq!(author(), system_author());
    }
}
