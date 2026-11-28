//! YAML-артефакт профиля данных:
//! `meta` (runner/generated_at/connection/params) + секции capture
//! (`columns` + `rows`). Пишется ТОЛЬКО после успешного прогона
//! (fail-семантика blocklist'а).

use crate::error::RunnerError;
use crate::params::Params;
use serde_yaml::{Mapping, Value};

pub struct ArtifactBuilder {
    root: Mapping,
    sections: usize,
}

impl ArtifactBuilder {
    pub fn new(
        runner: &str,
        connection_alias: &str,
        params: &Params,
        capture_limit: Option<usize>,
    ) -> Self {
        let mut meta = Mapping::new();
        meta.insert(
            Value::from("runner"),
            Value::from(format!("{} ({})", runner, env!("CARGO_PKG_VERSION"))),
        );
        meta.insert(
            Value::from("generated_at"),
            Value::from(chrono::Utc::now().to_rfc3339()),
        );
        meta.insert(Value::from("connection"), Value::from(connection_alias));
        let mut pm = Mapping::new();
        for (k, v) in params {
            pm.insert(Value::from(k.as_str()), Value::from(v.as_str()));
        }
        meta.insert(Value::from("params"), Value::Mapping(pm));
        if let Some(limit) = capture_limit {
            meta.insert(Value::from("capture_limit"), Value::from(limit as u64));
        }

        let mut root = Mapping::new();
        root.insert(Value::from("meta"), Value::Mapping(meta));
        ArtifactBuilder {
            root,
            sections: 0,
        }
    }

    pub fn add_capture(
        &mut self,
        name: &str,
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
    ) {
        let mut section = Mapping::new();
        section.insert(
            Value::from("columns"),
            Value::Sequence(columns.into_iter().map(Value::from).collect()),
        );
        let rows_seq: Vec<Value> = rows
            .into_iter()
            .map(|row| {
                Value::Sequence(
                    row.into_iter()
                        .map(|cell| match cell {
                            Some(s) => Value::from(s),
                            None => Value::Null,
                        })
                        .collect(),
                )
            })
            .collect();
        section.insert(Value::from("rows"), Value::Sequence(rows_seq));
        self.root
            .insert(Value::from(name.to_string()), Value::Mapping(section));
        self.sections += 1;
    }

    pub fn sections(&self) -> usize {
        self.sections
    }

    pub fn to_yaml(&self) -> String {
        serde_yaml::to_string(&Value::Mapping(self.root.clone())).unwrap_or_default()
    }

    pub fn write(&self, path: &std::path::Path) -> Result<(), RunnerError> {
        std::fs::write(path, self.to_yaml()).map_err(|e| {
            RunnerError::Io(std::io::Error::new(
                e.kind(),
                format!("{}: {}", path.display(), e),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn artifact_structure() {
        let mut params: Params = BTreeMap::new();
        params.insert("employee_code".to_string(), "123".to_string());
        let mut a = ArtifactBuilder::new("asisay-db-runner", "cis_zup_dev", &params, Some(100));
        a.add_capture(
            "lu_person",
            vec!["code".to_string(), "note".to_string()],
            vec![
                vec![Some("123".to_string()), None],
                vec![Some("124".to_string()), Some("ok".to_string())],
            ],
        );
        let yaml = a.to_yaml();
        assert!(yaml.contains("meta:"));
        assert!(yaml.contains("connection: cis_zup_dev"));
        assert!(yaml.contains("capture_limit: 100"));
        assert!(yaml.contains("lu_person:"));
        assert!(yaml.contains("columns:"));
        assert!(yaml.contains("rows:"));
        assert!(yaml.contains("null"));
        assert_eq!(a.sections(), 1);
    }
}
