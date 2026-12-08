/// Ícone do app (mesmo desenho do logo) em RGBA, com antisserrilhado.
pub fn app_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let accent = [79.0f32, 140.0, 255.0];
    const SS: usize = 4;
    for y in 0..size {
        for x in 0..size {
            let (mut cov_bg, mut cov_w, mut cov_r) = (0.0f32, 0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = (x as f32 + (sx as f32 + 0.5) / SS as f32) / s;
                    let py = (y as f32 + (sy as f32 + 0.5) / SS as f32) / s;
                    // quadrado arredondado
                    let r = 0.24;
                    let qx = (px - 0.5).abs() - (0.5 - r);
                    let qy = (py - 0.5).abs() - (0.5 - r);
                    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                    if d <= 0.0 {
                        cov_bg += 1.0;
                        let dc = ((px - 0.5).powi(2) + (py - 0.5).powi(2)).sqrt();
                        if (dc - 0.27).abs() <= 0.045 || dc <= 0.115 {
                            cov_w += 1.0;
                        }
                        if ((px - 0.79).powi(2) + (py - 0.21).powi(2)).sqrt() <= 0.075 {
                            cov_r += 1.0;
                        }
                    }
                }
            }
            let n = (SS * SS) as f32;
            let (a, w, rr) = (cov_bg / n, cov_w / n, cov_r / n);
            let mut c = accent;
            for k in 0..3 {
                c[k] = c[k] * (1.0 - w - rr).max(0.0) + 255.0 * w + [255.0, 90.0, 90.0][k] * rr;
            }
            let i = ((y * size + x) * 4) as usize;
            out[i] = c[0].min(255.0) as u8;
            out[i + 1] = c[1].min(255.0) as u8;
            out[i + 2] = c[2].min(255.0) as u8;
            out[i + 3] = (a * 255.0) as u8;
        }
    }
    out
}
