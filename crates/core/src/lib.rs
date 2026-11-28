//! asisay-runner-core — ядро раннера SQL-пайплайнов для PostgreSQL/Greenplum.
//!
//! Архитектура на вырост (задача 20261128_590/615 мастер-харнеса lm_hrdo_2):
//! ядро без CLI-специфики; тонкая обёртка — crates/cli; в перспективе
//! Tauri-GUI поверх того же API.
//!
//! Два процесса:
//! - «профиль данных»: SELECT с `capture` → YAML-артефакт (blocklist
//!   персональных данных с fail-семантикой);
//! - «перерасчёт»: последовательное исполнение скриптов, каждый — своя
//!   транзакция.

pub mod artifact;
pub mod blocklist;
pub mod connection;
pub mod error;
pub mod params;
pub mod pipeline;
pub mod report;
pub mod runner;

pub const RUNNER_NAME: &str = "asisay-db-runner";
