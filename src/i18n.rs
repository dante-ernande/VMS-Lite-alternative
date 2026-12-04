//! Idiomas da interface: português (original), inglês e espanhol.
//!
//! Os textos são escritos em português no código e passam por `tr`, que
//! procura a tradução em `i18n.tsv` (colunas: pt, en, es). Texto sem
//! tradução aparece em português.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::LazyLock;

pub const LANGS: [(&str, &str); 3] = [("pt", "Português"), ("en", "English"), ("es", "Español")];

static LANG: AtomicU8 = AtomicU8::new(0);

static TABLE: LazyLock<HashMap<&'static str, [&'static str; 2]>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    for line in include_str!("i18n.tsv").lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split('\t');
        if let (Some(pt), Some(en), Some(es)) = (it.next(), it.next(), it.next()) {
            m.insert(pt, [en, es]);
        }
    }
    m
});

pub fn set(code: &str) {
    let i = LANGS.iter().position(|(c, _)| *c == code).unwrap_or(0);
    LANG.store(i as u8, Ordering::Relaxed);
}

/// Traduz um texto escrito em português.
pub fn tr(s: &str) -> &str {
    match LANG.load(Ordering::Relaxed) {
        0 => s,
        l => TABLE.get(s).map(|t| t[l as usize - 1]).filter(|t| !t.is_empty()).unwrap_or(s),
    }
}

/// Como `tr`, para modelos com `{}`: cada `{}` recebe um argumento, em ordem.
pub fn trf(tpl: &str, args: &[&dyn std::fmt::Display]) -> String {
    let t = tr(tpl);
    let mut out = String::with_capacity(t.len() + 16);
    let mut it = args.iter();
    let mut rest = t;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = it.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabela_sem_erros() {
        for (n, line) in include_str!("i18n.tsv").lines().enumerate() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(cols.len(), 3, "linha {}: {line}", n + 1);
            for c in &cols[1..] {
                assert_eq!(c.matches("{}").count(), cols[0].matches("{}").count(), "linha {}: {line}", n + 1);
            }
        }
    }

    #[test]
    fn modelo_com_argumentos() {
        assert_eq!(trf("{} de {}", &[&1, &"x"]), "1 de x");
    }
}
