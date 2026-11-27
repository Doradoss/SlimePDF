//! Aviso de versiones nuevas: al arrancar se pregunta a GitHub cuál es la última versión
//! publicada del repositorio. Si es más nueva que la instalada se ofrece descargarla.
//!
//! La consulta va por WinHTTP (incluido en Windows) en otro hilo: no añade dependencias y no
//! retrasa el arranque. Sin conexión, simplemente no pasa nada.

/// Repositorio donde se publican las versiones.
pub const REPO: &str = "Doradoss/SlimePDF";

/// Versión de este ejecutable (la de `Cargo.toml`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Release {
    /// «1.2.0» (sin la «v» de la etiqueta).
    pub version: String,
    /// Página de la versión en GitHub.
    pub url: String,
    /// Notas de la versión, tal como se escribieron al publicarla.
    pub notes: String,
}

/// Resultado de una comprobación.
#[derive(Clone, Debug)]
pub enum Check {
    /// Hay una versión más nueva.
    Newer(Release),
    /// La instalada es la última.
    UpToDate,
    /// No se pudo consultar (sin conexión, repositorio sin versiones…).
    Failed(String),
}

/// «v1.10.2» → [1, 10, 2]. Lo que no sea número cuenta como 0.
fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).take(3).map(|x| x.parse().unwrap_or(0)).collect()
}

/// ¿Es `a` más nueva que `b`?
pub fn newer(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (parts(a), parts(b));
    x.resize(3, 0);
    y.resize(3, 0);
    x > y
}

/// GET por HTTPS con WinHTTP. Devuelve el cuerpo de la respuesta.
fn get(host: &str, path: &str) -> Result<Vec<u8>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::*;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let agent = wide(&format!("SlimePDF/{VERSION}"));
    let (whost, wpath, verb) = (wide(host), wide(path), wide("GET"));
    let headers = wide("Accept: application/vnd.github+json\r\n");
    unsafe {
        let session = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0);
        if session.is_null() {
            return Err("sesión".into());
        }
        // 8 s como mucho para cada paso
        WinHttpSetTimeouts(session, 8000, 8000, 8000, 8000);
        let close = |h: *mut core::ffi::c_void| {
            if !h.is_null() {
                WinHttpCloseHandle(h);
            }
        };
        let conn = WinHttpConnect(session, whost.as_ptr(), 443, 0);
        let req = if conn.is_null() { null_mut() } else { WinHttpOpenRequest(conn, verb.as_ptr(), wpath.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE) };
        let mut out = Vec::new();
        let ok = !req.is_null()
            && WinHttpSendRequest(req, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) != 0
            && WinHttpReceiveResponse(req, null_mut()) != 0;
        let mut status = 0u32;
        if ok {
            let mut len = 4u32;
            WinHttpQueryHeaders(req, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut status as *mut u32 as _, &mut len, null_mut());
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(req, &mut avail) == 0 || avail == 0 {
                    break;
                }
                let mut buf = vec![0u8; avail as usize];
                let mut read = 0u32;
                if WinHttpReadData(req, buf.as_mut_ptr() as _, avail, &mut read) == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..read as usize]);
                // una respuesta de versiones nunca es tan grande
                if out.len() > 4 * 1024 * 1024 {
                    break;
                }
            }
        }
        close(req);
        close(conn);
        close(session);
        match (ok, status) {
            (false, _) => Err("conexión".into()),
            (true, 200) => Ok(out),
            (true, s) => Err(format!("HTTP {s}")),
        }
    }
}

/// Pregunta a GitHub por la última versión publicada.
pub fn check() -> Check {
    // SLIME_UPDATE_REPO permite probar contra otro repositorio
    let repo = std::env::var("SLIME_UPDATE_REPO").unwrap_or_else(|_| REPO.to_string());
    let body = match get("api.github.com", &format!("/repos/{repo}/releases/latest")) {
        Ok(b) => b,
        Err(e) => return Check::Failed(e),
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) else { return Check::Failed("json".into()) };
    let tag = v["tag_name"].as_str().unwrap_or("");
    if tag.is_empty() {
        return Check::Failed("sin versión".into());
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if !newer(&version, VERSION) {
        return Check::UpToDate;
    }
    Check::Newer(Release {
        version,
        url: v["html_url"].as_str().map(|s| s.to_string()).unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest")),
        notes: v["body"].as_str().unwrap_or("").trim().to_string(),
    })
}

/// Abre una dirección en el navegador predeterminado.
pub fn open_url(url: &str) {
    // `explorer` abre la URL con el navegador predeterminado sin mostrar consola
    let _ = std::process::Command::new("explorer").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn compara_versiones() {
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("v1.10.0", "1.9.9"));
        assert!(newer("2.0", "1.99.99"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("0.9.0", "1.0.0"));
    }
}
