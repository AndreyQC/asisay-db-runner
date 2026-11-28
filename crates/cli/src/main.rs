//! asisay-db-runner — тонкий CLI-обёртка над asisay-runner-core.

use anyhow::{bail, Context, Result};
use asisay_runner_core::connection::ConnectionConfig;
use asisay_runner_core::params::Params;
use asisay_runner_core::pipeline::PipelineConfig;
use asisay_runner_core::runner::{self, RunOptions};
use clap::Parser;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "asisay-db-runner",
    version,
    about = "Rust-раннер SQL-пайплайнов для PostgreSQL/Greenplum (профиль данных / перерасчёт)",
    long_about = None
)]
struct Args {
    /// YAML подключения (формат db-pm connections/*.yaml, пароль crypto__ENV__…)
    #[arg(long, value_name = "FILE")]
    conn: PathBuf,

    /// YAML пайплайна (stages → scripts: fn | sql | path, маски {param})
    #[arg(long, value_name = "FILE")]
    pipeline: PathBuf,

    /// параметр подстановки (повторяемо), переопределяет дефолты пайплайна
    #[arg(long = "param", value_name = "K=V")]
    params: Vec<String>,

    /// выполнить только указанный stage
    #[arg(long, value_name = "NAME")]
    stage: Option<String>,

    /// файл YAML-артефакта (по умолчанию <pipeline>.profile.yaml)
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,

    /// валидация без исполнения (маски, файлы, подключение)
    #[arg(long)]
    dry_run: bool,

    /// поведение при ошибке скрипта: stop (по умолчанию) | continue
    #[arg(long, default_value = "stop", value_parser = ["stop", "continue"])]
    on_error: String,

    /// YAML-отчёт прогона (скрипты, статусы, объёмы)
    #[arg(long, value_name = "FILE")]
    log: Option<PathBuf>,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ОШИБКА: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = Args::parse();

    let mut cli_params: Params = BTreeMap::new();
    for p in &args.params {
        let (k, v) = p
            .split_once('=')
            .with_context(|| format!("--param '{}': ожидается k=v", p))?;
        cli_params.insert(k.trim().to_string(), v.to_string());
    }

    let conn = ConnectionConfig::load(&args.conn).context("загрузка подключения")?;
    let pipeline = PipelineConfig::load(&args.pipeline).context("загрузка пайплайна")?;
    pipeline.validate().context("валидация пайплайна")?;

    // CLI-параметры переопределяют дефолты пайплайна
    let mut merged: Params = pipeline.params.clone();
    for (k, v) in cli_params {
        merged.insert(k, v);
    }

    let on_error_continue = match args.on_error.as_str() {
        "stop" => false,
        "continue" => true,
        other => bail!("--on-error: '{}': ожидалось stop|continue", other),
    };

    let pipeline_name = args
        .pipeline
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("pipeline")
        .to_string();

    let opts = RunOptions {
        stage_filter: args.stage.clone(),
        on_error_continue,
        dry_run: args.dry_run,
        connection_alias: conn.alias().to_string(),
        pipeline_name: pipeline_name.clone(),
    };

    eprintln!("подключение к БД '{}'…", conn.alias());
    let mut client = conn.open().context("подключение к БД")?;
    let base_dir = PipelineConfig::base_dir(&args.pipeline);

    let (report, artifact) = runner::execute(&mut client, &pipeline, &merged, &base_dir, &opts)?;

    if opts.dry_run {
        eprintln!("dry-run: артефакт не пишется");
    } else if report.fatal {
        eprintln!("артефакт не пишется: прогон прерван (fatal)");
    } else {
        let out = args.out.clone().unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_default()
                .join(format!("{}.profile.yaml", pipeline_name))
        });
        artifact.write(&out).context("запись артефакта")?;
        println!("артефакт: {}", out.display());
    }

    if let Some(log) = &args.log {
        std::fs::write(log, report.to_yaml())
            .with_context(|| format!("запись отчёта {}", log.display()))?;
        println!("отчёт: {}", log.display());
    }

    println!("{}", report.summary_line());
    if report.fatal {
        std::process::exit(1);
    }
    if report.has_errors() {
        // continue-режим: ошибки зафиксированы в отчёте, но прогон дошёл до конца
        std::process::exit(2);
    }
    Ok(())
}
