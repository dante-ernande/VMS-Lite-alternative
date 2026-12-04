//! Medição de uso de CPU e memória (por processo ffmpeg e do próprio app).
//!
//! O percentual segue o Gerenciador de Tarefas: 100% = todos os núcleos.

#![allow(unsafe_code)]

use std::process::Child;
use std::time::Instant;

/// Uso de CPU calculado a partir de amostras do tempo de CPU acumulado.
#[derive(Default, Clone)]
pub struct CpuMeter {
    last: Option<(Instant, u64)>,
    pub pct: f32,
}

impl CpuMeter {
    /// `ticks` = tempo de CPU acumulado (unidades de 100 ns).
    pub fn sample(&mut self, ticks: Option<u64>) {
        let Some(t) = ticks else {
            self.last = None;
            self.pct = 0.0;
            return;
        };
        let now = Instant::now();
        if let Some((t0, c0)) = self.last {
            let wall = now.duration_since(t0).as_secs_f64();
            if wall > 0.05 && t >= c0 {
                let cpu = (t - c0) as f64 / 1e7;
                let v = (cpu / wall / cores() as f64 * 100.0) as f32;
                // suaviza para a leitura não pular
                self.pct = if self.pct == 0.0 { v } else { self.pct * 0.5 + v * 0.5 };
            }
        }
        self.last = Some((now, t));
    }
}

pub fn cores() -> f32 {
    std::thread::available_parallelism().map(|n| n.get() as f32).unwrap_or(1.0)
}

#[cfg(windows)]
mod imp {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    fn ft(f: &FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    pub fn ticks(h: HANDLE) -> Option<u64> {
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        // SAFETY: `h` é um handle de processo válido enquanto o Child existir.
        let ok = unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) };
        (ok != 0).then(|| ft(&k) + ft(&u))
    }

    pub fn child_ticks(c: &std::process::Child) -> Option<u64> {
        ticks(c.as_raw_handle() as HANDLE)
    }

    pub fn self_ticks() -> Option<u64> {
        // SAFETY: pseudo-handle do próprio processo, sempre válido.
        ticks(unsafe { GetCurrentProcess() })
    }

    pub fn self_mem_mb() -> Option<f32> {
        let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: estrutura com `cb` preenchido, handle do próprio processo.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.cb) };
        (ok != 0).then(|| m.WorkingSetSize as f32 / (1024.0 * 1024.0))
    }

    pub fn child_mem_mb(c: &std::process::Child) -> Option<f32> {
        let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: handle do processo filho, válido enquanto o Child existir.
        let ok = unsafe { K32GetProcessMemoryInfo(c.as_raw_handle() as HANDLE, &mut m, m.cb) };
        (ok != 0).then(|| m.WorkingSetSize as f32 / (1024.0 * 1024.0))
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn child_ticks(_c: &std::process::Child) -> Option<u64> {
        None
    }
    pub fn self_ticks() -> Option<u64> {
        None
    }
    pub fn self_mem_mb() -> Option<f32> {
        None
    }
    pub fn child_mem_mb(_c: &std::process::Child) -> Option<f32> {
        None
    }
}

pub fn child_ticks(c: &Child) -> Option<u64> {
    imp::child_ticks(c)
}
pub fn self_ticks() -> Option<u64> {
    imp::self_ticks()
}
pub fn self_mem_mb() -> Option<f32> {
    imp::self_mem_mb()
}
pub fn child_mem_mb(c: &Child) -> Option<f32> {
    imp::child_mem_mb(c)
}
