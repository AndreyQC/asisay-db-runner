//! Рантайм-гарда персональных данных: blocklist имён колонок.
//!
//! Совпадение — case-insensitive подстрока. Нарушение в capture-колонках —
//! fatal (RunnerError::Sensitive): артефакт не пишется, запрос надо
//! перепроектировать (рубеж №2 после дизайн-времени, рубеж №3 — ревью
//! исполнителя).

use crate::error::RunnerError;

pub const BUILTIN_TERMS: &[&str] = &[
    // русские
    "фамилия",
    "имя",
    "отчество",
    // англоязычные реквизиты ЛС
    "family_name",
    "first_name",
    "last_name",
    "full_name",
    "birth",
    "born",
    "passport",
    "phone",
    "email",
    "mail",
    "snils",
    "inn",
    "address",
];

#[derive(Debug, Clone)]
pub struct Blocklist {
    terms: Vec<String>,
}

impl Blocklist {
    /// Встроенный список + расширение из пайплайна (`sensitive_columns_extra`).
    pub fn new(extra: &[String]) -> Self {
        let mut terms: Vec<String> = BUILTIN_TERMS
            .iter()
            .map(|t| t.to_lowercase())
            .chain(extra.iter().map(|t| t.to_lowercase()))
            .collect();
        terms.sort();
        terms.dedup();
        Blocklist { terms }
    }

    /// Колонки, нарушившие blocklist.
    pub fn violations(&self, columns: &[String]) -> Vec<String> {
        columns
            .iter()
            .filter(|c| {
                let lc = c.to_lowercase();
                self.terms.iter().any(|t| lc.contains(t))
            })
            .cloned()
            .collect()
    }

    /// Ошибка Sensitive, если нарушения есть; иначе Ok.
    pub fn check(
        &self,
        capture: &str,
        stage: &str,
        script: &str,
        columns: &[String],
    ) -> Result<(), RunnerError> {
        let hits = self.violations(columns);
        if hits.is_empty() {
            return Ok(());
        }
        Err(RunnerError::Sensitive {
            capture: capture.to_string(),
            stage: stage.to_string(),
            script: script.to_string(),
            columns: hits.join(", "),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_personal_columns() {
        let bl = Blocklist::new(&[]);
        let hits = bl.violations(&[
            "code".to_string(),
            "Family_Name".to_string(),
            "birth_date".to_string(),
            "uuid".to_string(),
        ]);
        assert_eq!(hits, vec!["Family_Name", "birth_date"]);
    }

    #[test]
    fn russian_terms() {
        let bl = Blocklist::new(&[]);
        let hits = bl.violations(&["Фамилия".to_string(), "код".to_string()]);
        assert_eq!(hits, vec!["Фамилия"]);
    }

    #[test]
    fn extra_terms_from_pipeline() {
        let bl = Blocklist::new(&["grade_title".to_string()]);
        let hits = bl.violations(&["Grade_Title".to_string()]);
        assert_eq!(hits, vec!["Grade_Title"]);
    }

    #[test]
    fn check_ok_without_violations() {
        let bl = Blocklist::new(&[]);
        assert!(bl.check("cap", "stage", "script", &["code".to_string()]).is_ok());
    }

    #[test]
    fn check_err_on_violation() {
        let bl = Blocklist::new(&[]);
        let err = bl
            .check("cap", "stage", "script", &["passport_no".to_string()])
            .unwrap_err();
        assert!(err.to_string().contains("чувствительные колонки"));
    }
}
