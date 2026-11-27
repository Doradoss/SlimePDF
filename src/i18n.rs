//! Idiomas de la interfaz. Por ahora español e inglés.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Lang {
    Es,
    En,
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set(l: Lang) {
    LANG.store(if l == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn get() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Es
    }
}

/// Devuelve el texto en el idioma activo.
pub fn tr(es: &'static str, en: &'static str) -> &'static str {
    match get() {
        Lang::Es => es,
        Lang::En => en,
    }
}

/// Idioma del sistema, para el primer arranque.
pub fn system_default() -> Lang {
    let l = std::env::var("LANG").unwrap_or_default().to_lowercase();
    if l.starts_with("en") {
        return Lang::En;
    }
    #[cfg(windows)]
    {
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // El identificador primario 0x09 es inglés.
        if unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x09 {
            return Lang::En;
        }
    }
    Lang::Es
}
