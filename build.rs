//! Genera el icono del ejecutable a partir del logo SVG.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/icono-claro.svg");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico_path = out.join("slimepdf.ico");
    if let Err(e) = make_ico(&manifest.join("assets").join("icono-claro.svg"), &ico_path) {
        println!("cargo:warning=No se pudo crear el icono: {e}");
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico_path.to_str().unwrap());
    res.set("ProductName", "SlimePDF");
    res.set("FileDescription", "SlimePDF");
    if let Err(e) = res.compile() {
        println!("cargo:warning=No se pudo incrustar el icono: {e}");
    }
}

fn make_ico(svg: &Path, out: &Path) -> Result<(), String> {
    let data = std::fs::read(svg).map_err(|e| e.to_string())?;
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default())
        .map_err(|e| e.to_string())?;
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        let mut pix = resvg::tiny_skia::Pixmap::new(size, size).ok_or("pixmap")?;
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
        let img = ico::IconImage::from_rgba_data(size, size, rgba);
        dir.add_entry(ico::IconDirEntry::encode(&img).map_err(|e| e.to_string())?);
    }
    let f = std::fs::File::create(out).map_err(|e| e.to_string())?;
    dir.write(f).map_err(|e| e.to_string())
}
