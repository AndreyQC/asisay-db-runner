//! Пайплайн — YAML в стиле stage/foreach мастер-харнеса
//! (`tests/datasets/pipeline_default.yaml`), но с источниками SQL
//! `function | inline | file` вместо `functions` (вызовы fun_* в БД).

use crate::error::RunnerError;
use crate::params;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
pub struct PipelineConfig {
    #[serde(default)]
    pub name: String,
    /// дефолты параметров; CLI --param переопределяет
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    /// расширение встроенного blocklist'а персональных данных
    #[serde(default)]
    pub sensitive_columns_extra: Vec<String>,
    /// общая настройка: максимум строк, сохраняемых в одну capture-секцию
    /// (запрос вернул 10 000, limit 100 → в артефакт попадут первые 100)
    #[serde(default)]
    pub capture_limit: Option<usize>,
    pub stages: Vec<Stage>,
}

#[derive(Debug, Deserialize)]
pub struct Stage {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// зарезервировано; в v1 не реализуется — непустое значение = ошибка
    #[serde(default)]
    pub foreach: Vec<String>,
    #[serde(default)]
    pub scripts: Vec<Script>,
}

#[derive(Debug, Deserialize)]
pub struct Script {
    #[serde(default)]
    pub name: String,
    /// вызов существующей функции БД (schema-квалификация допускается)
    #[serde(rename = "fn", default)]
    pub function: Option<String>,
    /// инлайн-SQL прямо в YAML
    #[serde(default)]
    pub sql: Option<String>,
    /// путь к SQL-файлу (относительный — от файла пайплайна)
    #[serde(default)]
    pub path: Option<String>,
    /// для `fn` — именованные аргументы (значения могут нести {маски})
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    /// SELECT → секция YAML-артефакта; только для inline/file (v1)
    #[serde(default)]
    pub capture: Option<String>,
}

/// Разрешённый источник SQL.
#[derive(Debug, Clone)]
pub enum ResolvedSource {
    /// SELECT * FROM fn("arg" => 'value', ...) — собран, параметры подставлены
    Function { call_sql: String },
    /// готовый текст (inline или файл), маски подставлены
    Statement { sql: String },
}

impl PipelineConfig {
    pub fn load(path: &Path) -> Result<Self, RunnerError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| RunnerError::Pipeline(format!("{}: {}", path.display(), e)))?;
        let cfg: PipelineConfig = serde_yaml::from_str(&text)
            .map_err(|e| RunnerError::Pipeline(format!("{}: {}", path.display(), e)))?;
        Ok(cfg)
    }

    /// Каталог файла пайплайна (база для относительных путей скриптов).
    pub fn base_dir(path: &Path) -> PathBuf {
        path.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    pub fn stage(&self, name: &str) -> Option<&Stage> {
        self.stages.iter().find(|s| s.name == name)
    }

    /// Статическая валидация (дрейф-гарда формата).
    pub fn validate(&self) -> Result<(), RunnerError> {
        if self.stages.is_empty() {
            return Err(RunnerError::Pipeline("нет stages".to_string()));
        }
        for st in &self.stages {
            if !st.foreach.is_empty() {
                return Err(RunnerError::Pipeline(format!(
                    "stage '{}': foreach не реализован в v1 (поле зарезервировано)",
                    st.name
                )));
            }
            if st.scripts.is_empty() {
                return Err(RunnerError::Pipeline(format!(
                    "stage '{}': нет scripts",
                    st.name
                )));
            }
            for sc in &st.scripts {
                let sources = [&sc.function, &sc.sql, &sc.path]
                    .iter()
                    .filter(|x| x.is_some())
                    .count();
                if sources != 1 {
                    return Err(RunnerError::Pipeline(format!(
                        "stage '{}', script '{}': нужен ровно один из fn/sql/path (найдено {})",
                        st.name,
                        self.script_label(st, sc),
                        sources
                    )));
                }
                if sc.function.is_some() && sc.capture.is_some() {
                    return Err(RunnerError::Pipeline(format!(
                        "stage '{}', script '{}': capture с fn не поддерживается в v1",
                        st.name,
                        self.script_label(st, sc)
                    )));
                }
                if let Some(fn_name) = &sc.function {
                    if !is_function_name(fn_name) {
                        return Err(RunnerError::Pipeline(format!(
                            "stage '{}', script '{}': имя функции '{}' — ожидаются [A-Za-z0-9_.]",
                            st.name,
                            self.script_label(st, sc),
                            fn_name
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Человекочитаемая метка скрипта для лога/отчёта.
    pub fn script_label(&self, stage: &Stage, s: &Script) -> String {
        if !s.name.is_empty() {
            return s.name.clone();
        }
        if let Some(cap) = &s.capture {
            return cap.clone();
        }
        if let Some(f) = &s.function {
            return f.clone();
        }
        if let Some(p) = &s.path {
            return p.clone();
        }
        if let Some(sql) = &s.sql {
            let head: String = sql.chars().take(32).collect();
            return format!("{}#inline \"{}…\"", stage.name, head.replace('\n', " "));
        }
        format!("{}#{}", stage.name, "unknown")
    }

    /// Разрешить источник скрипта в готовый SQL (маски подставлены).
    pub fn resolve_script(
        &self,
        stage: &Stage,
        script: &Script,
        params: &BTreeMap<String, String>,
        base_dir: &Path,
    ) -> Result<ResolvedSource, RunnerError> {
        let label = self.script_label(stage, script);
        if let Some(fn_name) = &script.function {
            if script.params.is_empty() {
                return Ok(ResolvedSource::Function {
                    call_sql: format!("SELECT * FROM {}()", fn_name),
                });
            }
            let mut parts = Vec::new();
            for (k, v) in &script.params {
                if !params::is_ident(k) {
                    return Err(RunnerError::Pipeline(format!(
                        "script '{}': имя аргумента '{}' — не идентификатор",
                        label, k
                    )));
                }
                let value = params::substitute(v, params)?;
                parts.push(format!("\"{}\" => '{}'", k, value.replace('\'', "''")));
            }
            return Ok(ResolvedSource::Function {
                call_sql: format!("SELECT * FROM {}({})", fn_name, parts.join(", ")),
            });
        }
        if let Some(sql) = &script.sql {
            return Ok(ResolvedSource::Statement {
                sql: params::substitute(sql, params)?,
            });
        }
        if let Some(rel) = &script.path {
            let path = if Path::new(rel).is_absolute() {
                PathBuf::from(rel)
            } else {
                base_dir.join(rel)
            };
            let text = std::fs::read_to_string(&path).map_err(|e| {
                RunnerError::Pipeline(format!(
                    "script '{}': файл {}: {}",
                    label,
                    path.display(),
                    e
                ))
            })?;
            return Ok(ResolvedSource::Statement {
                sql: params::substitute(&text, params)?,
            });
        }
        Err(RunnerError::Pipeline(format!(
            "script '{}': не задан источник (fn/sql/path)",
            label
        )))
    }
}

fn is_function_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREE_SOURCES: &str = r#"
name: demo
params:
  employee_code: ""
stages:
  - name: inline-stage
    scripts:
      - sql: "SELECT 1"
        capture: one
  - name: file-stage
    scripts:
      - path: sql/lu_person.sql
        capture: lu_person
  - name: fn-stage
    scripts:
      - fn: cis_dmt_zup.fun_calc
        params: {zone: "{zone}"}
"#;

    #[test]
    fn parse_three_sources() {
        let cfg: PipelineConfig = serde_yaml::from_str(THREE_SOURCES).unwrap();
        assert_eq!(cfg.stages.len(), 3);
        cfg.validate().unwrap();
        assert_eq!(cfg.stages[0].scripts[0].sql.as_deref(), Some("SELECT 1"));
        assert_eq!(cfg.stages[1].scripts[0].path.as_deref(), Some("sql/lu_person.sql"));
        assert_eq!(
            cfg.stages[2].scripts[0].function.as_deref(),
            Some("cis_dmt_zup.fun_calc")
        );
    }

    #[test]
    fn validate_rejects_two_sources() {
        let cfg: PipelineConfig = serde_yaml::from_str(
            r#"
stages:
  - name: s
    scripts:
      - sql: "SELECT 1"
        path: a.sql
"#,
        )
        .unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_rejects_capture_with_fn() {
        let cfg: PipelineConfig = serde_yaml::from_str(
            r#"
stages:
  - name: s
    scripts:
      - fn: fun_x
        capture: c
"#,
        )
        .unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_rejects_foreach_v1() {
        let cfg: PipelineConfig = serde_yaml::from_str(
            r#"
stages:
  - name: s
    foreach: [zone]
    scripts:
      - sql: "SELECT 1"
"#,
        )
        .unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn resolve_function_builds_call() {
        let cfg: PipelineConfig = serde_yaml::from_str(
            r#"
stages:
  - name: s
    scripts:
      - fn: cis_dmt_zup.fun_calc
        params: {zone: "{zone}", note: "it's ok"}
"#,
        )
        .unwrap();
        let mut params: BTreeMap<String, String> = BTreeMap::new();
        params.insert("zone".to_string(), "s1".to_string());
        let resolved = cfg
            .resolve_script(&cfg.stages[0], &cfg.stages[0].scripts[0], &params, Path::new("."))
            .unwrap();
        match resolved {
            ResolvedSource::Function { call_sql } => {
                // BTreeMap: аргументы в алфавитном порядке — детерминированно
                assert_eq!(
                    call_sql,
                    "SELECT * FROM cis_dmt_zup.fun_calc(\"note\" => 'it''s ok', \"zone\" => 's1')"
                );
            }
            _ => panic!("ожидался Function"),
        }
    }

    #[test]
    fn resolve_file_missing_mask_fails() {
        let cfg: PipelineConfig = serde_yaml::from_str(
            r#"
stages:
  - name: s
    scripts:
      - sql: "SELECT '{code}'"
"#,
        )
        .unwrap();
        let params: BTreeMap<String, String> = BTreeMap::new();
        assert!(cfg
            .resolve_script(&cfg.stages[0], &cfg.stages[0].scripts[0], &params, Path::new("."))
            .is_err());
    }
}
