//! Edición de texto en el sitio («Editar todo»).
//!
//! Al hacer clic en un párrafo se abre una *sesión*: se saca una copia de esa página como
//! documento aparte y cada pulsación se aplica a la copia, que es lo que se dibuja. Así se ve
//! el resultado real (con las fuentes del PDF) y editar es igual de rápido en documentos
//! grandes. Al terminar, el contenido de la copia se traspasa a la página original de una vez
//! (un único paso de deshacer).

use crate::app::DocView;
use crate::engine::{Doc, EditGeom, Res};
use crate::pdfedit::TextStyle;
use std::rc::Rc;

/// Línea vacía recién creada con Intro (aún sin texto en el PDF).
#[derive(Clone, Debug)]
pub struct Virt {
    /// Línea bajo la que está.
    pub after: usize,
    pub along: f64,
    pub base: f64,
    /// Líneas que se bajaron para hacerle sitio: (línea base, comienzo) de cada una.
    pub below: Vec<(f64, f64)>,
}

pub struct EditSession {
    pub page: usize,
    /// Copia de la página que se está editando (siempre es su página 0).
    pub mini: Doc,
    pub geom: Rc<EditGeom>,
    pub line: usize,
    pub pos: usize,
    /// Otro extremo de la selección (línea, posición); el cursor es el extremo móvil.
    pub anchor: Option<(usize, usize)>,
    pub virt: Option<Virt>,
    /// Momento del último movimiento del cursor (para el parpadeo).
    pub moved_at: f64,
    /// El párrafo se quedó sin texto: la sesión debe cerrarse.
    pub closed: bool,
    /// El cuadro del párrafo está seleccionado entero (clic en su borde): sin cursor, y
    /// Suprimir lo borra.
    pub boxed: bool,
}

pub enum EditKey {
    Text(String),
    Backspace,
    Delete,
    /// Movimientos del cursor; `true` = con Mayús (extiende la selección).
    Left(bool),
    Right(bool),
    Up(bool),
    Down(bool),
    Home(bool),
    End(bool),
    Enter,
    Undo,
    SelectAll,
    /// Borra la selección (cortar).
    Cut,
}

impl EditSession {
    fn refresh(&mut self) -> Res<()> {
        self.geom = Rc::new(self.mini.edit_geom(0)?);
        Ok(())
    }

    pub fn changed(&self) -> bool {
        self.mini.can_undo()
    }

    /// Líneas del párrafo del cursor, de arriba abajo.
    pub fn block_lines(&self) -> Vec<usize> {
        self.geom.lines.get(self.line).and_then(|l| self.geom.blocks.get(l.block)).map(|b| b.lines.clone()).unwrap_or_default()
    }

    /// Línea anterior o siguiente dentro del mismo párrafo.
    fn neighbour(&self, delta: i32) -> Option<usize> {
        let lines = self.block_lines();
        let at = lines.iter().position(|x| *x == self.line)? as i32 + delta;
        if at < 0 {
            return None;
        }
        lines.get(at as usize).copied()
    }

    /// (línea base, comienzo) de las líneas del párrafo que hay bajo `line`.
    fn below(&self, line: usize) -> Vec<usize> {
        let Some(l) = self.geom.lines.get(line) else { return Vec::new() };
        let Some(b) = self.geom.blocks.get(l.block) else { return Vec::new() };
        b.lines.iter().skip_while(|x| **x != line).skip(1).copied().collect()
    }

    fn key_of(&self, line: usize) -> (f64, f64) {
        self.geom.lines.get(line).map(|l| (l.base, l.alongs.first().copied().unwrap_or(0.0))).unwrap_or((0.0, 0.0))
    }

    fn clamp(&mut self) {
        if self.geom.lines.is_empty() {
            self.line = 0;
            self.pos = 0;
            self.anchor = None;
            return;
        }
        self.line = self.line.min(self.geom.lines.len() - 1);
        self.pos = self.pos.min(self.geom.lines[self.line].len());
        if let Some((l, p)) = self.anchor {
            match self.geom.lines.get(l) {
                Some(g) if g.block == self.geom.lines[self.line].block => self.anchor = Some((l, p.min(g.len()))),
                _ => self.anchor = None,
            }
        }
    }

    // ------------------------------------------------------------ selección

    /// Extremos de la selección en orden de lectura, o `None` si no hay nada seleccionado.
    pub fn sel_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.anchor?;
        let c = (self.line, self.pos);
        if a == c || self.virt.is_some() {
            return None;
        }
        let lines = self.block_lines();
        let ia = lines.iter().position(|l| *l == a.0)?;
        let ic = lines.iter().position(|l| *l == c.0)?;
        Some(if (ia, a.1) <= (ic, c.1) { (a, c) } else { (c, a) })
    }

    /// Selección por líneas: (línea, desde, hasta).
    pub fn sel_spans(&self) -> Vec<(usize, usize, usize)> {
        let Some((a, b)) = self.sel_range() else { return Vec::new() };
        let lines = self.block_lines();
        let (Some(ia), Some(ib)) = (lines.iter().position(|l| *l == a.0), lines.iter().position(|l| *l == b.0)) else { return Vec::new() };
        let mut out = Vec::new();
        for (i, &l) in lines.iter().enumerate().take(ib + 1).skip(ia) {
            let n = self.geom.lines[l].len();
            let from = if i == ia { a.1 } else { 0 };
            let to = if i == ib { b.1 } else { n };
            if from < to {
                out.push((l, from, to));
            }
        }
        out
    }

    pub fn selected_text(&self) -> String {
        let mut out = String::new();
        for (i, (l, a, b)) in self.sel_spans().into_iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.extend(self.geom.lines[l].text.chars().skip(a).take(b - a));
        }
        out
    }

    /// Selecciona la palabra que hay bajo el cursor.
    pub fn select_word(&mut self) {
        let Some(l) = self.geom.lines.get(self.line) else { return };
        let chars: Vec<char> = l.text.chars().collect();
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
        let mut a = self.pos.min(chars.len());
        let mut b = a;
        while a > 0 && word(chars[a - 1]) {
            a -= 1;
        }
        while b < chars.len() && word(chars[b]) {
            b += 1;
        }
        if a < b {
            self.anchor = Some((self.line, a));
            self.pos = b;
            self.virt = None;
        }
    }

    /// Antes de mover el cursor: fija o suelta el ancla de la selección.
    fn begin_move(&mut self, extend: bool) {
        self.virt = None;
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some((self.line, self.pos));
            }
        } else {
            self.anchor = None;
        }
    }

    /// Quita el texto de las posiciones `a..b` de la línea del cursor.
    fn remove_range(&mut self, a: usize, b: usize) -> Res<()> {
        let Some(l) = self.geom.lines.get(self.line).cloned() else { return Ok(()) };
        let chars: Vec<char> = l.text.chars().collect();
        let (a, b) = (a.min(chars.len()), b.min(chars.len()));
        if a >= b {
            return Ok(());
        }
        if a == 0 && b == chars.len() {
            return self.kill_line();
        }
        let new: String = chars[..a].iter().chain(chars[b..].iter()).collect();
        let line = self.line;
        let key = self.key_of(line);
        self.mini.edit(|ed, std| ed.edit_line(0, line, &l.text, &new, None, std))?;
        self.refresh()?;
        // quitar el principio puede mover el comienzo de la línea: se busca sobre todo por su base
        self.line = self.geom.find_line(key.0, key.1).unwrap_or(line);
        self.pos = a;
        Ok(())
    }

    /// La línea del cursor se queda sin texto.
    fn kill_line(&mut self) -> Res<()> {
        let line = self.line;
        let Some(l) = self.geom.lines.get(line).cloned() else { return Ok(()) };
        let below = self.below(line);
        let below_keys: Vec<(f64, f64)> = below.iter().map(|b| self.key_of(*b)).collect();
        match (self.neighbour(-1), self.neighbour(1)) {
            (Some(prev), _) => {
                // queda como línea vacía, con el cursor esperando en ella
                let pk = self.key_of(prev);
                self.mini.edit(|ed, std| ed.clear_line(0, line, std))?;
                self.refresh()?;
                self.line = self.geom.find_line(pk.0, pk.1).unwrap_or(0);
                self.pos = self.geom.lines.get(self.line).map(|x| x.len()).unwrap_or(0);
                self.virt = Some(Virt { after: self.line, along: l.block_start, base: l.base, below: below_keys });
            }
            (None, Some(next)) => {
                // primera línea del párrafo: las de debajo suben a ocupar su sitio
                let nk = self.key_of(next);
                let unit = (-l.dir.1, l.dir.0);
                let up = l.base - nk.0;
                self.mini.edit(|ed, std| {
                    ed.shift_lines(0, &below, (unit.0 * up, unit.1 * up), std)?;
                    ed.clear_line(0, line, std)
                })?;
                self.refresh()?;
                self.line = self.geom.find_line(l.base, nk.1).unwrap_or(0);
                self.pos = 0;
            }
            (None, None) => {
                self.mini.edit(|ed, std| ed.clear_line(0, line, std))?;
                self.refresh()?;
                self.closed = true;
            }
        }
        Ok(())
    }

    /// Borra el texto seleccionado. Devuelve false si no había selección.
    fn delete_selection(&mut self) -> Res<bool> {
        let Some((a, b)) = self.sel_range() else {
            self.anchor = None;
            return Ok(false);
        };
        self.anchor = None;
        let depth = self.mini.undo_depth();
        let lines = self.block_lines();
        let (Some(ia), Some(ib)) = (lines.iter().position(|l| *l == a.0), lines.iter().position(|l| *l == b.0)) else { return Ok(false) };
        let first = self.key_of(a.0);
        let mut end = b.1;
        // varias líneas: primero se unen en la primera y luego se borra de una vez
        for step in ia..ib {
            self.line = self.geom.find_line(first.0, first.1).unwrap_or(a.0);
            let Some(lower) = self.neighbour(1) else { break };
            let lower_len = self.geom.lines[lower].len();
            let joined = self.mini.edit(|ed, std| ed.join_line(0, lower, std))?;
            if !joined {
                break;
            }
            self.refresh()?;
            self.line = self.geom.find_line(first.0, first.1).unwrap_or(a.0);
            let total = self.geom.lines.get(self.line).map(|l| l.len()).unwrap_or(0);
            if step + 1 == ib {
                end = total.saturating_sub(lower_len) + b.1;
            }
        }
        self.line = self.geom.find_line(first.0, first.1).unwrap_or(a.0);
        let res = self.remove_range(a.1, end);
        self.mini.squash_undo(depth);
        res.map(|_| true)
    }

    // ------------------------------------------------------------ formato

    /// Cambia el formato del texto seleccionado (o de todo el párrafo con `whole`).
    ///
    /// Cada línea se busca otra vez por su posición antes de cambiarla: al cambiar el tamaño,
    /// las líneas de la página pueden cambiar de número. Si cambia el tamaño de líneas
    /// enteras, el párrafo se vuelve a espaciar en proporción (si no, las líneas se montarían
    /// o el párrafo se partiría en varios cuadros).
    pub fn restyle(&mut self, style: &TextStyle, whole: bool) -> Res<()> {
        let mut spans = self.sel_spans();
        if spans.is_empty() && whole {
            spans = self.block_lines().into_iter().map(|l| (l, 0, self.geom.lines[l].len())).collect();
        }
        if spans.is_empty() {
            return Ok(());
        }
        // todo por posición (línea base, comienzo), que no cambia al cambiar el formato
        let block: Vec<usize> = self.block_lines();
        let block_keys: Vec<(f64, f64)> = block.iter().map(|l| self.key_of(*l)).collect();
        let old_sizes: Vec<f64> = block.iter().map(|l| self.geom.lines[*l].size).collect();
        let full: Vec<bool> = block.iter().map(|l| spans.iter().any(|(sl, a, b)| sl == l && *a == 0 && *b >= self.geom.lines[*l].len())).collect();
        let dir = self.geom.lines.get(block[0]).map(|l| l.dir).unwrap_or((1.0, 0.0));
        let keyed: Vec<((f64, f64), usize, usize)> = spans.iter().map(|(l, a, b)| (self.key_of(*l), *a, *b)).collect();
        let cursor = (self.key_of(self.line), self.pos);
        let anchor = self.anchor.map(|(l, p)| (self.key_of(l), p));

        let depth = self.mini.undo_depth();
        let mut res = Ok(());
        // con tamaños distintos ya no se sabría por las distancias que es un solo párrafo
        if style.size.is_some() || style.script != 0 {
            let l0 = self.line;
            self.mini.edit(|ed, std| ed.tag_block(0, l0, std))?;
            self.refresh()?;
        }
        let mut shifts: Vec<f64> = vec![0.0; block_keys.len()];
        let mut reflowed = false;
        let old_right = block.iter().filter_map(|l| self.geom.lines[*l].alongs.last().copied()).fold(f64::MIN, f64::max);
        for ((base, start), a, b) in keyed {
            let Some(l) = self.geom.find_line(base, start) else { continue };
            let n = self.geom.lines[l].len();
            let (a, b) = (a.min(n), b.min(n));
            if a >= b {
                continue;
            }
            if let Err(e) = self.mini.edit(|ed, std| ed.restyle_line(0, l, a, b, style, std).map(|_| ())) {
                res = Err(e);
                break;
            }
            if let Err(e) = self.refresh() {
                res = Err(e);
                break;
            }
        }
        // nuevo espaciado: el interlineado crece (o encoge) con el tamaño de las líneas enteras
        if res.is_ok() {
            if let Some(new) = style.size {
                let sizes: Vec<f64> = old_sizes.iter().zip(&full).map(|(old, f)| if *f { new } else { *old }).collect();
                // cada línea cambiada separa en proporción su distancia a la de encima; las de
                // debajo se mueven lo mismo para no montarse
                let nrm = (-dir.1, dir.0);
                let mut acc = 0.0;
                for k in 1..block_keys.len() {
                    // manda la mayor de las dos líneas: si no, la pequeña se metería en la grande
                    let ratio = sizes[k].max(sizes[k - 1]) / old_sizes[k].max(old_sizes[k - 1]).max(0.1);
                    acc += (block_keys[k].0 - block_keys[k - 1].0) * (ratio - 1.0);
                    shifts[k] = acc;
                }
                let moves: Vec<(usize, (f64, f64))> = block_keys
                    .iter()
                    .enumerate()
                    .skip(1)
                    .filter(|(k, _)| shifts[*k].abs() > 0.01)
                    .filter_map(|(k, &(base, start))| self.geom.find_line(base, start).map(|l| (l, (nrm.0 * shifts[k], nrm.1 * shifts[k]))))
                    .collect();
                if !moves.is_empty() {
                    if let Err(e) = self.mini.edit(|ed, std| ed.move_lines(0, &moves, std)) {
                        res = Err(e);
                        shifts.iter_mut().for_each(|v| *v = 0.0);
                    }
                    let _ = self.refresh();
                }
                // el texto vuelve a repartirse en el ancho que tenía el cuadro
                // (solo con el párrafo entero: con unas líneas sí y otras no, las repartidas se
                // montarían en las que no cambiaron)
                if res.is_ok() && full.iter().all(|f| *f) {
                    let mut done_blocks: Vec<usize> = Vec::new();
                    for (k, &(base, start)) in block_keys.iter().enumerate() {
                        if !full[k] {
                            continue;
                        }
                        let Some(l) = self.geom.find_line(base + shifts[k], start) else { continue };
                        let bi = self.geom.lines[l].block;
                        if done_blocks.contains(&bi) {
                            continue;
                        }
                        done_blocks.push(bi);
                        let right = self.geom.blocks[bi].lines.iter().filter_map(|x| self.geom.lines[*x].alongs.last().copied()).fold(f64::MIN, f64::max);
                        let d = old_right - right;
                        if d.abs() > 0.5 && self.mini.edit(|ed, std| ed.reflow_block_ex(0, l, 0.0, d, false, std)).is_ok() {
                            reflowed = true;
                            let _ = self.refresh();
                        }
                    }
                }
            }
        }
        self.mini.squash_undo(depth);
        self.refresh()?;
        // el cursor y la selección siguen en el mismo texto (las líneas de abajo se movieron)
        let moved = |(base, start): (f64, f64)| -> (f64, f64) {
            match block_keys.iter().position(|k| (k.0 - base).abs() < 0.01 && (k.1 - start).abs() < 0.01) {
                Some(k) => (base + shifts[k], start),
                None => (base, start),
            }
        };
        if reflowed {
            // las líneas se repartieron de nuevo: queda seleccionado lo que era el párrafo
            if let Some(l) = self.geom.find_line(block_keys[0].0, block_keys[0].1) {
                let lines = self.geom.blocks[self.geom.lines[l].block].lines.clone();
                let last = *lines.last().unwrap_or(&l);
                self.anchor = if full.iter().all(|f| *f) { Some((l, 0)) } else { None };
                self.line = last;
                self.pos = self.geom.lines[last].len();
            }
        } else {
            let (ck, cp) = cursor;
            let ck = moved(ck);
            if let Some(l) = self.geom.find_line(ck.0, ck.1) {
                self.line = l;
                self.pos = cp;
            }
            self.anchor = anchor.and_then(|(k, p)| {
                let k = moved(k);
                self.geom.find_line(k.0, k.1).map(|l| (l, p))
            });
        }
        self.clamp();
        res
    }

    /// Alinea las líneas del párrafo: 0 = izquierda, 1 = centro, 2 = derecha.
    pub fn align(&mut self, mode: u8) -> Res<()> {
        let lines = self.block_lines();
        let ext = |l: usize| {
            let g = &self.geom.lines[l];
            (g.alongs.first().copied().unwrap_or(0.0), g.alongs.last().copied().unwrap_or(0.0))
        };
        let lo = lines.iter().map(|l| ext(*l).0).fold(f64::MAX, f64::min);
        let hi = lines.iter().map(|l| ext(*l).1).fold(f64::MIN, f64::max);
        let mut moves = Vec::new();
        for &l in &lines {
            let (s, e) = ext(l);
            let d = match mode {
                0 => lo - s,
                1 => (lo + hi) / 2.0 - (s + e) / 2.0,
                _ => hi - e,
            };
            if d.abs() > 0.01 {
                let dir = self.geom.lines[l].dir;
                moves.push((l, (dir.0 * d, dir.1 * d)));
            }
        }
        if moves.is_empty() {
            return Ok(());
        }
        self.mini.edit(|ed, std| ed.move_lines(0, &moves, std))?;
        self.refresh()?;
        self.clamp();
        Ok(())
    }

    /// Fija el interlineado del párrafo (distancia entre líneas base, en puntos).
    pub fn set_leading(&mut self, new: f64) -> Res<()> {
        let lines = self.block_lines();
        let Some(l) = self.geom.lines.get(self.line) else { return Ok(()) };
        // más separadas ya no se reconocerían como un mismo párrafo
        let new = new.clamp(0.7 * l.size, 1.9 * l.size);
        let d = new - l.leading;
        if lines.len() < 2 || d.abs() < 0.01 {
            return Ok(());
        }
        let nrm = (-l.dir.1, l.dir.0);
        let moves: Vec<(usize, (f64, f64))> = lines.iter().enumerate().skip(1).map(|(k, li)| (*li, (-nrm.0 * d * k as f64, -nrm.1 * d * k as f64))).collect();
        self.mini.edit(|ed, std| ed.move_lines(0, &moves, std))?;
        self.refresh()?;
        self.clamp();
        Ok(())
    }

    /// Mueve un párrafo entero (desplazamiento en coordenadas de página).
    pub fn move_block(&mut self, block: usize, by: (f64, f64)) -> Res<()> {
        let Some(b) = self.geom.blocks.get(block) else { return Ok(()) };
        let moves: Vec<(usize, (f64, f64))> = b.lines.iter().map(|l| (*l, by)).collect();
        self.mini.edit(|ed, std| ed.move_lines(0, &moves, std))?;
        self.refresh()?;
        self.virt = None;
        self.clamp();
        Ok(())
    }

    /// Estira o encoge el cuadro de un párrafo por un lado (`by` es lo que se movió ese borde,
    /// en coordenadas de página) y reajusta sus líneas al ancho nuevo.
    pub fn resize_block(&mut self, block: usize, right_side: bool, by: (f64, f64)) -> Res<()> {
        let Some(b) = self.geom.blocks.get(block) else { return Ok(()) };
        let Some(&l0) = b.lines.first() else { return Ok(()) };
        let d = self.geom.lines[l0].dir;
        let along = by.0 * d.0 + by.1 * d.1;
        let (dl, dr) = if right_side { (0.0, along) } else { (along, 0.0) };
        self.mini.edit(|ed, std| ed.reflow_block(0, l0, dl, dr, std))?;
        self.refresh()?;
        self.virt = None;
        self.anchor = None;
        self.clamp();
        Ok(())
    }

    /// Borra un párrafo entero (todas sus líneas). La sesión queda cerrada.
    pub fn delete_block(&mut self, block: usize) -> Res<()> {
        let Some(b) = self.geom.blocks.get(block) else { return Ok(()) };
        let mut lines = b.lines.clone();
        // de la última a la primera: al quitar una línea, las siguientes cambian de número
        lines.sort_unstable_by(|a, b| b.cmp(a));
        self.mini.edit(|ed, std| {
            for l in &lines {
                ed.clear_line(0, *l, std)?;
            }
            Ok(())
        })?;
        self.refresh()?;
        self.anchor = None;
        self.virt = None;
        self.boxed = false;
        self.closed = true;
        self.clamp();
        Ok(())
    }

    /// Gira un párrafo entero alrededor de un punto (coordenadas de página, radianes).
    pub fn rotate_block(&mut self, block: usize, center: (f64, f64), angle: f64) -> Res<()> {
        let Some(b) = self.geom.blocks.get(block) else { return Ok(()) };
        let lines = b.lines.clone();
        self.mini.edit(|ed, std| ed.rotate_lines(0, &lines, center, angle, std))?;
        self.refresh()?;
        self.virt = None;
        self.anchor = None;
        self.clamp();
        Ok(())
    }

    // ------------------------------------------------------------ teclado

    /// Aplica una tecla. Devuelve el nombre de la fuente sustituta si hubo que usar una.
    fn key(&mut self, key: EditKey, style: Option<&TextStyle>) -> Res<Option<String>> {
        // con texto seleccionado, escribir o borrar lo sustituye
        let replaces = matches!(key, EditKey::Text(_) | EditKey::Backspace | EditKey::Delete | EditKey::Enter | EditKey::Cut);
        if replaces {
            let depth = self.mini.undo_depth();
            if self.delete_selection()? {
                if self.closed || matches!(key, EditKey::Backspace | EditKey::Delete | EditKey::Cut) {
                    return Ok(None);
                }
                let out = self.key_plain(key, style);
                self.mini.squash_undo(depth);
                return out;
            }
        }
        if matches!(key, EditKey::Cut) {
            return Ok(None);
        }
        self.key_plain(key, style)
    }

    fn key_plain(&mut self, key: EditKey, style: Option<&TextStyle>) -> Res<Option<String>> {
        let Some(l) = self.geom.lines.get(self.line).cloned() else { return Ok(None) };
        let n = l.len();
        let start = l.alongs.first().copied().unwrap_or(0.0);
        let unit = (-l.dir.1, l.dir.0);
        let mut sub = None;
        match key {
            EditKey::Text(s) => {
                let count = s.chars().count();
                if let Some(v) = self.virt.clone() {
                    let rep = self.mini.edit(|ed, std| ed.new_line_text(0, v.after, v.along, v.base, &s, style, std))?;
                    sub = rep.substituted;
                    self.refresh()?;
                    self.virt = None;
                    self.line = self.geom.find_line(v.base, v.along).unwrap_or(self.line);
                    self.pos = count;
                } else {
                    let chars: Vec<char> = l.text.chars().collect();
                    let p = self.pos.min(chars.len());
                    let new: String = chars[..p].iter().collect::<String>() + &s + &chars[p..].iter().collect::<String>();
                    let line = self.line;
                    let rep = self.mini.edit(|ed, std| ed.edit_line(0, line, &l.text, &new, style, std))?;
                    sub = rep.substituted;
                    self.refresh()?;
                    self.line = self.geom.find_line(l.base, start).unwrap_or(self.line);
                    self.pos = p + count;
                }
            }
            EditKey::Backspace | EditKey::Delete => {
                let back = matches!(key, EditKey::Backspace);
                if let Some(v) = self.virt.clone() {
                    if back {
                        // quitar la línea vacía: lo de debajo vuelve a subir
                        let below: Vec<usize> = v.below.iter().filter_map(|k| self.geom.find_line(k.0, k.1)).collect();
                        if !below.is_empty() {
                            let by = (unit.0 * l.leading, unit.1 * l.leading);
                            self.mini.edit(|ed, std| ed.shift_lines(0, &below, by, std))?;
                            self.refresh()?;
                        }
                        self.virt = None;
                        self.line = self.geom.find_line(l.base, start).unwrap_or(self.line);
                        self.pos = self.geom.lines.get(self.line).map(|x| x.len()).unwrap_or(0);
                    }
                    return Ok(None);
                }
                let target = if back { self.pos.checked_sub(1) } else { (self.pos < n).then_some(self.pos) };
                match target {
                    Some(p) => self.remove_range(p, p + 1)?,
                    None => {
                        // al principio (o al final con Supr): unir con la línea vecina
                        let (lower, upper) = if back { (Some(self.line), self.neighbour(-1)) } else { (self.neighbour(1), Some(self.line)) };
                        if let (Some(lower), Some(upper)) = (lower, upper) {
                            let up = self.geom.lines[upper].clone();
                            let joined = self.mini.edit(|ed, std| ed.join_line(0, lower, std))?;
                            if joined {
                                self.refresh()?;
                                self.line = self.geom.find_line(up.base, up.alongs.first().copied().unwrap_or(0.0)).unwrap_or(0);
                                self.pos = up.len();
                            }
                        }
                    }
                }
            }
            EditKey::Enter => {
                if self.virt.is_some() {
                    return Ok(None);
                }
                let line = self.line;
                if self.pos >= n {
                    // línea nueva vacía debajo: se abre hueco y el cursor espera ahí
                    let below = self.below(line);
                    let mut keys = Vec::new();
                    if !below.is_empty() {
                        keys = below.iter().map(|b| self.key_of(*b)).map(|k| (k.0 - l.leading, k.1)).collect();
                        let by = (-unit.0 * l.leading, -unit.1 * l.leading);
                        self.mini.edit(|ed, std| ed.shift_lines(0, &below, by, std))?;
                        self.refresh()?;
                        self.line = self.geom.find_line(l.base, start).unwrap_or(self.line);
                    }
                    self.virt = Some(Virt { after: self.line, along: l.block_start, base: l.base - l.leading, below: keys });
                } else {
                    let pos = self.pos;
                    self.mini.edit(|ed, std| ed.split_line(0, line, pos, std))?;
                    self.refresh()?;
                    self.line = self.geom.find_line(l.base - l.leading, l.block_start).unwrap_or(self.line);
                    self.pos = 0;
                }
            }
            EditKey::Left(sh) => {
                self.begin_move(sh);
                if self.pos > 0 {
                    self.pos -= 1;
                } else if let Some(p) = self.neighbour(-1) {
                    self.line = p;
                    self.pos = self.geom.lines[p].len();
                }
            }
            EditKey::Right(sh) => {
                self.begin_move(sh);
                if self.pos < n {
                    self.pos += 1;
                } else if let Some(nx) = self.neighbour(1) {
                    self.line = nx;
                    self.pos = 0;
                }
            }
            EditKey::Up(sh) | EditKey::Down(sh) => {
                self.begin_move(sh);
                let delta = if matches!(key, EditKey::Up(_)) { -1 } else { 1 };
                if let Some(t) = self.neighbour(delta) {
                    let a = l.alongs.get(self.pos).copied().unwrap_or(start);
                    let tl = &self.geom.lines[t];
                    self.pos = (0..tl.alongs.len()).min_by(|x, y| (tl.alongs[*x] - a).abs().total_cmp(&(tl.alongs[*y] - a).abs())).unwrap_or(0);
                    self.line = t;
                }
            }
            EditKey::Home(sh) => {
                self.begin_move(sh);
                self.pos = 0;
            }
            EditKey::End(sh) => {
                self.begin_move(sh);
                self.pos = n;
            }
            EditKey::SelectAll => {
                let lines = self.block_lines();
                if let (Some(&first), Some(&last)) = (lines.first(), lines.last()) {
                    self.virt = None;
                    self.anchor = Some((first, 0));
                    self.line = last;
                    self.pos = self.geom.lines[last].len();
                }
            }
            EditKey::Undo => {
                if self.mini.can_undo() {
                    self.mini.undo()?;
                    self.refresh()?;
                    self.virt = None;
                    self.anchor = None;
                    self.line = self.geom.find_line(l.base, start).unwrap_or(self.line);
                }
            }
            EditKey::Cut => {}
        }
        self.clamp();
        Ok(sub)
    }
}

impl DocView {
    /// Abre una sesión de edición en el párrafo que hay bajo el punto. Devuelve false si
    /// ahí no hay texto editable.
    pub fn start_session(&mut self, page: usize, pt: (f32, f32), now: f64) -> Res<bool> {
        let mini = self.doc.single_page(page)?;
        let geom = Rc::new(mini.edit_geom(0)?);
        let Some((line, pos)) = geom.hit(pt) else { return Ok(false) };
        self.session = Some(EditSession { page, mini, geom, line, pos, anchor: None, virt: None, moved_at: now, closed: false, boxed: false });
        self.forget_page_images(page);
        Ok(true)
    }

    /// Abre una sesión con el cursor al principio de un párrafo concreto (para moverlo).
    pub fn start_session_at_block(&mut self, page: usize, block: usize, now: f64) -> Res<bool> {
        let mini = self.doc.single_page(page)?;
        let geom = Rc::new(mini.edit_geom(0)?);
        let Some(line) = geom.blocks.get(block).and_then(|b| b.lines.first().copied()) else { return Ok(false) };
        self.session = Some(EditSession { page, mini, geom, line, pos: 0, anchor: None, virt: None, moved_at: now, closed: false, boxed: false });
        self.forget_page_images(page);
        Ok(true)
    }

    /// Mueve el cursor de la sesión al punto indicado. Con `extend` se alarga la selección
    /// desde donde estaba. Devuelve false si cae fuera del texto.
    pub fn session_click(&mut self, pt: (f32, f32), extend: bool, now: f64) -> bool {
        let Some(s) = self.session.as_mut() else { return false };
        let hit = if extend {
            s.geom.lines.get(s.line).and_then(|l| s.geom.hit_in_block(l.block, pt))
        } else {
            s.geom.hit(pt)
        };
        match hit {
            Some((line, pos)) => {
                s.boxed = false;
                if extend {
                    if s.anchor.is_none() {
                        s.anchor = Some((s.line, s.pos));
                    }
                } else {
                    s.anchor = None;
                }
                s.line = line;
                s.pos = pos;
                s.virt = None;
                s.moved_at = now;
                true
            }
            None => false,
        }
    }

    pub fn session_key(&mut self, key: EditKey, style: Option<&TextStyle>, now: f64) -> Res<Option<String>> {
        let Some(mut s) = self.session.take() else { return Ok(None) };
        let rev = s.mini.revision;
        let out = s.key(key, style);
        s.moved_at = now;
        let page = s.page;
        let redraw = s.mini.revision != rev;
        self.session = Some(s);
        if redraw {
            self.forget_page_images(page);
        }
        out
    }

    /// Cierra la sesión y pasa los cambios al documento. Devuelve true si cambió algo.
    pub fn end_session(&mut self) -> Res<bool> {
        let Some(s) = self.session.take() else { return Ok(false) };
        self.forget_page_images(s.page);
        if !s.changed() {
            return Ok(false);
        }
        self.doc.adopt_page(s.page, &s.mini)?;
        Ok(true)
    }

    /// Obliga a redibujar una página (su imagen en caché ya no vale).
    pub fn forget_page_images(&mut self, page: usize) {
        self.page_tex.remove(&page);
        self.patches.remove(&page);
        self.thumb_tex.remove(&page);
    }
}
