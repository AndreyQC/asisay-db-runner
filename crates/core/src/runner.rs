//! Исполнение пайплайна: stages последовательно, каждый скрипт — своя
//! транзакция (BEGIN … COMMIT/ROLLBACK). capture-SELECT'ы попадают в
//! артефакт; DML — в отчёт (rows_affected). Все значения — строки
//! (simple protocol), NULL — null в YAML.

use crate::artifact::ArtifactBuilder;
use crate::blocklist::Blocklist;
use crate::error::RunnerError;
use crate::params::Params;
use crate::pipeline::{PipelineConfig, ResolvedSource, Script, Stage};
use crate::report::{RunReport, ScriptOutcome};
use postgres::{Client, SimpleQueryMessage};
use std::path::Path;
use std::time::Instant;

pub struct RunOptions {
    pub stage_filter: Option<String>,
    pub on_error_continue: bool,
    pub dry_run: bool,
    pub connection_alias: String,
    pub pipeline_name: String,
}

/// Прогон пайплайна. Err — fatal (ошибка в режиме stop / blocklist) —
/// артефакт не пишется.
pub fn execute(
    client: &mut Client,
    pipeline: &PipelineConfig,
    params: &Params,
    base_dir: &Path,
    opts: &RunOptions,
) -> Result<(RunReport, ArtifactBuilder), RunnerError> {
    let started = chrono::Utc::now();
    let blocklist = Blocklist::new(&pipeline.sensitive_columns_extra);
    let mut artifact = ArtifactBuilder::new(
        crate::RUNNER_NAME,
        &opts.connection_alias,
        params,
        pipeline.capture_limit,
    );
    let mut outcomes: Vec<ScriptOutcome> = Vec::new();

    let stages: Vec<&Stage> = match &opts.stage_filter {
        Some(f) => vec![pipeline
            .stage(f)
            .ok_or_else(|| RunnerError::Pipeline(format!("stage '{}' не найден", f)))?],
        None => pipeline.stages.iter().collect(),
    };

    for stage in stages {
        for script in &stage.scripts {
            let label = pipeline.script_label(stage, script);
            let t0 = Instant::now();
            let outcome =
                run_script(client, pipeline, stage, script, &label, params, base_dir, &blocklist, opts);
            let duration_ms = t0.elapsed().as_millis();

            match outcome {
                Ok(res) => {
                    if let Some((capture, columns, rows)) = res.captured {
                        artifact.add_capture(&capture, columns, rows);
                    }
                    eprintln!(
                        "[{}] {} {} — {}{} ({} ms)",
                        stage.name,
                        res.status,
                        label,
                        volume(res.rows_captured, res.rows_affected),
                        if res.rows_truncated {
                            format!(" (обрезано capture_limit={})", pipeline.capture_limit.unwrap_or(0))
                        } else {
                            String::new()
                        },
                        duration_ms
                    );
                    outcomes.push(ScriptOutcome {
                        stage: stage.name.clone(),
                        script: label,
                        source: res.source,
                        status: res.status,
                        duration_ms,
                        rows_captured: res.rows_captured,
                        rows_affected: res.rows_affected,
                        rows_truncated: res.rows_truncated,
                        error: None,
                    });
                }
                Err(err) => {
                    let fatal = matches!(err, RunnerError::Sensitive { .. }) || !opts.on_error_continue;
                    eprintln!(
                        "[{}] ERROR {} ({} ms): {}",
                        stage.name, label, duration_ms, err
                    );
                    outcomes.push(ScriptOutcome {
                        stage: stage.name.clone(),
                        script: label,
                        source: source_kind(script),
                        status: "error".to_string(),
                        duration_ms,
                        rows_captured: 0,
                        rows_affected: 0,
                        rows_truncated: false,
                        error: Some(err.to_string()),
                    });
                    if fatal {
                        // артефакт не пишется, прогон прерван
                        let finished = chrono::Utc::now();
                        return Ok((
                            finish_report(started, finished, opts, outcomes, true),
                            artifact,
                        ));
                    }
                }
            }
        }
    }

    let finished = chrono::Utc::now();
    Ok((finish_report(started, finished, opts, outcomes, false), artifact))
}

struct ScriptResult {
    source: String,
    status: String,
    rows_captured: usize,
    rows_affected: u64,
    rows_truncated: bool,
    captured: Option<(String, Vec<String>, Vec<Vec<Option<String>>>)>,
}

#[allow(clippy::too_many_arguments)]
fn run_script(
    client: &mut Client,
    pipeline: &PipelineConfig,
    stage: &Stage,
    script: &Script,
    label: &str,
    params: &Params,
    base_dir: &Path,
    blocklist: &Blocklist,
    opts: &RunOptions,
) -> Result<ScriptResult, RunnerError> {
    let source_kind = source_kind(script);
    let resolved = pipeline.resolve_script(stage, script, params, base_dir)?;
    let (sql, capture) = match resolved {
        ResolvedSource::Function { call_sql } => (call_sql, None),
        ResolvedSource::Statement { sql } => (sql, script.capture.clone()),
    };

    if opts.dry_run {
        return Ok(ScriptResult {
            source: source_kind,
            status: "validated".to_string(),
            rows_captured: 0,
            rows_affected: 0,
            rows_truncated: false,
            captured: None,
        });
    }

    client.simple_query("BEGIN")?;

    // capture: имена колонок — из prepare() (метаданные запроса): известны
    // даже при пустом результате. Blocklist проверяется ДО исполнения —
    // чувствительная выборка не должна выполняться вовсе.
    let prepared_columns: Option<Vec<String>> = if capture.is_some() {
        match client.prepare(&sql) {
            Ok(stmt) => Some(stmt.columns().iter().map(|c| c.name().to_string()).collect()),
            // старые GP без binary-prepare — деградируем к колонкам из строк
            Err(_) => None,
        }
    } else {
        None
    };
    if let (Some(cap), Some(cols)) = (&capture, &prepared_columns) {
        if let Err(e) = blocklist.check(cap, &stage.name, label, cols) {
            let _ = client.simple_query("ROLLBACK");
            return Err(e);
        }
    }

    match execute_simple(client, &sql) {
        Ok((mut columns, rows, rows_affected)) => {
            if columns.is_empty() {
                if let Some(pre) = &prepared_columns {
                    columns = pre.clone();
                }
            }
            client.simple_query("COMMIT")?;
            // общая настройка capture_limit: обрезать сохраняемые строки
            let mut saved = rows.clone();
            let mut truncated = false;
            if let Some(limit) = pipeline.capture_limit {
                if saved.len() > limit {
                    saved.truncate(limit);
                    truncated = true;
                }
            }
            let rows_captured = capture.as_ref().map(|_| saved.len()).unwrap_or(0);
            let captured = capture.map(|c| (c, columns, saved));
            Ok(ScriptResult {
                source: source_kind,
                status: "ok".to_string(),
                rows_captured,
                rows_affected,
                rows_truncated: truncated,
                captured,
            })
        }
        Err(e) => {
            let _ = client.simple_query("ROLLBACK");
            Err(e)
        }
    }
}

/// simple protocol: все значения — строки, NULL — None; rows_affected —
/// из CommandComplete.
fn execute_simple(
    client: &mut Client,
    sql: &str,
) -> Result<(Vec<String>, Vec<Vec<Option<String>>>, u64), RunnerError> {
    let messages = client.simple_query(sql)?;
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<Option<String>>> = Vec::new();
    let mut rows_affected: u64 = 0;
    for msg in messages {
        match msg {
            SimpleQueryMessage::Row(r) => {
                if columns.is_empty() {
                    columns = r.columns().iter().map(|c| c.name().to_string()).collect();
                }
                let row: Vec<Option<String>> = (0..r.len())
                    .map(|i| r.get(i).map(|s| s.to_string()))
                    .collect();
                rows.push(row);
            }
            SimpleQueryMessage::CommandComplete(n) => {
                rows_affected = n;
            }
            _ => {}
        }
    }
    Ok((columns, rows, rows_affected))
}

fn source_kind(script: &Script) -> String {
    if script.function.is_some() {
        "function".to_string()
    } else if script.sql.is_some() {
        "inline".to_string()
    } else {
        "file".to_string()
    }
}

fn volume(rows_captured: usize, rows_affected: u64) -> String {
    if rows_captured > 0 {
        format!("captured {}", rows_captured)
    } else {
        format!("affected {}", rows_affected)
    }
}

fn finish_report(
    started: chrono::DateTime<chrono::Utc>,
    finished: chrono::DateTime<chrono::Utc>,
    opts: &RunOptions,
    outcomes: Vec<ScriptOutcome>,
    fatal: bool,
) -> RunReport {
    RunReport {
        started_at: started.to_rfc3339(),
        finished_at: finished.to_rfc3339(),
        connection: opts.connection_alias.clone(),
        pipeline: opts.pipeline_name.clone(),
        on_error_continue: opts.on_error_continue,
        dry_run: opts.dry_run,
        fatal,
        outcomes,
    }
}
