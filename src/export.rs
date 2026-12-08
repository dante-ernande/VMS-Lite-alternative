//! Reprodução: exportar um trecho para `.mp4` e a prévia ao arrastar a linha
//! do tempo.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::video::hidden;

/// Pedaço de um arquivo que entra no trecho (segundos dentro do arquivo).
#[derive(Debug, PartialEq)]
pub struct Part {
    pub path: PathBuf,
    pub from: f64,
    pub to: f64,
}

/// `files` = (arquivo, início em segundos do dia, duração), em ordem. Os
/// intervalos sem gravação ficam de fora.
pub fn plan(files: &[(PathBuf, f64, f64)], from: f64, to: f64) -> Vec<Part> {
    files
        .iter()
        .filter_map(|(path, start, dur)| {
            let a = (from - start).max(0.0);
            let b = (to - start).min(*dur);
            (b - a > 0.2).then(|| Part { path: path.clone(), from: a, to: b })
        })
        .collect()
}

/// Lista do demuxer `concat` (apóstrofos escapados).
fn concat_list(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|p| {
            let name = p.path.to_string_lossy().replace('\'', "'\\''");
            format!("file '{name}'\ninpoint {:.3}\noutpoint {:.3}\n", p.from, p.to)
        })
        .collect()
}

/// Copia o trecho sem recomprimir: o corte inicial cai no keyframe anterior.
pub fn run(ffmpeg: &str, parts: &[Part], out: &Path) -> Result<PathBuf, String> {
    if parts.is_empty() {
        return Err(crate::i18n::tr("Não há gravação nesse trecho").into());
    }
    let dir = out.parent().ok_or("pasta inválida")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let list = out.with_extension("txt");
    std::fs::write(&list, concat_list(parts)).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list)
        .args(["-map", "0:v", "-map", "0:a?", "-c", "copy", "-movflags", "+faststart"])
        .arg(out)
        .stdin(Stdio::null());
    hidden(&mut cmd);
    let res = cmd.output();
    let _ = std::fs::remove_file(&list);
    match res {
        Ok(o) if o.status.success() => Ok(out.to_path_buf()),
        Ok(o) => {
            let _ = std::fs::remove_file(out);
            Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("ffmpeg").to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Um quadro pequeno do arquivo, para a prévia.
pub fn thumbnail(ffmpeg: &str, path: &Path, at: f64) -> Option<egui::ColorImage> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-loglevel", "error", "-nostdin", "-ss", &format!("{:.2}", at.max(0.0)), "-i"])
        .arg(path)
        .args(["-an", "-frames:v", "1", "-vf", "scale=240:-2", "-f", "image2pipe", "-vcodec", "png", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    hidden(&mut cmd);
    let out = cmd.output().ok()?;
    let img = image::load_from_memory(&out.stdout).ok()?.to_rgb8();
    Some(egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trecho_atravessa_arquivos_e_pula_buracos() {
        let f = |n: &str, s: f64| (PathBuf::from(n), s, 60.0);
        let v = [f("a", 0.0), f("b", 60.0), f("c", 300.0)];
        let p = plan(&v, 30.0, 310.0);
        assert_eq!(p.len(), 3);
        assert_eq!((p[0].from, p[0].to), (30.0, 60.0));
        assert_eq!((p[1].from, p[1].to), (0.0, 60.0));
        assert_eq!((p[2].from, p[2].to), (0.0, 10.0));
        assert!(plan(&v, 150.0, 200.0).is_empty());
        assert!(concat_list(&plan(&[f("d'e", 0.0)], 0.0, 5.0)).starts_with("file 'd'\\''e'\n"));
    }

    /// Usa o ffmpeg: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn exporta_e_gera_previa() {
        let root = std::env::temp_dir().join(format!("vms-lite export {}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut files = Vec::new();
        for i in 0..2 {
            let p = root.join(format!("{i}.mkv"));
            let ok = Command::new("ffmpeg")
                .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=10", "-g", "10", "-pix_fmt", "yuv420p"])
                .arg(&p)
                .status()
                .unwrap();
            assert!(ok.success());
            files.push((p, i as f64 * 10.0, 10.0));
        }
        let out = run("ffmpeg", &plan(&files, 5.0, 15.0), &root.join("saida.mp4")).unwrap();
        let d = crate::video::probe_duration("ffmpeg", &out).unwrap();
        let thumb = thumbnail("ffmpeg", &files[0].0, 3.0).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert!((9.0..12.0).contains(&d), "duração {d}");
        assert_eq!(thumb.size, [240, 180]);
    }
}
