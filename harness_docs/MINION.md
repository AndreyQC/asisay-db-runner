<!-- [<[harness-yaml]]
id: 01M8GTWVECEM332TBHTBXK323A
project: asisay-db-runner
title: "MINION — карта мастеров asisay-db-runner"
type: doc
created: 2026-11-28
related: []
[[harness-yaml]>] -->

> 🔖 **harness-yaml** · документ в реестре · id `01M8GTWVECEM332TBHTBXK323A` · метаданные — в source

# MINION — карта мастеров asisay-db-runner

Этот репо — миньон: работа ведётся сессиями мастер-харнесов ниже.
Квалификатор `@<repo>` = `project.id` мастера (git-имя репо).

| Квалификатор | Клон мастера | Примечание |
|---|---|---|
| @personal-tasks | `C:/repos/personal/personal-tasks` | онбординг миньона |
| @lm_hrdo_2 | `C:/repos/reksoft/locomoko/lm_hrdo_2` | онбординг миньона |

## Резолв межрепо-ссылок

`harness-ulid:<ULID>@<repo>` → клон мастера из таблицы →
`make doc-find ID=<ULID>` (или `ID=<префикс>`) в клоне. Автоматизации
резолва нет: глобальный резолв ULID снимет `asisay_memory_service`
(единое пространство документов, пер-репо инжест реестров).

## Добавление мастера

Новый мастер дописывает строку в таблицу своим `minion-onboard`
(из клона мастера); вручную — только при коллизии имён репо
(эскалация квалификатора до `@<group>/<repo>`).
