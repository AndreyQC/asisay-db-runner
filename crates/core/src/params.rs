//! Параметры пайплайна и подстановка масок `{param}` — тот же стиль, что
//! `{zone}`/`{period}` в pipeline_default.yaml мастер-харнеса.
//!
//! Дрейф-гарда: маска в тексте, не разрешившаяся в параметр, — ошибка
//! запуска. Не-идентификаторное содержимое в фигурных скобках (например,
//! JSON-литерал `'{"a":1}'`) маской не считается.

use crate::error::RunnerError;
use std::collections::{BTreeMap, BTreeSet};

pub type Params = BTreeMap<String, String>;

/// Идентификаторная маска: `[A-Za-z_][A-Za-z0-9_]*`.
pub fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Все идентификаторные маски `{...}` в тексте (без дублей, по порядку).
pub fn find_masks(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(rel) = text[i + 1..].find('}') {
                let inner = &text[i + 1..i + 1 + rel];
                if is_ident(inner) && !out.iter().any(|m| m == inner) {
                    out.push(inner.to_string());
                }
                i += rel + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Подстановка `{mask}` в текст; неизвестная маска — ошибка (дрейф-гарда).
pub fn substitute(text: &str, params: &Params) -> Result<String, RunnerError> {
    let masks = find_masks(text);
    let mut missing: Vec<String> = Vec::new();
    for m in &masks {
        if !params.contains_key(m) {
            missing.push(m.clone());
        }
    }
    if !missing.is_empty() {
        let available: Vec<String> = params.keys().cloned().collect();
        return Err(RunnerError::Params(format!(
            "не заданы параметры: {} (доступные: {})",
            missing.join(", "),
            if available.is_empty() {
                "нет".to_string()
            } else {
                available.join(", ")
            }
        )));
    }
    let mut out = text.to_string();
    for m in &masks {
        let needle = format!("{{{}}}", m);
        if let Some(v) = params.get(m) {
            out = out.replace(&needle, v);
        }
    }
    Ok(out)
}

/// Маски, встречающиеся в наборе текстов (для валидации значений параметров
/// функций).
pub fn all_masks<'a, I: IntoIterator<Item = &'a str>>(texts: I) -> BTreeSet<String> {
    texts
        .into_iter()
        .flat_map(find_masks)
        .collect::<BTreeSet<String>>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_masks_basic() {
        let masks = find_masks("SELECT * FROM t WHERE z='{zone}' AND p='{period}'");
        assert_eq!(masks, vec!["zone", "period"]);
    }

    #[test]
    fn find_masks_ignores_json_and_empty() {
        let masks = find_masks("SELECT '{\"a\":1}', '{}', '{ok}'");
        assert_eq!(masks, vec!["ok"]);
    }

    #[test]
    fn substitute_ok() {
        let mut params: Params = BTreeMap::new();
        params.insert("zone".to_string(), "s1".to_string());
        let out = substitute("k='{zone}'", &params).unwrap();
        assert_eq!(out, "k='s1'");
    }

    #[test]
    fn substitute_drift_guard() {
        let params: Params = BTreeMap::new();
        let err = substitute("k='{unknown}'", &params).unwrap_err();
        assert!(err.to_string().contains("не заданы параметры"));
    }

    #[test]
    fn substitute_json_literal_untouched() {
        let params: Params = BTreeMap::new();
        let out = substitute("SELECT '{\"a\":1}'", &params).unwrap();
        assert_eq!(out, "SELECT '{\"a\":1}'");
    }
}
