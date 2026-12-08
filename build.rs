//! Embute o ícone no `.exe` (o mesmo desenho usado na janela e na bandeja).

#[path = "src/icon.rs"]
mod icon;

use std::path::PathBuf;

/// Arquivo `.ico` com os tamanhos usados pelo Windows (imagens DIB 32 bits).
fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| {
            let rgba = icon::app_icon_rgba(s);
            let mut d = Vec::new();
            for v in [40u32, s, s * 2] {
                d.extend(v.to_le_bytes());
            }
            d.extend(1u16.to_le_bytes());
            d.extend(32u16.to_le_bytes());
            d.extend([0u8; 24]);
            for row in rgba.chunks_exact(s as usize * 4).rev() {
                for p in row.chunks_exact(4) {
                    d.extend([p[2], p[1], p[0], p[3]]);
                }
            }
            // máscara vazia (a transparência vem do canal alfa)
            d.extend(vec![0u8; (s.div_ceil(32) * 4 * s) as usize]);
            d
        })
        .collect();
    let mut out = vec![0, 0, 1, 0];
    out.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&s, img) in sizes.iter().zip(&images) {
        let b = if s >= 256 { 0 } else { s as u8 };
        out.extend([b, b, 0, 0, 1, 0, 32, 0]);
        out.extend((img.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend(img);
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let path = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("vms-lite.ico");
    std::fs::write(&path, ico(&[16, 24, 32, 48, 64, 128, 256])).unwrap();
    let mut res = winresource::WindowsResource::new();
    res.set_icon(path.to_str().unwrap());
    if let Err(e) = res.compile() {
        println!("cargo:warning=ícone não embutido: {e}");
    }
}
