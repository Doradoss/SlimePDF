//! Estado de la aplicación y órdenes (abrir, guardar, páginas, zoom…).

use crate::engine::{self, Doc};
use crate::i18n::{self, tr};
use crate::settings::{Settings, ThemeMode};
use crate::theme::{self, Palette};
use egui::{Key, Modifiers, TextureHandle, Vec2};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Thumbs,
    Bookmarks,
    Comments,
    Fields,
    Attachments,
    Search,
    Layers,
    Signatures,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Hand,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    None,
    Width,
    Page,
}

/// Cómo se reparten las páginas en el visor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PageMode {
    Flow,
    Single,
    Double,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RibbonTab {
    Home,
    Edit,
    Comment,
    Convert,
    View,
    Organize,
    Tools,
    Form,
    Protect,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HomeNav {
    Recent,
    Starred,
    Folders,
}

#[derive(Clone, Debug)]
pub enum Cmd {
    Home,
    OpenDialog,
    OpenIn(PathBuf),
    /// Abre un archivo y va directo a una pestaña de herramientas.
    OpenFor(RibbonTab),
    /// Elegir un PDF y, si se abre, hacer algo con él.
    OpenThen(Box<Cmd>),
    OpenPaths(Vec<PathBuf>),
    CreateFromImages,
    CreateBlank,
    Combine,
    Save,
    SaveAs,
    CloseTab(usize),
    CloseTabForce(usize),
    Activate(usize),
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    ZoomTo(f32),
    SetFit(Fit),
    SetPageMode(PageMode),
    GoToPage(usize),
    SetTool(Tool),
    ToggleSide(Side),
    ToggleProps,
    ToggleEditAll,
    ToggleFullscreen,
    RotatePages(i32),
    DeletePages,
    CopyPages,
    CutPages,
    PastePages,
    InsertBlank,
    InsertFromFile,
    ReplacePages,
    ExtractPages,
    ExtractImage,
    MovePages(usize),
    ThumbSize(f32),
    ExportImages,
    ExportText,
    Prefs,
    /// Diálogo de propiedades del documento.
    Props,
    // --- selección y edición sobre la página ---
    CopyText,
    SelectAllText,
    Deselect,
    /// Marca el texto seleccionado (resaltar, subrayar…).
    Markup(crate::engine::Markup),
    /// Cambia el color y la opacidad de la marca seleccionada.
    MarkEdit(egui::Color32, f32),
    /// Opacidad de la marca seleccionada mientras se arrastra el deslizador (aún sin aplicar).
    MarkLive(f32),
    MarkDelete,
    /// Comentario de la marca seleccionada mientras se escribe (aún sin guardar en el PDF).
    MarkNoteLive(String),
    /// Guarda en el PDF el comentario de la marca seleccionada.
    MarkNote,
    /// Abre Propiedades con el cursor en el comentario de la marca (o lo suelta).
    MarkNoteFocus(bool),
    /// Copia el texto que cubre la marca seleccionada.
    MarkCopy,
    /// Poner una nota en la página, con su esquina en ese punto (puntos de página).
    AddNote(usize, (f32, f32)),
    /// Resaltar el texto seleccionado y abrir su comentario.
    NoteOnSelection,
    /// Abrir la ventana de una nota o del comentario de una marca: (página, anotación).
    NoteOpen(usize, usize),
    NoteClose,
    /// Guardar el texto escrito en la ventana de la nota.
    NoteSave,
    /// Añadir la respuesta escrita en la ventana de la nota.
    NoteReply,
    /// Color de la nota abierta o seleccionada.
    NoteColor([u8; 3]),
    /// Llevar una nota a otro sitio: página, anotación y nueva esquina superior izquierda.
    NoteMove(usize, usize, (f32, f32)),
    NoteDelete(usize, usize),
    ToggleNoteTool,
    /// Mostrar u ocultar los comentarios del documento (notas, resaltados…).
    ToggleAnnots,
    /// Pantalla «Unir PDF»: añadir archivos, unirlos, cerrarla, verla.
    /// Abrir la pantalla «Unir PDF» eligiendo los archivos.
    MergeStart,
    MergeAdd,
    MergeRun,
    MergeClose,
    MergeShow,
    /// Pantalla «PDF a…»: volver a ella, cerrarla, elegir otro PDF y convertir.
    ConvShow,
    ConvClose,
    ConvPick,
    ConvRun,
    MergeZoom(usize),
    MergeRemove(usize),
    ImageCopy,
    ImageSave,
    /// Pasar a «Editar todo» con la imagen seleccionada.
    ImageEdit,
    /// Cambiar la caja de la imagen seleccionada: (de, a) en puntos de página.
    ImageSet([f32; 4], [f32; 4]),
    ImageDelete,
    /// Activa o desactiva el rotulador: marcar texto con solo arrastrar.
    MarkTool(crate::engine::Markup),
    /// Activa el rotulador (sin apagarlo si ya lo estaba) o marca el texto ya seleccionado.
    MarkOn(crate::engine::Markup),
    MarkColor(crate::engine::Markup, egui::Color32),
    MarkOpacity(f32),
    EraseArea,
    /// Abre el diálogo de recorte de página.
    Crop,
    Print,
    Ocr,
    SaveAreaImage,
    ToggleAddText,
    CommitEdit,
    /// Aplicar al texto seleccionado (o al párrafo) lo que cambió en el panel de propiedades.
    Fmt(FmtAct),
    /// Mover un párrafo: página, párrafo y desplazamiento en puntos de pantalla.
    MoveBlock(usize, usize, (f32, f32)),
    /// Estirar el cuadro de un párrafo: página, párrafo, lado derecho (o izquierdo) y cuánto
    /// se movió ese borde (puntos de página).
    ResizeBlock(usize, usize, bool, f32),
    /// Girar un párrafo: página, párrafo y ángulo en pantalla (radianes, sentido horario).
    RotateBlock(usize, usize, f32),
    CancelEdit,
    /// «Guardar como» empezando en una carpeta concreta.
    SaveIn(PathBuf),
    About,
    /// Buscar ahora una versión nueva (avisa también si ya está al día).
    CheckUpdates,
    /// Convertir el PDF (el abierto, o uno que se elige) a otro formato.
    ConvertTo(crate::convert::Target),
    /// Convertir un archivo de otro formato a PDF.
    ConvertFrom(crate::convert::Source),
    /// Guardar como PDF la página web de esa dirección (o archivo HTML).
    ConvertWeb(String),
    ToggleTheme,
    Exit,
    /// Formas, dibujo, cuadros de texto y sellos.
    Draw(crate::draw::DrawCmd),
    /// Herramientas del documento (marca de agua, dividir, contraseña…).
    Tool(crate::toolsui::ToolCmd),
    /// Enlace nuevo en esa zona de la página.
    LinkNew(usize, [f32; 4]),
    FieldAdd(usize, [f32; 4], crate::forms::FieldKind),
    /// Rellenar un campo: página, anotación y valor.
    FieldValue(usize, usize, String),
    FieldSet(usize, Box<crate::forms::Field>),
    /// Firmar en un campo de firma.
    SignField(usize, [f32; 4]),
    /// Función que todavía no está programada.
    Soon(&'static str, &'static str),
}

#[derive(Default)]
pub struct PropsState {
    pub tab: usize,
    pub words: Option<usize>,
    pub fonts: Option<Vec<(String, bool)>>,
}

/// Estado del diálogo de recorte.
pub struct CropState {
    pub page: usize,
    /// Márgenes a quitar, en puntos de página: [arriba, abajo, izquierda, derecha].
    pub margins: [f32; 4],
    pub all: bool,
    /// Intervalo personalizado, p. ej. «1-3, 5».
    pub custom: String,
    /// 0 = todas, 1 = impares, 2 = pares.
    pub parity: u8,
    pub tex: Option<TextureHandle>,
    /// Borde que se está arrastrando en la vista previa.
    #[allow(dead_code)]
    pub drag: Option<u8>,
}

/// Formato para lo que el usuario escribe o marca (se cambia en el panel de propiedades).
#[derive(Clone)]
pub struct Format {
    /// Color de resaltado, subrayado, tachado y ondulado.
    pub mark_colors: [egui::Color32; 4],
    pub mark_opacity: f32,
    /// Familia elegida. Vacío = la fuente original del texto (o Helvetica en texto nuevo).
    pub font: String,
    pub size: f32,
    /// Usar el tamaño del texto de al lado en vez de `size`.
    pub size_auto: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// 1 = superíndice, −1 = subíndice.
    pub script: i8,
    pub color: egui::Color32,
    /// El usuario eligió un color (si no, al editar se hereda el del texto de al lado).
    pub color_set: bool,
    /// Espacio extra entre caracteres, en puntos.
    pub spacing: f32,
    /// Texto escrito en el buscador de fuentes del panel.
    pub font_filter: String,
    /// Línea (página, línea) donde estaba el cursor de edición la última vez: al pasar a otra,
    /// el panel vuelve a mostrar la fuente de ese texto.
    pub caret_at: Option<(usize, usize)>,
}

/// Qué cambió el usuario en el panel de propiedades (para aplicarlo al texto seleccionado).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FmtAct {
    Font,
    Size,
    Color,
    Underline,
    Strike,
    Script,
    Spacing,
    /// 0 = izquierda, 1 = centro, 2 = derecha.
    Align(u8),
    /// Interlineado del párrafo en puntos.
    Leading(f32),
}

/// Familias estándar del PDF: siempre disponibles y no hace falta incrustarlas.
pub const STD_FAMILIES: [&str; 3] = ["Helvetica", "Times", "Courier"];

impl Default for Format {
    fn default() -> Self {
        Format {
            mark_colors: [
                egui::Color32::from_rgb(255, 226, 0),
                egui::Color32::from_rgb(40, 160, 70),
                egui::Color32::from_rgb(225, 55, 55),
                egui::Color32::from_rgb(225, 55, 55),
            ],
            mark_opacity: 1.0,
            font: String::new(),
            size: 12.0,
            size_auto: true,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            script: 0,
            color: egui::Color32::BLACK,
            color_set: false,
            spacing: 0.0,
            font_filter: String::new(),
            caret_at: None,
        }
    }
}

impl Format {
    /// Vuelve a «como el texto de al lado» (al entrar en el modo edición).
    pub fn reset_text(&mut self) {
        let d = Format::default();
        self.font = d.font;
        self.size_auto = true;
        self.bold = false;
        self.italic = false;
        self.underline = false;
        self.strike = false;
        self.script = 0;
        self.color_set = false;
        self.spacing = 0.0;
    }

    /// Fuente para escribir con la familia dada y la negrita/cursiva actuales.
    fn spec_for(&self, family: &str) -> Result<crate::pdfedit::FontSpec, String> {
        use crate::pdfedit::FontSpec;
        let names = [
            ["Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique"],
            ["Times-Roman", "Times-Bold", "Times-Italic", "Times-BoldItalic"],
            ["Courier", "Courier-Bold", "Courier-Oblique", "Courier-BoldOblique"],
        ];
        if let Some(i) = STD_FAMILIES.iter().position(|f| f.eq_ignore_ascii_case(family)) {
            return Ok(FontSpec::standard(names[i][self.bold as usize + 2 * self.italic as usize]));
        }
        let f = crate::fonts::load(family, self.bold, self.italic)?;
        Ok(FontSpec { base: f.ps_name.clone(), embed: Some(f) })
    }

    /// Fuente elegida, o `None` si se conserva la original. `ctx_font` es la fuente del
    /// texto de al lado: con negrita o cursiva pedidas se busca una familia parecida.
    fn font_spec(&self, ctx_font: &str, force: bool) -> Result<Option<crate::pdfedit::FontSpec>, String> {
        if !self.font.is_empty() {
            return self.spec_for(&self.font).map(Some);
        }
        if !self.bold && !self.italic && !force {
            return Ok(None);
        }
        // misma familia si está instalada; si no, la estándar que más se parece
        let family = ctx_font.split(['-', ',']).next().unwrap_or("");
        let spaced = family.chars().fold(String::new(), |mut s, c| {
            if c.is_uppercase() && s.chars().last().map(|p| p.is_lowercase()).unwrap_or(false) {
                s.push(' ');
            }
            s.push(c);
            s
        });
        for cand in [family, spaced.as_str()] {
            if !cand.is_empty() && crate::fonts::has_family(cand) {
                return self.spec_for(cand).map(Some);
            }
        }
        let std = crate::pdfedit::standard_name(ctx_font, 0);
        let fam = if std.starts_with("Times") {
            "Times"
        } else if std.starts_with("Courier") {
            "Courier"
        } else {
            "Helvetica"
        };
        self.spec_for(fam).map(Some)
    }

    /// Estilo para el texto que se escribe al editar: `None` = igual que el texto de al lado.
    pub fn typing_style(&self, ctx_font: &str) -> Result<Option<crate::pdfedit::TextStyle>, String> {
        let st = crate::pdfedit::TextStyle {
            font: self.font_spec(ctx_font, false)?,
            size: if self.size_auto { None } else { Some(self.size as f64) },
            color: self.color_set.then(|| self.rgb()),
            spacing: (self.spacing != 0.0).then_some(self.spacing as f64),
            script: self.script,
            underline: self.underline,
            strike: self.strike,
        };
        Ok(if st.plain() { None } else { Some(st) })
    }

    /// Estilo completo para texto nuevo («Añadir texto»).
    pub fn new_text_style(&self) -> Result<crate::pdfedit::TextStyle, String> {
        let family = if self.font.is_empty() { "Helvetica" } else { self.font.as_str() };
        Ok(crate::pdfedit::TextStyle {
            font: Some(self.spec_for(family)?),
            size: Some(self.size as f64),
            color: Some(self.rgb()),
            spacing: (self.spacing != 0.0).then_some(self.spacing as f64),
            script: 0,
            underline: self.underline,
            strike: self.strike,
        })
    }

    /// Estilo con solo el atributo que acaba de cambiar (para el texto seleccionado).
    pub fn attr_style(&self, act: FmtAct, ctx_font: &str) -> Result<crate::pdfedit::TextStyle, String> {
        let mut st = crate::pdfedit::TextStyle::default();
        match act {
            FmtAct::Font => st.font = self.font_spec(ctx_font, true)?,
            FmtAct::Size => st.size = Some(self.size as f64),
            FmtAct::Color => st.color = Some(self.rgb()),
            FmtAct::Underline => st.underline = self.underline,
            FmtAct::Strike => st.strike = self.strike,
            FmtAct::Script => st.script = self.script,
            FmtAct::Spacing => st.spacing = Some(self.spacing as f64),
            FmtAct::Align(_) | FmtAct::Leading(_) => {}
        }
        Ok(st)
    }

    fn rgb(&self) -> [f64; 3] {
        let c = self.color;
        [c.r() as f64 / 255.0, c.g() as f64 / 255.0, c.b() as f64 / 255.0]
    }
}

pub enum Dialog {
    Tool(Box<crate::toolsui::Tool>),
    Crop(CropState),
    Print(Box<crate::print::PrintState>),
    Ocr(crate::ocr::OcrState),
    /// Reconocimiento de texto en marcha (el avance está en `App::ocr`).
    OcrProgress,
    /// Preferencias, con la categoría abierta.
    Prefs(usize),
    Props(PropsState),
    About,
    ConfirmClose(usize),
    ConfirmExit,
    Password { path: PathBuf, input: String, wrong: bool },
    /// Hay una versión nueva publicada.
    Update(crate::update::Release),
    /// Dirección de la página web que se quiere guardar como PDF.
    WebUrl(String),
}

pub struct Tex {
    pub tex: TextureHandle,
    pub px_w: u32,
}

/// Recorte nítido de la zona visible de una página (para zooms altos).
pub struct Patch {
    pub tex: TextureHandle,
    /// Región que cubre, en píxeles de la página a ese zoom: [x0, y0, x1, y1].
    pub px: [u32; 4],
    /// Tamaño de la página entera en píxeles a ese zoom.
    pub page_px: [u32; 2],
}

/// Una marca de texto seleccionada.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkSel {
    pub page: usize,
    /// Posición entre las anotaciones de la página.
    pub index: usize,
    pub kind: crate::engine::Markup,
    pub color: egui::Color32,
    pub opacity: f32,
    /// Zonas marcadas, en coordenadas de pantalla de la página [izq, arriba, der, abajo].
    pub quads: Vec<[f32; 4]>,
    /// Comentario de la marca (lo que se está escribiendo en Propiedades).
    pub note: String,
    /// Poner el cursor en el campo del comentario en cuanto se dibuje.
    pub focus_note: bool,
}

/// Texto seleccionado: página y caracteres (inicio del arrastre y posición actual).
#[derive(Clone, Copy, PartialEq)]
pub struct TextSel {
    pub page: usize,
    pub a: usize,
    pub b: usize,
}

impl TextSel {
    pub fn range(&self) -> std::ops::RangeInclusive<usize> {
        self.a.min(self.b)..=self.a.max(self.b)
    }
}

#[derive(Clone, Copy)]
pub enum Drag {
    /// Mover, girar o cambiar de tamaño una forma.
    Shape { page: usize, index: usize, grab: crate::shapes::Grab, from: crate::shapes::P, to: crate::shapes::P },
    /// Mover (tirador 8) o cambiar de tamaño un campo de formulario.
    Field {
        page: usize,
        index: usize,
        handle: u8,
        from: (f32, f32),
        #[allow(dead_code)]
        to: (f32, f32),
    },
    /// Selección de texto dentro de la sesión de edición.
    EditSel,
    /// Mover un párrafo en el modo edición: de dónde se agarró y dónde va (puntos de página).
    Block { page: usize, block: usize, from: (f32, f32), to: (f32, f32) },
    /// Estirar el cuadro de un párrafo por un lado: de dónde se agarró y dónde va (x de página).
    Resize { page: usize, block: usize, right: bool, from: f32, to: f32 },
    /// Mover el icono de una nota: de dónde se agarró y dónde va (puntos de página).
    Note { page: usize, index: usize, from: (f32, f32), to: (f32, f32) },
    /// Mover (tirador 8) o cambiar de tamaño (tiradores 0–7) la imagen seleccionada.
    Image { page: usize, handle: u8, from: (f32, f32), to: (f32, f32) },
    /// Girar un párrafo con su asa: ángulo actual en pantalla (radianes, sentido horario).
    Rotate { page: usize, block: usize, angle: f32 },
    Text { page: usize, anchor: usize },
    Area { page: usize, start: (f32, f32) },
    /// Mover la zona seleccionada (`grab` = punto agarrado respecto a su esquina).
    AreaMove { page: usize, grab: (f32, f32) },
    /// Cambiar el tamaño de la zona con uno de sus ocho tiradores.
    AreaResize { page: usize, handle: u8 },
}

/// Cuadro de edición abierto sobre la página.
pub struct EditBox {
    pub page: usize,
    /// Línea que se edita, o `None` si es texto nuevo.
    #[allow(dead_code)]
    pub line: Option<usize>,
    /// Caja en la página (puntos, origen arriba-izquierda).
    pub rect: [f32; 4],
    #[allow(dead_code)]
    pub old: String,
    pub text: String,
    pub size: f32,
    pub focus: bool,
    /// El cuadro está seleccionado entero (clic en su borde): Suprimir lo quita.
    pub boxed: bool,
}

#[derive(Default)]
pub struct SearchState {
    pub query: String,
    pub match_case: bool,
    pub results: Vec<(usize, [f32; 4])>,
    pub idx: usize,
    pub searched: bool,
    pub focus: bool,
}

pub struct DocView {
    pub id: u64,
    pub doc: Doc,
    pub zoom: f32,
    pub fit: Fit,
    pub scroll: Vec2,
    pub pending_scroll: Option<Vec2>,
    pub goto_page: Option<usize>,
    pub zoom_changed_at: f64,
    pub current: usize,
    pub sel: BTreeSet<usize>,
    pub anchor: usize,
    pub page_tex: HashMap<usize, Tex>,
    pub patches: HashMap<usize, Patch>,
    pub thumb_tex: HashMap<usize, Tex>,
    pub tex_rev: u64,
    pub side: Option<Side>,
    pub show_props: bool,
    pub thumb_w: f32,
    pub thumbs_follow: bool,
    pub drag_from: Option<usize>,
    pub tool: Tool,
    pub edit_all: bool,
    pub text_blocks: HashMap<usize, Vec<[f32; 4]>>,
    pub search: SearchState,
    /// Parte visible de cada página (0..1), para el recuadro de las miniaturas.
    pub visible: Vec<(usize, egui::Rect)>,
    pub page_input: String,
    pub first_layout: bool,
    /// Página fijada como actual tras «ir a página», hasta que el usuario se desplace.
    pub lock_page: Option<usize>,
    pub lock_y: f32,
    /// Tamaño real de la zona visible del visor (del fotograma anterior).
    pub view_size: Vec2,
    /// Zoom que había antes de un cambio aún no aplicado al desplazamiento.
    pub zoom_from: Option<f32>,
    /// (página, fracción x, fracción y) del punto que está en el centro de la vista.
    pub center_probe: (usize, f32, f32),
    #[allow(dead_code)]
    pub dbg_scroll: Vec2,
    pub chars: HashMap<usize, std::rc::Rc<Vec<crate::engine::CharBox>>>,
    pub sel_text: Option<TextSel>,
    /// Marca de texto seleccionada (para cambiarle el color o la opacidad, o borrarla).
    pub sel_mark: Option<MarkSel>,
    /// Comentario escrito y aún sin guardar en el PDF: (página, anotación, texto).
    pub note_draft: Option<(usize, usize, String)>,
    /// Zona seleccionada: página y rectángulo en puntos de página.
    pub sel_area: Option<(usize, [f32; 4])>,
    pub drag: Option<Drag>,
    pub mark_tool: Option<crate::engine::Markup>,
    pub add_text: bool,
    /// Líneas editables por página (modo «Editar todo»); `Err` si la página no se puede editar.
    pub edit_geo: HashMap<usize, std::rc::Rc<Result<crate::engine::EditGeom, String>>>,
    /// Sesión de edición de texto en el sitio.
    pub session: Option<crate::editing::EditSession>,
    /// Clic en otro párrafo mientras había una sesión abierta: (página, punto).
    pub pending_start: Option<(usize, (f32, f32))>,
    pub editing: Option<EditBox>,
    /// Notas de todo el documento, calculadas para una revisión concreta.
    pub notes_cache: Option<(u64, std::rc::Rc<Vec<Vec<crate::notes::Note>>>)>,
    /// Imágenes de cada página, calculadas para una revisión concreta.
    pub img_cache: HashMap<usize, (u64, std::rc::Rc<Vec<crate::objects::ImgBox>>)>,
    /// Nota seleccionada: (página, anotación).
    pub sel_note: Option<(usize, usize)>,
    /// Ventana de una nota (o del comentario de una marca) abierta.
    pub note_pop: Option<crate::objects::NotePop>,
    /// Herramienta «Nota»: el próximo clic en la página pone una nota.
    pub note_tool: bool,
    /// Imagen seleccionada.
    pub sel_image: Option<crate::objects::ImgSel>,
    /// Dónde se abrió el menú contextual: (página, punto de la página).
    pub ctx_point: Option<(usize, (f32, f32))>,
    pub page_mode: PageMode,
    /// Última vez que la rueda pasó de página (modo de una sola).
    pub turned_at: f64,
    /// Dónde está cada página en pantalla (para los guiones de prueba).
    pub page_rects: Vec<(usize, egui::Rect)>,
    /// Enlace sobre el que se abrió el menú contextual.
    pub ctx_link: Option<(usize, crate::doctools::Link)>,
    /// Herramienta de dibujo activa y lo que se está dibujando con ella.
    pub draw_tool: Option<crate::draw::DrawTool>,
    pub draft: Option<crate::draw::Draft>,
    /// Forma seleccionada: (página, anotación).
    pub sel_shape: Option<(usize, usize)>,
    /// Aspecto que se está probando en el panel, aún sin aplicar.
    pub shape_live: Option<crate::shapes::Style>,
    pub box_edit: Option<crate::draw::BoxEdit>,
    pub place: Option<crate::draw::Place>,
    pub shapes_cache: Option<(u64, std::rc::Rc<Vec<Vec<crate::shapes::Item>>>)>,
    /// Zonas marcadas para censurar.
    pub redact: Vec<(usize, [f32; 4])>,
    pub links_cache: Option<(u64, std::rc::Rc<Vec<Vec<crate::doctools::Link>>>)>,
    pub books_cache: Option<(u64, std::rc::Rc<Vec<crate::doctools::Bookmark>>)>,
    /// Marcador al que se le está cambiando el nombre.
    pub book_edit: Option<(usize, String)>,
    pub fields_cache: Option<(u64, std::rc::Rc<Vec<Vec<crate::forms::Field>>>)>,
    pub sel_field: Option<(usize, usize)>,
    pub field_edit: Option<crate::forms::FieldEdit>,
    pub field_menu: Option<(usize, crate::forms::Field)>,
}

impl DocView {
    pub fn new(id: u64, doc: Doc, s: &Settings) -> Self {
        use crate::settings::ZoomPref;
        let thumb_w = s.thumb_w;
        DocView {
            id,
            doc,
            zoom: 1.0,
            fit: match s.default_zoom {
                ZoomPref::FitWidth => Fit::Width,
                ZoomPref::FitPage => Fit::Page,
                _ => Fit::None,
            },
            scroll: Vec2::ZERO,
            pending_scroll: None,
            goto_page: None,
            zoom_changed_at: 0.0,
            current: 0,
            sel: BTreeSet::from([0]),
            anchor: 0,
            page_tex: HashMap::new(),
            patches: HashMap::new(),
            thumb_tex: HashMap::new(),
            tex_rev: 0,
            side: if s.open_thumbs { Some(Side::Thumbs) } else { None },
            show_props: false,
            thumb_w,
            thumbs_follow: false,
            drag_from: None,
            tool: if s.default_hand { Tool::Hand } else { Tool::Select },
            edit_all: false,
            text_blocks: HashMap::new(),
            search: SearchState::default(),
            visible: Vec::new(),
            page_input: "1".into(),
            first_layout: s.default_zoom == ZoomPref::Auto,
            lock_page: None,
            lock_y: 0.0,
            view_size: Vec2::ZERO,
            zoom_from: None,
            center_probe: (0, 0.0, 0.0),
            dbg_scroll: Vec2::ZERO,
            chars: HashMap::new(),
            sel_text: None,
            sel_area: None,
            sel_mark: None,
            note_draft: None,
            drag: None,
            mark_tool: None,
            add_text: false,
            edit_geo: HashMap::new(),
            session: None,
            pending_start: None,
            editing: None,
            notes_cache: None,
            img_cache: HashMap::new(),
            sel_note: None,
            note_pop: None,
            note_tool: false,
            sel_image: None,
            ctx_point: None,
            page_mode: PageMode::Flow,
            turned_at: 0.0,
            page_rects: Vec::new(),
            ctx_link: None,
            draw_tool: None,
            draft: None,
            sel_shape: None,
            shape_live: None,
            box_edit: None,
            place: None,
            shapes_cache: None,
            redact: Vec::new(),
            links_cache: None,
            books_cache: None,
            book_edit: None,
            fields_cache: None,
            sel_field: None,
            field_edit: None,
            field_menu: None,
        }
    }

    /// Páginas sobre las que actúan las órdenes: la selección o, si no hay, la actual.
    pub fn targets(&self) -> Vec<usize> {
        let n = self.doc.page_count();
        let v: Vec<usize> = self.sel.iter().copied().filter(|&i| i < n).collect();
        if v.is_empty() {
            vec![self.current.min(n.saturating_sub(1))]
        } else {
            v
        }
    }

    pub fn select_only(&mut self, i: usize) {
        self.sel.clear();
        self.sel.insert(i);
        self.anchor = i;
    }

    pub fn set_zoom(&mut self, z: f32, now: f64) {
        let z = z.clamp(0.1, MAX_ZOOM);
        if (z - self.zoom).abs() > 1e-4 {
            // el visor recoloca el desplazamiento para que el centro de la vista no se mueva
            self.zoom_from.get_or_insert(self.zoom);
            self.zoom = z;
            self.zoom_changed_at = now;
        }
    }

    /// Descarta las imágenes en caché cuando el documento ha cambiado.
    pub fn sync_revision(&mut self) {
        if self.tex_rev != self.doc.revision {
            self.page_tex.clear();
            self.patches.clear();
            self.thumb_tex.clear();
            self.chars.clear();
            self.edit_geo.clear();
            self.sel_text = None;
            self.sel_area = None;
            self.drag = None;
            self.editing = None;
            self.text_blocks.clear();
            self.tex_rev = self.doc.revision;
        }
    }

    /// Caracteres de una página (se calculan una vez y se guardan).
    pub fn page_chars(&mut self, page: usize) -> std::rc::Rc<Vec<crate::engine::CharBox>> {
        if let Some(c) = self.chars.get(&page) {
            return c.clone();
        }
        let c = std::rc::Rc::new(self.doc.chars(page));
        self.chars.insert(page, c.clone());
        c
    }

    /// Rectángulos (en puntos de página) que cubren el texto seleccionado, uno por línea.
    pub fn selection_rects(&mut self) -> Vec<[f32; 4]> {
        let Some(sel) = self.sel_text else { return Vec::new() };
        let chars = self.page_chars(sel.page);
        let mut out: Vec<[f32; 4]> = Vec::new();
        for i in sel.range() {
            let Some(c) = chars.get(i) else { break };
            let r = c.r;
            if r[2] - r[0] <= 0.01 || r[3] - r[1] <= 0.01 {
                continue;
            }
            match out.last_mut() {
                // misma línea: se une al tramo anterior
                Some(l) if (r[1] + r[3]) / 2.0 > l[1] && (r[1] + r[3]) / 2.0 < l[3] && r[0] >= l[0] - 1.0 => {
                    *l = [l[0], l[1].min(r[1]), l[2].max(r[2]), l[3].max(r[3])];
                }
                _ => out.push(r),
            }
        }
        out
    }

    pub fn selected_text(&mut self) -> String {
        let Some(sel) = self.sel_text else { return String::new() };
        let chars = self.page_chars(sel.page);
        sel.range().filter_map(|i| chars.get(i)).map(|c| c.s.as_str()).collect()
    }

    /// Marcas de una página con sus zonas en coordenadas de pantalla.
    fn page_marks(&self, page: usize) -> Vec<MarkSel> {
        let Some(info) = self.doc.pages.get(page).copied() else { return Vec::new() };
        engine::marks(&self.doc.pdf, page)
            .into_iter()
            .map(|m| MarkSel {
                page,
                index: m.index,
                kind: m.kind,
                color: egui::Color32::from_rgb(m.color[0], m.color[1], m.color[2]),
                opacity: m.color[3] as f32 / 255.0,
                quads: m
                    .quads
                    .iter()
                    .map(|q| {
                        let (a, b) = (info.to_disp(q[0], q[1]), info.to_disp(q[2], q[3]));
                        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
                    })
                    .collect(),
                note: m.note,
                focus_note: false,
            })
            .collect()
    }

    /// Selecciona la marca que hay en ese punto de la página (la de más arriba si hay
    /// varias) o quita la selección. Devuelve si había una.
    pub fn select_mark_at(&mut self, page: usize, pt: (f32, f32)) -> bool {
        let hit = |m: &MarkSel| m.quads.iter().any(|q| pt.0 >= q[0] - 1.0 && pt.0 <= q[2] + 1.0 && pt.1 >= q[1] - 1.0 && pt.1 <= q[3] + 1.0);
        self.sel_mark = self.page_marks(page).into_iter().rev().find(hit);
        self.sel_mark.is_some()
    }

    /// Selecciona la última marca de la página (la recién creada o recién cambiada).
    pub fn select_last_mark(&mut self, page: usize) {
        self.sel_mark = self.page_marks(page).pop();
    }

    pub fn after_change(&mut self) {
        // las posiciones de las anotaciones pueden haber cambiado
        self.sel_mark = None;
        self.note_draft = None;
        let n = self.doc.page_count();
        self.sel.retain(|&i| i < n);
        self.current = self.current.min(n.saturating_sub(1));
        self.search.results.clear();
        self.search.searched = false;
    }
}

pub struct PageClip {
    pub bytes: Vec<u8>,
    pub count: usize,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub until: f64,
}

/// Datos de un archivo reciente para mostrarlo en la lista.
#[derive(Clone)]
pub struct RecentMeta {
    pub exists: bool,
    pub modified: String,
    pub size: String,
}

pub struct TestOpts {
    pub script: Option<PathBuf>,
    pub screenshot: Option<PathBuf>,
    pub actions: Vec<String>,
}

pub struct App {
    pub pdfium: Result<&'static pdfium_render::prelude::Pdfium, String>,
    pub docs: Vec<DocView>,
    pub active: Option<usize>,
    /// Pantalla «Unir PDF» (con sus archivos) y si es la que se está viendo.
    pub merge: Option<crate::merge::MergeState>,
    pub merge_active: bool,
    /// Pantalla «PDF a…» (opciones de la conversión) y si es la que se ve.
    pub conv: Option<crate::convscreen::ConvState>,
    pub conv_active: bool,
    /// Comprobación de versiones en marcha: (respuesta, la pidió el usuario).
    pub update_rx: Option<(std::sync::mpsc::Receiver<crate::update::Check>, bool)>,
    /// Conversión de formato en marcha.
    pub convert_rx: Option<std::sync::mpsc::Receiver<crate::convert::Done>>,
    /// Aviso de ayuda de la herramienta de dibujo elegida: se quita al soltar la herramienta.
    pub tool_hint: Option<String>,
    pub settings: Settings,
    pub pal: Palette,
    applied_dark: Option<bool>,
    pub cmds: Vec<Cmd>,
    pub clip: Option<PageClip>,
    pub toast: Option<Toast>,
    pub dialog: Option<Dialog>,
    pub ribbon: RibbonTab,
    pub home_nav: HomeNav,
    pub home_search: String,
    /// Grupo de herramientas que se ve en inicio (`None` = archivos recientes).
    pub home_group: Option<usize>,
    pub recent_meta: Vec<RecentMeta>,
    pub recent_meta_at: f64,
    pub logo: Option<TextureHandle>,
    pub symbol: Option<TextureHandle>,
    next_id: u64,
    /// La ventana debe cerrarse al terminar este fotograma.
    pub exit: bool,
    /// Ventana propia, para que los diálogos de archivo la bloqueen mientras están abiertos.
    pub hwnd: Option<raw_window_handle::RawWindowHandle>,
    last_title: String,
    pub fullscreen: bool,
    pub test: TestOpts,
    pub frame: u64,
    want_shot: bool,
    pub test_menu: bool,
    pub test_mark: bool,
    /// Trabajo de impresión en curso: su resultado llega por aquí.
    pub printing: Option<std::sync::mpsc::Receiver<Result<usize, String>>>,
    pub ocr: Option<crate::ocr::OcrRun>,
    /// Aspecto de las próximas formas.
    pub shape_style: crate::shapes::Style,
    pub shape_clip: Option<crate::shapes::Shape>,
    /// Guion de pruebas en marcha.
    pub script: Option<crate::script::Script>,
    pub test_ctx: Option<egui::Context>,
    /// Compresión en marcha: (resultado, documento).
    pub compressing: Option<(std::sync::mpsc::Receiver<Result<Vec<u8>, String>>, u64)>,
    /// Lectura del texto de una zona en marcha.
    pub area_ocr: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    /// Un diálogo pide cerrarse desde dentro de una de sus acciones.
    pub dialog_done: Option<bool>,
    /// Duración del último fotograma (lo anota la ventana; se usa en las pruebas).
    pub fmt: Format,
    pub frame_ms: f32,
    /// Partes del último fotograma en ms: interfaz, teselado y rasterizado.
    pub frame_parts: [f32; 3],
    frame_log: Vec<f32>,
    parts_sum: [f32; 3],
}

pub const MAX_ZOOM: f32 = 64.0;
const ZOOM_STEPS: [f32; 22] = [
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 64.0,
];

/// Envoltorio para pasar la ventana a los diálogos nativos.
struct Parent(raw_window_handle::RawWindowHandle);

impl raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // La ventana vive tanto como la aplicación.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

impl raw_window_handle::HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        #[cfg(windows)]
        {
            Ok(raw_window_handle::DisplayHandle::windows())
        }
        #[cfg(not(windows))]
        {
            Err(raw_window_handle::HandleError::NotSupported)
        }
    }
}

impl App {
    /// Diálogo de archivos ligado a la ventana: mientras está abierto no se puede usar la app.
    pub fn file_dialog(&self) -> rfd::FileDialog {
        let d = rfd::FileDialog::new();
        match self.hwnd {
            Some(h) => d.set_parent(&Parent(h)),
            None => d,
        }
    }

    pub fn new(
        ctx: &egui::Context,
        hwnd: Option<raw_window_handle::RawWindowHandle>,
        files: Vec<PathBuf>,
        settings: Settings,
        test: TestOpts,
    ) -> Self {
        theme::install_fonts(ctx);
        i18n::set(settings.lang);
        crate::notes::set_author(&settings.author);
        let script = test.script.as_deref().and_then(|p| match crate::script::Script::load(p) {
            Ok(s) => Some(s),
            Err(e) => {
                let _ = std::fs::write(p.with_extension("log"), format!("GUION: {e}"));
                None
            }
        });
        let mut app = App {
            pdfium: engine::init_pdfium(),
            docs: Vec::new(),
            active: None,
            merge: None,
            merge_active: false,
            conv: None,
            conv_active: false,
            update_rx: None,
            convert_rx: None,
            tool_hint: None,
            settings,
            pal: theme::palette(true),
            applied_dark: None,
            cmds: Vec::new(),
            clip: None,
            toast: None,
            dialog: None,
            ribbon: RibbonTab::Home,
            home_nav: HomeNav::Recent,
            home_search: String::new(),
            home_group: None,
            recent_meta: Vec::new(),
            recent_meta_at: -100.0,
            logo: None,
            symbol: None,
            next_id: 1,
            exit: false,
            hwnd,
            last_title: String::new(),
            fullscreen: false,
            test,
            frame: 0,
            want_shot: false,
            test_menu: false,
            test_mark: false,
            printing: None,
            ocr: None,
            shape_style: Default::default(),
            shape_clip: None,
            script,
            test_ctx: None,
            compressing: None,
            area_ocr: None,
            dialog_done: None,
            fmt: Format::default(),
            frame_ms: 0.0,
            frame_parts: [0.0; 3],
            frame_log: Vec::new(),
            parts_sum: [0.0; 3],
        };
        app.sync_theme(ctx);
        if let Err(e) = &app.pdfium {
            app.toast = Some(Toast {
                text: format!("{} ({e})", tr("No se encontró el motor PDF (pdfium.dll)", "PDF engine (pdfium.dll) not found")),
                error: true,
                until: f64::MAX,
            });
        }
        if !files.is_empty() {
            app.cmds.push(Cmd::OpenPaths(files));
        }
        // aviso de versiones nuevas (no en las pruebas)
        if app.settings.check_updates && !app.settings.volatile && app.test.screenshot.is_none() {
            app.start_update_check(ctx, false);
        }
        app
    }

    /// Pregunta a GitHub por la última versión, en otro hilo. `manual`: lo pidió el usuario
    /// (entonces también se avisa si ya está al día o si no hubo conexión).
    pub fn start_update_check(&mut self, ctx: &egui::Context, manual: bool) {
        if self.update_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::update::check());
            ctx.request_repaint();
        });
        self.update_rx = Some((rx, manual));
    }

    /// Recoge el resultado de la comprobación de versiones.
    fn poll_update(&mut self, ctx: &egui::Context) {
        use crate::update::Check;
        let Some((rx, manual)) = &self.update_rx else { return };
        let manual = *manual;
        let Ok(res) = rx.try_recv() else { return };
        self.update_rx = None;
        match res {
            Check::Newer(r) if manual || r.version != self.settings.skip_version => {
                if self.dialog.is_none() || manual {
                    self.dialog = Some(Dialog::Update(r));
                }
            }
            Check::Newer(_) => {}
            Check::UpToDate if manual => {
                self.say(ctx, format!("{} ({})", tr("Tienes la última versión", "You have the latest version"), crate::update::VERSION));
            }
            Check::Failed(e) if manual => {
                self.fail(ctx, format!("{} ({e})", tr("No se pudo comprobar si hay versiones nuevas", "Could not check for new versions")));
            }
            _ => {}
        }
    }

    pub fn is_dark(&self, ctx: &egui::Context) -> bool {
        match self.settings.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true),
        }
    }

    fn sync_theme(&mut self, ctx: &egui::Context) {
        let dark = self.is_dark(ctx);
        if self.applied_dark != Some(dark) {
            theme::apply(ctx, dark);
            self.pal = theme::palette(dark);
            self.applied_dark = Some(dark);
            self.logo = None;
            self.symbol = None;
        }
        if self.logo.is_none() {
            let (icon, sym): (&[u8], &[u8]) = if dark {
                (include_bytes!("../assets/icono-oscuro.svg"), include_bytes!("../assets/simbolo-oscuro.svg"))
            } else {
                (include_bytes!("../assets/icono-claro.svg"), include_bytes!("../assets/simbolo-claro.svg"))
            };
            self.logo = crate::svg_image(icon, 160).map(|i| ctx.load_texture("logo", i, egui::TextureOptions::LINEAR));
            self.symbol = crate::svg_image(sym, 160).map(|i| ctx.load_texture("symbol", i, egui::TextureOptions::LINEAR));
        }
    }

    pub fn cur(&self) -> Option<&DocView> {
        self.active.and_then(|i| self.docs.get(i))
    }

    pub fn cur_mut(&mut self) -> Option<&mut DocView> {
        match self.active {
            Some(i) => self.docs.get_mut(i),
            None => None,
        }
    }

    pub fn say(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        self.toast = Some(Toast { text: text.into(), error: false, until: ctx.input(|i| i.time) + 3.2 });
    }

    pub fn fail(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        self.toast = Some(Toast { text: text.into(), error: true, until: ctx.input(|i| i.time) + 6.0 });
    }

    // ---------- abrir / crear ----------

    fn add_doc(&mut self, doc: Doc) {
        let id = self.next_id;
        self.next_id += 1;
        self.docs.push(DocView::new(id, doc, &self.settings));
        self.active = Some(self.docs.len() - 1);
    }

    fn open_path(&mut self, ctx: &egui::Context, path: PathBuf, password: Option<String>) {
        let pdfium = match &self.pdfium {
            Ok(p) => *p,
            Err(_) => {
                self.fail(ctx, tr("No se puede abrir: falta pdfium.dll junto al programa", "Cannot open: pdfium.dll is missing next to the program"));
                return;
            }
        };
        if let Some(i) = self.docs.iter().position(|d| d.doc.path.as_deref() == Some(path.as_path())) {
            self.active = Some(i);
            return;
        }
        if engine::is_image(&path) {
            match engine::images_to_pdf(pdfium, std::slice::from_ref(&path)) {
                Ok(bytes) => {
                    let name = path
                        .file_stem()
                        .map(|s| format!("{}.pdf", s.to_string_lossy()))
                        .unwrap_or_else(|| "imagen.pdf".into());
                    match Doc::from_bytes(pdfium, bytes, None, name, None) {
                        Ok(mut d) => {
                            d.dirty = true;
                            self.add_doc(d);
                            self.settings.touch_recent(&path);
                            self.recent_meta_at = -100.0;
                            self.say(ctx, tr("Imagen convertida a PDF. Guárdala para conservarla.", "Image converted to PDF. Save it to keep it."));
                        }
                        Err(e) => self.fail(ctx, engine::err(e)),
                    }
                }
                Err(e) => self.fail(ctx, format!("{}: {e}", tr("No se pudo convertir la imagen", "Could not convert the image"))),
            }
            return;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.fail(ctx, format!("{}: {e}", engine::file_name(&path)));
                return;
            }
        };
        match Doc::from_bytes(pdfium, bytes, Some(path.clone()), engine::file_name(&path), password.clone()) {
            Ok(d) => {
                self.add_doc(d);
                self.settings.touch_recent(&path);
                self.recent_meta_at = -100.0;
            }
            Err(e) if engine::is_password_error(&e) => {
                self.dialog = Some(Dialog::Password { path, input: String::new(), wrong: password.is_some() });
            }
            Err(e) => self.fail(
                ctx,
                format!("{} «{}»: {}", tr("No se pudo abrir", "Could not open"), engine::file_name(&path), engine::err(e)),
            ),
        }
    }

    pub fn open_with_password(&mut self, ctx: &egui::Context, path: PathBuf, password: String) {
        self.open_path(ctx, path, Some(password));
    }

    /// Abre un PDF recién creado (convertido) en una pestaña nueva, sin guardar.
    pub fn open_new_pdf(&mut self, ctx: &egui::Context, bytes: Vec<u8>, name: String) {
        self.new_doc_from_bytes(ctx, bytes, name);
    }

    fn new_doc_from_bytes(&mut self, ctx: &egui::Context, bytes: Vec<u8>, name: String) {
        let Ok(pdfium) = &self.pdfium else { return };
        match Doc::from_bytes(pdfium, bytes, None, name, None) {
            Ok(mut d) => {
                d.dirty = true;
                self.add_doc(d);
            }
            Err(e) => self.fail(ctx, engine::err(e)),
        }
    }

    fn unique_name(&self, base: &str) -> String {
        let mut n = 1;
        loop {
            let name = if n == 1 { format!("{base}.pdf") } else { format!("{base} {n}.pdf") };
            if !self.docs.iter().any(|d| d.doc.name == name) {
                return name;
            }
            n += 1;
        }
    }

    fn pick_files(&self, images_only: bool, pdf_only: bool, dir: Option<&PathBuf>) -> Option<Vec<PathBuf>> {
        let mut d = self.file_dialog();
        if !images_only && !pdf_only {
            let mut all = vec!["pdf"];
            all.extend_from_slice(engine::IMAGE_EXTS);
            d = d.add_filter(tr("PDF e imágenes", "PDF and images"), &all);
        }
        if !images_only {
            d = d.add_filter("PDF", &["pdf"]);
        }
        if !pdf_only {
            d = d.add_filter(tr("Imágenes", "Images"), engine::IMAGE_EXTS);
        }
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.pick_files()
    }

    // ---------- guardar / cerrar ----------

    fn save(&mut self, ctx: &egui::Context, idx: usize, ask: bool) -> bool {
        self.save_in(ctx, idx, ask, None)
    }

    /// Guarda el documento; con `ask` pregunta dónde (empezando en `folder` si se indica).
    fn save_in(&mut self, ctx: &egui::Context, idx: usize, ask: bool, folder: Option<PathBuf>) -> bool {
        let Some(dv) = self.docs.get(idx) else { return false };
        let path = match (&dv.doc.path, ask) {
            (Some(p), false) => p.clone(),
            _ => {
                let mut d = self.file_dialog().add_filter("PDF", &["pdf"]).set_file_name(&dv.doc.name);
                let dir = folder.or_else(|| dv.doc.path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf()));
                if let Some(dir) = dir {
                    d = d.set_directory(dir);
                }
                match d.save_file() {
                    Some(mut p) => {
                        if p.extension().is_none() {
                            p.set_extension("pdf");
                        }
                        p
                    }
                    None => return false,
                }
            }
        };
        let Some(dv) = self.docs.get_mut(idx) else { return false };
        match dv.doc.save_to(&path) {
            Ok(()) => {
                self.settings.touch_recent(&path);
                self.recent_meta_at = -100.0;
                self.say(ctx, tr("Guardado", "Saved"));
                true
            }
            Err(e) => {
                self.fail(ctx, format!("{}: {e}", tr("No se pudo guardar", "Could not save")));
                false
            }
        }
    }

    pub fn save_and_close(&mut self, ctx: &egui::Context, idx: usize) {
        if self.save(ctx, idx, false) {
            self.close_now(idx);
        }
    }

    fn close_now(&mut self, idx: usize) {
        if idx >= self.docs.len() {
            return;
        }
        self.docs.remove(idx);
        self.active = match self.active {
            Some(a) if a == idx => {
                if self.docs.is_empty() {
                    None
                } else {
                    Some(idx.min(self.docs.len() - 1))
                }
            }
            Some(a) if a > idx => Some(a - 1),
            other => other,
        };
    }

    pub fn exit_now(&mut self, ctx: &egui::Context) {
        self.exit = true;
        ctx.request_repaint();
    }

    // ---------- páginas ----------

    /// Guarda en el PDF el comentario de marca que esté a medio escribir, conservando la
    /// marca que haya seleccionada.
    fn save_note(&mut self, ctx: &egui::Context) {
        let Some(dv) = self.cur_mut() else { return };
        let Some((page, index, text)) = dv.note_draft.take() else { return };
        let keep = dv.sel_mark.as_ref().map(|m| (m.page, m.index));
        let stored = engine::marks(&dv.doc.pdf, page).into_iter().find(|x| x.index == index).map(|x| x.note);
        if stored.is_none() || stored.as_deref() == Some(text.as_str()) {
            return;
        }
        if self.modify_cur(ctx, |_, pdf| engine::set_mark_note(pdf, page, index, &text)) {
            if let (Some(dv), Some((p, i))) = (self.cur_mut(), keep) {
                dv.sel_mark = dv.page_marks(p).into_iter().find(|x| x.index == i);
            }
        }
    }

    /// Guarda en el PDF el texto escrito en la ventana de la nota abierta, si cambió.
    fn save_note_pop(&mut self, ctx: &egui::Context) {
        let Some(dv) = self.cur_mut() else { return };
        let Some(pop) = dv.note_pop.clone() else { return };
        if pop.text == pop.saved {
            return;
        }
        match dv.doc.edit(|ed, _| crate::notes::set_text(ed, pop.page, pop.index, &pop.text)) {
            Ok(()) => {
                if let Some(p) = dv.note_pop.as_mut() {
                    p.saved = pop.text.clone();
                }
            }
            Err(e) => self.fail(ctx, e),
        }
    }

    fn modify_cur<F>(&mut self, ctx: &egui::Context, f: F) -> bool
    where
        F: FnOnce(&'static pdfium_render::prelude::Pdfium, &mut pdfium_render::prelude::PdfDocument<'static>) -> engine::Res<()>,
    {
        let Some(dv) = self.cur_mut() else { return false };
        match dv.doc.modify(f) {
            Ok(()) => {
                dv.after_change();
                true
            }
            Err(e) => {
                dv.after_change();
                self.fail(ctx, e);
                false
            }
        }
    }

    fn copy_pages(&mut self, ctx: &egui::Context) -> bool {
        let Some(dv) = self.cur() else { return false };
        let pages = dv.targets();
        match dv.doc.extract(&pages) {
            Ok(bytes) => {
                self.clip = Some(PageClip { bytes, count: pages.len() });
                self.shape_clip = None;
                // Marca en el portapapeles del sistema para que Ctrl+V llegue a la aplicación.
                ctx.copy_text("SlimePDF".into());
                true
            }
            Err(e) => {
                self.fail(ctx, e);
                false
            }
        }
    }

    fn insert_bytes_after_selection(&mut self, ctx: &egui::Context, bytes: Vec<u8>) -> Option<usize> {
        let dv = self.cur()?;
        let at = dv.targets().last().copied().unwrap_or(0) + 1;
        let mut added = 0usize;
        let ok = self.modify_cur(ctx, |pdfium, pdf| {
            added = engine::insert_pdf(pdfium, pdf, &bytes, at)?;
            Ok(())
        });
        if ok && added > 0 {
            if let Some(dv) = self.cur_mut() {
                dv.sel = (at..at + added).collect();
                dv.anchor = at;
                dv.goto_page = Some(at);
                dv.thumbs_follow = true;
            }
            Some(added)
        } else {
            None
        }
    }

    fn delete_targets(&mut self, ctx: &egui::Context) -> bool {
        let Some(dv) = self.cur() else { return false };
        let pages = dv.targets();
        if pages.len() >= dv.doc.page_count() {
            self.fail(ctx, tr("Un PDF necesita al menos una página", "A PDF needs at least one page"));
            return false;
        }
        let first = pages[0];
        let ok = self.modify_cur(ctx, |_, pdf| engine::delete_pages(pdf, &pages));
        if ok {
            if let Some(dv) = self.cur_mut() {
                let i = first.min(dv.doc.page_count().saturating_sub(1));
                dv.select_only(i);
                dv.goto_page = Some(i);
            }
        }
        ok
    }

    // ---------- órdenes ----------

    /// Cierra la sesión de edición en el sitio (si la hay) y guarda sus cambios en el documento.
    pub fn commit_session(&mut self, ctx: &egui::Context) {
        let Some(dv) = self.cur_mut() else { return };
        if dv.session.is_none() {
            return;
        }
        let res = dv.end_session();
        dv.after_change();
        if let Err(e) = res {
            self.fail(ctx, edit_error(&e));
        }
    }

    pub fn run(&mut self, ctx: &egui::Context, cmd: Cmd) {
        let now = ctx.input(|i| i.time);
        // Casi todas las órdenes necesitan el documento al día: antes se cierra la edición en curso.
        let keeps_session = matches!(
            cmd,
            Cmd::ZoomIn
                | Cmd::ZoomOut
                | Cmd::ZoomTo(_)
                | Cmd::SetFit(_)
                | Cmd::SetPageMode(_)
                | Cmd::ToggleProps
                | Cmd::ToggleFullscreen
                | Cmd::ToggleTheme
                | Cmd::Soon(..)
                | Cmd::CommitEdit
                | Cmd::CancelEdit
                | Cmd::ThumbSize(_)
                | Cmd::Fmt(_)
                | Cmd::MarkColor(..)
                | Cmd::MarkOpacity(_)
                | Cmd::MoveBlock(..)
                | Cmd::ResizeBlock(..)
                | Cmd::RotateBlock(..)
        );
        if !keeps_session {
            self.commit_session(ctx);
        }
        // lo que se está dibujando con el lápiz o escribiendo en un cuadro no se pierde
        if !keeps_session && !matches!(cmd, Cmd::Draw(_)) {
            self.flush_draw(ctx);
        }
        // al pasar a otra herramienta se suelta la de dibujo
        if matches!(cmd, Cmd::ToggleEditAll | Cmd::ToggleAddText | Cmd::MarkTool(_) | Cmd::ToggleNoteTool | Cmd::SetTool(_) | Cmd::Crop) {
            if let Some(dv) = self.cur_mut() {
                dv.drop_draw();
            }
        }
        match cmd {
            Cmd::Home => {
                self.active = None;
                self.merge_active = false;
                self.conv_active = false;
            }
            Cmd::Activate(i) => {
                if i < self.docs.len() {
                    self.active = Some(i);
                    self.merge_active = false;
                    self.conv_active = false;
                }
            }
            Cmd::MergeShow => {
                if self.merge.is_some() {
                    self.active = None;
                    self.merge_active = true;
                    self.conv_active = false;
                }
            }
            Cmd::ConvShow => {
                if self.conv.is_some() {
                    self.active = None;
                    self.conv_active = true;
                    self.merge_active = false;
                }
            }
            Cmd::ConvClose => self.conv_close(),
            Cmd::ConvPick => self.conv_pick(ctx),
            Cmd::ConvRun => self.conv_run(ctx),
            Cmd::MergeAdd => {
                let Ok(pdfium) = &self.pdfium else { return };
                let pdfium = *pdfium;
                if let Some(files) = self.pick_files(false, false, None) {
                    let bad = self.merge.get_or_insert_with(Default::default).add(ctx, pdfium, files);
                    self.active = None;
                    self.merge_active = true;
                    self.conv_active = false;
                    if let Some(e) = bad.first() {
                        self.fail(ctx, format!("{} ({e})", tr("Algún archivo no se pudo abrir", "Some file could not be opened")));
                    }
                }
            }
            Cmd::MergeRun => {
                let Ok(pdfium) = &self.pdfium else { return };
                let pdfium = *pdfium;
                let Some(st) = &self.merge else { return };
                let list: Vec<(PathBuf, i32)> = st.items.iter().map(|i| (i.path.clone(), i.rot)).collect();
                match crate::merge::combine(pdfium, &list) {
                    Ok(bytes) => {
                        self.merge = None;
                        self.merge_active = false;
                        let name = self.unique_name(tr("Combinado", "Combined"));
                        self.new_doc_from_bytes(ctx, bytes, name);
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::MergeClose => {
                self.merge = None;
                self.merge_active = false;
            }
            // se resuelven dentro de la pantalla de unir
            Cmd::MergeZoom(_) | Cmd::MergeRemove(_) => {}
            Cmd::OpenDialog => {
                if let Some(files) = self.pick_files(false, false, None) {
                    self.run(ctx, Cmd::OpenPaths(files));
                }
            }
            Cmd::OpenIn(dir) => {
                if let Some(files) = self.pick_files(false, false, Some(&dir)) {
                    self.run(ctx, Cmd::OpenPaths(files));
                }
            }
            Cmd::OpenFor(tab) => {
                if let Some(files) = self.pick_files(false, false, None) {
                    let before = self.docs.len();
                    self.run(ctx, Cmd::OpenPaths(files));
                    if self.docs.len() > before || self.active.is_some() {
                        self.ribbon = tab;
                    }
                }
            }
            Cmd::OpenThen(next) => {
                if let Some(files) = self.pick_files(false, false, None) {
                    self.run(ctx, Cmd::OpenPaths(files));
                    if self.active.is_some() {
                        // la censura y la contraseña están en Proteger; lo demás, en Editar
                        self.ribbon = match &*next {
                            Cmd::Draw(_) | Cmd::Tool(crate::toolsui::ToolCmd::Protect | crate::toolsui::ToolCmd::Unlock) => RibbonTab::Protect,
                            Cmd::Tool(crate::toolsui::ToolCmd::Split) => RibbonTab::Organize,
                            Cmd::Tool(crate::toolsui::ToolCmd::Compress) => RibbonTab::Tools,
                            _ => RibbonTab::Edit,
                        };
                        self.cmds.push(*next);
                    }
                }
            }
            Cmd::OpenPaths(files) => {
                for f in files {
                    self.open_path(ctx, f, None);
                }
            }
            Cmd::CreateFromImages => {
                let Ok(pdfium) = &self.pdfium else { return };
                let pdfium = *pdfium;
                if let Some(files) = self.pick_files(true, false, None) {
                    match engine::images_to_pdf(pdfium, &files) {
                        Ok(bytes) => {
                            let base = files[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "imagenes".into());
                            let name = self.unique_name(&base);
                            self.new_doc_from_bytes(ctx, bytes, name);
                        }
                        Err(e) => self.fail(ctx, e),
                    }
                }
            }
            Cmd::CreateBlank => {
                let Ok(pdfium) = &self.pdfium else { return };
                match engine::blank_pdf(pdfium) {
                    Ok(bytes) => {
                        let name = self.unique_name(tr("Sin título", "Untitled"));
                        self.new_doc_from_bytes(ctx, bytes, name);
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            // «Unir PDF»: primero la pantalla de unir, para ver los archivos y ordenarlos a mano
            Cmd::MergeStart => {
                if self.merge.is_some() {
                    self.run(ctx, Cmd::MergeShow);
                }
                self.run(ctx, Cmd::MergeAdd);
            }
            Cmd::Combine => {
                let Ok(pdfium) = &self.pdfium else { return };
                let pdfium = *pdfium;
                if let Some(files) = self.pick_files(false, false, None) {
                    if files.len() < 2 {
                        self.say(ctx, tr("Elige dos o más archivos para combinarlos", "Pick two or more files to combine"));
                        return;
                    }
                    match engine::combine(pdfium, &files) {
                        Ok(bytes) => {
                            let name = self.unique_name(tr("Combinado", "Combined"));
                            self.new_doc_from_bytes(ctx, bytes, name);
                        }
                        Err(e) => self.fail(ctx, e),
                    }
                }
            }
            Cmd::Save => {
                if let Some(i) = self.active {
                    self.save(ctx, i, false);
                }
            }
            Cmd::SaveAs => {
                if let Some(i) = self.active {
                    self.save(ctx, i, true);
                }
            }
            Cmd::CloseTab(i) => {
                if self.docs.get(i).map(|d| d.doc.dirty).unwrap_or(false) {
                    self.active = Some(i);
                    self.dialog = Some(Dialog::ConfirmClose(i));
                } else {
                    self.close_now(i);
                }
            }
            Cmd::CloseTabForce(i) => self.close_now(i),
            Cmd::Undo | Cmd::Redo => {
                let undo = matches!(cmd, Cmd::Undo);
                if let Some(dv) = self.cur_mut() {
                    let r = if undo { dv.doc.undo() } else { dv.doc.redo() };
                    dv.after_change();
                    if let Err(e) = r {
                        self.fail(ctx, e);
                    }
                }
            }
            Cmd::ZoomIn | Cmd::ZoomOut => {
                let zin = matches!(cmd, Cmd::ZoomIn);
                if let Some(dv) = self.cur_mut() {
                    let z = dv.zoom;
                    let next = if zin {
                        ZOOM_STEPS.iter().copied().find(|&s| s > z + 0.005).unwrap_or(MAX_ZOOM)
                    } else {
                        ZOOM_STEPS.iter().rev().copied().find(|&s| s < z - 0.005).unwrap_or(0.1)
                    };
                    dv.fit = Fit::None;
                    dv.set_zoom(next, now);
                }
            }
            Cmd::ZoomTo(z) => {
                if let Some(dv) = self.cur_mut() {
                    dv.fit = Fit::None;
                    dv.set_zoom(z, now);
                }
            }
            Cmd::SetFit(f) => {
                if let Some(dv) = self.cur_mut() {
                    dv.fit = f;
                    if f == Fit::None {
                        dv.set_zoom(1.0, now);
                    }
                }
            }
            Cmd::SetPageMode(m) => {
                if let Some(dv) = self.cur_mut() {
                    dv.page_mode = m;
                    // se sigue viendo la misma página
                    dv.goto_page = Some(dv.current);
                }
            }
            Cmd::GoToPage(i) => {
                if let Some(dv) = self.cur_mut() {
                    let i = i.min(dv.doc.page_count().saturating_sub(1));
                    dv.goto_page = Some(i);
                    dv.thumbs_follow = true;
                }
            }
            Cmd::SetTool(t) => {
                if let Some(dv) = self.cur_mut() {
                    dv.tool = t;
                }
            }
            Cmd::ToggleSide(s) => {
                if let Some(dv) = self.cur_mut() {
                    dv.side = if dv.side == Some(s) { None } else { Some(s) };
                    if dv.side == Some(Side::Search) {
                        dv.search.focus = true;
                    }
                    if dv.side == Some(Side::Thumbs) {
                        dv.thumbs_follow = true;
                    }
                }
            }
            Cmd::ToggleProps => {
                if let Some(dv) = self.cur_mut() {
                    dv.show_props = !dv.show_props;
                }
            }
            Cmd::ToggleEditAll => {
                if let Some(dv) = self.cur_mut() {
                    dv.edit_all = !dv.edit_all;
                    dv.add_text = false;
                    dv.mark_tool = None;
                    dv.sel_text = None;
                    dv.sel_area = None;
                    dv.editing = None;
                    if dv.edit_all {
                        dv.tool = Tool::Select;
                        dv.show_props = true;
                    }
                    let on = dv.edit_all;
                    if on {
                        self.fmt.reset_text();
                        self.say(ctx, tr("Modo edición: haz clic en un texto para escribir, arrastra para seleccionar o agarra el borde de un bloque para moverlo.", "Edit mode: click text to type, drag to select, or grab a block's border to move it."));
                    }
                }
            }
            Cmd::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            Cmd::RotatePages(q) => {
                if let Some(dv) = self.cur() {
                    let pages = dv.targets();
                    self.modify_cur(ctx, |_, pdf| engine::rotate_pages(pdf, &pages, q));
                }
            }
            Cmd::DeletePages => {
                self.delete_targets(ctx);
            }
            Cmd::CopyPages => {
                if self.copy_pages(ctx) {
                    let n = self.clip.as_ref().map(|c| c.count).unwrap_or(0);
                    self.say(ctx, format!("{n} {}", tr("página(s) copiada(s)", "page(s) copied")));
                }
            }
            Cmd::CutPages => {
                let Some(dv) = self.cur() else { return };
                if dv.targets().len() >= dv.doc.page_count() {
                    self.fail(ctx, tr("Un PDF necesita al menos una página", "A PDF needs at least one page"));
                    return;
                }
                if self.copy_pages(ctx) {
                    self.delete_targets(ctx);
                }
            }
            Cmd::PastePages => {
                if self.cur().is_none() || self.paste_shape(ctx) {
                    return;
                }
                match self.clip.as_ref().map(|c| c.bytes.clone()) {
                    Some(bytes) => {
                        if let Some(n) = self.insert_bytes_after_selection(ctx, bytes) {
                            self.say(ctx, format!("{n} {}", tr("página(s) pegada(s)", "page(s) pasted")));
                        }
                    }
                    None => self.say(ctx, tr("No hay páginas copiadas", "No pages copied")),
                }
            }
            Cmd::InsertBlank => {
                let Some(dv) = self.cur() else { return };
                let at = dv.targets().last().copied().unwrap_or(0) + 1;
                let info = dv.doc.pages[(at - 1).min(dv.doc.page_count() - 1)];
                if self.modify_cur(ctx, |_, pdf| engine::insert_blank(pdf, at, info.w, info.h)) {
                    if let Some(dv) = self.cur_mut() {
                        dv.select_only(at);
                        dv.goto_page = Some(at);
                        dv.thumbs_follow = true;
                    }
                }
            }
            Cmd::InsertFromFile => {
                let Ok(pdfium) = &self.pdfium else { return };
                let pdfium = *pdfium;
                if self.cur().is_none() {
                    return;
                }
                if let Some(files) = self.pick_files(false, false, None) {
                    match engine::combine(pdfium, &files) {
                        Ok(bytes) => {
                            self.insert_bytes_after_selection(ctx, bytes);
                        }
                        Err(e) => self.fail(ctx, e),
                    }
                }
            }
            Cmd::ReplacePages => {
                let Ok(pdfium) = &self.pdfium else { return };
                let pdfium = *pdfium;
                let Some(dv) = self.cur() else { return };
                let pages = dv.targets();
                if let Some(files) = self.pick_files(false, false, None) {
                    match engine::combine(pdfium, &files) {
                        Ok(bytes) => {
                            let at = pages[0];
                            let mut added = 0;
                            let ok = self.modify_cur(ctx, |pdfium, pdf| {
                                engine::delete_pages(pdf, &pages)?;
                                added = engine::insert_pdf(pdfium, pdf, &bytes, at)?;
                                Ok(())
                            });
                            if ok {
                                if let Some(dv) = self.cur_mut() {
                                    dv.sel = (at..at + added).collect();
                                    dv.anchor = at;
                                    dv.goto_page = Some(at);
                                }
                            }
                        }
                        Err(e) => self.fail(ctx, e),
                    }
                }
            }
            Cmd::ExtractPages => {
                let Some(dv) = self.cur() else { return };
                let pages = dv.targets();
                match dv.doc.extract(&pages) {
                    Ok(bytes) => {
                        let stem = dv.doc.name.trim_end_matches(".pdf").to_string();
                        let name = self.unique_name(&format!("{stem} - {}", tr("extracto", "extract")));
                        self.new_doc_from_bytes(ctx, bytes, name);
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::ExtractImage => {
                let Some(dv) = self.cur() else { return };
                let page = dv.targets()[0];
                let stem = dv.doc.name.trim_end_matches(".pdf").to_string();
                let Some(path) = self.file_dialog()
                    .add_filter("PNG", &["png"])
                    .add_filter("JPEG", &["jpg"])
                    .set_file_name(format!("{stem} - {}.png", page + 1))
                    .save_file()
                else {
                    return;
                };
                let w = (dv.doc.pages[page].w * 200.0 / 72.0) as u32;
                let res = dv
                    .doc
                    .render_rgba(page, w)
                    .ok_or_else(|| "render".to_string())
                    .and_then(|img| save_image(&img, &path));
                match res {
                    Ok(()) => self.say(ctx, tr("Imagen guardada", "Image saved")),
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::MovePages(target) => {
                let Some(dv) = self.cur() else { return };
                let pages = dv.targets();
                let n = dv.doc.page_count();
                if pages.len() >= n {
                    return;
                }
                // Si la selección ya está junta en el destino, no hay nada que mover.
                let contiguous = pages.windows(2).all(|w| w[1] == w[0] + 1);
                if contiguous && target >= pages[0] && target <= pages[pages.len() - 1] + 1 {
                    return;
                }
                let bytes = match dv.doc.extract(&pages) {
                    Ok(b) => b,
                    Err(e) => {
                        self.fail(ctx, e);
                        return;
                    }
                };
                let at = target - pages.iter().filter(|&&p| p < target).count();
                let count = pages.len();
                let ok = self.modify_cur(ctx, |pdfium, pdf| {
                    engine::delete_pages(pdf, &pages)?;
                    engine::insert_pdf(pdfium, pdf, &bytes, at)?;
                    Ok(())
                });
                if ok {
                    if let Some(dv) = self.cur_mut() {
                        dv.sel = (at..at + count).collect();
                        dv.anchor = at;
                    }
                }
            }
            Cmd::ThumbSize(w) => {
                let w = w.clamp(90.0, 320.0);
                self.settings.thumb_w = w;
                if let Some(dv) = self.cur_mut() {
                    dv.thumb_w = w;
                    dv.thumbs_follow = true;
                }
                self.settings.save();
            }
            Cmd::ExportImages => {
                let Some(dv) = self.cur() else { return };
                let Some(dir) = self.file_dialog().pick_folder() else { return };
                let stem = dv.doc.name.trim_end_matches(".pdf").to_string();
                let mut done = 0;
                let mut error = None;
                for i in 0..dv.doc.page_count() {
                    let w = (dv.doc.pages[i].w * 200.0 / 72.0) as u32;
                    let path = dir.join(format!("{stem} - {:03}.png", i + 1));
                    match dv.doc.render_rgba(i, w).ok_or_else(|| "render".to_string()).and_then(|img| save_image(&img, &path)) {
                        Ok(()) => done += 1,
                        Err(e) => {
                            error = Some(e);
                            break;
                        }
                    }
                }
                match error {
                    None => self.say(ctx, format!("{done} {}", tr("imágenes guardadas", "images saved"))),
                    Some(e) => self.fail(ctx, e),
                }
            }
            Cmd::ExportText => {
                let Some(dv) = self.cur() else { return };
                let stem = dv.doc.name.trim_end_matches(".pdf").to_string();
                let Some(path) = self.file_dialog()
                    .add_filter(tr("Texto", "Text"), &["txt"])
                    .set_file_name(format!("{stem}.txt"))
                    .save_file()
                else {
                    return;
                };
                let mut out = String::new();
                for i in 0..dv.doc.page_count() {
                    out.push_str(&dv.doc.page_text(i));
                    out.push_str("\r\n\r\n");
                }
                match std::fs::write(&path, out) {
                    Ok(()) => self.say(ctx, tr("Texto guardado", "Text saved")),
                    Err(e) => self.fail(ctx, e.to_string()),
                }
            }
            Cmd::CopyText => {
                if let Some(dv) = self.cur_mut() {
                    let text = dv.selected_text();
                    if !text.is_empty() {
                        ctx.copy_text(text);
                        self.say(ctx, tr("Texto copiado", "Text copied"));
                    }
                }
            }
            Cmd::SelectAllText => {
                if let Some(dv) = self.cur_mut() {
                    let page = dv.current;
                    let n = dv.page_chars(page).len();
                    dv.sel_area = None;
                    dv.sel_text = (n > 0).then_some(TextSel { page, a: 0, b: n - 1 });
                }
            }
            Cmd::Deselect => {
                if let Some(dv) = self.cur_mut() {
                    dv.sel_text = None;
                    dv.sel_area = None;
                    dv.sel_mark = None;
                }
            }
            Cmd::MarkLive(v) => {
                if let Some(m) = self.cur_mut().and_then(|dv| dv.sel_mark.as_mut()) {
                    m.opacity = v.clamp(0.1, 1.0);
                }
            }
            Cmd::MarkEdit(c, opacity) => {
                // el comentario a medio escribir se guarda antes: la marca se va a rehacer
                self.save_note(ctx);
                let Some(m) = self.cur().and_then(|dv| dv.sel_mark.clone()) else { return };
                let opacity = opacity.clamp(0.1, 1.0);
                let color = pdfium_render::prelude::PdfColor::new(c.r(), c.g(), c.b(), (opacity * 255.0).round() as u8);
                if self.modify_cur(ctx, |_, pdf| engine::recolor_mark(pdf, m.page, m.index, color)) {
                    if let Some(dv) = self.cur_mut() {
                        dv.select_last_mark(m.page);
                    }
                    // y queda como color de las próximas marcas de ese tipo
                    self.fmt.mark_colors[mark_index(m.kind)] = c;
                    self.fmt.mark_opacity = opacity;
                }
            }
            Cmd::MarkNoteLive(text) => {
                if let Some(dv) = self.cur_mut() {
                    if let Some(m) = dv.sel_mark.as_mut() {
                        m.note = text.clone();
                        dv.note_draft = Some((m.page, m.index, text));
                    }
                }
            }
            Cmd::MarkNote => self.save_note(ctx),
            Cmd::MarkNoteFocus(on) => {
                if let Some(dv) = self.cur_mut() {
                    if on {
                        dv.show_props = true;
                    }
                    if let Some(m) = dv.sel_mark.as_mut() {
                        m.focus_note = on;
                    }
                }
            }
            Cmd::MarkCopy => {
                let Some(dv) = self.cur_mut() else { return };
                let Some(m) = dv.sel_mark.clone() else { return };
                let chars = dv.page_chars(m.page);
                // los caracteres cuyo centro cae dentro de alguna zona de la marca
                let inside = |c: &crate::engine::CharBox| {
                    let (x, y) = ((c.r[0] + c.r[2]) / 2.0, (c.r[1] + c.r[3]) / 2.0);
                    m.quads.iter().any(|q| x >= q[0] - 0.5 && x <= q[2] + 0.5 && y >= q[1] - 0.5 && y <= q[3] + 0.5)
                };
                let text: String = chars.iter().filter(|c| inside(c)).map(|c| c.s.as_str()).collect();
                if !text.trim().is_empty() {
                    ctx.copy_text(text);
                    self.say(ctx, tr("Texto copiado", "Text copied"));
                }
            }
            Cmd::AddNote(page, pt) => {
                self.save_note_pop(ctx);
                let Some(dv) = self.cur_mut() else { return };
                let Some(info) = dv.doc.pages.get(page).copied() else { return };
                let at = info.to_pdf(pt.0, pt.1);
                match dv.doc.edit(|ed, _| crate::notes::add(ed, page, at, crate::objects::NOTE_YELLOW, "")) {
                    Ok(index) => {
                        dv.note_tool = false;
                        dv.sel_note = Some((page, index));
                        dv.note_pop = Some(crate::objects::NotePop::new(page, index, crate::notes::Kind::Note, String::new()));
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::NoteOnSelection => {
                self.run(ctx, Cmd::Markup(crate::engine::Markup::Highlight));
                if let Some(m) = self.cur().and_then(|dv| dv.sel_mark.clone()) {
                    self.run(ctx, Cmd::NoteOpen(m.page, m.index));
                }
            }
            Cmd::NoteOpen(page, index) => {
                self.save_note_pop(ctx);
                let Some(dv) = self.cur_mut() else { return };
                let Some(n) = dv.notes().get(page).and_then(|v| v.iter().find(|n| n.index == index).cloned()) else { return };
                match n.kind {
                    crate::notes::Kind::Note => dv.sel_note = Some((page, index)),
                    crate::notes::Kind::Shape => dv.sel_shape = Some((page, index)),
                    _ => {}
                }
                dv.note_pop = Some(crate::objects::NotePop::new(page, index, n.kind, n.text));
            }
            Cmd::NoteSave => self.save_note_pop(ctx),
            Cmd::NoteClose => {
                self.save_note_pop(ctx);
                if let Some(dv) = self.cur_mut() {
                    dv.note_pop = None;
                }
            }
            Cmd::NoteReply => {
                self.save_note_pop(ctx);
                let Some(dv) = self.cur_mut() else { return };
                let Some(pop) = dv.note_pop.clone() else { return };
                let text = pop.reply.trim().to_string();
                if text.is_empty() {
                    return;
                }
                match dv.doc.edit(|ed, _| crate::notes::add_reply(ed, pop.page, pop.index, &text)) {
                    Ok(()) => {
                        if let Some(p) = dv.note_pop.as_mut() {
                            p.reply.clear();
                        }
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::NoteColor(c) => {
                let Some(dv) = self.cur_mut() else { return };
                let target = match &dv.note_pop {
                    Some(p) if p.kind == crate::notes::Kind::Note => Some((p.page, p.index)),
                    _ => dv.sel_note,
                };
                if let Some((page, index)) = target {
                    if let Err(e) = dv.doc.edit(|ed, _| crate::notes::set_color(ed, page, index, c)) {
                        self.fail(ctx, e);
                    }
                }
            }
            Cmd::NoteMove(page, index, pt) => {
                let Some(dv) = self.cur_mut() else { return };
                let Some(info) = dv.doc.pages.get(page).copied() else { return };
                let at = info.to_pdf(pt.0, pt.1);
                if let Err(e) = dv.doc.edit(|ed, _| crate::notes::move_to(ed, page, index, at)) {
                    self.fail(ctx, e);
                }
            }
            Cmd::NoteDelete(page, index) => {
                let Some(dv) = self.cur_mut() else { return };
                // lo escrito en esa nota ya no hace falta guardarlo
                if dv.note_pop.as_ref().map(|p| (p.page, p.index)) == Some((page, index)) {
                    dv.note_pop = None;
                }
                match dv.doc.edit(|ed, _| crate::notes::delete(ed, page, index)) {
                    Ok(()) => {
                        dv.sel_note = None;
                        dv.note_pop = None;
                        dv.after_change();
                    }
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::ToggleAnnots => {
                if let Some(dv) = self.cur_mut() {
                    dv.doc.show_annots = !dv.doc.show_annots;
                    // las páginas se vuelven a dibujar con o sin comentarios
                    dv.page_tex.clear();
                    dv.patches.clear();
                    dv.thumb_tex.clear();
                    if !dv.doc.show_annots {
                        dv.sel_note = None;
                        dv.sel_mark = None;
                        dv.note_pop = None;
                    }
                }
            }
            Cmd::ToggleNoteTool => {
                if let Some(dv) = self.cur_mut() {
                    dv.note_tool = !dv.note_tool;
                    if dv.note_tool {
                        dv.mark_tool = None;
                        dv.add_text = false;
                        dv.tool = Tool::Select;
                        self.say(ctx, tr("Haz clic donde quieras poner la nota.", "Click where you want to place the note."));
                    }
                }
            }
            Cmd::ImageCopy => {
                let Some(dv) = self.cur() else { return };
                let Some(s) = dv.sel_image.clone() else { return };
                let img = dv.doc.image_pixels(s.page, s.pdf).or_else(|| dv.doc.render_area(s.page, s.disp, 200.0));
                match img {
                    Some(img) => {
                        let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                        ctx.output_mut(|o| o.commands.push(egui::OutputCommand::CopyImage(ci)));
                        self.say(ctx, tr("Imagen copiada", "Image copied"));
                    }
                    None => self.fail(ctx, tr("No se pudo leer la imagen", "Could not read the image")),
                }
            }
            Cmd::ImageSave => {
                let Some(dv) = self.cur() else { return };
                let Some(s) = dv.sel_image.clone() else { return };
                let stem = dv.doc.name.trim_end_matches(".pdf").to_string();
                let Some(path) = self.file_dialog().add_filter("PNG", &["png"]).add_filter("JPEG", &["jpg"]).set_file_name(format!("{stem} - {}.png", tr("imagen", "image"))).save_file() else {
                    return;
                };
                let img = dv.doc.image_pixels(s.page, s.pdf).or_else(|| dv.doc.render_area(s.page, s.disp, 200.0));
                match img.ok_or_else(|| "render".to_string()).and_then(|img| save_image(&img, &path)) {
                    Ok(()) => self.say(ctx, tr("Imagen guardada", "Image saved")),
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::ImageEdit => {
                let keep = self.cur().and_then(|dv| dv.sel_image.clone());
                if !self.cur().map(|dv| dv.edit_all).unwrap_or(true) {
                    self.run(ctx, Cmd::ToggleEditAll);
                }
                if let Some(dv) = self.cur_mut() {
                    dv.sel_image = keep;
                }
            }
            Cmd::ImageSet(from, to) => {
                if self.cur().map(|dv| dv.session.is_some()).unwrap_or(false) {
                    self.commit_session(ctx);
                }
                let Some(dv) = self.cur_mut() else { return };
                let Some(s) = dv.sel_image.clone() else { return };
                let Some(info) = dv.doc.pages.get(s.page).copied() else { return };
                let (a, b) = (info.rect_to_pdf(from), info.rect_to_pdf(to));
                let f = |r: [f32; 4]| [r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64];
                match dv.doc.edit(|ed, std| ed.transform_image(s.page, s.op, f(a), f(b), std)) {
                    // la imagen sigue seleccionada en su sitio nuevo (se vuelve a buscar por la caja)
                    Ok(()) => dv.sel_image = Some(crate::objects::ImgSel { page: s.page, op: s.op, pdf: b, disp: to }),
                    Err(e) => self.fail(ctx, edit_error(&e)),
                }
            }
            Cmd::ImageDelete => {
                if self.cur().map(|dv| dv.session.is_some()).unwrap_or(false) {
                    self.commit_session(ctx);
                }
                let Some(dv) = self.cur_mut() else { return };
                let Some(s) = dv.sel_image.take() else { return };
                if let Err(e) = dv.doc.edit(|ed, std| ed.delete_image(s.page, s.op, std)) {
                    self.fail(ctx, edit_error(&e));
                }
            }
            Cmd::MarkDelete => {
                let Some(m) = self.cur().and_then(|dv| dv.sel_mark.clone()) else { return };
                self.modify_cur(ctx, |_, pdf| engine::delete_mark(pdf, m.page, m.index));
            }
            Cmd::MarkColor(kind, c) => self.fmt.mark_colors[mark_index(kind)] = c,
            Cmd::MarkOpacity(v) => self.fmt.mark_opacity = v.clamp(0.1, 1.0),
            Cmd::MarkOn(kind) => {
                let Some(dv) = self.cur() else { return };
                if dv.sel_text.is_some() {
                    self.cmds.push(Cmd::Markup(kind));
                } else if dv.mark_tool != Some(kind) {
                    self.run(ctx, Cmd::MarkTool(kind));
                }
            }
            Cmd::MarkTool(kind) => {
                if let Some(dv) = self.cur_mut() {
                    // con texto ya seleccionado se marca directamente
                    if dv.sel_text.is_some() {
                        self.cmds.push(Cmd::Markup(kind));
                        return;
                    }
                    dv.mark_tool = if dv.mark_tool == Some(kind) { None } else { Some(kind) };
                    dv.edit_all = false;
                    dv.add_text = false;
                    dv.editing = None;
                    if dv.mark_tool.is_some() {
                        dv.tool = Tool::Select;
                        self.say(ctx, tr("Arrastra sobre el texto para marcarlo. Pulsa Esc para terminar.", "Drag over text to mark it. Press Esc to finish."));
                    }
                }
            }
            Cmd::Markup(kind) => {
                use crate::engine::Markup as K;
                let Some(dv) = self.cur_mut() else { return };
                let Some(sel) = dv.sel_text else {
                    self.say(ctx, tr("Selecciona antes el texto que quieres marcar", "Select the text you want to mark first"));
                    return;
                };
                let rects = dv.selection_rects();
                let Some(info) = dv.doc.pages.get(sel.page).copied() else { return };
                let rects: Vec<[f32; 4]> = rects.into_iter().map(|r| info.rect_to_pdf(r)).collect();
                let c = self.fmt.mark_colors[match kind {
                    K::Highlight => 0,
                    K::Underline => 1,
                    K::Strikeout => 2,
                    K::Squiggly => 3,
                }];
                let alpha = (self.fmt.mark_opacity.clamp(0.05, 1.0) * 255.0).round() as u8;
                let color = pdfium_render::prelude::PdfColor::new(c.r(), c.g(), c.b(), alpha);
                if self.modify_cur(ctx, |_, pdf| engine::add_markup(pdf, sel.page, kind, &rects, color)) {
                    // la marca nueva queda seleccionada: su color y opacidad se cambian en Propiedades
                    if let Some(dv) = self.cur_mut() {
                        dv.sel_text = None;
                        dv.select_last_mark(sel.page);
                    }
                }
            }
            Cmd::EraseArea => {
                let Some(dv) = self.cur_mut() else { return };
                let Some((page, r)) = dv.sel_area else { return };
                let Some(info) = dv.doc.pages.get(page).copied() else { return };
                let pr = info.rect_to_pdf(r);
                let res = dv.doc.edit(|ed, std| ed.erase(page, [pr[0] as f64, pr[1] as f64, pr[2] as f64, pr[3] as f64], std));
                dv.after_change();
                match res {
                    Ok(0) => {}
                    Ok(n) => self.say(ctx, format!("{n} {}", tr("elementos borrados", "items erased"))),
                    Err(e) if e == "nothing" => self.say(ctx, tr("No hay nada que borrar en esa zona", "There is nothing to erase in that area")),
                    Err(e) => self.fail(ctx, edit_error(&e)),
                }
            }
            Cmd::SaveAreaImage => {
                let Some(dv) = self.cur() else { return };
                let Some((page, r)) = dv.sel_area else { return };
                let stem = dv.doc.name.trim_end_matches(".pdf").to_string();
                let Some(path) = self.file_dialog().add_filter("PNG", &["png"]).add_filter("JPEG", &["jpg"]).set_file_name(format!("{stem} - {}.png", tr("recorte", "clip"))).save_file() else {
                    return;
                };
                match dv.doc.render_area(page, r, 200.0).ok_or_else(|| "render".to_string()).and_then(|img| save_image(&img, &path)) {
                    Ok(()) => self.say(ctx, tr("Imagen guardada", "Image saved")),
                    Err(e) => self.fail(ctx, e),
                }
            }
            Cmd::ToggleAddText => {
                if let Some(dv) = self.cur_mut() {
                    dv.add_text = !dv.add_text;
                    dv.edit_all = false;
                    dv.mark_tool = None;
                    dv.sel_text = None;
                    dv.sel_area = None;
                    dv.editing = None;
                    if dv.add_text {
                        dv.tool = Tool::Select;
                        dv.show_props = true;
                        self.say(ctx, tr("Haz clic donde quieras escribir. Intro pasa a otra línea; haz clic fuera para terminar.", "Click where you want to type. Enter starts a new line; click outside to finish."));
                    }
                }
            }
            Cmd::CancelEdit => {
                if let Some(dv) = self.cur_mut() {
                    dv.editing = None;
                }
            }
            Cmd::CommitEdit => {
                self.commit_session(ctx);
                let style = self.fmt.new_text_style();
                let Some(dv) = self.cur_mut() else { return };
                // ¿había un clic pendiente en otro párrafo? se abre ahí la sesión nueva
                if let Some((page, pt)) = dv.pending_start.take() {
                    if let Err(e) = dv.start_session(page, pt, now) {
                        self.fail(ctx, edit_error(&e));
                        return;
                    }
                }
                // texto nuevo («Añadir texto»)
                let Some(dv) = self.cur_mut() else { return };
                let Some(eb) = dv.editing.take() else { return };
                if eb.text.trim().is_empty() {
                    return;
                }
                let Some(info) = dv.doc.pages.get(eb.page).copied() else { return };
                // una línea del PDF por cada línea del cuadro; la primera línea base queda a 0,8
                // de la letra y las siguientes, un interlineado (1,2 veces la letra) más abajo
                let lines: Vec<String> = eb.text.trim_end().split('\n').map(|l| l.trim_end().to_string()).collect();
                let res = style.and_then(|st| {
                    dv.doc.edit(|ed, std| {
                        for (i, l) in lines.iter().enumerate() {
                            if l.trim().is_empty() {
                                continue;
                            }
                            let (x, y) = info.to_pdf(eb.rect[0], eb.rect[1] + eb.size * 0.8 + i as f32 * eb.size * 1.2);
                            ed.add_text(eb.page, x as f64, y as f64, l, eb.size as f64, &st, std, info.rot)?;
                        }
                        Ok(())
                    })
                });
                dv.after_change();
                if let Err(e) = res {
                    self.fail(ctx, edit_error(&e));
                }
            }
            Cmd::Fmt(act) => {
                let fmt = self.fmt.clone();
                let Some(dv) = self.cur_mut() else { return };
                let Some(s) = dv.session.as_mut() else { return };
                let ctx_font = s.geom.lines.get(s.line).map(|l| l.font.clone()).unwrap_or_default();
                let res = match act {
                    FmtAct::Align(m) => s.align(m),
                    FmtAct::Leading(v) => s.set_leading(v as f64),
                    // el espaciado es del párrafo entero si no hay nada seleccionado
                    other => fmt.attr_style(other, &ctx_font).and_then(|st| s.restyle(&st, other == FmtAct::Spacing)),
                };
                s.moved_at = now;
                let page = s.page;
                dv.forget_page_images(page);
                if let Err(e) = res {
                    self.fail(ctx, edit_error(&e));
                }
            }
            Cmd::RotateBlock(page, block, angle) => {
                let Some(dv) = self.cur_mut() else { return };
                let Some(info) = dv.doc.pages.get(page).copied() else { return };
                let Some(s) = dv.session.as_mut().filter(|s| s.page == page) else { return };
                let Some(r) = s.geom.blocks.get(block).map(|b| b.rect) else { return };
                let c = info.to_pdf((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                // en la página el eje vertical va al revés que en pantalla
                let res = s.rotate_block(block, (c.0 as f64, c.1 as f64), -angle as f64);
                s.moved_at = now;
                dv.forget_page_images(page);
                if let Err(e) = res {
                    self.fail(ctx, edit_error(&e));
                }
            }
            Cmd::MoveBlock(page, block, by) => {
                // la sesión abierta en otra página se guarda antes
                if self.cur().and_then(|d| d.session.as_ref()).map(|s| s.page != page).unwrap_or(false) {
                    self.commit_session(ctx);
                }
                let Some(dv) = self.cur_mut() else { return };
                let Some(info) = dv.doc.pages.get(page).copied() else { return };
                let mut res = Ok(());
                if dv.session.is_none() {
                    res = dv.start_session_at_block(page, block, now).map(|_| ());
                }
                if let (Ok(()), Some(s)) = (&res, dv.session.as_mut()) {
                    let (a, b) = (info.to_pdf(0.0, 0.0), info.to_pdf(by.0, by.1));
                    res = s.move_block(block, ((b.0 - a.0) as f64, (b.1 - a.1) as f64));
                    s.moved_at = now;
                }
                dv.forget_page_images(page);
                if let Err(e) = res {
                    self.fail(ctx, edit_error(&e));
                }
            }
            Cmd::ResizeBlock(page, block, right, dx) => {
                if self.cur().and_then(|d| d.session.as_ref()).map(|s| s.page != page).unwrap_or(false) {
                    self.commit_session(ctx);
                }
                let Some(dv) = self.cur_mut() else { return };
                let Some(info) = dv.doc.pages.get(page).copied() else { return };
                let mut res = Ok(());
                if dv.session.is_none() {
                    res = dv.start_session_at_block(page, block, now).map(|_| ());
                }
                if let (Ok(()), Some(s)) = (&res, dv.session.as_mut()) {
                    let (a, b) = (info.to_pdf(0.0, 0.0), info.to_pdf(dx, 0.0));
                    res = s.resize_block(block, right, ((b.0 - a.0) as f64, (b.1 - a.1) as f64));
                    s.moved_at = now;
                }
                dv.forget_page_images(page);
                match res {
                    Err(e) if e == "narrow" => self.say(ctx, tr("El cuadro no puede ser tan estrecho", "The box cannot be that narrow")),
                    Err(e) => self.fail(ctx, edit_error(&e)),
                    Ok(()) => {}
                }
            }
            Cmd::Ocr => {
                let spanish = matches!(self.settings.lang, crate::i18n::Lang::Es);
                if let Some(dv) = self.cur() {
                    let n = dv.doc.page_count();
                    self.dialog = Some(Dialog::Ocr(crate::ocr::OcrState::new(dv.current.min(n.saturating_sub(1)), n, spanish)));
                }
            }
            Cmd::Print => {
                if let Some(dv) = self.cur() {
                    let page = dv.current.min(dv.doc.page_count().saturating_sub(1));
                    self.dialog = Some(Dialog::Print(Box::new(crate::print::PrintState::new(ctx, page, &self.settings.last_printer))));
                }
            }
            Cmd::Crop => {
                let Some(dv) = self.cur() else { return };
                let page = dv.current.min(dv.doc.page_count().saturating_sub(1));
                let info = dv.doc.pages[page];
                // con una zona seleccionada, el recorte empieza ajustado a ella
                let margins = match dv.sel_area {
                    Some((pg, r)) if pg == page => [r[1], info.h - r[3], r[0], info.w - r[2]],
                    _ => [0.0; 4],
                };
                self.dialog = Some(Dialog::Crop(CropState { page, margins, all: false, custom: String::new(), parity: 0, tex: None, drag: None }));
            }
            Cmd::Prefs => self.dialog = Some(Dialog::Prefs(0)),
            Cmd::Props => {
                if self.cur().is_some() {
                    self.dialog = Some(Dialog::Props(PropsState::default()));
                }
            }
            Cmd::SaveIn(dir) => {
                if let Some(i) = self.active {
                    self.save_in(ctx, i, true, Some(dir));
                }
            }
            Cmd::About => self.dialog = Some(Dialog::About),
            Cmd::ConvertTo(t) => self.conv_open(ctx, t),
            Cmd::ConvertFrom(s) => self.convert_from(ctx, s),
            Cmd::ConvertWeb(u) => self.convert_web(ctx, u),
            Cmd::CheckUpdates => {
                self.start_update_check(ctx, true);
                self.say(ctx, tr("Buscando versiones nuevas…", "Checking for new versions…"));
            }
            Cmd::ToggleTheme => {
                self.settings.theme = if self.is_dark(ctx) { ThemeMode::Light } else { ThemeMode::Dark };
                self.settings.save();
            }
            Cmd::Exit => {
                if self.docs.iter().any(|d| d.doc.dirty) {
                    self.dialog = Some(Dialog::ConfirmExit);
                } else {
                    self.exit_now(ctx);
                }
            }
            Cmd::Draw(c) => self.draw_cmd(ctx, c),
            Cmd::Tool(c) => self.tool_cmd(ctx, c),
            Cmd::LinkNew(page, r) => self.new_link(page, r),
            Cmd::FieldAdd(page, r, kind) => self.field_add(ctx, page, r, kind),
            Cmd::FieldValue(page, i, v) => self.field_value(ctx, page, i, v),
            Cmd::FieldSet(page, f) => self.field_set(ctx, page, *f),
            Cmd::SignField(page, r) => self.sign_field(page, r),
            Cmd::Soon(es, en) => {
                let name = tr(es, en);
                self.say(ctx, format!("{name}: {}", tr("disponible en una próxima versión", "coming in a future version")));
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // con el cursor de edición activo, el teclado es del texto (lo atiende el visor)
        if self.cur().map(|d| d.session.is_some()).unwrap_or(false) {
            return;
        }
        if self.dialog.is_some() {
            return;
        }
        let typing = ctx.text_edit_focused();
        // cuadro de texto o llamada abierto: Esc lo termina (egui ya le quitó el foco al llegar
        // la tecla, así que aquí no cuenta como «escribiendo»)
        let boxing = self.cur().map(|d| d.box_edit.is_some()).unwrap_or(false);
        let has_mark = self.cur().map(|d| d.sel_mark.is_some()).unwrap_or(false);
        let sel_note = self.cur().and_then(|d| d.sel_note);
        // en «Editar todo» la imagen seleccionada se puede borrar con Supr; fuera, solo copiar
        let has_image = self.cur().map(|d| d.sel_image.is_some()).unwrap_or(false);
        let image_edit = self.cur().map(|d| d.sel_image.is_some() && d.edit_all).unwrap_or(false);
        let has_shape = self.cur().map(|d| d.sel_shape.is_some()).unwrap_or(false);
        let has_field = self.cur().map(|d| d.sel_field.is_some()).unwrap_or(false);
        let mut cmds = Vec::new();
        let n_docs = self.docs.len();
        let active = self.active;
        ctx.input_mut(|i| {
            let cs = Modifiers::COMMAND | Modifiers::SHIFT;
            if i.consume_key(cs, Key::S) {
                cmds.push(Cmd::SaveAs);
            }
            if i.consume_key(cs, Key::Z) {
                cmds.push(Cmd::Redo);
            }
            if i.consume_key(Modifiers::COMMAND, Key::O) {
                cmds.push(Cmd::OpenDialog);
            }
            if i.consume_key(Modifiers::COMMAND, Key::N) {
                cmds.push(Cmd::CreateBlank);
            }
            if i.consume_key(Modifiers::COMMAND, Key::S) {
                cmds.push(Cmd::Save);
            }
            if i.consume_key(Modifiers::COMMAND, Key::K) {
                cmds.push(Cmd::Prefs);
            }
            if i.consume_key(Modifiers::COMMAND, Key::D) {
                cmds.push(Cmd::Props);
            }
            if i.consume_key(Modifiers::COMMAND, Key::P) && active.is_some() {
                cmds.push(Cmd::Print);
            }
            if i.consume_key(Modifiers::NONE, Key::F11) {
                cmds.push(Cmd::ToggleFullscreen);
            }
            if let Some(a) = active {
                if i.consume_key(Modifiers::COMMAND, Key::W) {
                    cmds.push(Cmd::CloseTab(a));
                }
                if i.consume_key(Modifiers::CTRL, Key::Tab) && n_docs > 1 {
                    cmds.push(Cmd::Activate((a + 1) % n_docs));
                }
                if i.consume_key(Modifiers::COMMAND, Key::F) {
                    cmds.push(Cmd::ToggleSide(Side::Search));
                }
                if i.consume_key(Modifiers::COMMAND, Key::Plus) || i.consume_key(Modifiers::COMMAND, Key::Equals) {
                    cmds.push(Cmd::ZoomIn);
                }
                if i.consume_key(Modifiers::COMMAND, Key::Minus) {
                    cmds.push(Cmd::ZoomOut);
                }
                if i.consume_key(Modifiers::COMMAND, Key::Num0) {
                    cmds.push(Cmd::ZoomTo(1.0));
                }
                if !typing {
                    if i.consume_key(Modifiers::COMMAND, Key::Z) {
                        cmds.push(Cmd::Undo);
                    }
                    if i.consume_key(Modifiers::COMMAND, Key::Y) {
                        cmds.push(Cmd::Redo);
                    }
                    if i.consume_key(Modifiers::NONE, Key::Delete) {
                        cmds.push(match (sel_note, has_image) {
                            _ if has_shape => Cmd::Draw(crate::draw::DrawCmd::Delete),
                            _ if has_field => Cmd::Tool(crate::toolsui::ToolCmd::FieldDelete),
                            (Some((pg, ix)), _) => Cmd::NoteDelete(pg, ix),
                            (None, true) if image_edit => Cmd::ImageDelete,
                            _ if has_mark => Cmd::MarkDelete,
                            _ => Cmd::DeletePages,
                        });
                    }
                    if i.consume_key(Modifiers::COMMAND, Key::A) {
                        cmds.push(Cmd::SelectAllText);
                    }
                    if i.consume_key(Modifiers::COMMAND, Key::E) {
                        cmds.push(Cmd::ToggleEditAll);
                    }
                    if i.consume_key(Modifiers::NONE, Key::Escape) {
                        cmds.push(if boxing { Cmd::Draw(crate::draw::DrawCmd::BoxDone) } else { Cmd::Deselect });
                    }
                    for e in &i.events {
                        match e {
                            egui::Event::Copy => cmds.push(if has_shape { Cmd::Draw(crate::draw::DrawCmd::Copy) } else if has_image { Cmd::ImageCopy } else { Cmd::CopyPages }),
                            egui::Event::Cut if has_shape => cmds.extend([Cmd::Draw(crate::draw::DrawCmd::Copy), Cmd::Draw(crate::draw::DrawCmd::Delete)]),
                            egui::Event::Cut => cmds.push(Cmd::CutPages),
                            egui::Event::Paste(_) => cmds.push(Cmd::PastePages),
                            _ => {}
                        }
                    }
                }
            }
        });
        // Ctrl+F con el panel ya abierto solo debe enfocar el campo, no cerrarlo.
        for c in cmds {
            let has_sel = self
                .cur()
                .map(|d| d.sel_text.is_some() || d.sel_area.is_some() || d.sel_mark.is_some() || d.sel_note.is_some() || d.sel_image.is_some() || d.note_pop.is_some() || d.note_tool || d.sel_shape.is_some() || d.sel_field.is_some() || d.draft.is_some() || d.draw_tool.is_some())
                .unwrap_or(false);
            let has_text = self.cur().map(|d| d.sel_text.is_some()).unwrap_or(false);
            match c {
                Cmd::ToggleSide(Side::Search) => {
                    if let Some(dv) = self.cur_mut() {
                        dv.side = Some(Side::Search);
                        dv.search.focus = true;
                    }
                }
                // con texto seleccionado, Ctrl+C copia el texto y no las páginas
                Cmd::CopyPages if has_text => self.cmds.push(Cmd::CopyText),
                // Supr solo borra páginas si no hay nada seleccionado en el documento
                Cmd::DeletePages if has_sel => {}
                Cmd::Deselect => {
                    // Esc: primero quita la selección; si no hay, sale del modo activo
                    let ink = self.cur().map(|d| matches!(&d.draft, Some(x) if x.kind == crate::draw::DrawTool::Shape(crate::shapes::Kind::Ink))).unwrap_or(false);
                    if ink {
                        self.flush_draw(ctx);
                    }
                    if let Some(dv) = self.cur_mut() {
                        if dv.draft.is_some() {
                            // a medio dibujar: se descarta solo eso
                            dv.draft = None;
                        } else if dv.sel_shape.is_some() && dv.draw_tool.is_some() {
                            // con la forma recién hecha, Esc suelta la herramienta y la deja seleccionada
                            dv.draw_tool = None;
                        } else if has_sel {
                            dv.drop_draw();
                            dv.sel_field = None;
                            dv.sel_text = None;
                            dv.sel_area = None;
                            dv.sel_mark = None;
                            dv.sel_note = None;
                            dv.sel_image = None;
                            dv.note_pop = None;
                            dv.note_tool = false;
                        } else {
                            dv.mark_tool = None;
                            dv.add_text = false;
                            dv.edit_all = false;
                        }
                    }
                }
                other => self.cmds.push(other),
            }
        }
        if !typing {
            let (pgdn, pgup, home, end) = ctx.input(|i| {
                (i.key_pressed(Key::PageDown), i.key_pressed(Key::PageUp), i.key_pressed(Key::Home), i.key_pressed(Key::End))
            });
            if let Some(dv) = self.cur_mut() {
                let n = dv.doc.page_count();
                if pgdn && dv.current + 1 < n {
                    dv.goto_page = Some(dv.current + 1);
                }
                if pgup && dv.current > 0 {
                    dv.goto_page = Some(dv.current - 1);
                }
                if home {
                    dv.goto_page = Some(0);
                }
                if end && n > 0 {
                    dv.goto_page = Some(n - 1);
                }
                if pgdn || pgup || home || end {
                    dv.thumbs_follow = true;
                }
            }
        }
    }

    fn handle_test(&mut self, ctx: &egui::Context) {
        let Some(path) = self.test.screenshot.clone() else { return };
        self.frame += 1;
        ctx.request_repaint();
        let go = self.test.actions.iter().any(|a| a == "ocrgo");
        if go {
            // la captura espera a que termine el reconocimiento
            if self.frame == 70 && self.ocr.is_some() {
                self.frame = 69;
                return;
            }
            if self.frame == 45 {
                if let Some(Dialog::Ocr(st)) = self.dialog.take() {
                    self.start_ocr(ctx, &st);
                }
            }
            if self.frame == 75 {
                if let Some(dv) = self.cur_mut() {
                    dv.side = Some(Side::Search);
                    dv.search.query = "queueing".into();
                }
            }
        }
        if self.frame == 40 && self.test.actions.iter().any(|a| a == "ocradv") {
            if let Some(Dialog::Ocr(st)) = self.dialog.as_mut() {
                st.advanced = true;
            }
        }
        if self.frame == 30 {
            for a in self.test.actions.clone() {
                match a.as_str() {
                    "editall" => self.cmds.push(Cmd::ToggleEditAll),
                    "props" => self.cmds.push(Cmd::ToggleProps),
                    "search" => {
                        if let Some(dv) = self.cur_mut() {
                            dv.side = Some(Side::Search);
                            dv.search.query = "the".into();
                        }
                    }
                    "prefs" => self.cmds.push(Cmd::Prefs),
                    "filemenu" => self.test_menu = true,
                    "markmenu" => self.test_mark = true,
                    "print" | "printadv" => self.cmds.push(Cmd::Print),
                    "ocr" | "ocradv" => self.cmds.push(Cmd::Ocr),
                    "confirmexit" => self.dialog = Some(Dialog::ConfirmExit),
                    "docprops" => self.cmds.push(Cmd::Props),
                    "maximize" => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true)),
                    "home" => self.cmds.push(Cmd::Home),
                    // grupos de herramientas de la pantalla de inicio
                    g if g.starts_with("homegroup") => self.home_group = g[9..].parse().ok(),
                    "organize" => self.ribbon = RibbonTab::Organize,
                    "converttab" => self.ribbon = RibbonTab::Convert,
                    "webdialog" => self.dialog = Some(Dialog::WebUrl(String::new())),
                    "comment" => self.ribbon = RibbonTab::Comment,
                    "copypaste" => {
                        self.cmds.push(Cmd::CopyPages);
                        self.cmds.push(Cmd::PastePages);
                        self.cmds.push(Cmd::RotatePages(1));
                    }
                    "fitpage" => self.cmds.push(Cmd::SetFit(Fit::Page)),
                    _ => {}
                }
            }
        }
        let _ = path;
        if self.test.actions.iter().any(|a| a == "deepzoom") {
            if self.frame == 31 {
                self.cmds.push(Cmd::ZoomTo(MAX_ZOOM));
            }
            if self.frame == 40 {
                if let Some(dv) = self.cur_mut() {
                    let s = MAX_ZOOM * 96.0 / 72.0;
                    dv.pending_scroll = Some(egui::vec2(71.0 * s, 54.0 * s));
                }
            }
        }
        let acts = self.test.actions.clone();
        let has = |name: &str| acts.iter().any(|a| a == name);
        if has("zoomtest") {
            // el punto del documento en el centro de la vista no debe cambiar al hacer zoom
            if self.frame == 31 {
                if let Some(dv) = self.cur_mut() {
                    dv.fit = Fit::None;
                    dv.pending_scroll = Some(egui::vec2(0.0, 420.0));
                }
            }
            if matches!(self.frame, 40 | 50 | 60 | 70) {
                self.cmds.push(Cmd::ZoomIn);
            }
            if matches!(self.frame, 39 | 49 | 59 | 69 | 79) {
                if let (Some(dv), Some(p)) = (self.cur(), &self.test.screenshot) {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p.with_extension("zoom.txt")) {
                        let c = dv.center_probe;
                        let _ = writeln!(f, "zoom {:.0}%: pagina {} x={:.4} y={:.4} scroll=({:.1},{:.1})", dv.zoom * 100.0, c.0 + 1, c.1, c.2, dv.scroll.x, dv.scroll.y);
                    }
                }
            }
        }
        if self.frame == 32 {
            if has("seltext") || has("highlight") {
                if let Some(dv) = self.cur_mut() {
                    dv.sel_text = Some(TextSel { page: 0, a: 60, b: 230 });
                }
                if has("highlight") {
                    self.cmds.push(Cmd::Markup(crate::engine::Markup::Highlight));
                }
            }
            if has("selarea") {
                if let Some(dv) = self.cur_mut() {
                    dv.sel_area = Some((0, [180.0, 150.0, 420.0, 215.0]));
                }
            }
            if has("editline") {
                self.cmds.push(Cmd::ToggleEditAll);
            }
            if has("splitmenu") {
                self.cmds.push(Cmd::ToggleAddText);
            }
            if has("addtext") {
                self.cmds.push(Cmd::ToggleAddText);
            }
        }
        if self.frame == 62 && has("editresize") {
            // estira (o encoge) el cuadro del párrafo en edición: SLIME_RESIZE = puntos, negativo encoge;
            // SLIME_RESIZE_LEFT mueve el borde izquierdo en vez del derecho
            let dx: f32 = std::env::var("SLIME_RESIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(-150.0);
            let right = std::env::var("SLIME_RESIZE_LEFT").is_err();
            let at = self.cur().and_then(|dv| dv.session.as_ref()).and_then(|s| s.geom.lines.get(s.line).map(|l| (s.page, l.block)));
            if let Some((page, block)) = at {
                self.cmds.push(Cmd::ResizeBlock(page, block, right, dx));
            }
        }
        // notas: poner una, escribirle, responder y dejarla abierta
        if has("noteadd") {
            match self.frame {
                45 => self.cmds.push(Cmd::AddNote(0, (430.0, 240.0))),
                52 => {
                    if let Some(p) = self.cur_mut().and_then(|dv| dv.note_pop.as_mut()) {
                        p.text = "Revisar este planteamiento".into();
                    }
                    self.cmds.push(Cmd::NoteSave);
                }
                58 if has("notereply") => {
                    if let Some(p) = self.cur_mut().and_then(|dv| dv.note_pop.as_mut()) {
                        p.reply = "De acuerdo, lo miro".into();
                    }
                    self.cmds.push(Cmd::NoteReply);
                }
                64 if has("noteclose") => self.cmds.push(Cmd::NoteClose),
                _ => {}
            }
        }
        if self.frame == 66 && has("sidecomments") {
            if let Some(dv) = self.cur_mut() {
                dv.side = Some(Side::Comments);
            }
        }
        // imágenes: seleccionar la primera de la página indicada (SLIME_IMG_PAGE, desde 0)
        if self.frame == 50 && has("imgselect") {
            let page: usize = std::env::var("SLIME_IMG_PAGE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            if has("imgedit") {
                self.cmds.push(Cmd::ToggleEditAll);
            }
            let shot = self.test.screenshot.clone();
            if let Some(dv) = self.cur_mut() {
                dv.goto_page = Some(page);
                let imgs = dv.page_images(page);
                dv.sel_image = imgs.iter().max_by(|a, b| (a.disp[2] - a.disp[0]).total_cmp(&(b.disp[2] - b.disp[0]))).map(|b| crate::objects::ImgSel { page, op: b.op, pdf: b.pdf, disp: b.disp });
                if let Some(p) = &shot {
                    let _ = std::fs::write(p.with_extension("img.txt"), format!("{} imágenes; {:?}", imgs.len(), dv.sel_image));
                }
            }
        }
        if self.frame == 60 && has("imgmove") {
            if let Some(s) = self.cur().and_then(|dv| dv.sel_image.clone()) {
                let d = s.disp;
                self.cmds.push(Cmd::ImageSet(d, [d[0] + 40.0, d[1] - 120.0, d[0] + 40.0 + (d[2] - d[0]) * 1.5, d[1] - 120.0 + (d[3] - d[1]) * 1.5]));
            }
        }
        if self.frame == 70 && has("imgdelete") {
            self.cmds.push(Cmd::ImageDelete);
        }
        // pantalla «Unir PDF» con los archivos de SLIME_MERGE (separados por «|»)
        if self.frame == 40 && has("merge") {
            if let (Ok(pdfium), Ok(list)) = (self.pdfium.clone(), std::env::var("SLIME_MERGE")) {
                let files: Vec<PathBuf> = list.split('|').map(PathBuf::from).collect();
                let mut st = self.merge.take().unwrap_or_default();
                let _ = st.add(ctx, pdfium, files);
                self.merge = Some(st);
                self.active = None;
                self.merge_active = true;
            }
        }
        // pantalla «PDF a Excel» con el documento abierto
        if self.frame == 40 && has("convscreen") {
            self.cmds.push(Cmd::ConvertTo(crate::convert::Target::Excel));
        }
        if self.frame == 50 && has("convsheets") {
            if let Some(c) = self.conv.as_mut() {
                c.one_sheet = false;
                c.ocr = true;
            }
        }
        if self.frame == 75 && has("hideannots") {
            self.cmds.push(Cmd::ToggleAnnots);
        }
        if self.frame == 60 && has("mergezoom") {
            if let Some(m) = self.merge.as_mut() {
                m.open_zoom(1);
            }
        }
        if self.frame == 50 && has("updatedialog") {
            self.dialog = Some(Dialog::Update(crate::update::Release {
                version: "1.1.0".into(),
                url: String::new(),
                notes: "- Ejemplo de novedad
- Otra mejora".into(),
            }));
        }
        if self.frame == 60 && has("mergerun") {
            self.cmds.push(Cmd::MergeRun);
        }
        if self.frame == 70 && has("markedit") {
            // cambia el color y la opacidad de la marca recién hecha (queda seleccionada)
            self.cmds.push(Cmd::MarkEdit(egui::Color32::from_rgb(200, 80, 230), 0.6));
        }
        if self.frame == 80 && has("markedit2") {
            // segundo cambio: otro color conservando la opacidad que tenga la marca
            let m = self.cur().and_then(|dv| dv.sel_mark.clone());
            if let Some(p) = &self.test.screenshot {
                let _ = std::fs::write(p.with_extension("mark.txt"), format!("{m:?}"));
            }
            if let Some(m) = m {
                self.cmds.push(Cmd::MarkEdit(egui::Color32::from_rgb(60, 200, 90), m.opacity));
            }
        }
        if self.frame == 84 && has("marknote") {
            // escribe un comentario en la marca seleccionada y lo guarda
            self.cmds.push(Cmd::MarkNoteLive("Revisar esta parte".into()));
            self.cmds.push(Cmd::MarkNote);
        }
        if self.frame == 58 && acts.iter().any(|a| a.starts_with("print") && a != "print") {
            if let Some(Dialog::Print(ps)) = self.dialog.as_mut() {
                ps.advanced = true;
                ps.scroll_end = has("printend");
                ps.st.gray = has("printadv") || has("printjob");
                if has("printadv") {
                    ps.st.mode = 2;
                    ps.st.per_sheet = 4;
                }
                // variantes del diálogo: horizontal, papel del documento, póster, folleto…
                ps.st.landscape = has("printland");
                ps.st.as_image = has("printimage");
                ps.st.source_size = has("printsrc");
                if has("printposter") {
                    ps.st.mode = 1;
                    ps.st.tile_scale = 200.0;
                    ps.st.overlap_cm = 1.0;
                    ps.st.cut_marks = true;
                    ps.st.labels = true;
                }
                if has("printbooklet") {
                    ps.st.mode = 3;
                }
                if has("printmulti") {
                    ps.st.mode = 2;
                    ps.st.per_sheet = 2;
                    ps.st.order = 1;
                }
                if has("printmarks") {
                    ps.st.bleed = true;
                    ps.st.size_mode = 2;
                    ps.st.scale = 70.0;
                }
                if let Some(n) = acts.iter().find_map(|a| a.strip_prefix("printsheet")) {
                    ps.test_sheet(n.parse().unwrap_or(0));
                }
            }
        }
        if self.frame == 60 && has("printprops") {
            // abre las propiedades de la impresora indicada (o la predeterminada)
            let hwnd = match self.hwnd {
                Some(raw_window_handle::RawWindowHandle::Win32(h)) => h.hwnd.get(),
                _ => 0,
            };
            if let Some(Dialog::Print(ps)) = self.dialog.as_mut() {
                if let Ok(name) = std::env::var("SLIME_TEST_PRINTER") {
                    ps.select(&name);
                }
                ps.open_properties(if std::env::var("SLIME_TEST_NOOWNER").is_ok() { 0 } else { hwnd });
            }
        }
        if self.frame == 60 && has("printjob") {
            // imprime de verdad a un archivo con la impresora PDF de Windows (sin diálogos)
            let mut log = String::new();
            if let (Some(Dialog::Print(ps)), Some(shot)) = (self.dialog.as_mut(), self.test.screenshot.clone()) {
                let found = ps.select("Microsoft Print to PDF");
                log.push_str(&format!("impresora PDF encontrada: {found}\n"));
                let out = shot.with_extension("printed.pdf");
                let _ = std::fs::remove_file(&out);
                if let (true, Some(Dialog::Print(ps))) = (found, self.dialog.as_ref()) {
                    match (self.print_job(ps, Some(out.display().to_string())), self.pdfium.clone()) {
                        // «printspawn»: por el proceso auxiliar, como al imprimir de verdad
                        (Some(job), Ok(_)) if has("printspawn") => log.push_str(&format!("trabajo: {:?}\n", crate::print::spawn_job(job))),
                        (Some(job), Ok(pdfium)) => log.push_str(&format!("trabajo: {:?}\n", crate::print::run_job(pdfium, job))),
                        _ => log.push_str("sin trabajo\n"),
                    }
                }
                let _ = std::fs::write(shot.with_extension("print.txt"), log);
            }
        }
        if has("addtext") {
            if self.frame == 50 {
                for _ in 0..100 {
                    if !crate::fonts::families().is_empty() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                self.fmt.font = "Segoe Print".into();
                self.fmt.size = 20.0;
                self.fmt.underline = true;
                self.fmt.color = egui::Color32::from_rgb(30, 60, 200);
                if let Some(dv) = self.cur_mut() {
                    // «addmulti»: varias líneas, como si se hubiera pulsado Intro; «addboxed»: el cuadro seleccionado entero
                    let text = if has("addmulti") { "aaaa\naaaa\nwqazaaaa".to_string() } else { "Texto con fuente del sistema".to_string() };
                    dv.editing = Some(EditBox { page: 0, line: None, rect: [120.0, 420.0, 300.0, 446.0], old: String::new(), text, size: 20.0, focus: !has("addboxed"), boxed: has("addboxed") });
                }
            }
            if self.frame == 60 && has("addcommit") {
                self.cmds.push(Cmd::CommitEdit);
            }
        }
        // cambiar el tamaño de varias líneas de un párrafo: SLIME_SIZE puntos (16 por defecto);
        // con «sizepart» solo se seleccionan las dos primeras líneas
        if has("sizesel") {
            let now = ctx.input(|i| i.time);
            let frame = self.frame;
            if frame == 40 {
                self.cmds.push(Cmd::ToggleEditAll);
            }
            if frame == 48 {
                self.fmt.size = std::env::var("SLIME_SIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(16.0);
                let part = has("sizepart");
                if let Some(dv) = self.cur_mut() {
                    let _ = dv.start_session(0, (300.0, 132.0), now);
                    if let Some(s) = dv.session.as_mut() {
                        let lines = s.block_lines();
                        if let (Some(&first), Some(&last)) = (lines.first(), lines.get(if part { 1 } else { lines.len() - 1 })) {
                            s.anchor = Some((first, 0));
                            s.line = last;
                            s.pos = s.geom.lines[last].len();
                        }
                    }
                }
            }
            if frame == 52 {
                self.cmds.push(Cmd::Fmt(FmtAct::Size));
            }
        }
        // «Editar todo» con el cuadro de un párrafo seleccionado entero (como al hacer clic en su borde);
        // con «boxdelete», además se borra con Suprimir
        if has("boxsel") {
            let now = ctx.input(|i| i.time);
            let frame = self.frame;
            if frame == 40 {
                self.cmds.push(Cmd::ToggleEditAll);
            }
            if let Some(dv) = self.cur_mut() {
                if frame == 48 {
                    let _ = dv.start_session(0, (300.0, 132.0), now);
                    if let Some(s) = dv.session.as_mut() {
                        s.boxed = true;
                    }
                }
                if frame == 56 && has("boxdelete") {
                    if let Some(s) = dv.session.as_mut() {
                        if let Some(b) = s.geom.lines.get(s.line).map(|l| l.block) {
                            let _ = s.delete_block(b);
                        }
                        let page = s.page;
                        dv.forget_page_images(page);
                    }
                }
            }
        }
        if has("editline") {
            use crate::editing::EditKey;
            let now = ctx.input(|i| i.time);
            let mut res: Vec<String> = Vec::new();
            let frame = self.frame;
            if let Some(dv) = self.cur_mut() {
                // clic en la segunda línea del primer párrafo y, después, unas teclas
                match frame {
                    45 => {
                        // SLIME_EDIT_AT = «página,x,y» (página desde 0, punto en la página) cambia dónde se hace clic
                        let at: Vec<f32> = std::env::var("SLIME_EDIT_AT").ok().map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect()).unwrap_or_default();
                        let (page, pt) = if at.len() == 3 { (at[0] as usize, (at[1], at[2])) } else { (0, (300.0, 132.0)) };
                        res.push(format!("abrir: {:?}", dv.start_session(page, pt, now)));
                    }
                    50 => res.push(format!("escribir: {:?}", dv.session_key(EditKey::Text("XY ".into()), None, now))),
                    54 if has("editenter") => res.push(format!("intro: {:?}", dv.session_key(EditKey::Enter, None, now))),
                    58 if has("editenter") => res.push(format!("escribir 2: {:?}", dv.session_key(EditKey::Text("Z".into()), None, now))),
                    62 if has("editend") => {
                        res.push(format!("fin: {:?}", dv.session_key(EditKey::End(false), None, now)));
                        res.push(format!("intro al final: {:?}", dv.session_key(EditKey::Enter, None, now)));
                        res.push(format!("texto: {:?}", dv.session_key(EditKey::Text("nueva".into()), None, now)));
                    }
                    62 if has("editbs") => {
                        // Intro al final, una letra y borrarla: debe volver a quedar la línea vacía
                        res.push(format!("fin: {:?}", dv.session_key(EditKey::End(false), None, now)));
                        res.push(format!("intro: {:?}", dv.session_key(EditKey::Enter, None, now)));
                        res.push(format!("letra: {:?}", dv.session_key(EditKey::Text("a".into()), None, now)));
                        res.push(format!("borrar: {:?}", dv.session_key(EditKey::Backspace, None, now)));
                        res.push(format!("vacía: {:?}", dv.session.as_ref().map(|s| s.virt.is_some())));
                        res.push(format!("otra vez: {:?}", dv.session_key(EditKey::Text("ok".into()), None, now)));
                    }
                    62 if has("editsel") => {
                        // seleccionar con Mayús dos líneas y media, y escribir encima
                        res.push(format!("inicio: {:?}", dv.session_key(EditKey::Home(false), None, now)));
                        for _ in 0..10 {
                            let _ = dv.session_key(EditKey::Right(false), None, now);
                        }
                        let _ = dv.session_key(EditKey::Down(true), None, now);
                        let _ = dv.session_key(EditKey::Down(true), None, now);
                        res.push(format!("selección: {:?}", dv.session.as_ref().map(|s| s.selected_text())));
                        if !has("editselkeep") {
                            res.push(format!("reemplazar: {:?}", dv.session_key(EditKey::Text("[REEMPLAZO]".into()), None, now)));
                        }
                    }
                    62 if has("editfmt") => {
                        // esperar a que termine la lectura de fuentes del sistema
                        for _ in 0..100 {
                            if !crate::fonts::families().is_empty() {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                        res.push(format!("fuentes del sistema: {}", crate::fonts::families().len()));
                        let _ = dv.session_key(EditKey::Home(false), None, now);
                        for _ in 0..12 {
                            let _ = dv.session_key(EditKey::Right(true), None, now);
                        }
                        res.push(format!("selección: {:?}", dv.session.as_ref().map(|s| s.selected_text())));
                    }
                    70 if has("editfmt") => {
                        let _ = dv.session_key(EditKey::End(false), None, now);
                    }
                    _ => {}
                }
            }
            if has("editfmt") {
                match frame {
                    63 => {
                        self.fmt.font = "Georgia".into();
                        self.fmt.bold = true;
                        self.cmds.push(Cmd::Fmt(FmtAct::Font));
                    }
                    64 => {
                        self.fmt.color = egui::Color32::from_rgb(200, 30, 30);
                        self.fmt.color_set = true;
                        self.fmt.underline = true;
                        self.cmds.push(Cmd::Fmt(FmtAct::Color));
                        self.cmds.push(Cmd::Fmt(FmtAct::Underline));
                    }
                    66 => {
                        self.fmt.size = 14.0;
                        self.fmt.size_auto = false;
                        self.cmds.push(Cmd::Fmt(FmtAct::Size));
                    }
                    72 => {
                        // texto nuevo escrito con una fuente del sistema
                        self.fmt.font = "Comic Sans MS".into();
                        self.fmt.bold = false;
                        self.fmt.underline = false;
                        self.fmt.color = egui::Color32::from_rgb(20, 110, 60);
                        let st = self.fmt.typing_style("");
                        if let (Ok(st), Some(dv)) = (st, self.cur_mut()) {
                            res.push(format!("escribir con fuente: {:?}", dv.session_key(EditKey::Text(" Hola".into()), st.as_ref(), now)));
                        }
                    }
                    _ => {}
                }
            }
            if has("editrot") {
                if frame >= 70 && has("editrotcursor") {
                    crate::viewer::rotate_cursor(ctx, Some(egui::pos2(1010.0, 262.0)));
                }
                let block = self.cur().and_then(|d| d.session.as_ref()).and_then(|s| s.geom.lines.get(s.line).map(|l| l.block)).unwrap_or(0);
                match frame {
                    // girar de verdad y, después, dejar a la vista el arrastre de un giro y de un movimiento
                    62 => self.cmds.push(Cmd::RotateBlock(0, block, 12f32.to_radians())),
                    70 if has("editrotdrag") => {
                        if let Some(dv) = self.cur_mut() {
                            dv.drag = Some(Drag::Rotate { page: 0, block, angle: -20f32.to_radians() });
                        }
                    }
                    70 if has("editguides") => {
                        if let Some(dv) = self.cur_mut() {
                            dv.drag = Some(Drag::Block { page: 0, block, from: (0.0, 0.0), to: (40.0, 150.0) });
                        }
                    }
                    _ => {}
                }
            }
            if has("editmove") {
                match frame {
                    62 => self.cmds.push(Cmd::Fmt(FmtAct::Align(2))),
                    64 => self.cmds.push(Cmd::Fmt(FmtAct::Leading(22.0))),
                    66 => {
                        let block = self.cur().and_then(|d| d.session.as_ref()).and_then(|s| s.geom.lines.get(s.line).map(|l| l.block)).unwrap_or(0);
                        self.cmds.push(Cmd::MoveBlock(0, block, (-60.0, 250.0)));
                    }
                    _ => {}
                }
            }
            if let Some(Some(t)) = (frame == 78).then(|| self.toast.as_ref().map(|t| t.text.clone())) {
                res.push(format!("aviso: {t}"));
            }
            if self.frame == 80 && has("editcommit") {
                self.cmds.push(Cmd::CommitEdit);
            }
            if let (false, Some(p)) = (res.is_empty(), &self.test.screenshot) {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p.with_extension("edit.txt")) {
                    for r in res {
                        let _ = writeln!(f, "{r}");
                    }
                }
            }
        }
        if self.frame == 34 {
            if has("crop") {
                self.cmds.push(Cmd::Crop);
            }
            if has("marktool") {
                self.cmds.push(Cmd::MarkTool(crate::engine::Markup::Highlight));
            }
        }
        if self.frame > 30 && self.frame < 90 && self.test.actions.iter().any(|a| a == "scroll") {
            if let Some(dv) = self.cur_mut() {
                dv.pending_scroll = Some(dv.scroll + egui::vec2(0.0, 37.0));
            }
        }
        if self.frame > 30 && self.frame < 90 && self.test.actions.iter().any(|a| a == "seldrag") {
            // como arrastrar una selección de texto: crece en cada fotograma (mide su coste)
            let frame = self.frame;
            if let Some(dv) = self.cur_mut() {
                dv.sel_text = Some(TextSel { page: 0, a: 20, b: 20 + (frame as usize - 30) * 12 });
            }
            ctx.request_repaint();
        }
        if self.frame > 32 && self.frame <= 90 {
            self.frame_log.push(self.frame_ms);
            for i in 0..3 {
                self.parts_sum[i] += self.frame_parts[i];
            }
        }
        if self.frame == 90 {
            if let Some(p) = &self.test.screenshot {
                let mut v = self.frame_log.clone();
                v.sort_by(|a, b| a.total_cmp(b));
                let avg = v.iter().sum::<f32>() / v.len().max(1) as f32;
                let _ = std::fs::write(
                    p.with_extension("txt"),
                    format!(
                        "fotogramas: media {:.1} ms, mediana {:.1} ms, peor {:.1} ms | interfaz {:.1}, teselado {:.1}, rasterizado {:.1}",
                        avg,
                        v[v.len() / 2],
                        v[v.len() - 1],
                        self.parts_sum[0] / v.len() as f32,
                        self.parts_sum[1] / v.len() as f32,
                        self.parts_sum[2] / v.len() as f32
                    ),
                );
            }
            self.want_shot = true;
        }
        if self.frame > 600 && std::env::var("SLIME_TEST_HOLD").is_err() {
            self.exit_now(ctx);
        }
    }

    pub fn wants_screenshot(&self) -> bool {
        self.want_shot || self.script.as_ref().map(|s| s.shot.is_some()).unwrap_or(false)
    }

    /// La ventana pide la ruta donde guardar la captura de pruebas (una sola vez).
    pub fn take_screenshot_request(&mut self) -> Option<PathBuf> {
        if std::mem::take(&mut self.want_shot) {
            self.test.screenshot.clone()
        } else {
            None
        }
    }

    /// La ventana no tiene marco de Windows: aquí se dibuja un borde fino y se permite
    /// cambiar su tamaño arrastrando desde los bordes y las esquinas.
    fn window_frame(&mut self, ctx: &egui::Context) {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        // se recuerda para abrir la próxima vez igual (minimizada no cuenta como cambio)
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if maximized != self.settings.maximized && !minimized && !self.fullscreen {
            self.settings.maximized = maximized;
            self.settings.save();
        }
        if maximized || self.fullscreen {
            return;
        }
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("window_frame")));
        painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, self.pal.border), egui::StrokeKind::Inside);

        let (pos, pressed, down) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_down()));
        let Some(pos) = pos else { return };
        if down && !pressed {
            return;
        }
        const M: f32 = 5.0;
        const C: f32 = 14.0;
        let (l, r) = (pos.x < rect.min.x + M, pos.x > rect.max.x - M);
        let (t, b) = (pos.y < rect.min.y + M, pos.y > rect.max.y - M);
        if !(l || r || t || b) {
            return;
        }
        // cerca de una esquina se redimensiona en diagonal
        let (nl, nr) = (pos.x < rect.min.x + C, pos.x > rect.max.x - C);
        let (nt, nb) = (pos.y < rect.min.y + C, pos.y > rect.max.y - C);
        use egui::viewport::ResizeDirection as D;
        use egui::CursorIcon as I;
        let (dir, icon) = if (t || l) && nt && nl {
            (D::NorthWest, I::ResizeNwSe)
        } else if (t || r) && nt && nr {
            (D::NorthEast, I::ResizeNeSw)
        } else if (b || l) && nb && nl {
            (D::SouthWest, I::ResizeNeSw)
        } else if (b || r) && nb && nr {
            (D::SouthEast, I::ResizeNwSe)
        } else if l {
            (D::West, I::ResizeHorizontal)
        } else if r {
            (D::East, I::ResizeHorizontal)
        } else if t {
            (D::North, I::ResizeVertical)
        } else {
            (D::South, I::ResizeVertical)
        };
        ctx.set_cursor_icon(icon);
        if pressed {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }

    /// El usuario quiere cerrar la ventana. Devuelve true si se puede cerrar ya.
    pub fn close_requested(&mut self) -> bool {
        if self.exit || self.test.screenshot.is_some() || !self.docs.iter().any(|d| d.doc.dirty) {
            true
        } else {
            self.dialog = Some(Dialog::ConfirmExit);
            false
        }
    }
}

/// Mensaje comprensible para un error del editor de contenido.
/// Posición de cada tipo de marca en `Format::mark_colors`.
pub fn mark_index(kind: crate::engine::Markup) -> usize {
    use crate::engine::Markup as K;
    match kind {
        K::Highlight => 0,
        K::Underline => 1,
        K::Strikeout => 2,
        K::Squiggly => 3,
    }
}

pub fn edit_error(code: &str) -> String {
    if code == "encrypted" {
        tr("Este PDF está protegido y su contenido todavía no se puede editar.", "This PDF is protected and its content cannot be edited yet.").to_string()
    } else if code == "nofont" {
        tr("Esa fuente no se puede usar para escribir (no tiene letras normales o su formato no se puede incrustar).", "That font cannot be used for typing (it has no regular letters or its format cannot be embedded).").to_string()
    } else if code.starts_with("char:") {
        tr(
            "Ese texto tiene caracteres que todavía no se pueden escribir (solo alfabeto latino). No se cambió nada.",
            "That text has characters that cannot be written yet (Latin alphabet only). Nothing was changed.",
        )
        .to_string()
    } else {
        format!(
            "{} ({code})",
            tr(
                "No se pudo aplicar el cambio con total seguridad, así que el documento se dejó como estaba.",
                "The change could not be applied safely, so the document was left as it was."
            )
        )
    }
}

fn save_image(img: &image::RgbaImage, path: &std::path::Path) -> engine::Res<()> {
    let is_jpg = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .map(|e| e == "jpg" || e == "jpeg")
        .unwrap_or(false);
    if is_jpg {
        image::DynamicImage::ImageRgba8(img.clone()).to_rgb8().save(path).map_err(|e| e.to_string())
    } else {
        img.save(path).map_err(|e| e.to_string())
    }
}

impl App {
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.sync_theme(&ctx);

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            self.cmds.push(Cmd::OpenPaths(dropped));
        }

        self.shortcuts(&ctx);

        let title = match self.cur() {
            Some(d) => format!("{}{} - SlimePDF", d.doc.name, if d.doc.dirty { " *" } else { "" }),
            None => "SlimePDF".to_string(),
        };
        if self.last_title != title {
            self.last_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        self.window_frame(&ctx);
        self.tab_strip(ui);
        if self.merge_active && self.merge.is_some() {
            self.merge_ui(ui);
        } else if self.conv_active && self.conv.is_some() {
            self.conv_ui(ui);
        } else if self.cur().is_some() {
            self.ribbon_ui(ui);
            self.status_bar(ui);
            self.left_rail(ui);
            self.side_panel(ui);
            self.right_rail(ui);
            self.props_panel(ui);
            self.canvas(ui);
        } else {
            self.home(ui);
        }
        self.poll_print(&ctx);
        // un comentario escrito en una marca que ya no está seleccionada se guarda ahora
        let stale = self.cur().map(|dv| match (&dv.note_draft, &dv.sel_mark) {
            (Some((page, index, _)), Some(m)) => (*page, *index) != (m.page, m.index),
            (Some(_), None) => true,
            _ => false,
        });
        if stale == Some(true) {
            self.save_note(&ctx);
        }
        self.poll_ocr(&ctx);
        self.poll_tools(&ctx);
        self.poll_update(&ctx);
        self.poll_convert(&ctx);
        // la ayuda de una herramienta de dibujo no se queda en pantalla cuando ya se soltó
        if let Some(h) = &self.tool_hint {
            let armed = self.cur().map(|d| d.draw_tool.is_some()).unwrap_or(false);
            if !armed {
                if self.toast.as_ref().is_some_and(|t| &t.text == h) {
                    self.toast = None;
                }
                self.tool_hint = None;
            }
        }
        self.dialogs(&ctx);
        self.toast_ui(&ctx);

        let cmds = std::mem::take(&mut self.cmds);
        for c in cmds {
            self.run(&ctx, c);
        }
        self.handle_test(&ctx);
    }
}
