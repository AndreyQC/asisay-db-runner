-- Слепок журнала процессов: только идентификаторы/флаги/имена процессов.
-- Чувствительные поля (dateofbirth, email и т.п.) в выборку не включаются —
-- blocklist раннера ловит их (fail), если добавить.
SELECT
    process_log_id,
    source_system_key,
    date_of_logging,
    batch_guid,
    process_name,
    '{person_code}' AS param_echo
FROM "cis_dmt_zup"."zup_process_log"
LIMIT 5
