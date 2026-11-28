//! Ошибки раннера.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error("конфиг подключения: {0}")]
    Connection(String),

    #[error("пайплайн: {0}")]
    Pipeline(String),

    #[error("параметры: {0}")]
    Params(String),

    #[error(
        "blocklist: capture '{capture}' (stage '{stage}', script '{script}') содержит чувствительные колонки: {columns}"
    )]
    Sensitive {
        capture: String,
        stage: String,
        script: String,
        columns: String,
    },

    #[error("БД: {0}")]
    Db(#[from] postgres::Error),

    #[error("IO: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Other(String),
}
