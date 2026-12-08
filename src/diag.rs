//! Log de diagnóstico opcional (`%APPDATA%\VMS Lite\diagnostico.log`), para
//! suporte. Senhas são removidas antes de gravar.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Acima disto o arquivo vira `.antigo` e começa outro.
const MAX_BYTES: u64 = 1_000_000;

static ON: AtomicBool = AtomicBool::new(false);
static LOCK: Mutex<()> = Mutex::new(());

pub fn path() -> PathBuf {
    crate::config::Config::path().with_file_name("diagnostico.log")
}

/// Liga ou desliga; ao ligar anota a versão.
pub fn set(on: bool) {
    if ON.swap(on, Ordering::Relaxed) != on && on {
        log(&format!(
            "VMS Lite {} · {} {} · {} núcleos",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            crate::perf::cores() as u32
        ));
    }
}

pub fn log(msg: &str) {
    if ON.load(Ordering::Relaxed) {
        append(&path(), msg, MAX_BYTES);
    }
}

fn append(file: &Path, msg: &str, max: u64) {
    let Ok(_guard) = LOCK.lock() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(file).map(|m| m.len() > max).unwrap_or(false) {
        let _ = std::fs::rename(file, file.with_extension("antigo.log"));
    }
    let msg = crate::video::redact(msg).replace(['\r', '\n'], " ");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
    }
}

/// Registra falhas inesperadas do app no log, se estiver ligado.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(&format!("PANIC: {info}"));
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_senhas_e_gira_o_arquivo() {
        let dir = std::env::temp_dir().join(format!("vms-diag-{}", std::process::id()));
        let file = dir.join("diagnostico.log");
        append(&file, "falha em rtsp://admin:segredo@10.0.0.2:554/a\nsegunda linha", 10);
        let first = std::fs::read_to_string(&file).unwrap();
        assert!(!first.contains("segredo") && first.lines().count() == 1, "{first}");
        append(&file, "depois", 10);
        assert!(std::fs::read_to_string(&file).unwrap().contains("depois"));
        assert!(file.with_extension("antigo.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
