//! Ecuaciones del PDF.
//!
//! En un PDF una ecuación es solo letras sueltas y rayas: el numerador de una fracción es
//! texto encima de una raya y el denominador, texto debajo; un exponente es una letra más
//! pequeña y más alta. Aquí se reconstruye la estructura (fracciones, superíndices y
//! subíndices) a partir de esas posiciones, para escribirla como ecuación de Word (OMML) o
//! como texto en una línea («λ = L/W», «e^(−μt)», «P₀») para Excel, HTML y Markdown.
//!
//! Qué es ecuación: los caracteres con fuente matemática (Cambria Math y similares) o con
//! letras matemáticas de Unicode (𝑃, 𝜆…). Una línea casi toda matemática es una ecuación
//! aparte; dentro de un párrafo, los trozos matemáticos son ecuaciones en la línea.

use crate::convert::{make_line, push_run, xml, Ch, Line, Run};
use crate::xlsx::Seg;

/// Un elemento de una ecuación.
#[derive(Clone, Debug)]
pub(crate) enum M {
    /// Texto. Tipo: 0 = matemático (Word pone las letras en cursiva), 1 = recto,
    /// 2 = texto normal (palabras, con sus espacios).
    T(String, u8),
    /// Fracción: numerador y denominador.
    F(Vec<M>, Vec<M>),
    Sup(Box<M>, Vec<M>),
    Sub(Box<M>, Vec<M>),
    SubSup(Box<M>, Vec<M>, Vec<M>),
    /// Sumatorio, productorio o integral: signo, límite de abajo, de arriba y lo que suma.
    Nary(char, Vec<M>, Vec<M>, Vec<M>),
    /// Paréntesis grandes (crecen con lo que encierran): apertura, cierre y contenido.
    D(char, char, Vec<M>),
}

fn cx(c: &Ch) -> f32 {
    (c.x0 + c.x1) / 2.0
}

fn cy(c: &Ch) -> f32 {
    c.y + 0.3 * c.size
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// Las rayas de `bars` que son de fracción para estos caracteres (con texto encima y debajo).
fn frac_bars(chars: &[Ch], bars: &[Seg]) -> Vec<Seg> {
    bars.iter()
        .filter(|b| {
            let inx = |c: &Ch| cx(c) >= b.a - 1.0 && cx(c) <= b.b + 1.0;
            chars.iter().any(|c| inx(c) && c.y > b.at && c.y - b.at < 2.5 * c.size) && chars.iter().any(|c| inx(c) && cy(c) < b.at && b.at - c.y < 2.4 * c.size)
        })
        .copied()
        .collect()
}

enum E {
    C(Ch, i8),
    /// Fracción: x, la fracción, sus caracteres y si va de exponente (1) o subíndice (−1).
    Fr(f32, M, Vec<Ch>, i8),
}

impl E {
    fn x(&self) -> f32 {
        match self {
            E::C(c, _) => c.x0,
            E::Fr(x, ..) => *x,
        }
    }
    fn kind(&self) -> i8 {
        match self {
            E::C(_, k) | E::Fr(_, _, _, k) => *k,
        }
    }
    fn chars(&self) -> Vec<Ch> {
        match self {
            E::C(c, _) => vec![c.clone()],
            E::Fr(_, _, cs, _) => cs.clone(),
        }
    }
}

/// Reconstruye la ecuación formada por estos caracteres y rayas.
pub(crate) fn tree(chars: Vec<Ch>, bars: &[Seg]) -> Vec<M> {
    if chars.is_empty() {
        return Vec::new();
    }
    let fb = frac_bars(&chars, bars);
    // fracciones de primer nivel (las que no están dentro del numerador o denominador de otra)
    let top: Vec<Seg> = fb.iter().filter(|b| !fb.iter().any(|o| (o.b - o.a) > (b.b - b.a) + 0.5 && o.a - 1.0 <= b.a && b.b <= o.b + 1.0)).copied().collect();
    let mut pool = chars;
    let mut els: Vec<E> = Vec::new();
    let mut fr_at: Vec<f32> = Vec::new();
    for b in &top {
        let inx = |c: &Ch| cx(c) >= b.a - 1.0 && cx(c) <= b.b + 1.0;
        let (mine, rest): (Vec<Ch>, Vec<Ch>) = pool.into_iter().partition(|c| inx(c) && (c.y > b.at || cy(c) < b.at));
        pool = rest;
        if mine.is_empty() {
            continue;
        }
        let raw = mine.clone();
        let (num, den): (Vec<Ch>, Vec<Ch>) = mine.into_iter().partition(|c| c.y > b.at);
        els.push(E::Fr(b.a, M::F(tree(num, bars), tree(den, bars)), raw, 0));
        fr_at.push(b.at);
    }
    // límites de ∑ ∏ ∫: lo que está justo encima y debajo del signo
    // (después de sacar las fracciones: así la fila principal es la que queda)
    let mut limits: Vec<(Ch, Vec<Ch>, Vec<Ch>)> = Vec::new();
    {
        let ops: Vec<Ch> = pool.iter().filter(|c| "∑∏∫⋃⋂".contains(c.c)).cloned().collect();
        // altura de la fila (el signo puede tener su origen arriba, como en LaTeX)
        let size0 = {
            let mut v: Vec<f32> = pool.iter().filter(|c| !"∑∏∫⋃⋂".contains(c.c)).map(|c| c.size).collect();
            v.sort_by(|a, b| a.total_cmp(b));
            v.get(v.len() * 7 / 10).copied().unwrap_or(10.0)
        };
        let base0 = median(pool.iter().filter(|c| (c.size - size0).abs() < 0.15 * size0).map(|c| c.y).collect());
        for op in ops {
            let (lo_x, hi_x) = (op.x0 - 0.6 * op.size, op.x1 + 0.6 * op.size);
            let (mine, rest): (Vec<Ch>, Vec<Ch>) = pool.into_iter().partition(|c| {
                let x = cx(c);
                !(c.x0 == op.x0 && c.y == op.y) && x >= lo_x && x <= hi_x && c.size < 0.9 * size0.max(op.size) && (c.y > base0 + 0.5 * size0 || c.y < base0 - 0.4 * size0)
            });
            pool = rest;
            let (hi, lo): (Vec<Ch>, Vec<Ch>) = mine.into_iter().partition(|c| c.y > base0);
            limits.push((op, lo, hi));
        }
    }
    // fila principal: tamaño y línea base de la mayoría
    // tamaño de la fila: el de las letras normales (los índices pueden ser mayoría)
    let size = {
        let mut v: Vec<f32> = pool.iter().filter(|c| !"∑∏∫⋃⋂".contains(c.c)).map(|c| c.size).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v.get(v.len() * 7 / 10).copied().unwrap_or(1.0).max(1.0)
    };
    let base = {
        let v: Vec<f32> = pool.iter().filter(|c| (c.size - size).abs() < 0.15 * size).map(|c| c.y).collect();
        if v.is_empty() { median(pool.iter().map(|c| c.y).collect()) } else { median(v) }
    };
    // una fracción pequeña muy por encima de la fila es un exponente (e elevado a −11/120…)
    if !pool.is_empty() {
        let mut fi = 0;
        for e in els.iter_mut() {
            if let E::Fr(_, _, cs, k) = e {
                let small = cs.iter().all(|c| c.size < 0.88 * size);
                let at = fr_at[fi];
                if small && at - base > 0.6 * size {
                    *k = 1;
                } else if small && base - at > 0.3 * size {
                    *k = -1;
                }
                fi += 1;
            }
        }
    }
    for c in pool {
        let small = c.size < 0.88 * size;
        let big = c.size > 1.15 * size || "∑∏∫⋃⋂".contains(c.c);
        let k = if big {
            0
        } else if (small && c.y - base > 0.15 * size) || c.y - base > 0.45 * size {
            1
        } else if (small && base - c.y > 0.08 * size) || base - c.y > 0.4 * size {
            -1
        } else {
            0
        };
        els.push(E::C(c, k));
    }
    els.sort_by(|a, b| a.x().total_cmp(&b.x()));

    // tipo de cada letra: palabras rectas de dos o más letras son texto normal
    let n = els.len();
    let mut kind = vec![0u8; n];
    let mut i = 0;
    while i < n {
        if let E::C(c, 0) = &els[i] {
            if c.c.is_alphabetic() && !c.italic {
                let mut j = i;
                while j + 1 < n {
                    match (&els[j], &els[j + 1]) {
                        (E::C(a, 0), E::C(b, 0)) if b.c.is_alphabetic() && !b.italic && b.x0 - a.x1 < 0.25 * size && !b.space => j += 1,
                        _ => break,
                    }
                }
                let k = if j > i { 2 } else { 1 };
                for item in kind.iter_mut().take(j + 1).skip(i) {
                    *item = k;
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }

    let mut out: Vec<M> = Vec::new();
    let mut prev_x1: Option<f32> = None;
    let mut prev_kind = 0u8;
    let mut i = 0;
    while i < n {
        match &els[i] {
            E::C(c, 0) => {
                let k = kind[i];
                if let Some(px) = prev_x1 {
                    let gap = c.x0 - px;
                    if gap > 1.5 * size {
                        // equaciones separadas en la misma fila
                        let em = (gap / size).round().clamp(1.0, 8.0) as usize;
                        out.push(M::T("\u{2003}".repeat(em), 2));
                    } else if (k == 2 || prev_kind == 2) && (gap > 0.15 * size || c.space) {
                        out.push(M::T(" ".into(), 2));
                    }
                }
                // paréntesis grande: lo que hay hasta el que lo cierra va dentro
                if "([{".contains(c.c) && c.size > 1.12 * size {
                    let close = match c.c {
                        '(' => ')',
                        '[' => ']',
                        _ => '}',
                    };
                    let mut depth = 0;
                    let mut end = None;
                    for (j, e) in els.iter().enumerate().skip(i + 1) {
                        if let E::C(d, _) = e {
                            if d.c == c.c && d.size > 1.12 * size {
                                depth += 1;
                            } else if d.c == close && d.size > 1.12 * size {
                                if depth == 0 {
                                    end = Some(j);
                                    break;
                                }
                                depth -= 1;
                            }
                        }
                    }
                    if let Some(j) = end {
                        let mut inner: Vec<Ch> = els[i + 1..j].iter().flat_map(|e| e.chars()).collect();
                        // los límites de un ∑ de dentro vuelven con él (se buscan otra vez dentro)
                        let (x0, x1) = (c.x1, els[j].x());
                        for (op, lo, hi) in &limits {
                            if op.x0 > x0 && op.x0 < x1 {
                                inner.extend(lo.iter().cloned());
                                inner.extend(hi.iter().cloned());
                            }
                        }
                        out.push(M::D(c.c, close, tree(inner, bars)));
                        prev_x1 = None;
                        prev_kind = 0;
                        i = j + 1;
                        continue;
                    }
                }
                let lim = limits.iter().find(|(op, _, _)| op.x0 == c.x0 && op.y == c.y && op.c == c.c);
                match lim {
                    Some((op, lo, hi)) => {
                        let (mut lo, mut hi) = (lo.clone(), hi.clone());
                        let mut j = i + 1;
                        // límites a la derecha del signo (∑ en línea o dentro de una fracción)
                        if lo.is_empty() && hi.is_empty() {
                            while j < n && els[j].kind() != 0 {
                                if els[j].kind() > 0 {
                                    hi.extend(els[j].chars());
                                } else {
                                    lo.extend(els[j].chars());
                                }
                                j += 1;
                            }
                        }
                        // lo que suma: hasta el siguiente signo de igualdad o comparación
                        let mut body: Vec<Ch> = Vec::new();
                        while j < n {
                            match &els[j] {
                                E::C(d, 0) if "=<>≤≥≈⇒,+−)]∑∏∫".contains(d.c) => break,
                                e => body.extend(e.chars()),
                            }
                            j += 1;
                        }
                        out.push(M::Nary(op.c, tree(lo, bars), tree(hi, bars), tree(body, bars)));
                        prev_x1 = None;
                        prev_kind = 0;
                        i = j;
                        continue;
                    }
                    None => out.push(M::T(c.c.to_string(), k)),
                }
                prev_x1 = Some(c.x1);
                prev_kind = k;
                i += 1;
            }
            E::Fr(_, m, raw, 0) => {
                out.push(m.clone());
                prev_x1 = raw.iter().map(|c| c.x1).reduce(f32::max);
                prev_kind = 0;
                i += 1;
            }
            e => {
                let k = e.kind();
                // todos los índices seguidos: los de arriba y los de abajo pueden ir mezclados
                // por su x (P₀², o los límites de un ∑ en una fracción)
                let mut grp: Vec<Ch> = Vec::new();
                let mut other: Vec<Ch> = Vec::new();
                while i < n && els[i].kind() != 0 {
                    if els[i].kind() == k {
                        grp.extend(els[i].chars());
                    } else {
                        other.extend(els[i].chars());
                    }
                    i += 1;
                }
                prev_x1 = grp.iter().chain(&other).map(|c| c.x1).fold(None, |a: Option<f32>, x| Some(a.map_or(x, |a| a.max(x))));
                prev_kind = 0;
                let base = match out.pop() {
                    Some(M::T(t, kk)) if t.chars().count() > 1 && kk != 2 => {
                        // solo la última letra lleva el índice
                        let mut t = t;
                        let last = t.pop().unwrap();
                        out.push(M::T(t, kk));
                        M::T(last.to_string(), kk)
                    }
                    Some(m) => m,
                    None => M::T(String::new(), 0),
                };
                let s = tree(grp, bars);
                let el = if other.is_empty() {
                    if k > 0 { M::Sup(Box::new(base), s) } else { M::Sub(Box::new(base), s) }
                } else {
                    let o = tree(other, bars);
                    if k > 0 { M::SubSup(Box::new(base), o, s) } else { M::SubSup(Box::new(base), s, o) }
                };
                out.push(el);
            }
        }
    }
    out
}

// ---------------------------------------------------------------- salida

/// La ecuación en OMML (el formato de las ecuaciones de Word). `size` en puntos.
pub(crate) fn omml(items: &[M], size: f32) -> String {
    let half = (size * 2.0).round().clamp(2.0, 3276.0) as i32;
    let mut s = String::new();
    let mut i = 0;
    while i < items.len() {
        match &items[i] {
            M::T(_, k) => {
                // trozos de texto seguidos del mismo tipo, en una sola pieza
                let mut text = String::new();
                while let Some(M::T(t, kk)) = items.get(i) {
                    if kk != k {
                        break;
                    }
                    text.push_str(t);
                    i += 1;
                }
                if text.is_empty() {
                    continue;
                }
                let mpr = match k {
                    1 => "<m:rPr><m:sty m:val=\"p\"/></m:rPr>",
                    2 => "<m:rPr><m:nor/></m:rPr>",
                    _ => "",
                };
                s.push_str(&format!(
                    "<m:r>{mpr}<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/><w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/></w:rPr><m:t xml:space=\"preserve\">{}</m:t></m:r>",
                    xml(&text)
                ));
                continue;
            }
            M::F(n, d) => s.push_str(&format!("<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>", omml(n, size), omml(d, size))),
            M::Sup(b, x) => s.push_str(&format!("<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>", omml(std::slice::from_ref(b), size), omml(x, size))),
            M::Sub(b, x) => s.push_str(&format!("<m:sSub><m:e>{}</m:e><m:sub>{}</m:sub></m:sSub>", omml(std::slice::from_ref(b), size), omml(x, size))),
            M::SubSup(b, lo, hi) => s.push_str(&format!(
                "<m:sSubSup><m:e>{}</m:e><m:sub>{}</m:sub><m:sup>{}</m:sup></m:sSubSup>",
                omml(std::slice::from_ref(b), size),
                omml(lo, size),
                omml(hi, size)
            )),
            M::Nary(op, lo, hi, body) => {
                let mut pr = format!("<m:chr m:val=\"{op}\"/><m:limLoc m:val=\"{}\"/>", if *op == '∫' { "subSup" } else { "undOvr" });
                if lo.is_empty() {
                    pr.push_str("<m:subHide m:val=\"1\"/>");
                }
                if hi.is_empty() {
                    pr.push_str("<m:supHide m:val=\"1\"/>");
                }
                s.push_str(&format!("<m:nary><m:naryPr>{pr}</m:naryPr><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:nary>", omml(lo, size), omml(hi, size), omml(body, size)));
            }
            M::D(a, b, inner) => s.push_str(&format!("<m:d><m:dPr><m:begChr m:val=\"{a}\"/><m:endChr m:val=\"{b}\"/></m:dPr><m:e>{}</m:e></m:d>", omml(inner, size))),
        }
        i += 1;
    }
    s
}

fn wrap(items: &[M]) -> String {
    let t = linear(items);
    if t.chars().count() > 1 && t.contains([' ', '+', '−', '-', '=', '·', '⋅', '*', '/', ',']) {
        format!("({t})")
    } else {
        t
    }
}

fn script(items: &[M], sup: bool) -> String {
    let t = linear(items);
    let map = |c: char| -> Option<char> {
        let (from, to) = if sup { ("0123456789+−-=()n", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁻⁼⁽⁾ⁿ") } else { ("0123456789+−-=()", "₀₁₂₃₄₅₆₇₈₉₊₋₋₌₍₎") };
        from.chars().position(|f| f == c).and_then(|i| to.chars().nth(i))
    };
    match t.chars().map(map).collect::<Option<String>>() {
        Some(s) if !s.is_empty() => s,
        _ => format!("{}{}", if sup { "^" } else { "_" }, wrap(items)),
    }
}

/// La ecuación como texto en una línea: «λ = L/W = 1/12», «e^(−μt)», «P₀».
pub(crate) fn linear(items: &[M]) -> String {
    let mut s = String::new();
    for m in items {
        match m {
            M::T(t, _) => s.push_str(&t.replace('\u{2003}', "  ")),
            M::F(n, d) => {
                if s.ends_with(|c: char| c.is_alphanumeric() || c == ')') {
                    s.push(' ');
                }
                s.push_str(&format!("{}/{}", wrap(n), wrap(d)));
            }
            M::Sup(b, x) => s.push_str(&format!("{}{}", linear(std::slice::from_ref(b)), script(x, true))),
            M::Sub(b, x) => s.push_str(&format!("{}{}", linear(std::slice::from_ref(b)), script(x, false))),
            M::SubSup(b, lo, hi) => s.push_str(&format!("{}{}{}", linear(std::slice::from_ref(b)), script(lo, false), script(hi, true))),
            M::Nary(op, lo, hi, body) => {
                s.push(*op);
                match (lo.is_empty(), hi.is_empty()) {
                    (false, false) => s.push_str(&format!("[{}..{}]", linear(lo), linear(hi))),
                    (false, true) => s.push_str(&format!("[{}]", linear(lo))),
                    (true, false) => s.push_str(&format!("[..{}]", linear(hi))),
                    _ => {}
                }
                s.push(' ');
                s.push_str(&linear(body));
            }
            M::D(a, b, inner) => s.push_str(&format!("{a}{}{b}", linear(inner))),
        }
    }
    s
}

/// ¿Tiene alguna fracción? (las líneas con fracciones necesitan más alto)
pub(crate) fn has_frac(items: &[M]) -> bool {
    items.iter().any(|m| match m {
        M::F(..) => true,
        M::Sup(b, x) | M::Sub(b, x) => has_frac(std::slice::from_ref(b)) || has_frac(x),
        M::SubSup(b, l, h) => has_frac(std::slice::from_ref(b)) || has_frac(l) || has_frac(h),
        M::Nary(..) => true,
        M::D(_, _, x) => has_frac(x),
        M::T(..) => false,
    })
}

// ---------------------------------------------------------------- líneas de la página

/// Una parte de la página: una línea de texto o una ecuación aparte (puede ocupar varias
/// líneas: numeradores, la fila principal y denominadores).
pub(crate) enum Part {
    Text(Line),
    Math(Vec<Ch>),
}

/// ¿Es una línea de ecuación? Cuentan como matemáticos los caracteres de fuente
/// matemática y, si hay alguno, las letras cursivas sueltas o en grupos cortos (las
/// variables: en algunos PDF van con la cursiva del texto).
fn is_math(l: &Line) -> bool {
    let n = l.chars.len();
    let m = l.chars.iter().filter(|c| c.math).count();
    if n == 0 || m == 0 {
        return false;
    }
    let mut vars = 0;
    let mut i = 0;
    while i < n {
        let c = &l.chars[i];
        if !c.math && c.italic && c.c.is_alphabetic() {
            let mut j = i;
            while j + 1 < n && !l.chars[j + 1].math && l.chars[j + 1].italic && l.chars[j + 1].c.is_alphabetic() && l.chars[j + 1].x0 - l.chars[j].x1 < 0.15 * c.size {
                j += 1;
            }
            if j - i < 3 {
                vars += j - i + 1;
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    (m + vars) * 10 >= n * 6
}


/// Separa las ecuaciones aparte de las líneas de texto. Las líneas de una misma ecuación
/// se juntan por sus fracciones: el numerador, la línea de la raya y el denominador.
pub(crate) fn split(lines: Vec<Line>, bars: &[Seg]) -> Vec<Part> {
    let mut groups: Vec<Vec<Ch>> = lines.into_iter().map(|l| l.chars).collect();
    let info = |g: &Vec<Ch>| -> (f32, f32) {
        let l = make_line(g.clone());
        (l.y, l.size)
    };
    if std::env::var("SLIME_MATH_DEBUG").is_ok() {
        for g in &groups {
            let (y, s) = info(g);
            let t: String = { let mut v = g.clone(); v.sort_by(|a, b| a.x0.total_cmp(&b.x0)); v.iter().map(|c| c.c).collect() };
            let sz: Vec<String> = { let mut v = g.clone(); v.sort_by(|a, b| a.x0.total_cmp(&b.x0)); v.iter().map(|c| format!("{}{:.1}@{:.1}", c.c, c.size, c.y)).collect() };
            eprintln!("grupo y {y:.1} tam {s:.1} «{t}» {}", sz.join(" "));
        }
        for b in bars {
            eprintln!("raya y {:.1} x {:.0}..{:.0}", b.at, b.a, b.b);
        }
    }
    // índices sueltos (un «3» de ρ³ que quedó como línea aparte): a la línea de al lado
    let mut i = 0;
    while i < groups.len() {
        let g = &groups[i];
        let brackets = !g.is_empty() && g.iter().all(|c| "()[]{}|‖⟨⟩".contains(c.c));
        if brackets {
            let (y, s) = info(g);
            let (a0, a1) = (g.iter().map(|c| c.x0).fold(f32::MAX, f32::min), g.iter().map(|c| c.x1).fold(f32::MIN, f32::max));
            let target = (0..groups.len())
                .filter(|&j| j != i && groups[j].iter().any(|c| c.x1 > a0 - 1.0 && c.x0 < a1 + 1.0))
                .filter(|&j| info(&groups[j]).1 >= 0.5 * s && (info(&groups[j]).0 - y).abs() < 1.2 * s.max(info(&groups[j]).1))
                .min_by(|&a, &b| {
                    let d = |j: usize| {
                        let (yj, sj) = info(&groups[j]);
                        (yj + 0.3 * sj - (y + 0.3 * s)).abs()
                    };
                    d(a).total_cmp(&d(b))
                });
            if let Some(j) = target {
                let g = groups.remove(i);
                let j = if j > i { j - 1 } else { j };
                groups[j].extend(g);
                continue;
            }
        }
        // (las variables cursivas cuentan: en algunos PDF van con la letra del texto)
        let small_math = g.iter().filter(|c| c.math || c.italic || c.c.is_ascii_digit() || "=+−-<>≤≥,.′".contains(c.c)).count() * 10 >= g.len() * 8 && g.iter().any(|c| c.math);
        if small_math {
            let (y, s) = info(g);
            let (a0, a1) = (g.iter().map(|c| c.x0).fold(f32::MAX, f32::min), g.iter().map(|c| c.x1).fold(f32::MIN, f32::max));
            let target = (0..groups.len())
                .filter(|&j| j != i)
                .filter(|&j| {
                    let (yj, sj) = info(&groups[j]);
                    let near = s < 0.88 * sj && (y - yj).abs() < 1.05 * sj && groups[j].iter().any(|c| c.x0 - 2.0 * sj < a1 && c.x1 + 2.0 * sj > a0);
                    // con su base justo a la izquierda (el paréntesis de (λ/μ)ˢ) puede estar algo más lejos
                    let based = s < 0.88 * sj && (y - yj).abs() < 1.45 * sj && groups[j].iter().any(|c| c.x1 > a0 - 0.8 * c.size && c.x1 < a0 + 0.3 * c.size);
                    // límites de un sumatorio o una integral, encima o debajo del signo
                    let limit = s < 0.88 * sj && (y - yj).abs() < 1.6 * sj && groups[j].iter().any(|c| "∑∏∫⋃⋂".contains(c.c) && c.x0 - 2.0 < a1 && c.x1 + 2.0 > a0);
                    near || based || limit
                })
                .min_by(|&a, &b| {
                    // primero la línea con un carácter justo a la izquierda del índice (su base)
                    let base = |j: usize| groups[j].iter().any(|c| c.x1 > a0 - 0.8 * c.size && c.x1 < a0 + 0.3 * c.size);
                    base(b).cmp(&base(a)).then((info(&groups[a]).0 - y).abs().total_cmp(&(info(&groups[b]).0 - y).abs()))
                });
            if std::env::var("SLIME_MATH_DEBUG").is_ok() {
                eprintln!("índice suelto «{}» y {y:.1} tam {s:.1} → {:?}", g.iter().map(|c| c.c).collect::<String>(), target.map(|j| info(&groups[j])));
            }
            if let Some(j) = target {
                let g = groups.remove(i);
                let j = if j > i { j - 1 } else { j };
                groups[j].extend(g);
                continue;
            }
        }
        i += 1;
    }
    // fracciones: el numerador y el denominador pasan a la línea de la raya; si no la hay,
    // las líneas se juntan en una ecuación aparte
    let n = groups.len();
    let mut display = vec![false; n];
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut order: Vec<&Seg> = bars.iter().filter(|b| b.b - b.a < 250.0).collect();
    order.sort_by(|a, b| (a.b - a.a).total_cmp(&(b.b - b.a)));
    for b in order {
        let inx = |c: &Ch| (c.x0 + c.x1) / 2.0 >= b.a - 1.0 && (c.x0 + c.x1) / 2.0 <= b.b + 1.0;
        let lines: Vec<(f32, f32)> = groups.iter().map(|g| if g.is_empty() { (f32::NAN, 1.0) } else { info(g) }).collect();
        let owner = (0..n)
            .filter(|&k| !groups[k].is_empty())
            .filter(|&k| b.at >= lines[k].0 - 0.15 * lines[k].1 && b.at <= lines[k].0 + 0.65 * lines[k].1)
            .filter(|&k| groups[k].iter().any(|c| c.x1 > b.a - 4.0 * lines[k].1 && c.x0 < b.b + 4.0 * lines[k].1))
            .min_by(|&a, &c| (lines[a].0 + 0.25 * lines[a].1 - b.at).abs().total_cmp(&(lines[c].0 + 0.25 * lines[c].1 - b.at).abs()));
        // una línea que pasa por encima de los extremos de la raya es otra fila, no el
        // numerador o el denominador (estos quedan dentro del ancho de la raya)
        let straddles = |k: usize| {
            let big = lines[k].1 * 0.9;
            groups[k].iter().any(|c| c.size >= big && !"()[]{}|".contains(c.c) && ((c.x0 < b.a - 1.0 && c.x1 > b.a + 1.0) || (c.x0 < b.b - 1.0 && c.x1 > b.b + 1.0)))
        };
        let pick = |above: bool| -> Vec<usize> {
            (0..n)
                .filter(|&k| Some(k) != owner && !groups[k].is_empty() && groups[k].iter().any(inx) && !straddles(k))
                .filter(|&k| if above { lines[k].0 > b.at && lines[k].0 - b.at < 1.6 * lines[k].1 } else { lines[k].0 < b.at && b.at - lines[k].0 < 2.0 * lines[k].1 })
                .collect::<Vec<usize>>()
        };
        // la más cercana a la raya y, de las demás, solo las pegadas a ella (la misma fila
        // partida en dos alturas); más lejos ya es la fila siguiente
        let close = |mut v: Vec<usize>| -> Vec<usize> {
            v.sort_by(|&a, &c| (lines[a].0 - b.at).abs().total_cmp(&(lines[c].0 - b.at).abs()));
            let mut out: Vec<usize> = Vec::new();
            // alto ocupado por lo ya tomado: la siguiente línea tiene que solaparse con él
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for k in v {
                let (y, s) = lines[k];
                let (kb, kt) = (y - 0.25 * s, y + 0.75 * s);
                if !out.is_empty() && (kt < lo + 0.15 * s || kb > hi - 0.15 * s) {
                    break;
                }
                out.push(k);
                lo = lo.min(kb);
                hi = hi.max(kt);
            }
            out
        };
        // el numerador o el denominador pueden estar ya en la línea de la raya
        let in_owner = |above: bool| owner.map(|o| groups[o].iter().any(|c| inx(c) && if above { c.y > b.at } else { (c.y + 0.3 * c.size) < b.at })).unwrap_or(false);
        let nums = if in_owner(true) { Vec::new() } else { close(pick(true)) };
        let dens = if in_owner(false) { Vec::new() } else { close(pick(false)) };
        if (nums.is_empty() && !in_owner(true)) || (dens.is_empty() && !in_owner(false)) {
            continue;
        }
        let has_math = nums.iter().chain(&dens).any(|&k| groups[k].iter().any(|c| inx(c) && c.math)) || owner.map(|o| groups[o].iter().any(|c| inx(c) && c.math)).unwrap_or(false);
        if !has_math {
            continue;
        }
        match owner {
            Some(o) if !nums.is_empty() || !dens.is_empty() || in_owner(true) => {
                let osize = lines[o].1;
                for &k in nums.iter().chain(&dens) {
                    let (mine, rest): (Vec<Ch>, Vec<Ch>) = std::mem::take(&mut groups[k]).into_iter().partition(|c| inx(c));
                    // numerador del tamaño normal: es una ecuación aparte (en una línea de
                    // texto las fracciones van más pequeñas)
                    if nums.contains(&k) && mine.iter().any(|c| c.size >= 0.9 * osize) {
                        display[o] = true;
                    }
                    groups[k] = rest;
                    groups[o].extend(mine);
                }
            }
            Some(_) => {}
            None => {
                if nums.is_empty() || dens.is_empty() {
                    continue;
                }
                let mathy = |k: usize| {
                    let g = &groups[k];
                    g.iter().filter(|c| c.math).count() * 10 >= g.len() * 6
                };
                if !nums.iter().chain(&dens).all(|&k| mathy(k)) {
                    continue;
                }
                let first = nums[0];
                for &k in nums.iter().chain(&dens) {
                    let (x, y) = (find(&mut parent, first), find(&mut parent, k));
                    parent[y] = x;
                    display[k] = true;
                }
            }
        }
    }
    // signos grandes (∑ de LaTeX, con su línea base propia) y límites sueltos: con la fila
    // de la ecuación que tienen pegada
    {
        let made: Vec<Option<Line>> = groups.iter().map(|g| if g.is_empty() { None } else { Some(make_line(g.clone())) }).collect();
        let span = |l: &Line| (l.chars.iter().map(|c| c.x0).fold(f32::MAX, f32::min), l.chars.iter().map(|c| c.x1).fold(f32::MIN, f32::max));
        for a in 0..n {
            for b in a + 1..n {
                let (Some(la), Some(lb)) = (&made[a], &made[b]) else { continue };
                if !(is_math(la) || display[a]) || !(is_math(lb) || display[b]) {
                    continue;
                }
                let special = |l: &Line| l.chars.iter().any(|c| "∑∏∫".contains(c.c)) || l.chars.len() <= 4;
                if !special(la) && !special(lb) {
                    continue;
                }
                // alto ocupado por sus caracteres; un ∑ puede bajar mucho de su origen
                let ext = |l: &Line| {
                    // (con el origen arriba, como en LaTeX, el signo queda por encima de la fila)
                    let only_ops = l.chars.iter().filter(|c| !"∑∏∫()[]{}".contains(c.c)).all(|c| l.chars.iter().any(|o| "∑∏∫".contains(o.c) && c.size < 0.85 * o.size));
                    let lo = l.chars.iter().map(|c| if "∑∏∫".contains(c.c) && only_ops { c.y - 2.2 * c.size } else { c.y - 0.2 * c.size }).fold(f32::MAX, f32::min);
                    let hi = l.chars.iter().map(|c| c.y + 0.7 * c.size).fold(f32::MIN, f32::max);
                    (lo, hi)
                };
                let ((ya0, ya1), (yb0, yb1)) = (ext(la), ext(lb));
                let ((xa0, xa1), (xb0, xb1)) = (span(la), span(lb));
                if ya0 < yb1 && yb0 < ya1 && xa0 < xb1 + la.size && xb0 < xa1 + lb.size {
                    let (x, y) = (find(&mut parent, a), find(&mut parent, b));
                    parent[y] = x;
                    display[a] = true;
                    display[b] = true;
                }
            }
        }
    }
    let roots: Vec<usize> = (0..n).map(|i| find(&mut parent, i)).collect();
    let mut out: Vec<(f32, Part)> = Vec::new();
    let mut joined: std::collections::HashMap<usize, Vec<Ch>> = std::collections::HashMap::new();
    for (i, g) in groups.into_iter().enumerate() {
        if g.is_empty() {
            continue;
        }
        let l = make_line(g);
        // empieza con texto normal («From Section 4.5, …»): es un párrafo con ecuaciones dentro
        let wordy = l.chars.first().map(|c| !c.math).unwrap_or(false);
        let math = (display[i] && !wordy) || is_math(&l) || roots[i] != i || roots.iter().enumerate().any(|(k, r)| *r == i && k != i);
        if math {
            joined.entry(roots[i]).or_default().extend(l.chars);
        } else {
            out.push((l.y + l.size, Part::Text(l)));
        }
    }
    for (_, chars) in joined {
        let top = chars.iter().map(|c| c.y + c.size).fold(f32::MIN, f32::max);
        out.push((top, Part::Math(chars)));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, p)| p).collect()
}

/// Un trozo de una línea de texto: texto con su estilo, una ecuación o un tabulador.
pub(crate) enum Piece {
    Text(Run),
    Math(Vec<M>, f32),
    /// Tabulador hasta esa x (puntos del PDF).
    Tab(f32),
}

fn run_of(c: &Ch, text: &str) -> Run {
    Run { text: text.to_string(), size: c.size, bold: c.bold, italic: c.italic, font: c.font.clone(), color: c.color, script: 0, underline: c.underline }
}

/// Trozos de una línea: el texto, con los trozos matemáticos como ecuaciones y los huecos
/// grandes como tabuladores.
pub(crate) fn pieces(l: &Line, bars: &[Seg]) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut group: Vec<Ch> = Vec::new();
    let size = l.size;
    let flush = |out: &mut Vec<Piece>, group: &mut Vec<Ch>| {
        if !group.is_empty() {
            let s = median(group.iter().map(|c| c.size).collect());
            out.push(Piece::Math(tree(std::mem::take(group), bars), s));
        }
    };
    // lo que está encima o debajo de una raya de fracción es parte de la ecuación aunque
    // tenga la letra normal («10 customers / 120 min»)
    let fr = frac_bars(&l.chars, bars);
    let in_frac = |c: &Ch| fr.iter().any(|b| (c.x0 + c.x1) / 2.0 >= b.a - 1.0 && (c.x0 + c.x1) / 2.0 <= b.b + 1.0);
    let mut prev_x1 = f32::MIN;
    for c in &l.chars {
        let gap = c.x0 - prev_x1;
        let first = prev_x1 == f32::MIN;
        prev_x1 = prev_x1.max(c.x1);
        if c.math || in_frac(c) {
            if !first && gap > 1.0 * size && group.is_empty() {
                out.push(Piece::Tab(c.x0));
            } else if !first && group.is_empty() && (gap > 0.18 * size || c.space) {
                push_space(&mut out, c);
            }
            group.push(c.clone());
            continue;
        }
        let had_math = !group.is_empty();
        flush(&mut out, &mut group);
        if !first && gap > 1.0 * size {
            out.push(Piece::Tab(c.x0));
        } else if !first && (gap > 0.18 * size || c.space) && (gap > -0.2 * size || had_math) {
            push_space(&mut out, c);
        }
        // el sub/superíndice de un texto normal
        let script = if c.size < 0.85 * size && c.y - l.y > 0.18 * size {
            1
        } else if c.size < 0.85 * size && l.y - c.y > 0.1 * size {
            -1
        } else {
            0
        };
        let r = Run { script, ..run_of(c, &c.c.to_string()) };
        match out.last_mut() {
            Some(Piece::Text(last)) if same_style(last, &r) => last.text.push_str(&r.text),
            _ => out.push(Piece::Text(r)),
        }
    }
    flush(&mut out, &mut group);
    out
}

fn same_style(a: &Run, b: &Run) -> bool {
    a.bold == b.bold && a.italic == b.italic && (a.size - b.size).abs() < 0.6 && a.font == b.font && a.color == b.color && a.script == b.script && a.underline == b.underline
}

fn push_space(out: &mut Vec<Piece>, like: &Ch) {
    match out.last_mut() {
        Some(Piece::Text(r)) => r.text.push(' '),
        _ => out.push(Piece::Text(run_of(like, " "))),
    }
}

/// Los trozos como texto plano con estilo (las ecuaciones, en una línea).
pub(crate) fn flat_runs(ps: &[Piece], like: Option<&Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for p in ps {
        match p {
            Piece::Text(r) => push_run(&mut out, r.clone()),
            Piece::Math(m, s) => {
                let base = like.cloned().or_else(|| out.last().cloned());
                let r = match base {
                    Some(b) => Run { text: linear(m), size: *s, italic: false, script: 0, underline: false, ..b },
                    None => Run { text: linear(m), size: *s, bold: false, italic: false, font: "Cambria Math".into(), color: [0, 0, 0], script: 0, underline: false },
                };
                push_run(&mut out, r);
            }
            Piece::Tab(_) => {
                let base = out.last().cloned().or_else(|| like.cloned()).unwrap_or(Run { text: String::new(), size: 11.0, bold: false, italic: false, font: String::new(), color: [0, 0, 0], script: 0, underline: false });
                push_run(&mut out, Run { text: "  ".into(), ..base });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: char, x: f32, y: f32, size: f32) -> Ch {
        Ch { c, x0: x, x1: x + size * 0.5, y, size, bold: false, italic: true, font: "Cambria Math".into(), color: [0, 0, 0], space: false, math: true, underline: false }
    }

    #[test]
    fn fraccion_y_exponente() {
        // λ = L/W  y  e^x
        let chars = vec![ch('λ', 0.0, 100.0, 10.0), ch('=', 8.0, 100.0, 10.0), ch('L', 20.0, 108.0, 10.0), ch('W', 20.0, 92.0, 10.0), ch('e', 40.0, 100.0, 10.0), ch('x', 46.0, 105.0, 7.0)];
        let bars = vec![Seg { at: 103.0, a: 18.0, b: 28.0 }];
        let t = tree(chars, &bars);
        assert_eq!(linear(&t), "λ=L/We^x");
        assert!(has_frac(&t));
        let o = omml(&t, 10.0);
        assert!(o.contains("<m:f>") && o.contains("<m:sSup>"));
    }
}
