//! Guiones de prueba: `--script <archivo>` mete en la aplicación los mismos sucesos que el
//! ratón y el teclado, con la ventana oculta, y saca capturas por el camino. Así se prueba la
//! interacción de verdad (arrastres, dobles clics, escritura) sin tocar el ratón del usuario.
//!
//! Una orden por línea. Los puntos se dan en pantalla (`400,300`) o en una página
//! (`p0:120,300`, en puntos y con el origen arriba a la izquierda):
//!
//! ```text
//! click PUNTO [mods]      dbl PUNTO        rclick PUNTO
//! drag PUNTO PUNTO [mods] path PUNTO PUNTO PUNTO…      move PUNTO
//! hold PUNTO PUNTO…       (como path, sin soltar)          release
//! key NOMBRE [mods]       text TEXTO       wait MS
//! tool FORMA              cmd ORDEN [ARG]  ribbon N
//! shot ARCHIVO.png        dump             save ARCHIVO.pdf
//! press RÓTULO            (pulsa ese botón, pestaña o entrada de menú de la interfaz)
//! ```

use crate::app::{App, Cmd, RibbonTab};
use crate::draw::{DrawCmd, DrawTool};
use crate::forms::FieldKind;
use crate::shapes::Kind;
use crate::toolsui::ToolCmd;
use egui::{Event, Modifiers, PointerButton, Pos2};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
enum At {
    Screen(f32, f32),
    Page(usize, f32, f32),
    Label(String),
}

#[derive(Clone, Debug)]
enum Step {
    Move(At),
    Button(PointerButton, bool),
    Mods(Modifiers),
    Key(egui::Key, bool),
    Text(String),
    Clip(u8, String),
    Wait(u64),
    Wheel(f32),
    Cmd(Vec<String>),
    Shot(PathBuf),
    Dump,
    Save(PathBuf),
    /// Fotogramas en blanco para que la interfaz se asiente.
    Idle(u32),
}

pub struct Script {
    steps: VecDeque<Step>,
    until: Option<Instant>,
    pos: Pos2,
    mods: Modifiers,
    log: PathBuf,
    pub shot: Option<PathBuf>,
}

fn at(s: &str) -> At {
    let (page, rest) = match s.strip_prefix('p').and_then(|r| r.split_once(':')) {
        Some((k, r)) => (k.parse().ok(), r),
        None => (None, s),
    };
    let mut n = rest.split(',').map(|v| v.parse::<f32>().unwrap_or(0.0));
    let (x, y) = (n.next().unwrap_or(0.0), n.next().unwrap_or(0.0));
    match page {
        Some(k) => At::Page(k, x, y),
        None => At::Screen(x, y),
    }
}

fn mods(words: &[&str]) -> Modifiers {
    let mut m = Modifiers::NONE;
    for w in words {
        match *w {
            "shift" => m |= Modifiers::SHIFT,
            "ctrl" => m |= Modifiers::CTRL | Modifiers::COMMAND,
            "alt" => m |= Modifiers::ALT,
            _ => {}
        }
    }
    m
}

impl Script {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut q = VecDeque::from([Step::Idle(12), Step::Cmd(vec!["cmd".into(), "fit".into()]), Step::Idle(6)]);
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let w: Vec<&str> = line.split_whitespace().collect();
            let pts: Vec<At> = w[1..].iter().filter(|s| s.contains(',')).map(|s| at(s)).collect();
            let m = mods(&w[1..]);
            use PointerButton::{Primary, Secondary};
            match w[0] {
                "move" => q.push_back(Step::Move(pts[0].clone())),
                "click" | "dbl" | "rclick" => {
                    let b = if w[0] == "rclick" { Secondary } else { Primary };
                    q.extend([Step::Move(pts[0].clone()), Step::Idle(1), Step::Mods(m)]);
                    for _ in 0..if w[0] == "dbl" { 2 } else { 1 } {
                        q.extend([Step::Button(b, true), Step::Button(b, false)]);
                    }
                    q.extend([Step::Mods(Modifiers::NONE), Step::Idle(2)]);
                    if w[0] == "click" {
                        // para que dos clics seguidos del guion no cuenten como uno doble
                        q.push_back(Step::Wait(320));
                    }
                }
                "drag" | "path" | "hold" => {
                    q.extend([Step::Move(pts[0].clone()), Step::Idle(1), Step::Mods(m), Step::Button(Primary, true)]);
                    for k in 1..pts.len() {
                        for i in 1..=8 {
                            let t = i as f32 / 8.0;
                            let mix = |a: f32, b: f32| a + (b - a) * t;
                            q.push_back(Step::Move(match (&pts[k - 1], &pts[k]) {
                                (At::Page(p, x, y), At::Page(_, u, v)) => At::Page(*p, mix(*x, *u), mix(*y, *v)),
                                (At::Screen(x, y), At::Screen(u, v)) => At::Screen(mix(*x, *u), mix(*y, *v)),
                                _ => pts[k].clone(),
                            }));
                        }
                    }
                    if w[0] != "hold" {
                        q.extend([Step::Idle(1), Step::Button(Primary, false), Step::Mods(Modifiers::NONE), Step::Idle(3)]);
                    }
                }
                "key" => {
                    let k = egui::Key::from_name(w.get(1).copied().unwrap_or("")).ok_or_else(|| format!("tecla: {line}"))?;
                    if m.command && matches!(k, egui::Key::C | egui::Key::X | egui::Key::V) {
                        // el sistema los entrega como sucesos propios, no como teclas
                        q.push_back(Step::Clip(match k { egui::Key::C => 0, egui::Key::X => 1, _ => 2 }, w.get(3).map(|s| s.to_string()).unwrap_or("SlimePDF".into())));
                    } else {
                        q.extend([Step::Mods(m), Step::Key(k, true), Step::Key(k, false), Step::Mods(Modifiers::NONE)]);
                    }
                    q.push_back(Step::Idle(2));
                }
                "text" => {
                    for (i, part) in line[4..].trim_start().split("\\n").enumerate() {
                        if i > 0 {
                            q.extend([Step::Key(egui::Key::Enter, true), Step::Key(egui::Key::Enter, false)]);
                        }
                        q.push_back(Step::Text(part.to_string()));
                    }
                    q.push_back(Step::Idle(2));
                }
                "press" => q.extend([Step::Move(At::Label(line[5..].trim().to_string())), Step::Idle(2), Step::Button(Primary, true), Step::Button(Primary, false), Step::Wait(330)]),
                "release" => q.extend([Step::Button(Primary, false), Step::Idle(3)]),
                "wheel" => q.extend([Step::Wheel(w[1].parse().unwrap_or(0.0)), Step::Wait(500)]),
                "wait" => q.push_back(Step::Wait(w[1].parse().unwrap_or(100))),
                "tool" | "cmd" | "ribbon" => q.extend([Step::Cmd(w.iter().map(|s| s.to_string()).collect()), Step::Idle(3)]),
                "shot" => q.extend([Step::Idle(4), Step::Shot(PathBuf::from(line[4..].trim())), Step::Idle(1)]),
                "dump" => q.push_back(Step::Dump),
                "save" => q.push_back(Step::Save(PathBuf::from(line[4..].trim()))),
                _ => return Err(format!("orden desconocida: {line}")),
            }
        }
        Ok(Script { steps: q, until: None, pos: Pos2::new(5.0, 400.0), mods: Modifiers::NONE, log: path.with_extension("log"), shot: None })
    }
}

fn command(app: &mut App, w: &[String]) -> Option<()> {
    let arg = |i: usize| w.get(i).map(|s| s.as_str()).unwrap_or("");
    let n = |i: usize| arg(i).parse::<usize>().unwrap_or(0);
    if w[0] == "ribbon" {
        use RibbonTab::*;
        app.ribbon = *[Home, Edit, Comment, Convert, View, Organize, Tools, Form, Protect].get(n(1))?;
        return Some(());
    }
    let c = if w[0] == "tool" {
        let t = match arg(1) {
            "Eraser" => DrawTool::Eraser,
            "Link" => DrawTool::Link,
            "Redact" => DrawTool::Redact,
            "FText" => DrawTool::Field(FieldKind::Text),
            "FCheck" => DrawTool::Field(FieldKind::Check),
            "FRadio" => DrawTool::Field(FieldKind::Radio),
            "FCombo" => DrawTool::Field(FieldKind::Combo),
            "FList" => DrawTool::Field(FieldKind::List),
            "FDate" => DrawTool::Field(FieldKind::Date),
            "FSign" => DrawTool::Field(FieldKind::Sign),
            s => DrawTool::Shape(Kind::from_tag(s.as_bytes())?),
        };
        Cmd::Draw(DrawCmd::Tool(t))
    } else {
        use crate::pagedecor::DecorKind as K;
        match arg(1) {
            // la página entera a la vista: un punto fuera de la ventana caería en su borde
            "fit" => Cmd::SetFit(crate::app::Fit::Page),
            "single" => Cmd::SetPageMode(crate::app::PageMode::Single),
            "double" => Cmd::SetPageMode(crate::app::PageMode::Double),
            "flow" => Cmd::SetPageMode(crate::app::PageMode::Flow),
            "undo" => Cmd::Undo,
            "redo" => Cmd::Redo,
            "editall" => Cmd::ToggleEditAll,
            "props" => Cmd::ToggleProps,
            "rotate" => Cmd::RotatePages(1),
            "blank" => Cmd::InsertBlank,
            "goto" => Cmd::GoToPage(n(2)),
            "side" => Cmd::ToggleSide(*[crate::app::Side::Bookmarks, crate::app::Side::Comments, crate::app::Side::Fields].get(n(2))?),
            "stamp" => Cmd::Draw(DrawCmd::StampText(n(2))),
            // imagen del disco: el diálogo de archivos no se puede manejar desde un guion
            "image" | "imgstamp" => {
                let img = crate::engine::open_image(std::path::Path::new(&w[2..].join(" "))).ok()?;
                let ctx = app.test_ctx.clone()?;
                app.arm(&ctx, crate::shapes::Spec::Image(img), arg(1) == "image");
                return Some(());
            }
            // dividir sin el diálogo de carpeta: páginas por archivo y destino
            "splitto" => {
                let d = app.cur()?;
                let g: Vec<Vec<usize>> = (0..d.doc.page_count()).collect::<Vec<_>>().chunks(n(2).max(1)).map(|c| c.to_vec()).collect();
                crate::toolsui::split_to(&d.doc, &g, std::path::Path::new(&w[3..].join(" "))).ok()?;
                return Some(());
            }
            "area" => {
                let v: Vec<f32> = arg(2).split(',').filter_map(|x| x.parse().ok()).collect();
                app.cur_mut()?.sel_area = Some((0, [*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?]));
                return Some(());
            }
            "opacity" => {
                app.shape_style.opacity = arg(2).parse().ok()?;
                return Some(());
            }
            "width" => {
                app.shape_style.width = arg(2).parse().ok()?;
                return Some(());
            }
            "fill" => {
                app.shape_style.fill = Some([255, 226, 0]);
                return Some(());
            }
            "nofill" => {
                app.shape_style.fill = None;
                return Some(());
            }
            "theme" => Cmd::ToggleTheme,
            "prefs" => Cmd::Prefs,
            "watermark" => Cmd::Tool(ToolCmd::Decor(K::Watermark)),
            "background" => Cmd::Tool(ToolCmd::Decor(K::Background)),
            "header" => Cmd::Tool(ToolCmd::Decor(K::Header)),
            "bates" => Cmd::Tool(ToolCmd::Numbers(true)),
            "numbers" => Cmd::Tool(ToolCmd::Numbers(false)),
            "split" => Cmd::Tool(ToolCmd::Split),
            "size" => Cmd::Tool(ToolCmd::PageSize),
            "labels" => Cmd::Tool(ToolCmd::Labels),
            "compress" => Cmd::Tool(ToolCmd::Compress),
            "straighten" => Cmd::Tool(ToolCmd::Straighten),
            "flatten" => Cmd::Tool(ToolCmd::Flatten),
            "clean" => Cmd::Tool(ToolCmd::Clean),
            "protect" => Cmd::Tool(ToolCmd::Protect),
            "unlock" => Cmd::Tool(ToolCmd::Unlock),
            "redact" => Cmd::Tool(ToolCmd::Redact),
            "sign" => Cmd::Tool(ToolCmd::Sign),
            "bookmark" => Cmd::Tool(ToolCmd::AddBookmark),
            "cropimage" => Cmd::Tool(ToolCmd::CropImage),
            "ocrarea" => Cmd::Tool(ToolCmd::OcrArea),
            "linktext" => Cmd::Tool(ToolCmd::LinkText),
            "imagepdf" => Cmd::Tool(ToolCmd::ImagePdf),
            "formclear" => Cmd::Tool(ToolCmd::FormClear),
            _ => return None,
        }
    };
    app.cmds.push(c);
    Some(())
}

impl App {
    /// Sustituye la entrada del fotograma por la del guion. Devuelve si hay guion.
    pub fn script_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) -> bool {
        let Some(mut s) = self.script.take() else { return false };
        self.test_ctx = Some(ctx.clone());
        raw.events.clear();
        raw.focused = true;
        ctx.request_repaint();
        let seen = crate::widgets::SEEN.replace(Some(Vec::new())).unwrap_or_default();
        if let Some(t) = s.until {
            if Instant::now() < t {
                self.script = Some(s);
                return true;
            }
            s.until = None;
        }
        let place = |app: &App, a: &At| -> Pos2 {
            match *a {
                // el último dibujado es el que está encima (menús y diálogos)
                At::Label(ref l) => seen.iter().rev().find(|x| x.0 == *l).map(|x| x.1.center()).unwrap_or(Pos2::new(-1.0, -1.0)),
                At::Screen(x, y) => Pos2::new(x, y),
                At::Page(k, x, y) => {
                    let Some(d) = app.cur() else { return Pos2::ZERO };
                    let r = d.page_rects.iter().find(|p| p.0 == k).map(|p| p.1).unwrap_or(egui::Rect::NOTHING);
                    let sc = d.doc.pages.get(k).map(|i| r.width() / i.w).unwrap_or(1.0);
                    r.min + egui::vec2(x, y) * sc
                }
            }
        };
        let log = |s: &Script, t: String| {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&s.log) {
                let _ = writeln!(f, "{t}");
            }
        };
        match s.steps.pop_front() {
            Some(Step::Move(a)) => {
                s.pos = place(self, &a);
                if let (At::Label(l), true) = (&a, s.pos.x < 0.0) {
                    log(&s, format!("NO ESTÁ EL BOTÓN «{l}»"));
                }
                raw.events.push(Event::PointerMoved(s.pos));
            }
            Some(Step::Button(button, pressed)) => raw.events.push(Event::PointerButton { pos: s.pos, button, pressed, modifiers: s.mods }),
            Some(Step::Mods(m)) => {
                s.mods = m;
                raw.events.push(Event::ModifiersChanged(m));
            }
            Some(Step::Key(key, pressed)) => raw.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: s.mods }),
            Some(Step::Text(t)) => raw.events.push(Event::Text(t)),
            Some(Step::Clip(k, t)) => raw.events.push(match k { 0 => Event::Copy, 1 => Event::Cut, _ => Event::Paste(t) }),
            Some(Step::Wheel(y)) => raw.events.push(Event::MouseWheel { source: egui::MouseWheelSource::Wheel, unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, y), phase: egui::TouchPhase::Move, modifiers: s.mods }),
            Some(Step::Wait(ms)) => s.until = Some(Instant::now() + Duration::from_millis(ms)),
            Some(Step::Cmd(w)) => {
                if command(self, &w).is_none() {
                    log(&s, format!("ORDEN DESCONOCIDA {w:?}"));
                }
            }
            Some(Step::Shot(p)) => s.shot = Some(p),
            Some(Step::Dump) => {
                let t = self.toast.as_ref().map(|t| format!("aviso{}: {}\n", if t.error { " DE ERROR" } else { "" }, t.text)).unwrap_or_default();
                let dialog = self.dialog.is_some();
                let d = self.cur_mut().map(|d| {
                    let mut o = format!("página {} de {} · sucio {} · deshacer {} · forma {:?} · herramienta {:?} · campo {:?} · diálogo {}\n", d.current + 1, d.doc.page_count(), d.doc.dirty, d.doc.undo_depth(), d.sel_shape, d.draw_tool, d.sel_field, dialog);
                    for (k, v) in d.shapes().iter().enumerate() {
                        for x in v {
                            let f = x.shape.frame();
                            o += &format!("  p{k} #{} {:?} marco {:.0?} giro {:.0}° trazos {:?} {:?}\n", x.index, x.shape.kind, f.b, f.rot.to_degrees(), x.shape.strokes.iter().map(|s| s.len()).collect::<Vec<_>>(), x.shape.text);
                        }
                    }
                    for (k, v) in d.fields().iter().enumerate() {
                        for f in v {
                            o += &format!("  p{k} campo #{} {:?} «{}» = {:?} {:.0?}\n", f.index, f.kind, f.name, f.value, f.rect);
                        }
                    }
                    for (k, v) in d.links().iter().enumerate() {
                        for l in v {
                            o += &format!("  p{k} enlace #{} {:?}\n", l.index, l.target);
                        }
                    }
                    for b in d.bookmarks().iter() {
                        o += &format!("  marcador {}{} → {:?}\n", "  ".repeat(b.level), b.title, b.page);
                    }
                    o
                });
                log(&s, format!("--- {t}{}", d.unwrap_or_default()));
            }
            Some(Step::Save(p)) => {
                let r = self.cur_mut().map(|d| d.doc.save_to(&p));
                log(&s, format!("guardar {}: {r:?}", p.display()));
            }
            Some(Step::Idle(n)) if n > 1 => s.steps.push_front(Step::Idle(n - 1)),
            Some(Step::Idle(_)) => {}
            None => {
                self.exit = true;
            }
        }
        self.script = Some(s);
        true
    }
}
