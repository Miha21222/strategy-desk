# Контракты между крейтами

Меняет только тимлид. Агент, которому нужно другое, пишет это в отчёте.

> С 0.3.0 Electron-кода в репозитории нет. Пути `src/…`, `scripts/preview/…`, `workflows/…` здесь — история: `git show v0.2.3:<путь>`. Генераторы эталонов (`rust/fixtures/tools/*.ts`, `capture-*.sh`) — в коммите `346b611`; эталоны заморожены (`rust/fixtures/golden/README.md`).

## desk-core (чисто, без I/O)

Модули и что в них переезжает из TS:

| Модуль | Из TS | Публичное |
| --- | --- | --- |
| `vault` | типы `src/shared/macro.ts` | структуры файлов `state/*` (`ScaleFile`, `MacroFile`, `ReviewFile`, `HumanRead`, `DayAnswers`, `Remember`, `Drift`, `Week`, `Ideas`, `Shots`, …) с `serde`, неизвестные поля не роняют разбор |
| `normalize` | `normalize*` | `fn normalize_<kind>(serde_json::Value) -> <Type>` — та же терпимость к старым версиям и пустым полям, что в TS |
| `day` | `loadDay()` из `src/main/macro-state.ts` (чистая часть) | `DayInput` (имя файла → байты) → `Day` (то, что отдаёт `loadDay`). `Day` сериализуется в тот же JSON, что `scripts/preview/dump.ts` — это и есть golden-тест |
| `zones`, `gauge` | зоны ±15/±40 %, геометрия спидометра | чистые функции от `ScaleConfig` |
| `windows` | состояния окон 09:30/16:00/20:00, ТЗ №21 | `fn window_state(region, now: DateTime<Utc>, day: &Day) -> WindowState`; часы окон из `chrono-tz` (Europe/Berlin, America/New_York) |
| `stats` | CSV-статистика | `fn factor_stats(csv: &str) -> FactorStats` |
| `names` | построение имён файлов | `fn state_file(kind, date: NaiveDate, region) -> String` — только из проверенной даты |

Время: `desk-core` никогда не вызывает `Utc::now()`. `now` приходит аргументом.

## desk-app ↔ desk-ui

UI не ждёт ничего на кадре. Он отправляет `Command` и рисует последний `Snapshot`.

```rust
// desk-app
pub enum Command {
    OpenDay(NaiveDate),
    Today,
    WriteHumanRead { date: NaiveDate, region: Region, side: HumanSide, before_scale: bool },
    WriteDayAnswers { date: NaiveDate, regions: desk_core::vault::DayAnswerRegions, note: String },
    LoadShot(String),            // vault-relative; bytes land in Snapshot.shots
    Chat(ChatCommand),          // Send { chat_id, text } | Stop { chat_id } | New { kind }
    CheckStatus,
    LaunchTradingView,
    RunTask(TaskId),            // ids, never commands (rule of the old app)
}

pub struct Snapshot {           // cheap to clone: Arc inside
    pub day: Option<Arc<desk_core::day::Day>>,
    pub days_index: Arc<Vec<DayMark>>,
    pub index: Arc<desk_core::day::MacroIndex>,   // carries no-vault / no-state-dir
    pub shots: Arc<HashMap<String, ShotState>>,   // Ready(LoadedShot) | Refused(reason)
    pub chats: Arc<ChatsView>,
    pub status: Arc<StatusLights>,
    pub tasks: Arc<TasksView>,
    pub errors: Arc<Vec<UserError>>,   // i18n key + vars, never a sentence
    pub rev: u64,                      // bumps on every change
}

pub struct AppHandle { /* send(Command); snapshot() -> Snapshot; set_repaint(Box<dyn Fn() + Send + Sync>) */ }
```

`desk-app` будит UI через колбэк `set_repaint` (в UI — `ctx.request_repaint()`), только когда `rev` изменился.

## Драйвер Claude (desk-app::claude)

Процесс: `claude -p --input-format stream-json --output-format stream-json --verbose [--resume <id>]`, cwd = vault, инструменты `MACRO_ALLOWED`, приложение `prompt/macro-review.md` или `prompt/ask.md`, окружение из `macro_env` (порт `src/main/macro-env.ts`).

```rust
pub enum DriverEvent {
    SessionStarted { session_id: String },
    TextDelta { text: String },
    ToolCall { id: String, name: String, summary: String },
    ToolResult { id: String, ok: bool },
    Usage { input: u64, output: u64, cost_usd: Option<f64> },
    Done { stop: StopReason },
    Error { key: String, detail: String },
}
```

Строка stream-json, которую драйвер не понял, — `tracing::warn` и пропуск, не падение. Обрыв процесса = `Error` + `Done`.

## Запись в vault

Ровно два файла владельца (`human_read_<D>_<region>.json`, `day_answers_<D>.json`): временный файл рядом + rename. Больше Desk в vault ничего не пишет.

## Хуки для замеров (QA · перформанс, docs/rust/PERF.md)

| Хук | Где | Что делает |
| --- | --- | --- |
| `--bench-first-frame` | desk-ui | одна строка JSON `{"first_frame_ms", "rss_mb"}` после первого кадра, выход 0 |
| `DESK_FRAME_STATS=1` | desk-ui | p50/p95/p99/max времени кадра в stderr каждые 10 с |
| `--bench-switch N` | desk-ui | N переключений дня/экрана, `{"switch_ms":[…]}`, выход 0 |
| `DESK_BENCH_AUTOCHAT=1` | desk-ui | после первого кадра сам отправляет одно сообщение в чат |
| `DESK_CLAUDE_BIN=<exe>` | desk-app | запускать этот exe вместо `claude` (для `fake-claude`) |
| `DESK_BENCH_WATCH=1` | desk-app | строка в stderr с `t_unix_ms` на каждый новый `rev` |

## Тестовые швы безоконного `run` (QA · функционал, 29.11)

Тесты уровня exe (`desk-ui/tests/run_exe.rs`) запускают собранный `strategy-desk run …` так, как его
запускает Планировщик. Чтобы такой запуск не трогал данные и Диспетчер учётных данных владельца:

| Шов | Где | Что делает |
| --- | --- | --- |
| `DESK_DATA_DIR=<dir>` | desk-app `paths::data_dir_from_env`, читает `main` только для `run` | папка данных вместо `%APPDATA%\strategy-desk-rs`; такая папка считается «не настоящей»: без импорта `config.json` Electron и без `Documents\Strategy Desk` (как у `AppConfig` с `data_dir`) |
| `DESK_TEST_SECRETS=file` | desk-app `secrets::store_for_run` | секреты из `<data>/test-secrets.json` (`FileStore`, открытый JSON) вместо keyring — **только** вместе с `DESK_DATA_DIR`, и не если эта папка = настоящая папка данных. Обычный запуск (Планировщик, ярлык) не задаёт ни одной переменной и всегда получает Диспетчер учётных данных. Лог запуска пишет `secrets: FileStore(TEST, …)` / `secrets: KeyringStore …` — значения никогда |
| `DESK_CLAUDE_BIN=<exe>` | уже был (см. выше) | в тестах — `fake-claude` из desk-bench, его собирает `cargo test --workspace` (`desk-bench/tests/fake_claude_bin.rs`) |

`desk-app/tests/e2e_windows.rs` (настоящие keyring, Планировщик, HKCU, `uv sync`) — `#[ignore]` и
отказывается работать без `DESK_E2E_FRESH_VM=1` + `GITHUB_ACTIONS=true` + `RUNNER_ENVIRONMENT=github-hosted`:
он удаляет все задачи «Strategy Desk *» / «Trading Macro *» пользователя. Гоняет его только
`.github/workflows/rust-e2e-windows.yml`.

## Решения тимлида (25.11)

- Проверка года 1000–9999 для имён файлов владельца переезжает в `desk_core::names`; в desk-app второй копии нет.
- Метки полосы дней (`DayMark`) пока строит desk-app из `MacroIndex`.
- Точный отрезок окна США в недели рассинхрона часов: 15:00 / 15:30 / 17:30 по Киеву (как в golden `windows.json`, ответ `tz`).

### Решения владельца (30.11, 0.4.0)

- **Новый действующий фикс `Fix::TvAuto`** (проверка `CheckId::Tradingview`, когда TradingView запущен без порта или порт
  занят чужим): кнопка запускает лестницу «Автоисправление TradingView». Это решение того же рода, что новый инструмент в
  allowlist: владелец одобрил его сам. Закрыть TradingView лестница может **только после «да»** владельца на вопрос в
  `NeedsConfirm`; принудительное закрытие — только после второго «да».
- **`OpenUrl`** открывает адрес в браузере по умолчанию, только из allowlist: `https://www.tradingview.com/…`,
  `https://tradingview.com/…`, `https://github.com/Miha21222/…`. Любой другой адрес не открывается (журнал, warn).
- **Отчёт об ошибке** уходит одним HTTPS-запросом на адрес владельца (`report_url` в `rust/packaging/pins.toml`, его
  Cloudflare Worker `relay/bug-report/`); в exe нет ни одного секрета, ключ Resend живёт только в секретах Worker.

## Чат (этап 5)

```rust
pub enum ChatCommand {
    New { kind: ChatKind },                       // Ask → «+ Новый чат»
    OpenMacro { date: NaiveDate },                // один макро-чат на день, title = desk_core::prompts::macro_chat_title
    Open { chat_id: ChatId },                     // любой чат из списка
    SendMacro { date: NaiveDate, text: String },  // в макро-чат дня (например, discuss_prompt)
    Send { chat_id: ChatId, text: String },
    Run { window: WindowId, date: NaiveDate },    // «Запустить / Пересобрать обзор»: OpenMacro + Send(run_command)
    Stop { chat_id: ChatId },
    Rename { chat_id: ChatId, title: String },
    Delete { chat_id: ChatId },                   // только из списка чатов, с подтверждением в UI
}

pub struct ChatsView {
    pub list: Vec<ChatMeta>,                      // новые сверху
    pub open: Option<ChatId>,
    pub transcripts: HashMap<ChatId, Arc<Transcript>>,   // только открытые/последние, не все
}
pub struct ChatMeta { id, kind, title, date: Option<NaiveDate>, created_at, updated_at, session_id: Option<String>, busy: bool, cost_usd: f64 }
pub struct Transcript { pub items: Vec<ChatItem> }       // User{text,at} | Assistant{text,at,live:bool} | Tool{id,name,summary,ok:Option<bool>} | Notice{key,vars}
```

- Хранение: `%APPDATA%\strategy-desk-rs\chats\<id>.json` (meta + transcript), атомарно; чтение старых чатов Electron — не нужно.
- Один процесс `claude` на чат, `--resume <session_id>` при следующем запуске Desk; `busy` чат не принимает `Send` (UI блокирует).
- Макро-чат и «Новый чат» — `macro_env` + `prompt/macro-review.md` / `prompt/ask.md` (через `include_str!`), cwd = vault, инструменты `MACRO_ALLOWED`.
- **Окружение сессии — одно на всех** (29.11): `desk_app::session_env::build` даёт и безоконному `run`, и каждому чату
  (обзор дня, «Пересобрать обзор», «+ Новый чат») один и тот же договор vault: `TV_SESSIONID` из хранилища секретов
  (читается при каждом запуске процесса, регистрируется в редакторе журнала, только в окружении ребёнка),
  `MACRO_PYTHON` + `Scripts` венва первым в PATH, `MACRO_CLAUDE`, `MACRO_VAULT`, `TV_CDP_URL`, `PYTHONIOENCODING`,
  пути рантайма, `DISABLE_AUTOUPDATER`. Нет sessionid — чат всё равно стартует, журнал пишет warn
  (`session env: no TradingView sessionid…`); `run` выходит с 1. Сменились cookie, порт CDP или рантайм — простаивающие
  процессы чатов завершаются, следующий ход стартует с `--resume` и новым окружением.
- Где взять `claude`: `DESK_CLAUDE_BIN`, затем `claude` в PATH; не нашли — `Notice{key:"chat.error.no_claude"}` (мастер настройки — этап 6).
- Стрим: `TextDelta` дописывается в последний `Assistant{live:true}`; снимок обновляется не чаще 30 раз в секунду.

## Подключения, мастер, настройки, расписание (этап 6)

Порядок источников правды — старое приложение: `src/shared/preflight.ts` (проверки и их порядок), `src/main/preflight.ts` (пробы),
`src/shared/tasks.ts` + `src/main/tasks.ts` (задачи), `src/renderer/setup.ts` (страницы мастера), `src/main/status.ts`, `src/main/tv-launch.ts`,
`src/main/runtime-spec.ts`, `src/main/vault-template.ts`, `src/shared/defaults.ts` (настройки), `src/main/macro-env.ts`.
Из ТЗ: пункты 16–20 и 23. Без базы курса (gt-rag), без официального MCP, без Codex, без legacy.

desk-core (чисто):
- `settings`: `Settings { vault, claude_bin, tvmcp_path, cdp_port, theme, scale, macro_mcp, schedule: { eu, us, review, enabled } , setup_skipped }`,
  `serde` с дефолтами и терпимостью к старым полям; `import_electron(old_config_json) -> Settings` (vaultPath, tvmcpPath, cdpPort, theme, macroMcp, расписание; секреты не переносятся).
- `preflight`: `CheckId` (vault, claude, claude_auth, uv, tvmcp, tradingview, cdp, tv_session, scheduler, timezone), `Facts` → `Vec<Check { id, state: Ok|Warn|Fail|Skipped, detail_key, vars, fix: Option<Fix> }>`;
  `Fix` = `Task(TaskId)` | `Copy { text, explain_key }` | `LaunchTradingView` | `PickFolder` | `SetCdpPort(u16)` — тот же список «что делает само», что в старом CLAUDE.md.
- `schedule`: `fn planned_runs(date, settings) -> Vec<PlannedRun { window, at_local }>` и `fn due_window(now, settings) -> Option<WindowId>` — Планировщик будит Desk в обе возможные минуты (например 15:00 и 16:00 для США), `run` сам решает по `windows::window_times`, его ли это окно, иначе выходит с кодом 0 без работы.
- `wizard`: страницы `vault → claude → tvmcp → tradingview → session → schedule`, правила пропуска и «что ослабнет без шага».

desk-app (I/O):
- `settings_store`: `%APPDATA%\strategy-desk-rs\settings.json` атомарно; при первом старте — `import_electron` из `%APPDATA%\strategy-desk\config.json`, если он есть.
- `secrets`: sessionid TradingView в Диспетчере учётных данных (`keyring`, сервис `strategy-desk`, ключ `tv_session`); наружу только `has_tv_session`.
- `status`: лампочки `StatusLights { tradingview, cdp, claude, vault }` по событию (старт, фокус окна, за 5 мин до окна) и по кнопке; TradingView через `sysinfo`, CDP — один GET `/json/version` с таймаутом 1,5 с, Claude — `claude --version` + проверка входа.
- `tv_launch`: запуск TradingView Desktop (MSIX) с `--remote-debugging-port`, никогда не убивает запущенный.
- `tasks`: `TaskId` (claude_install, claude_login, provision_runtime, vault_create, session_check, scheduler_register, scheduler_unregister); UI называет id, не команду; вывод построчно в снимок; ввод в stdin только для claude_login.
- `runtime`: среда Python для tvmcp и скриптов vault — `uv sync --frozen` в `%APPDATA%\strategy-desk-rs\py` (внешний режим: готовый checkout + uv в PATH — как `preferExternal`).
- `vault_template`: создание vault из шаблона, только недостающие файлы, ничего не перезаписывать; шаблон вшивается `include_dir` из `resources/vault-template`, если он подготовлен (`scripts/rust/build-installer.ps1`, шаг 3), иначе пустой.
- `scheduler`: задачи Планировщика Windows через `schtasks`/PowerShell на `strategy-desk.exe run --window <eu|us|review>` в минуты из `planned_runs`; cookie в реестре больше не пишется.
- `run`: безоконный режим `strategy-desk run --window eu|us|review [--date D]`: настройки + sessionid из keyring + `macro_env`, `due_window`, затем `claude -p` с `run_command`, лог в `%APPDATA%\strategy-desk-rs\logs\run-<D>-<w>.log`, код выхода 0/1.

desk-ui: лампочки в боковой панели с «Запустить TradingView», страница «Настройки» (vault с выбором папки, тема, масштаб, sessionid — поле + «Проверить», macroMcp, расписание, «Очистить рантайм»), мастер первого запуска (6 страниц, у каждой ошибки одна кнопка «Исправить»), «Диагностика» — тот же список проверок, вывод задач.

## Установщик и обновления (этап 7)

Из ТЗ: пункт 22 и этап 7. Порт `src/main/updater.ts` и `build/installer.nsh` без electron-updater и electron-builder.

### desk-app ↔ desk-ui: обновления

```rust
// Command (добавлено)
CheckUpdate,      // «Проверить обновления»; раз в сутки то же самое делает сам desk-app, если settings.update_check
DownloadUpdate,   // из Available (или Failed после неудачной загрузки найденной версии)
InstallUpdate,    // из Ready или Blocked; при занятости → Blocked, иначе запуск установщика и ВЫХОД из процесса

// Snapshot (добавлено)
pub update: Arc<UpdateView>,

pub struct UpdateView { pub state: UpdateState, pub current: String, pub checked_at: i64 }   // checked_at: мс, 0 = ни разу
pub enum UpdateState {
    Idle,                                              // после старта, пока ни одной проверки
    Checking,
    UpToDate,
    Available { version: String, notes: String },      // notes = текст релиза (Markdown), ≤ 4000 символов
    Downloading { version: String, done: u64, total: u64 },   // total 0 = размер неизвестен
    Ready { version: String },                         // скачан И проверен sha256
    Blocked { version: String, reason: UpdateBlock },  // нажали «Установить», а что-то идёт; повторное нажатие спрашивает снова
    Failed { error_key: String, detail: String },
}
pub enum UpdateBlock { ChatRunning, TaskRunning, ReviewRunning }   // в этом порядке проверки
```

- Типы — `desk_app::{UpdateView, UpdateState, UpdateBlock}` (модуль `desk_app::update`). Нажатие не в своём состоянии ничего не делает (UI может не прятать кнопки, но лучше прятать).
- **`InstallUpdate` завершает процесс сам** (`std::process::exit(0)` после запуска установщика `/S /RELAUNCH`); UI ничего для этого не делает. Установщик ждёт, пока exe освободится, ставит и запускает Desk снова.
- `ReviewRunning` = живой `<data>\logs\run.lock` (запланированный `strategy-desk run`, который Desk не запускал). `ChatRunning` = любой чат `busy`, `TaskRunning` = любая задача.
- Автоматическая проверка: только в установленной сборке (рядом с exe лежит `uninstall.exe`), не раньше минуты после старта, раз в 24 ч от последней проверки любого рода (`<data>\update.json`, переживает перезапуск; неудачная проверка тоже считается — без шквала повторов), не во время `Checking/Downloading/Ready/Blocked`. Скачивание и установка — только по нажатию.
- В dev-сборке (`cargo run`) проверка и загрузка по кнопке работают, «Установить» отвечает `Failed{update.error.not_installed}`.
- i18n-ключи: `update.error.{bad_answer, no_checksum, not_installed, launch, nothing_to_install}`, `fetch.error.{network, status, io, hash, archive, too_large}`; `detail` — сырой текст (код HTTP, ошибка ОС), не фраза.

### Настройки (desk-core::settings, добавлено)

- `update_check: bool` — по умолчанию `true`; при импорте из Electron — `autoCheckUpdates` (выключает только явный `false`); мусор в файле читается как `true`.
- `tray_reminder: bool` — по умолчанию `false` (и при импорте). Только поле и хранение; трей делает UI.

### Релиз на GitHub (Miha21222/strategy-desk, публичный, без токена)

- Desk читает `GET /repos/Miha21222/strategy-desk/releases?per_page=20` и берёт новейший релиз, который не draft и не prerelease, с тегом-версией (`v0.3.1`) **больше текущей** и с ДВУМЯ ассетами по https:
  `strategy-desk-<version>-x64-setup.exe` и `strategy-desk-<version>-x64-setup.exe.sha256`.
  Релизы Electron (`Strategy-Desk-<v>-x64.exe`, `latest.yml`) по имени не подходят никогда; понижения версии нет.
- `.sha256` — одна строка `<64 hex>  <имя установщика>` (формат sha256sum, как у релизов Electron); BOM/CRLF допустимы, чужое имя = нет суммы.
- Скачивание: `<data>\updates\<имя>.part` → sha256 → переименование; старые файлы в `updates\` удаляются. Файл под настоящим именем всегда проверен.
- Текущая версия: `DESK_VERSION` при сборке (ставит `build-installer.ps1`), иначе версия workspace (`rust/Cargo.toml`, с 0.3.0 — `0.3.0`). `DESK_UPDATE_PRETEND=<версия>` в окружении делает её старше — так владелец проверяет весь путь на настоящем релизе.
- HTTP: `ureq` 3; на Windows TLS самой системы (schannel через native-tls) и её хранилище корней — антивирус с проверкой HTTPS кладёт свой корень туда; rustls + ring стоили бы +2,0 МБ exe. На Linux (dev, тесты) — rustls + platform-verifier. `HTTPS_PROXY` из окружения. Клиент создаётся при первом запросе, не на старте.

### Установщик (`rust/packaging/installer.nsi`)

- Per-user, без UAC: `%LOCALAPPDATA%\Programs\<SD_DIRNAME>`, ярлык в меню «Пуск», запись в HKCU `…\Uninstall\StrategyDeskRs`.
  Раскладка: `strategy-desk.exe`, `tvmcp\` (pyproject + uv.lock + исходники), `uninstall.exe`. uv в поставке нет.
- **`SD_DIRNAME` = «Strategy Desk RS», и в 0.3.0 тоже**: Electron стоит в `%LOCALAPPDATA%\Programs\Strategy Desk` со своим `resources\tvmcp` и на время перехода остаётся установленным; общая папка значила бы, что любой из двух деинсталляторов ломает второе приложение. Обновление ставится в папку из `InstallDirRegKey`, поэтому переименование позже — это миграция, а не параметр `-DirName`.
- Ключи: `/S` (тихо), `/D=<папка>` (последним, без кавычек), `/RELAUNCH` (запустить Desk после установки — так зовёт updater). Установка поверх запущенного Desk ждёт до 60 с, пока exe освободится; потом спрашивает (тихо: код 2, ничего не заменено).
- Деинсталлятор: спрашивает про `%APPDATA%\strategy-desk-rs\py` (тихо = оставить, `/REMOVERUNTIME` = удалить), удаляет задачи Планировщика `Strategy Desk *`, которые запускают ИМЕННО этот exe; настройки, чаты, логи и vault не трогает.

### Пины и uv (`rust/packaging/pins.toml` — одно место)

- `tvmcp_repo` + `tvmcp_commit` (сейчас `a1c1bc1`, 2026-09-22), `uv_version` (0.13.10), `uv_url`, `uv_sha256`, `uv_member`, `uv_exe_sha256`. Читают: `desk_app::pins` (`include_str!`), `build-installer.ps1`, релизный workflow.
- **uv не вшит** (uv.exe ≈ 33 МБ при бюджете установщика 20 МБ). Задача `provision_runtime` первым шагом скачивает колесо uv с PyPI (`files.pythonhosted.org`, официальная сборка astral-sh), сверяет sha256 колеса и затем самого `uv.exe`, кладёт его в `<data>\py\uv\<version>\uv.exe`; уже лежащий там файл используется только при совпадении суммы. Каждый шаг — строка вывода задачи; команда в `TaskState::command` — две строки (скачивание с URL и суммой, затем `uv sync`). Ошибки — `fetch.error.*`.
  Почему PyPI, а не zip из GitHub Releases astral-sh: сумма берётся из JSON PyPI и проверена при закреплении; адрес на `files.pythonhosted.org` неизменяем. `uv.exe` рядом с `strategy-desk.exe` (ручная офлайн-раскладка) имеет приоритет — тогда скачивания нет.
- Сборка релиза — только на ПК владельца: `scripts/rust/build-installer.ps1 -Version 0.3.0` (шаблон vault — шаг 3 того же скрипта из его vault, без Node; в git не попадает). CI (`rust-release.yml`, только вручную) собирает с синтетическим шаблоном `-Template demo`, имя `…-setup-DEMO.exe` updater не выбирает никогда; результат — артефакт workflow, не GitHub Release.

## Журнал работы (desk-app::journal, 29.11)

Один файл на запуск процесса — окно и каждый безоконный `run --window …`, от старта до выхода. Его читает тимлид,
чтобы увидеть, как приложение ведёт себя у владельца на самом деле.

```rust
// desk_app::journal
pub enum SessionKind { App, Run(WindowId) }
pub enum JournalLevel { Normal, Detailed }          // Default = Detailed (0.3.x); from_detailed(bool)
pub fn init(kind: SessionKind, data_dir: &Path, level: JournalLevel) -> JournalGuard;
impl JournalGuard {
    pub fn end(&mut self, reason: &str);            // session_end {reason, uptime_s} + fsync; второй вызов — ничего
    pub fn file(&self) -> &Path;
}                                                   // Drop без end = end("drop")
pub fn end_process(reason: &str);                   // для выхода без раскрутки стека (process::exit после установщика)
pub fn set_level(level: JournalLevel);              // на ходу; desk-app сам зовёт по settings.journal_detailed
pub fn set_secrets(values: &[&str]);                // значения → «***» во всех строках, только добавляются
pub fn current_file() -> Option<PathBuf>;           // после init; сам файл появляется через миг (поток записи)
pub fn logs_dir(data: &Path) -> PathBuf;            // <data>/logs
pub fn argv_for_log(args: &[String]) -> Vec<String>;
pub fn parse_name(name: &str) -> Option<Parsed>;    // {prefix, started, pid}
```

- **UI пишет в журнал обычными макросами `tracing`** (`tracing::info!(…)`, `debug!`, `warn!`, `error!`); target —
  путь модуля (`desk_ui::…`), отдельной `ui_event` нет. Поля — `key = value`, `%display`, `?debug` (`?vec` ляжет
  списком). Текст сообщения — короткая фраза-ключ вида `"область: что случилось"`.
- **Кто зовёт `init`:** окно — desk-ui (`main.rs`, путь `Cli::Window`: `SessionKind::App`, папка данных
  `paths::data_dir(None)`, `JournalLevel::Detailed`; guard жить до конца `app::run`, затем `end("window closed")`
  или своя причина). Безоконный run — desk-app (отдельный блок в `main.rs`, `Cli::Run`), причина `exit <code>`.
  `init` зовётся один раз на процесс и как можно раньше: события до него в файл не попадают.
- Стоимость `init` на старте — канал, поток, подписчик, хук паники: ~0,4 мс в debug-сборке (`journal: init`,
  поле `init_us`). Папка, хранение, прошлый файл, версия ОС, `settings.json` и открытие файла — в потоке записи.
- Файл: `<data>/logs/<app|run-eu|run-us|run-review>-YYYY-MM-DD_HH-MM-SS-<pid>.jsonl` (местное время старта).
  Строка — один JSON-объект: `ts` (местное, `2026-11-29T09:30:00.123+02:00`), `lvl` (`ERROR|WARN|INFO|DEBUG`),
  `target`, `msg`, затем поля события (совпавшее имя → `f_<имя>`, строка длиннее 4000 символов обрезается).
  Сброс на диск после каждой пачки; `end` и паника — с `fsync`. Сверх 64 МБ в одном файле — только warn/error.
- Хранение при старте: файлы журнала старше 30 дней удаляются, затем самые старые, пока все вместе > 150 МБ.
  `run-<D>-<w>.log` и `run.lock` не трогаются и пишутся как прежде.
- Первая строка `session_start`: `version`, `git_sha` (build.rs desk-app; `DESK_GIT_SHA` из окружения сильнее),
  `kind`, `window`, `pid`, `exe`, `args` (через редактор), `data_dir`, `level`, `os`, `vault` и `settings` — как в
  `settings.json` на диске (`null`, если файла ещё нет; секретов в настройках нет), `previous_session`
  `{file, ended_cleanly, last_event_ts, last_msg, still_running}` — прошлый файл того же вида, `retention`.
  Нет `session_end` у прошлого и его процесс не жив → вторая строка `previous_session_unclean` (warn).
  `has_tv_session` — в событиях `secrets: store` (окно) и `run: secrets` (run).
- Паника: строка `panic {panic_msg, location, thread, backtrace}` (error) и сброс до штатного хука; release
  собран с `panic = "abort"`, поэтому `session_end` после паники нет — это и есть признак.
- **Чего в файле не бывает:** значений секретов (sessionid регистрируется при чтении и записи в `secrets`, код
  входа — при `TaskInput`; плюс `TV_SESSIONID=…`/`sessionid=…` в тексте и поля с именами `token`, `cookie`,
  `password`, `*_token`, … — всё в `***`), значений окружения (только ключи), текста сообщений чата и ответов
  (только длины, число и имена инструментов, длительности), содержимого двух файлов владельца сверх
  `{date, region, side}` / id ответов и длины заметки.
- Что пишет desk-app: каждая `Command` (`command {cmd, args, ms, outcome, error_key}`), каждая ошибка для UI
  (`app: error shown to the owner`, error), загрузка дня (`day: loaded {date, ms, read_ms, files}`, битые файлы —
  warn), пачки watcher (debug), записи в vault, чат (запуск с argv, сессия, `turn_start`/`turn_end` с токенами,
  стоимостью, инструментами и мс, stderr — warn, стоп, ошибки драйвера, конец процесса), задачи (старт с
  показанной командой, вывод — debug, при ошибке — последние 40 строк warn, итог и мс), смену лампочек,
  запуск TradingView, Планировщик, рантайм, решения обновлений, сохранение настроек (`changed` — имена ключей),
  все шаги run; раз в минуту — сводка публикаций снимка (debug).

## Автоисправление TradingView (0.4.0, desk-core::tv_fix + desk-app::tv_fix)

Кнопка «Исправить» у TradingView (`Fix::TvAuto`, kind `tv_auto`, подпись `preflight.fix.tvAuto`) → `Command::FixTradingView`.
desk-app проходит лестницу шагов и после каждого публикует `Snapshot::tv_fix`. Решение «что дальше» — чистая функция
`desk_core::tv_fix::decide(&Memo) -> Action` (таблица, юнит-тесты на каждую ветку); desk-app только собирает факты и
выполняет действия. Каждый шаг — строка журнала с target `desk_app::tv_fix`.

```rust
// Command (добавлено)
FixTradingView,            // запустить лестницу; во время Running/NeedsConfirm — ничего
TvFixConfirm(bool),        // ответ на NeedsConfirm; в другом состоянии — ничего
OpenUrl(String),           // браузер по умолчанию, только allowlist (см. «Решения владельца»)

// Snapshot (добавлено)
pub tv_fix: Arc<TvFixView>,

pub struct TvFixView {
    pub state: TvFixState,
    pub steps: Vec<(String, StepOutcome)>,          // ключ шага (tvfix.step.*) и итог, по порядку
}
pub enum TvFixState {
    Idle,
    Running { step: String },                                       // ключ шага, который идёт сейчас
    NeedsConfirm { question_key: String, vars: Vec<(String, String)> },
    Fixed { how_key: String, vars: Vec<(String, String)> },
    Failed { summary_key: String, vars: Vec<(String, String)>, report: BugContext },
}
pub enum StepOutcome { Ok, Failed, Skipped }        // desk_core::tv_fix, serde snake_case
pub const TV_DESKTOP_URL: &str = "https://www.tradingview.com/desktop/";   // desk_app::tv_fix
```

Типы: `desk_app::{TvFixView, TvFixState}` (модуль `desk_app::tv_fix`), `StepOutcome` — из `desk_core::tv_fix`.

Лестница (порт = `settings.cdp_port`):

| Шаг | Ключ | Что | Дальше |
| --- | --- | --- | --- |
| a | `tvfix.step.probe` | `cdp_probe`, 3 с: отвечает TradingView | да → `Fixed{tvfix.how.already}` |
| b | `tvfix.step.find_exe` | TradingView.exe (настройка, MSIX, per-user) | нет → `Failed{tvfix.fail.no_exe}`; UI предлагает `OpenUrl(TV_DESKTOP_URL)` |
| — | `tvfix.step.inspect` | процессы TradingView (главный — без `--type=`) и его `--remote-debugging-port`; владелец порта | |
| c | `tvfix.step.pick_port` | порт держит не TradingView (или CDP отвечает не TradingView) → первый свободный в 9222..=9240, `settings.cdp_port` сохраняется | нет свободного → `Failed{tvfix.fail.no_free_port}` |
| d | `tvfix.step.close` | TradingView запущен, у главного процесса нет флага для порта → `NeedsConfirm{tvfix.ask.restart}` → да: `CloseMainWindow` (PowerShell), ждать ≤ 15 с | нет → `Failed{tvfix.fail.declined}` |
| d' | `tvfix.step.force_close` | не закрылся → `NeedsConfirm{tvfix.ask.force}` → да: `Stop-Process -Force` | нет → `Failed{tvfix.fail.declined}`; жив и после → `Failed{tvfix.fail.cannot_close}` |
| e | `tvfix.step.launch_shell` | запуск через оболочку (`start_script`), ждать 40 с, пробы по 3 с | порт ответил → `Fixed{tvfix.how.started}` (или `tvfix.how.port_switched{port}` после c) |
| e' | `tvfix.step.deep_probe` | TradingView с флагом и (по данным ОС) владеет портом, но проба молчит → одна проба 10 с, сырой ответ (первые 2 КБ: строка статуса + заголовки) в журнал | ответил → `Fixed{tvfix.how.slow}`; нет → `Failed{tvfix.fail.port_silent{port}}` |
| f | `tvfix.step.launch_direct` | после e флага нет: TradingView не запущен → прямой запуск (CreateProcess, старый способ); запущен без флага → `NeedsConfirm{tvfix.ask.restart_direct}` → да: закрыть (мягко, затем принудительно) и прямой запуск | порт ответил → `Fixed{tvfix.how.direct}`; иначе `Failed{tvfix.fail.no_flag}`; нет → `Failed{tvfix.fail.declined}` |
| — | | флаг есть, но порт держит другой процесс | `Failed{tvfix.fail.port_taken{port, owner}}` |

- i18n-ключи (UI пишет русские строки): шаги `tvfix.step.{probe, find_exe, inspect, pick_port, close, force_close,
  launch_shell, deep_probe, launch_direct}`; вопросы `tvfix.ask.{restart, force, restart_direct}`; итоги
  `tvfix.how.{already, started, port_switched, slow, direct}`; провалы `tvfix.fail.{no_exe, declined, no_free_port,
  cannot_close, port_silent, no_flag, port_taken}`. Тексты вопросов (решение владельца): restart — «Закрыть TradingView и
  открыть заново с портом? Вкладки и разметка сохранятся»; force — «TradingView не закрылся за 15 секунд. Закрыть
  принудительно?»; restart_direct — «TradingView открылся без порта. Закрыть его и запустить другим способом?».
- `Failed.report` — готовый `BugContext` для «Отчёта об ошибке» (UI предлагает «Отправить отчёт» с черновиком
  `draft_from(&report)`).
- После `Fixed` / `Failed` desk-app сам обновляет лампочки и проверки. Новая лестница начинается с пустыми `steps`.

## Отчёт об ошибке (0.4.0, desk-app::report + relay/bug-report)

```rust
// Command (добавлено)
SendBugReport(Box<BugReport>),            // один HTTPS POST на report_url
SaveBugReport(Box<BugReport>, PathBuf),   // тот же отчёт zip-файлом по выбранному пути (запасной путь)

// Snapshot (добавлено)
pub report: Arc<ReportView>,

pub struct BugReport {
    pub subject: String,                  // непустой, ≤ 200 символов
    pub body: String,                     // ≤ 20 000 символов
    pub reply_to: Option<String>,         // e-mail для ответа; пусто = None
    pub screenshots: Vec<PathBuf>,        // png/jpg/jpeg/webp, ≤ 5 файлов, ≤ 5 МБ каждый
    pub include_journal: bool,
    pub context: Option<BugContext>,
}
pub struct BugContext {                   // Serialize/Deserialize
    pub title_hint: String,               // ключ итога (tvfix.fail.*) или пусто
    pub steps: Vec<(String, StepOutcome)>,
    pub journal_excerpt: Vec<String>,     // ≤ 200 последних строк этой сессии, через редактор
    pub version: String,
    pub os: String,
}
pub struct ReportView { pub state: ReportState }
pub enum ReportState {
    Idle,
    Sending,                              // и для SaveBugReport
    Sent { id: String },
    Saved { path: PathBuf },
    Failed { error_key: String, detail: String },
}
pub fn draft_from(ctx: &BugContext) -> (String, String);   // desk_app::report, чистая
pub fn report_configured() -> bool;                         // report_url не пуст
```

- Типы: `desk_app::{BugReport, BugContext, ReportView, ReportState}` (модуль `desk_app::report`).
- `draft_from`: тема «Strategy Desk 0.4.0 · TradingView: порт не ответил» (версия + фраза по `title_hint`), тело —
  коротко по-русски: что пробовали (шаги с итогом), что не вышло, версия и ОС, 10 главных строк журнала (warn/error
  в первую очередь). Владелец читает его глазами перед отправкой и правит.
- Журнал (`include_journal`): одно вложение `journal.jsonl` — прошлая сессия того же вида, затем текущая, каждая
  ещё раз через редактор; вместе не больше 2 МБ (обрезается начало, текущая в приоритете). Никогда — vault, настройки,
  секреты.
- Проверки до отправки (ключ ошибки → `Failed`): `report.error.{subject_empty, too_long, reply_to, too_many_files,
  bad_type, file_too_large, read, too_large}` (`detail` — имя файла или размер); весь запрос ≤ 18 МБ.
- Транспорт: `POST <report_url>`, `multipart/form-data`: поля `subject`, `body`, `reply_to`?, `version`, `os`,
  `context`? (JSON BugContext), файлы `journal` (journal.jsonl) и `screenshot` (×n, с именем и типом). Заголовок
  `X-Desk-Version`. Таймаут 30 с. Ответ `200 {"id": "…"}` → `Sent{id}`; 429 → `report.error.rate_limited`; иной код →
  `report.error.server` (detail = код); сеть → `fetch.error.network`.
- `report_url` пуст (сборка без Worker) → `Failed{report.error.not_configured}`, UI предлагает «Сохранить в файл».
- `SaveBugReport`: zip (report.txt с темой и текстом, context.json, journal.jsonl, скриншоты) → `Saved{path}`; ошибка →
  `report.error.save`.
- Worker (`relay/bug-report/`): только `POST /report`; ≤ 20 МБ всего, ≤ 6 файлов, обязательны `subject`, `body` и
  заголовок `X-Desk-Version`; лимит 5 в час и 20 в сутки на IP (KV); письмо через Resend (`RESEND_API_KEY` — секрет
  Worker, `REPORT_TO` — переменная) с темой `[Strategy Desk] <subject>`, вложениями base64 и `reply_to`; тела запросов
  не логирует. Ответы: 200 `{"id"}`, 400 `{"error": "bad_request"}`, 413 `{"error": "too_large"}`, 429
  `{"error": "rate_limited"}`, 502 `{"error": "mail_failed"}`.
