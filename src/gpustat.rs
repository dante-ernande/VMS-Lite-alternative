//! Uso da GPU por processo, pelos contadores "GPU Engine" do Windows (os
//! mesmos do Gerenciador de Tarefas).

#![allow(unsafe_code)]

use std::collections::HashMap;

/// PID de uma instância como `pid_1234_luid_..._engtype_3D`.
#[cfg_attr(not(windows), allow(dead_code))]
fn pid_of(instance: &str) -> Option<u32> {
    instance.strip_prefix("pid_")?.split('_').next()?.parse().ok()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
    };

    pub struct GpuMeter {
        query: isize,
        counter: isize,
    }

    impl GpuMeter {
        pub fn new() -> Option<Self> {
            let path: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage\0".encode_utf16().collect();
            // SAFETY: ponteiros de saída válidos; o caminho termina em zero.
            unsafe {
                let mut query = 0isize;
                if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                    return None;
                }
                let mut counter = 0isize;
                if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) != 0 {
                    PdhCloseQuery(query);
                    return None;
                }
                PdhCollectQueryData(query);
                Some(Self { query, counter })
            }
        }

        /// Uso (%) por PID desde a amostra anterior: o motor mais ocupado.
        pub fn sample(&mut self) -> HashMap<u32, f32> {
            let mut usage = HashMap::new();
            // SAFETY: primeiro pede o tamanho; depois lê num buffer alinhado
            // desse tamanho. Os nomes apontam para dentro do próprio buffer.
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return usage;
                }
                let (mut size, mut count) = (0u32, 0u32);
                let r = PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut());
                if r != PDH_MORE_DATA || size == 0 {
                    return usage;
                }
                let mut buf = vec![0u64; (size as usize).div_ceil(8)];
                let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 {
                    return usage;
                }
                for item in std::slice::from_raw_parts(items, count as usize) {
                    let len = (0..512).take_while(|&i| *item.szName.add(i) != 0).count();
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(item.szName, len));
                    if let Some(pid) = pid_of(&name) {
                        let v = item.FmtValue.Anonymous.doubleValue as f32;
                        let e: &mut f32 = usage.entry(pid).or_default();
                        *e = e.max(v);
                    }
                }
            }
            usage
        }
    }

    impl Drop for GpuMeter {
        fn drop(&mut self) {
            // SAFETY: consulta aberta em `new`.
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub struct GpuMeter;
    impl GpuMeter {
        pub fn new() -> Option<Self> {
            None
        }
        pub fn sample(&mut self) -> HashMap<u32, f32> {
            HashMap::new()
        }
    }
}

pub use imp::GpuMeter;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_da_instancia() {
        assert_eq!(pid_of("pid_4321_luid_0x0_0x1_phys_0_eng_3_engtype_VideoDecode"), Some(4321));
        assert_eq!(pid_of("_Total"), None);
    }

    #[test]
    #[ignore]
    fn le_os_contadores_do_windows() {
        let mut m = GpuMeter::new().expect("contadores de GPU");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let u = m.sample();
        println!("{} processos usando a GPU", u.len());
        assert!(!u.is_empty() && u.values().all(|v| v.is_finite() && *v >= 0.0));
    }
}
