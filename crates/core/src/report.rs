//! Отчёт прогона (`--log report.yaml`): скрипты, статусы, длительность,
//! объёмы. stderr-логирование ведёт CLI; отчёт — машиночитаемый след.

use serde_yaml::{Mapping, Value};

#[derive(Debug, Clone)]
pub struct ScriptOutcome {
    pub stage: String,
    pub script: String,
    /// function | inline | file
    pub source: String,
    /// ok | validated | error
    pub status: String,
    pub duration_ms: u128,
    pub rows_captured: usize,
    pub rows_affected: u64,
    /// capture обрезан общей настройкой capture_limit
    pub rows_truncated: bool,
    pub error: Option<String>,
}

#[derive(Debug)]
pub struct RunReport {
    pub started_at: String,
    pub finished_at: String,
    pub connection: String,
    pub pipeline: String,
    pub on_error_continue: bool,
    pub dry_run: bool,
    /// true — прогон прерван (stop-ошибка / blocklist): артефакт не пишется
    pub fatal: bool,
    pub outcomes: Vec<ScriptOutcome>,
}

impl RunReport {
    pub fn has_errors(&self) -> bool {
        self.outcomes.iter().any(|o| o.status == "error")
    }

    pub fn summary_line(&self) -> String {
        let ok = self.outcomes.iter().filter(|o| o.status == "ok").count();
        let err = self.outcomes.iter().filter(|o| o.status == "error").count();
        let validated = self
            .outcomes
            .iter()
            .filter(|o| o.status == "validated")
            .count();
        format!(
            "итог: ok={} validated={} errors={} fatal={} (dry_run={})",
            ok, validated, err, self.fatal, self.dry_run
        )
    }

    pub fn to_yaml(&self) -> String {
        let mut root = Mapping::new();
        let mut run = Mapping::new();
        run.insert(
            Value::from("started_at"),
            Value::from(self.started_at.as_str()),
        );
        run.insert(
            Value::from("finished_at"),
            Value::from(self.finished_at.as_str()),
        );
        run.insert(
            Value::from("connection"),
            Value::from(self.connection.as_str()),
        );
        run.insert(Value::from("pipeline"), Value::from(self.pipeline.as_str()));
        run.insert(
            Value::from("on_error_continue"),
            Value::from(self.on_error_continue),
        );
        run.insert(Value::from("dry_run"), Value::from(self.dry_run));
        run.insert(Value::from("fatal"), Value::from(self.fatal));
        root.insert(Value::from("run"), Value::Mapping(run));

        let scripts: Vec<Value> = self
            .outcomes
            .iter()
            .map(|o| {
                let mut m = Mapping::new();
                m.insert(Value::from("stage"), Value::from(o.stage.as_str()));
                m.insert(Value::from("script"), Value::from(o.script.as_str()));
                m.insert(Value::from("source"), Value::from(o.source.as_str()));
                m.insert(Value::from("status"), Value::from(o.status.as_str()));
                m.insert(
                    Value::from("duration_ms"),
                    Value::from(o.duration_ms as u64),
                );
                m.insert(
                    Value::from("rows_captured"),
                    Value::from(o.rows_captured as u64),
                );
                m.insert(Value::from("rows_affected"), Value::from(o.rows_affected));
                m.insert(
                    Value::from("rows_truncated"),
                    Value::from(o.rows_truncated),
                );
                if let Some(e) = &o.error {
                    m.insert(Value::from("error"), Value::from(e.as_str()));
                }
                Value::Mapping(m)
            })
            .collect();
        root.insert(Value::from("scripts"), Value::Sequence(scripts));
        serde_yaml::to_string(&Value::Mapping(root)).unwrap_or_default()
    }
}
