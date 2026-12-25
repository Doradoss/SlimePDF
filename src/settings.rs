//! Preferencias y archivos recientes, guardados en %APPDATA%\SlimePDF\settings.json.

use crate::i18n::Lang;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    #[serde(default)]
    pub starred: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub lang: Lang,
    pub theme: ThemeMode,
    #[serde(default)]
    pub recents: Vec<Recent>,
    #[serde(default = "default_thumb")]
    pub thumb_w: f32,
    #[serde(default)]
    pub home_grid: bool,
    /// Cuántos archivos recientes se recuerdan.
    #[serde(default = "default_recent_limit")]
    pub recent_limit: usize,
    #[serde(default)]
    pub default_zoom: ZoomPref,
    /// Empezar con la herramienta mano en lugar de la de selección.
    #[serde(default)]
    pub default_hand: bool,
    /// Mostrar el panel de miniaturas al abrir un documento.
    #[serde(default = "default_true")]
    pub open_thumbs: bool,
    /// Última impresora elegida en el diálogo de imprimir (si sigue instalada, es la que
    /// sale marcada la próxima vez).
    #[serde(default)]
    pub last_printer: String,
    /// Buscar versiones nuevas al arrancar.
    #[serde(default = "default_true")]
    pub check_updates: bool,
    /// Versión que el usuario pidió no volver a avisar.
    #[serde(default)]
    pub skip_version: String,
    /// La ventana estaba maximizada al cerrar la aplicación.
    #[serde(default)]
    pub maximized: bool,
    /// Nombre que se guarda como autor de los comentarios, marcas y formas (vacío: el
    /// usuario de Windows).
    #[serde(default)]
    pub author: String,
    /// No se guarda en disco (modo de pruebas).
    #[serde(skip)]
    pub volatile: bool,
}

fn default_thumb() -> f32 {
    150.0
}

fn default_recent_limit() -> usize {
    20
}

fn default_true() -> bool {
    true
}

/// Zoom con el que se abre un documento.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ZoomPref {
    /// 100 %, o ajustado al ancho si la página no cabe.
    #[default]
    Auto,
    FitWidth,
    FitPage,
    Actual,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            lang: crate::i18n::system_default(),
            theme: ThemeMode::System,
            recents: Vec::new(),
            thumb_w: default_thumb(),
            home_grid: false,
            recent_limit: default_recent_limit(),
            default_zoom: ZoomPref::Auto,
            default_hand: false,
            open_thumbs: true,
            last_printer: String::new(),
            maximized: false,
            check_updates: true,
            skip_version: String::new(),
            author: String::new(),
            volatile: false,
        }
    }
}

fn file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("SlimePDF").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if self.volatile {
            return;
        }
        if let Some(f) = file() {
            if let Some(dir) = f.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(s) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(f, s);
            }
        }
    }

    pub fn touch_recent(&mut self, path: &Path) {
        let starred = self
            .recents
            .iter()
            .find(|r| r.path == path)
            .map(|r| r.starred)
            .unwrap_or(false);
        self.recents.retain(|r| r.path != path);
        self.recents.insert(0, Recent { path: path.to_path_buf(), starred });
        // Los destacados no se pierden aunque la lista sea larga.
        self.trim_recents();
        self.save();
    }

    pub fn trim_recents(&mut self) {
        let limit = self.recent_limit.clamp(1, 100);
        let mut plain = 0;
        self.recents.retain(|r| {
            if r.starred {
                true
            } else {
                plain += 1;
                plain <= limit
            }
        });
    }
}
