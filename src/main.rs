#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! SlimePDF: lector y editor de PDF hecho en Rust.

mod app;
mod chrome;
mod convert;
mod convscreen;
mod dialogs;
mod doctools;
mod docx;
mod draw;
mod editing;
mod engine;
mod fonts;
mod forms;
mod home;
mod math;
mod merge;
mod notes;
mod objects;
mod i18n;
mod icons;
mod ocr;
mod scan;
mod pagedecor;
mod panels;
mod pdfedit;
mod print;
mod script;
mod settings;
mod shapes;
mod shell;
mod side;
mod theme;
mod toolsui;
mod update;
mod viewer;
mod widgets;
mod xlsx;

use std::path::PathBuf;

/// Dibuja un SVG como imagen cuadrada de `size` píxeles.
pub fn svg_image(svg: &[u8], size: u32) -> Option<egui::ColorImage> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pix = resvg::tiny_skia::Pixmap::new(size, size)?;
    let s = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(s, s), &mut pix.as_mut());
    let rgba: Vec<u8> = pix
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Some(egui::ColorImage::from_rgba_unmultiplied([size as usize, size as usize], &rgba))
}

/// Prueba interna del motor: crea, combina, copia, gira y guarda sin abrir la ventana.
fn selftest(dir: PathBuf) -> Result<(), String> {
    use engine::Doc;
    let pdfium = engine::init_pdfium()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let img_path = dir.join("img.png");
    let mut img = image::RgbaImage::new(640, 400);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgba([(x / 3) as u8, (y / 2) as u8, 140, if x < 100 { 0 } else { 255 }]);
    }
    img.save(&img_path).map_err(|e| e.to_string())?;

    let bytes = engine::images_to_pdf(pdfium, &[img_path.clone(), img_path.clone()])?;
    let mut a = Doc::from_bytes(pdfium, bytes, None, "a.pdf".into(), None).map_err(engine::err)?;
    println!("imagenes -> pdf: {} paginas, {:.0}x{:.0} pt", a.page_count(), a.pages[0].w, a.pages[0].h);

    let blank = engine::blank_pdf(pdfium)?;
    let b = Doc::from_bytes(pdfium, blank, None, "b.pdf".into(), None).map_err(engine::err)?;
    let clip = b.extract(&[0])?;
    a.modify(|pdfium, pdf| engine::insert_pdf(pdfium, pdf, &clip, 1).map(|_| ()))?;
    println!("pegar: {} paginas (la 2 mide {:.0}x{:.0})", a.page_count(), a.pages[1].w, a.pages[1].h);
    a.modify(|_, pdf| engine::rotate_pages(pdf, &[0], 1))?;
    println!("girar: pagina 1 ahora {:.0}x{:.0}", a.pages[0].w, a.pages[0].h);
    a.modify(|_, pdf| engine::delete_pages(pdf, &[2]))?;
    println!("eliminar: {} paginas", a.page_count());
    a.undo()?;
    println!("deshacer: {} paginas", a.page_count());
    a.redo()?;
    a.modify(|_, pdf| engine::insert_blank(pdf, 0, 300.0, 300.0))?;
    println!("pagina en blanco: {} paginas", a.page_count());
    let out = dir.join("selftest.pdf");
    a.save_to(&out)?;
    let combined = engine::combine(pdfium, &[out.clone(), img_path.clone()])?;
    println!("combinar: {} paginas", engine::count_pages(pdfium, &combined));
    let png = a.render_rgba(1, 600).ok_or("render")?;
    png.save(dir.join("selftest.png")).map_err(|e| e.to_string())?;
    for f in std::env::args().skip_while(|a| a != "--with").skip(1) {
        let bytes = std::fs::read(&f).map_err(|e| e.to_string())?;
        let d = Doc::from_bytes(pdfium, bytes, None, "x.pdf".into(), None).map_err(engine::err)?;
        println!(
            "{f}: {} paginas, {} bloques de texto en la 1, {} resultados de 'the'",
            d.page_count(),
            d.text_blocks(0).len(),
            d.search("the", false).len()
        );
    }
    println!("OK");
    Ok(())
}

/// Prueba interna de la edición de contenido sobre un PDF real: edita líneas, borra una
/// zona, añade texto y resaltado, y deja el resultado en `dir` para revisarlo.
fn edittest(dir: PathBuf, file: PathBuf) -> Result<(), String> {
    use engine::Doc;
    let pdfium = engine::init_pdfium()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let mut d = Doc::from_bytes(pdfium, bytes, None, "x.pdf".into(), None).map_err(engine::err)?;
    // `--page N` (desde 1): la prueba se hace sobre esa página, extraída a un documento aparte
    if let Some(n) = std::env::args().skip_while(|a| a != "--page").nth(1).and_then(|n| n.parse::<usize>().ok()) {
        d = d.single_page(n.saturating_sub(1))?;
        let _ = std::fs::write(dir.join("pagina.pdf"), &d.bytes);
    }
    let shot = |d: &Doc, name: &str| {
        if let Some(img) = d.render_rgba(0, 1700) {
            let _ = img.save(dir.join(name));
        }
    };
    shot(&d, "edit-0-original.png");
    if let Ok(ed) = pdfedit::Editor::open(&d.bytes) {
        let std = |b: &str| engine::std_widths(pdfium, b);
        for f in ed.debug_fonts(0, &std) {
            println!("fuente {f}");
        }
        // `--runs`: cómo está troceada cada línea en tramos (operadores de texto)
        if std::env::args().any(|a| a == "--runs") {
            if let Ok(m) = ed.model(0, &std) {
                for (i, l) in m.lines.iter().enumerate() {
                    println!("L{i} base {:.1} [{:.1}..{:.1}] bloque {} «{}»", l.base, l.start(), l.end(), l.block, l.text.chars().take(50).collect::<String>());
                    for &ri in &l.runs {
                        println!("      {}", m.debug_run(ri));
                    }
                }
            }
        }
    }
    let lines = d.edit_lines(0)?;
    println!("--- {} lineas editables en la pagina 1", lines.len());
    for (i, (_, t, s)) in lines.iter().enumerate() {
        println!("{i:3} [{s:.1}] {t}");
    }
    // cada prueba: (texto que identifica la línea, buscar, reemplazar)
    let tests: Vec<(String, String, String)> = std::env::args()
        .skip_while(|a| a != "--edit")
        .skip(1)
        .collect::<Vec<_>>()
        .chunks(3)
        .filter(|c| c.len() == 3)
        .map(|c| (c[0].clone(), c[1].clone(), c[2].clone()))
        .collect();
    for (k, (key, find, repl)) in tests.iter().enumerate() {
        let lines = d.edit_lines(0)?;
        let Some((idx, (_, old, _))) = lines.iter().enumerate().find(|(_, l)| l.1.contains(key.as_str())) else {
            println!("!! no hay linea con «{key}»");
            continue;
        };
        let new = if find.is_empty() { format!("{old}{repl}") } else { old.replacen(find.as_str(), repl, 1) };
        let old = old.clone();
        match d.edit(|ed, std| ed.edit_line(0, idx, &old, &new, None, std)) {
            Ok(rep) => println!("ok  «{old}»\n -> «{new}»  {rep:?}"),
            Err(e) => println!("ERR ({e}) «{old}» -> «{new}»"),
        }
        shot(&d, &format!("edit-{}.png", k + 1));
    }
    if std::env::args().any(|a| a == "--blocks") {
        let find = |d: &Doc, key: &str| -> Result<(usize, engine::LineGeom, engine::EditGeom), String> {
            let g = d.edit_geom(0)?;
            let i = g.lines.iter().position(|l| l.text.contains(key)).ok_or(format!("sin linea «{key}»"))?;
            Ok((i, g.lines[i].clone(), g))
        };
        let g = d.edit_geom(0)?;
        println!("--- {} parrafos", g.blocks.len());
        for (i, b) in g.blocks.iter().enumerate() {
            let first = &g.lines[b.lines[0]].text;
            println!("{i:2} ({} lineas) {}", b.lines.len(), first.chars().take(60).collect::<String>());
        }
        // partir una línea por la mitad
        let (i, l, _) = find(&d, "rate per busy server")?;
        let pos = l.text.find("and the steady").unwrap_or(10);
        println!("partir: {:?}", d.edit(|ed, std| ed.split_line(0, i, pos, std)));
        shot(&d, "blk-1-split.png");
        // volver a unirla
        let (i, _, _) = find(&d, "and the steady-state expected number")?;
        println!("unir: {:?}", d.edit(|ed, std| ed.join_line(0, i, std)));
        shot(&d, "blk-2-join.png");
        // Intro al final del párrafo y escribir en la línea nueva
        let (i, l, g) = find(&d, "when it is busy serving")?;
        let below: Vec<usize> = g.blocks[l.block].lines.iter().skip_while(|x| **x != i).skip(1).copied().collect();
        println!("lineas por debajo en el parrafo: {}", below.len());
        println!("linea nueva: {:?}", d.edit(|ed, std| ed.new_line_text(0, i, l.block_start, l.base - l.leading, "Nueva linea escrita debajo, con ñ y Z.", None, std)));
        // partir una línea con subíndices y símbolos
        let (i, l, _) = find(&d, "system for Q")?;
        let pos = l.text.find("Determine").unwrap_or(5);
        println!("partir con formulas: {:?}", d.edit(|ed, std| ed.split_line(0, i, pos, std)));
        shot(&d, "blk-3-final.png");
        // borrado exacto de una zona que corta letras por la mitad
        let info = d.pages[0];
        let r = info.rect_to_pdf([150.0, 268.0, 330.0, 275.0]);
        println!("borrador: {:?}", d.edit(|ed, std| ed.erase(0, [r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64], std)));
        shot(&d, "blk-4-erase.png");
    }
    if std::env::args().any(|a| a == "--extras") {
        let info = d.pages[0];
        // borrar una zona (en pantalla: x 60..330, y 235..262 aprox. «Problem 2. Show that»)
        let r = info.rect_to_pdf([60.0, 232.0, 330.0, 262.0]);
        match d.edit(|ed, std| ed.erase(0, [r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64], std)) {
            Ok(n) => println!("borrador: {n} elementos"),
            Err(e) => println!("ERR borrador: {e}"),
        }
        let (x, y) = info.to_pdf(72.0, 700.0);
        match d.edit(|ed, std| ed.add_text(0, x as f64, y as f64, "Texto añadido con SlimePDF: ¿qué tal? 123", 12.0, &pdfedit::TextStyle::default(), std, info.rot)) {
            Ok(()) => println!("texto añadido"),
            Err(e) => println!("ERR añadir: {e}"),
        }
        let r = info.rect_to_pdf([100.0, 110.0, 400.0, 126.0]);
        d.modify(|_, pdf| engine::add_markup(pdf, 0, engine::Markup::Highlight, &[r], pdfium_render::prelude::PdfColor::new(255, 226, 0, 255)))?;
        let r = info.rect_to_pdf([100.0, 132.0, 400.0, 148.0]);
        d.modify(|_, pdf| engine::add_markup(pdf, 0, engine::Markup::Underline, &[r], pdfium_render::prelude::PdfColor::new(220, 40, 40, 255)))?;
        println!("marcas añadidas; caracteres en la pagina: {}", d.chars(0).len());
        shot(&d, "edit-extras.png");
    }
    d.save_to(&dir.join("edit-result.pdf"))?;
    println!("OK");
    Ok(())
}

/// Prueba del OCR sin ventana: convierte la primera página del PDF en una imagen (como si
/// fuera un escaneo), la reconoce y guarda el resultado en los tres modos.
fn ocrtest(dir: PathBuf, file: PathBuf) -> Result<(), String> {
    use engine::Doc;
    let pdfium = engine::init_pdfium()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    println!("idiomas: {:?}", ocr::languages());
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    fonts::start_scan();
    // una foto se pasa a PDF tal cual; de un PDF se saca antes la imagen de su primera página
    let scan = if engine::is_image(&file) {
        engine::images_to_pdf(pdfium, &[file.clone()])?
    } else {
        let src = Doc::from_bytes(pdfium, bytes, None, "src.pdf".into(), None).map_err(engine::err)?;
        let png = dir.join("scan.png");
        src.render_rgba(0, 1654).ok_or("render")?.save(&png).map_err(|e| e.to_string())?;
        engine::images_to_pdf(pdfium, &[png])?
    };
    std::fs::write(dir.join("scan.pdf"), &scan).map_err(|e| e.to_string())?;
    let langs: Vec<String> = ocr::languages().into_iter().map(|l| l.0).filter(|t| t.starts_with("es") || t.starts_with("en")).collect();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let t = std::time::Instant::now();
    for mode in 0..3u8 {
        let mut done = ocr::job(pdfium, scan.clone(), None, &[0], &langs, 300, mode, true, &cancel, None)?;
        println!("reconocido en {:.2} s: {} líneas; enderezado {:?}", t.elapsed().as_secs_f32(), done.pages[0].lines.len(), done.turned);
        let scan = done.bytes.take().unwrap_or(scan.clone());
        let mut d = Doc::from_bytes(pdfium, scan.clone(), None, "scan.pdf".into(), None).map_err(engine::err)?;
        println!("texto antes: {} caracteres", d.page_text(0).trim().chars().count());
        let n = ocr::apply(&mut d, &mut done.pages, mode)?;
        let text = d.page_text(0);
        println!("modo {mode}: {n} palabras, {} caracteres. Empieza: {:?}", text.trim().chars().count(), text.trim().chars().take(160).collect::<String>());
        d.save_to(&dir.join(format!("ocr-modo{mode}.pdf")))?;
        d.render_rgba(0, 1400).ok_or("render")?.save(dir.join(format!("ocr-modo{mode}.png"))).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Prueba de cambio de tamaño: reduce y agranda cada párrafo (entero y a medias) y comprueba
/// que sigue siendo un solo cuadro y que no pierde texto.
fn sizetest(file: PathBuf) -> Result<(), String> {
    use editing::EditSession;
    let pdfium = engine::init_pdfium()?;
    let doc = engine::Doc::from_bytes(pdfium, std::fs::read(&file).map_err(|e| e.to_string())?, None, "x.pdf".into(), None).map_err(engine::err)?;
    let (mut bad, mut total) = (0, 0);
    let letters = |g: &engine::EditGeom| g.lines.iter().map(|l| l.text.chars().filter(|c| !c.is_whitespace()).count()).sum::<usize>();
    for page in 0..doc.page_count().min(6) {
        let g0 = doc.single_page(page)?.edit_geom(0)?;
        for (bi, b) in g0.blocks.iter().enumerate() {
            let size = g0.lines[b.lines[0]].size;
            for (name, half, seq) in [("entero", 0, vec![0.6, 0.35, 0.15, 1.0]), ("líneas", 1, vec![0.5, 0.2]), ("palabras", 2, vec![0.4]), ("crecer", 0, vec![1.6])] {
                if half == 1 && b.lines.len() < 2 {
                    continue;
                }
                let mini = doc.single_page(page)?;
                let geom = std::rc::Rc::new(mini.edit_geom(0)?);
                let mut s = EditSession { page, mini, geom, line: b.lines[0], pos: 0, anchor: None, virt: None, moved_at: 0.0, closed: false, boxed: false };
                let n = b.lines.len();
                match half {
                    0 => {
                        s.anchor = Some((b.lines[0], 0));
                        s.line = b.lines[n - 1];
                    }
                    1 => {
                        s.anchor = Some((b.lines[0], 0));
                        s.line = b.lines[(n - 1) / 2];
                    }
                    _ => {
                        s.anchor = Some((b.lines[0], g0.lines[b.lines[0]].len() / 2));
                        s.line = b.lines[n / 2];
                    }
                }
                s.pos = g0.lines[s.line].len();
                for f in seq {
                    let st = pdfedit::TextStyle { size: Some(size * f), ..Default::default() };
                    total += 1;
                    let r = s.restyle(&st, false);
                    let (nb, nl) = (s.geom.blocks.len(), letters(&s.geom));
                    if r.is_err() || nb != g0.blocks.len() || nl != letters(&g0) {
                        bad += 1;
                        println!("p{} b{bi} {name} x{f}: {r:?} cuadros {} -> {nb}, letras {} -> {nl} «{}»", page + 1, g0.blocks.len(), letters(&g0), g0.lines[b.lines[0]].text.chars().take(30).collect::<String>());
                        break;
                    }
                }
            }
        }
    }
    println!("{bad} fallos de {total}");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(pos) = args.iter().position(|a| a == "--sizetest") {
        if let Err(e) = sizetest(args.get(pos + 1).map(PathBuf::from).unwrap_or_default()) {
            println!("ERROR: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--edittest") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("edittest"));
        let file = args.get(pos + 2).map(PathBuf::from).unwrap_or_default();
        if let Err(e) = edittest(dir, file) {
            println!("ERROR: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--ocrtest") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("ocrtest"));
        let file = args.get(pos + 2).map(PathBuf::from).unwrap_or_default();
        if let Err(e) = ocrtest(dir, file) {
            println!("ERROR: {e}");
            std::process::exit(1);
        }
        return;
    }
    // `--convert <pdf> <salida>`: convierte según la extensión de la salida (docx, xlsx, pptx,
    // html, md); `--topdf <archivo|url> <salida.pdf>`: lo contrario
    if let Some(pos) = args.iter().position(|a| a == "--convert" || a == "--topdf") {
        let (src, out) = (args.get(pos + 1).cloned().unwrap_or_default(), PathBuf::from(args.get(pos + 2).cloned().unwrap_or_default()));
        let t0 = std::time::Instant::now();
        let res = if args[pos] == "--convert" {
            let ext = out.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let target = match ext.as_str() {
                "docx" => convert::Target::Word,
                "xlsx" => convert::Target::Excel,
                "pptx" => convert::Target::PowerPoint,
                "html" => convert::Target::Html,
                _ => convert::Target::Markdown,
            };
            engine::init_pdfium().and_then(|p| std::fs::read(&src).map_err(|e| e.to_string()).and_then(|b| convert::from_pdf(p, &b, None, target, xlsx::Options { one_sheet: std::env::var("SLIME_XLSX_SHEETS").is_err(), ocr: std::env::var("SLIME_OCR").is_ok() }, &out)))
        } else {
            let ext = std::path::Path::new(&src).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let bytes = match ext.as_str() {
                "docx" | "doc" | "rtf" | "odt" | "txt" => convert::office_to_pdf(convert::Source::Word, std::path::Path::new(&src)),
                "xlsx" | "xls" | "csv" | "ods" => convert::office_to_pdf(convert::Source::Excel, std::path::Path::new(&src)),
                "pptx" | "ppt" | "odp" => convert::office_to_pdf(convert::Source::PowerPoint, std::path::Path::new(&src)),
                _ => convert::web_to_pdf(&src),
            };
            bytes.and_then(|b| std::fs::write(&out, b).map_err(|e| e.to_string()))
        };
        println!("{:?} en {:.1} s", res, t0.elapsed().as_secs_f32());
        return;
    }
    if args.iter().any(|a| a == "--checkupdate") {
        println!("instalada {}: {:?}", update::VERSION, update::check());
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--printjob") {
        // proceso auxiliar de impresión (ver `print::spawn_job`): la última línea es el resultado
        match args.get(pos + 1).ok_or_else(|| "args".to_string()).and_then(|p| print::run_job_file(std::path::Path::new(p))) {
            Ok(n) => println!("ok {n}"),
            Err(e) => println!("err {e}"),
        }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--selftest") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("selftest"));
        if let Err(e) = selftest(dir) {
            eprintln!("ERROR: {e}");
            std::process::exit(1);
        }
        return;
    }

    let mut settings = settings::Settings::load();
    let mut test = app::TestOpts { script: None, screenshot: None, actions: Vec::new() };
    let mut files = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--screenshot" => {
                test.screenshot = it.next().map(PathBuf::from);
                settings.volatile = true;
            }
            "--theme" => {
                settings.theme = match it.next().as_deref() {
                    Some("light") => settings::ThemeMode::Light,
                    _ => settings::ThemeMode::Dark,
                }
            }
            "--lang" => {
                settings.lang = match it.next().as_deref() {
                    Some("en") => i18n::Lang::En,
                    _ => i18n::Lang::Es,
                }
            }
            // guion de sucesos de ratón y teclado, con la ventana oculta
            "--script" => {
                settings.volatile = true;
                test.script = it.next().map(PathBuf::from);
            }
            "--do" => test.actions.extend(it.next()),
            // No guarda ajustes ni recientes (para pruebas y mediciones).
            "--volatile" => settings.volatile = true,
            _ if a.starts_with("--") => {}
            _ => files.push(PathBuf::from(a)),
        }
    }

    fonts::start_scan();
    if let Err(e) = shell::run(files, settings, test) {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}
