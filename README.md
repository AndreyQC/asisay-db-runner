# asisay-db-runner

Rust-раннер SQL-пайплайнов для PostgreSQL/Greenplum:
**подключаемся к БД → исполняем запросы по пайплайну → сохраняем результаты.**

Два процесса одной утилитой:

- **профиль данных** — SELECT-выборки по сущности с `capture` → YAML-артефакт
  (blocklist персональных данных с fail-семантикой); для передачи команде
  разработчиков для воспроизведения дефектов на синтетике;
- **перерасчёт** — последовательное исполнение DML-скриптов, каждый — своя
  транзакция.

Требования: **без установки** (одиночный exe), **малый размер** (~2 МБ),
эффективность. CLI сейчас; ядро (`asisay-runner-core`) — отдельный lib-crate,
готов под будущий Tauri-GUI.

## Сборка

```bash
cargo build --release   # → target/release/asisay-db-runner.exe (~2 МБ)
cargo test              # юнит-тесты ядра
```

## Использование

```bash
asisay-db-runner \
  --conn connections/demo.yaml \
  --pipeline examples/profile_smoke.yaml \
  --param person_code=12345 \
  [--stage NAME] [--out profile.yaml] [--dry-run] \
  [--on-error=stop|continue] [--log report.yaml]
```

Коды выхода: `0` — успех, `1` — фатальная остановка (stop-ошибка / blocklist,
артефакт не пишется), `2` — continue-режим, ошибки зафиксированы в отчёте.

## Формат подключения — db-pm (`connections/*.yaml`)

```yaml
host: db.example
port: 5432
database: cis_zup_dev
username: hrdo_user
password: crypto__ENVOS_CRYPTO_01__gAAAAA…   # только crypto-паттерн
type: postgres
```

Пароль — **только** `crypto__<ENV_VAR>__<fernet-token>`; ключ берётся из
переменной окружения из префикса (plaintext отклоняется). `ssh_tunnel`
в v1 игнорируется. TLS — при `ssl: true` (schannel/Windows cert store).

## Формат пайплайна (стиль pipeline_default.yaml)

```yaml
name: profile-employee
params:                       # дефолты; CLI --param переопределяет
  person_code: ""
sensitive_columns_extra: []   # расширение встроенного blocklist'а
capture_limit: 100            # общая настройка: максимум строк в capture-секции
stages:
  - name: probe
    scripts:
      - sql: "SELECT 1 AS one, '{person_code}' AS echo"   # инлайн-SQL
        capture: probe
  - name: person
    scripts:
      - path: sql/person_smoke.sql                        # файл по пути
        capture: lu_person
  - name: recalc
    scripts:
      - fn: cis_dmt_zup.fun_calc                          # функция БД
        params: {zone: "{zone}"}
```

Три источника шага: `fn` (функция БД с именованными аргументами; v1 — без
capture), `sql` (инлайн), `path` (файл, относительный — от пайплайна).
Маски `{param}` подставляются во все типы; неизвестная маска — ошибка запуска
(дрейф-гарда). `foreach` зарезервирован (не реализован в v1).

`capture_limit` — общая настройка пайплайна: обрезает сохраняемые в capture
строки (запрос вернул 10 000, limit 100 → в артефакт первые 100; в отчёте —
`rows_truncated`). Пример протокола запуска на метаданных (оценочные счётчики
`n_live_tup` всех таблиц всех схем, без сканирования):
[examples/run_protocol_estimated.yaml](examples/run_protocol_estimated.yaml).

## Безопасность персональных данных

1. **дизайн-время** — запросы проектируются так, чтобы ФИО/дата рождения/
   паспорт/телефон/e-mail/СНИЛС/ИНН/адрес не попадали в выборку (только
   коды, UUID, даты);
2. **рантайм-гарда** — blocklist имён колонок (встроенный +
   `sensitive_columns_extra`), проверяется **до исполнения** по метаданным
   запроса (prepare); нарушение → фатальная остановка, артефакт не пишется;
3. **ревью исполнителя** — сотрудник с правом немаскированных данных
   просматривает YAML-артефакт перед передачей.

## Известные ограничения v1

- `foreach`, `session_set`, `skip_if_empty` — зарезервированы, не реализованы;
- значения в артефакте — строки (simple protocol), NULL — `null`;
- только PostgreSQL/Greenplum (протокол 3.0), ClickHouse — не в v1;
- идемпотентность скриптов перерасчёта — ответственность авторов скриптов.
