//! Colores, tipografías y estilo. La paleta sale del logo (guinda / rosa).

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Visuals};
use std::sync::Arc;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Fondo de la tira de pestañas (lo más profundo).
    pub base: Color32,
    /// Barras de herramientas y paneles.
    pub chrome: Color32,
    /// Fondo del área de contenido de inicio.
    pub surface: Color32,
    /// Tarjetas y campos.
    pub card: Color32,
    /// Fondo detrás de las páginas del PDF.
    pub canvas: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub icon: Color32,
    pub hover: Color32,
    pub press: Color32,
    /// Color de marca para texto e iconos activos.
    pub accent: Color32,
    /// Relleno de botones principales.
    pub accent_fill: Color32,
    pub accent_fill_hover: Color32,
    pub on_accent: Color32,
    /// Fondo suave de elementos seleccionados.
    pub accent_soft: Color32,
    pub danger: Color32,
    pub shadow: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            base: rgb(0x151013),
            chrome: rgb(0x1f191c),
            surface: rgb(0x1a1518),
            card: rgb(0x272024),
            canvas: rgb(0x110d0f),
            border: rgb(0x362c31),
            text: rgb(0xf3ecef),
            muted: rgb(0xa5979e),
            icon: rgb(0xd9ced3),
            hover: rgb(0x30272c),
            press: rgb(0x3a2f35),
            accent: rgb(0xe08aab),
            accent_fill: rgb(0xa93b67),
            accent_fill_hover: rgb(0xbb4a77),
            on_accent: rgb(0xffffff),
            accent_soft: rgb(0x40222f),
            danger: rgb(0xf0736b),
            shadow: Color32::from_black_alpha(110),
        }
    } else {
        Palette {
            dark,
            base: rgb(0xeee6ea),
            chrome: rgb(0xfbf8f9),
            surface: rgb(0xf6f1f3),
            card: rgb(0xffffff),
            canvas: rgb(0xe6dfe2),
            border: rgb(0xe3d8dd),
            text: rgb(0x2b1f25),
            muted: rgb(0x7d6e75),
            icon: rgb(0x4a3c43),
            hover: rgb(0xf1e7eb),
            press: rgb(0xe9dbe1),
            accent: rgb(0x952f57),
            accent_fill: rgb(0x952f57),
            accent_fill_hover: rgb(0xa83a66),
            on_accent: rgb(0xffffff),
            accent_soft: rgb(0xf8e1ea),
            danger: rgb(0xc8362e),
            shadow: Color32::from_black_alpha(40),
        }
    }
}

/// Colores de las tarjetas de herramientas (iguales en ambos temas).
pub mod tint {
    use egui::Color32;
    pub const ROSE: Color32 = Color32::from_rgb(0xd9, 0x5f, 0x8f);
    pub const AMBER: Color32 = Color32::from_rgb(0xe0, 0x9a, 0x2e);
    pub const TEAL: Color32 = Color32::from_rgb(0x2f, 0xa8, 0x9e);
    pub const VIOLET: Color32 = Color32::from_rgb(0x8e, 0x6f, 0xdb);
    pub const BLUE: Color32 = Color32::from_rgb(0x4a, 0x8f, 0xe3);
    pub const GREEN: Color32 = Color32::from_rgb(0x55, 0xab, 0x68);
    pub const CORAL: Color32 = Color32::from_rgb(0xe5, 0x74, 0x55);
}

pub fn reg(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}

pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn icon_fill(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons_fill".into()))
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let defaults = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut load = |name: &str, file: &str| -> bool {
        match std::fs::read(format!("{windir}\\Fonts\\{file}")) {
            Ok(bytes) => {
                fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
                true
            }
            Err(_) => false,
        }
    };
    let has_ui = load("ui", "segoeui.ttf");
    let has_semi = load("ui_semi", "seguisb.ttf") || load("ui_semi", "segoeuib.ttf");

    fonts.font_data.insert(
        "phosphor".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Phosphor.ttf"))),
    );
    fonts.font_data.insert(
        "phosphor_fill".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Phosphor-Fill.ttf"))),
    );

    let mut prop: Vec<String> = Vec::new();
    if has_ui {
        prop.push("ui".into());
    }
    prop.extend(defaults.iter().cloned());
    prop.push("phosphor".into());

    let mut semi_f: Vec<String> = Vec::new();
    if has_semi {
        semi_f.push("ui_semi".into());
    }
    semi_f.extend(prop.iter().cloned());

    fonts.families.insert(FontFamily::Proportional, prop.clone());
    fonts.families.insert(FontFamily::Name("semi".into()), semi_f);
    let mut ic = vec!["phosphor".to_string()];
    ic.extend(prop.iter().filter(|n| *n != "phosphor").cloned());
    fonts.families.insert(FontFamily::Name("icons".into()), ic);
    let mut icf = vec!["phosphor_fill".to_string()];
    icf.extend(prop.iter().cloned());
    fonts.families.insert(FontFamily::Name("icons_fill".into()), icf);
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let p = palette(dark);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.chrome;
    v.window_fill = p.card;
    v.extreme_bg_color = if dark { rgb(0x171215) } else { rgb(0xffffff) };
    v.faint_bg_color = p.surface;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = if dark { rgb(0x7a3452) } else { rgb(0xf3b9cd) };
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.window_stroke = Stroke::new(1.0, p.border);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.popup_shadow = egui::Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: p.shadow,
    };
    v.window_shadow = egui::Shadow {
        offset: [0, 10],
        blur: 32,
        spread: 0,
        color: p.shadow,
    };
    let r = CornerRadius::same(7);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = p.hover;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.6));
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.active.weak_bg_fill = p.press;
    v.widgets.active.bg_fill = p.press;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.open.weak_bg_fill = p.hover;
    v.widgets.open.bg_fill = p.hover;
    let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 10.0;
        s.spacing.scroll.floating = true;
        s.spacing.scroll.fade.strength = 0.0;
        s.interaction.tooltip_delay = 0.45;
        use egui::TextStyle as T;
        s.text_styles.insert(T::Body, reg(14.0));
        s.text_styles.insert(T::Button, reg(14.0));
        s.text_styles.insert(T::Small, reg(12.0));
        s.text_styles.insert(T::Heading, semi(20.0));
    });
}
