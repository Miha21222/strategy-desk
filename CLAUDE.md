# CLAUDE.md — Strategy Desk

Agent onboarding for this repo. Code, comments and prompts are English; every string the user sees is
Russian. The user guide is `README.md` + `docs/rust/GUIDE.md`; the spec is `docs/rust/TZ.md`; the
contracts between crates are `docs/rust/CONTRACTS.md`; who owns which paths is `docs/rust/TEAM.md`.

## What it is

Strategy Desk 0.3 is a native Windows app in Rust (egui) that draws the owner's `macro-review` cycle:
the Europe review at 09:00, the US review at 15:40 (14:40 in the weeks the clocks shift apart), the day's
review at 20:00 (Kyiv). The reviews themselves are written by the vault's `macro-review` skill running in
the user's own Claude Code (`claude -p`); the desk reads the files the skill writes, shows them, and lets
the owner answer before he sees the needle. One `strategy-desk.exe`, no WebView, no telemetry, no account
of its own: the user's Claude subscription, his TradingView cookie, his vault.

The Electron desk (0.2.x, TypeScript) was removed in 0.3.0. Comments and docs that cite `src/…`,
`scripts/preview/…`, `macro.test.ts` or `dump.ts` point at that code: read it with
`git show v0.2.3:<path>`. The golden-fixture generators (`rust/fixtures/tools/*.ts`, `capture-*.sh`)
lived on the `rust` branch only: `git show 346b611:<path>`.

## Layout

```
rust/                         the Cargo workspace (version in rust/Cargo.toml [workspace.package])
  crates/desk-core/           pure logic: vault types + normalize, the day, zones, gauge, windows, stats,
                              names, settings, preflight, wizard, schedule, prompts. No I/O, no clock.
  crates/desk-app/            everything that waits: watcher, vault reads/writes, chat driver, tasks, status,
                              runtime (uv), scheduler, headless run, secrets, updater, settings store
  crates/desk-ui/             the `strategy-desk` binary: eframe/egui window, screen, chat, connect (lights,
                              settings, diagnostics, wizard), tray, update, help; build.rs embeds GUIDE images
  crates/desk-bench/          criterion benches, fake-claude, gen-vault, perf-sample, slow-writer
  fixtures/                   golden (frozen answers of the old app), edge vaults, chat streams, vault-template
  packaging/                  installer.nsi, pins.toml (tvmcp commit, uv wheel + hashes), icon.ico
prompt/macro-review.md        appendix to Claude Code's prompt for a review chat (include_str! in desk-app)
prompt/ask.md                 the same for «+ Новый чат» (answer from memory, never run a review)
docs/rust/                    TZ, TEAM, CONTRACTS, TEST_PLAN, PERF, UI_CHECKLIST, GUIDE (+ guide/ images),
                              SWITCHOVER (0.2.x -> 0.3.0), perf/ (bench reports)
scripts/rust/                 build-installer.ps1 (the release), smoke-installer.ps1, check-schedule.ps1 (read-only report on the schedule), bench.ps1, bench-sim.sh, report.py
scripts/make-demo-vault.py    the synthetic demo vault (golden fixtures, benches, `--demo`)
.github/workflows/            rust.yml (verify), rust-e2e-windows.yml (fresh Windows user), rust-release.yml (smoke installer)
.github/e2e/                  step/summary/gui helpers of the e2e workflow
```

## Crates and their rules

- **desk-core is pure.** No file, process, network or `Utc::now()`: `now` is an argument, input is bytes.
  It owns the data contract of the vault's `state/` files (`vault`, `normalize`: unknown fields never fail
  a parse, old shapes are tolerated as in the TS), `day` (`DayInput` -> `Day`, the golden-tested JSON),
  `windows` (window times from Europe/Berlin and America/New_York via chrono-tz), `names` (file names only
  from a checked date, year 1000-9999), `preflight` (`Facts` -> `Vec<Check>`), `wizard`, `schedule`.
- **desk-app never blocks the frame.** The UI sends a `Command` and draws the latest `Snapshot`
  (`Arc` inside, cheap to clone, `rev` bumps on every change); desk-app wakes the UI through
  `set_repaint` only when `rev` changed. Errors reach the UI as an i18n key + vars (`UserError`), never as
  a sentence. The types are in CONTRACTS.md; only the lead changes them.
- **desk-ui draws, it does not compute.** Strings go through `t("section.key")` (`i18n_ru.rs`, generated
  once from the old `ru.ts` and edited by hand since 0.3.0; `i18n_connect.rs`; `desk.*` / `error.*` in
  `i18n.rs`). Markdown is parsed once per message; only the live message is re-parsed.
- **The desk computes nothing about the market.** Every number on screen comes from a file the skill
  wrote. An argument from the owner («Не согласен?») is a chat turn (`discuss_prompt`); the agent records
  it with `scale.py discuss` and the watcher redraws.
- **The desk writes exactly two files into the vault**: `state/human_read_<D>_<region>.json` («Твой
  взгляд») and `state/day_answers_<D>.json` («Твой день»), temp file + rename, names from a checked date
  (`vault_write.rs`). Nothing else, ever. Vault creation (`vault_create`) copies the template and never
  overwrites a file.
- **«Сначала человек» is the whole screen** (note 23): on the day itself a window with a review and no
  read shows only the question, no needle, no agent text, no plan. «Показать обзор без ответа» is the way
  around, and a read given after it is stored with `before_scale: false`.

## Watcher, chat, tasks, headless run, scheduler, logs

- **Watcher** (`watch.rs`): `notify` on `<vault>/indices-kb/state`, debounced 300 ms, re-reads only the
  file that changed, off the UI thread. `ideas.json` is dateless: it reloads whatever day is on screen.
- **Chat driver** (`claude/`, `chat/`): one `claude -p --input-format stream-json --output-format
  stream-json --verbose [--resume <session>]` process per chat, cwd = vault, `--allowedTools`
  `MACRO_ALLOWED` / `--disallowedTools` `MACRO_DISALLOWED` (`claude/config.rs`, flags mirror Agent SDK
  0.3.278), appendix `prompt/macro-review.md` or `prompt/ask.md`, env from `macro_env.rs`. One review
  chat per day («Обзор дня DD.MM»), plus ask chats. A stream-json line the parser does not know is
  `tracing::warn` and skipped, never a crash; a dead process is `Error` + `Done`. Chats live in
  `<data>\chats\<id>.json`; the Electron `chats.json` is not read. `claude` is found via
  `DESK_CLAUDE_BIN`, then PATH (an npm `.cmd` shim cannot be spawned without a shell and is not looked for).
- **The macro env** (`macro_env.rs`) is the ONE spelling of what a review session gets, chat or scheduled:
  `MACRO_VAULT`, `MACRO_PYTHON` (the provisioned venv), `MACRO_CLAUDE`, `TV_SESSIONID`, `TV_CDP_URL`,
  `PYTHONIOENCODING=utf-8`, the venv's `Scripts` in front of PATH. `settings.macro_mcp`: `bundled` (the
  desk's tvmcp server) or `user` (the owner's `~/.claude` provides it).
- **Tasks** (`tasks.rs`, ids in `desk_core::preflight::TaskId`): claude_install, claude_login,
  provision_runtime, vault_create, session_check, scheduler_register, scheduler_unregister. The UI names a
  task id, never a command; the command is built in desk-app and shown before it runs; output streams line
  by line; stdin is open only for `claude_login`. Nothing runs at launch; a wizard page may press only
  `AUTO_TASKS` (provision_runtime, session_check), once per wizard session.
- **Preflight** (`desk_core::preflight` + `desk-app/diagnose.rs`): never runs a network or destructive
  command by itself; the only fixes that act are `Task`, `LaunchTradingView`, `PickFolder`, `SetCdpPort`,
  each behind a press; anything else is `Copy` (text + one sentence of what it does). Adding a fix kind
  that acts is a security decision. It caches nothing: «Проверить заново» probes again. A skipped wizard
  step is remembered (`setup_skipped`) and the feature it weakens says so itself.
- **Lights** (`status.rs`): on start, on window focus, 5 min before a window, on a press. TradingView by
  `sysinfo`, CDP one `GET /json/version` (1.5 s timeout). `tv_launch.rs` starts TradingView Desktop with
  `--remote-debugging-port` and never kills a running one.
- **Headless run** (`run.rs`): `strategy-desk.exe run --window eu|us|review [--date D]` — settings, the
  sessionid from the Credential Manager, the macro env, `due_window` (the scheduler fires at every minute
  a window may have, e.g. US 14:40 and 15:40; the wrong one exits 0 doing nothing), then `claude -p`
  with the review command. One run at a time (`<data>\logs\run.lock`); exit code 0/1.
- **Scheduler** (`scheduler.rs`): Task Scheduler jobs «Strategy Desk EU 0900», «Strategy Desk US 1440»,
  «Strategy Desk US 1540», «Strategy Desk Review 2000» -> `strategy-desk.exe run --window …`. Register
  first removes the Electron desk's «Trading Macro EU/US» and «Trading Review» and any stale «Strategy
  Desk *», and clears `TV_SESSIONID` from the user's environment (the old app kept the cookie there).
  Nothing is written into HKCU any more.
- **Logs** (`<data>\logs\`): `run-<D>-<window>.log` per headless run and the app's session journal. A
  log says which secret store was used (`KeyringStore` / `FileStore(TEST…)`), never a value.

## Data, secrets, settings

- `<data>` = `%APPDATA%\strategy-desk-rs` (`settings.json`, `chats\`, `logs\`, `py\`, `updates\`,
  `update.json`). The Electron desk's `%APPDATA%\strategy-desk` is only read once: the first start imports
  its `config.json` (vault, tvmcp path, CDP port, theme, scale, `macroMcp`, wizard progress). The schedule
  is NOT imported (it starts off, so two apps never run one window), nor any secret.
- The TradingView sessionid lives in the Windows Credential Manager (`keyring`, service `strategy-desk`,
  key `tv_session`). It never reaches the UI (`has_tv_session` only), argv, a file or a log; it travels to
  Python in the environment only.
- Test seams (CONTRACTS.md): `DESK_DATA_DIR`, `DESK_TEST_SECRETS=file` (only with `DESK_DATA_DIR`),
  `DESK_CLAUDE_BIN`. A normal start sets none of them.
- No secret and no file of a real vault in git: demo vault and synthetic data only.
- Text the owner reads goes through the vault's `humanizer` skill (the macro-review skill's «Стиль
  текста»; the two prompt appendices repeat the rule).

## The Python runtime (tvmcp + the vault's scripts)

The installer carries the tvmcp sources at the pinned commit (`rust/packaging/pins.toml`) but no uv and
no venv. `provision_runtime` downloads the pinned uv wheel from PyPI (sha256 of the wheel and of
`uv.exe`), then `uv sync --frozen` into `<data>\py`. External mode: a complete tvmcp checkout
(`pyproject.toml` + `.venv`) in `settings.tvmcp_path` and `uv` on PATH are used instead, nothing installed
again (`preferExternal`). Landmines, each paid for once:

- **A Windows venv is not relocatable** (`Scripts\python.exe` reads `home=` from `pyvenv.cfg`): it is built
  on the user's PC, never shipped.
- **`uv sync --frozen` cannot resolve.** A `uv.lock` that drifted from `pyproject.toml` fails the first run
  on the user's PC with nothing he can do; `build-installer.ps1` runs `uv lock --check` and refuses.
- **Long paths.** `uv sync` near the 260-character limit fails with `os error 3`; `%APPDATA%\…\py` is
  short, a deep test directory is not.
- **`PYTHONIOENCODING=utf-8` is load-bearing.** The content is Russian; a cp1251 stdout dies on the
  first «→» with a traceback that says nothing about encodings until its last line.
- **Caches go next to the data, not the code.** `NUMBA_CACHE_DIR`, `PYTHONPYCACHEPREFIX`, `UV_CACHE_DIR`
  point into `<data>\py` (`runtime.rs`): the install folder is wiped by the uninstaller.
- **The environment outlives the app.** The uninstaller asks about `<data>\py` (~600 MB; silent = keep);
  Settings has «Очистить рантайм».
- **Windows PowerShell 5.1 reads a `.ps1` without a BOM in the ANSI code page.** The vault template's
  scripts get a BOM when staged; `scripts/rust/*.ps1` are ASCII or UTF-8 with BOM
  (`build-installer.ps1` has one and checks it).
- **A scheduled job needs a real path.** The Task Scheduler and PowerShell ask the OS for the exe; the
  preflight flags old jobs that point into the Electron `app.asar` (0.2.1) as stale.

## Packaging and release

- `scripts/rust/build-installer.ps1` (Windows PowerShell 5.1 or 7, git, cargo, NSIS 3; no Node):
  template first (`-Template owner`: the owner's vault -> `resources/vault-template`, a fixed file list,
  exact-text rewrites and a scrub that fails on owner paths/names/secrets/Notion; gitignored, NEVER
  committed; `-TemplateOnly` stops there), then the pinned uv for `uv lock --check`, the tvmcp payload,
  `cargo build --release -p desk-ui --features desk-app/vault-template` with `DESK_VERSION`, `makensis
  -WX`, the `.sha256`. Size gates: exe <= 15 MB, installer <= 20 MB.
- The installer (`rust/packaging/installer.nsi`): per user, no UAC, `%LOCALAPPDATA%\Programs\Strategy
  Desk RS`, HKCU `…\Uninstall\StrategyDeskRs`. The folder name stays «Strategy Desk RS» in 0.3.0 so the
  Electron desk can stay installed next to it; updates install over `InstallDirRegKey`, so renaming it is a
  migration. NSIS landmines (`setup.exe` name, `$` in strings, `/D=` last, the uninstaller's copy in
  `%TEMP%`, `include_dir` and new files): docs/rust/TEAM.md «Грабли установщика».
- **Release = the owner's PC.** Bump `version` in `rust/Cargo.toml`, add the CHANGELOG.md section, run
  `build-installer.ps1`, publish a GitHub release tagged `v<version>` (not a pre-release) with exactly
  `strategy-desk-<v>-x64-setup.exe` and its `.sha256`, the CHANGELOG section as the body (the updater shows
  it). Never attach `latest.yml`: that is what the Electron updater reads. Agents never tag or publish.
- **CI builds smoke installers only**: `rust-release.yml` with `-Template demo` (`…-setup-DEMO.exe`, a
  name the updater never picks), as a workflow artifact, then a silent install / run / reinstall /
  uninstall (`smoke-installer.ps1`).
- The updater (`desk-app/update`): `GET /repos/Miha21222/strategy-desk/releases`, newest non-draft,
  non-pre-release with both assets by name, newer than `DESK_VERSION`; once a day in an installed build,
  download and install on a press, sha256 checked, never over a running chat, task or scheduled run.
  `DESK_UPDATE_PRETEND=<v>` makes the running build older to walk the real path.

## Branches and CI

| Branch | Meaning | What may land |
| --- | --- | --- |
| `stage` | integration and local testing | every change, through a PR |
| `main` | production source of truth | only reviewed merges of a `stage` -> `main` PR |
| `rust` | the rewrite's integration branch (until stage 8 lands on `stage`) | the agents' lanes, merged by the lead |

Never commit to `main` directly, never merge a PR without being asked, never call something shipped
because it is on `stage`. Agent lanes and their branches: docs/rust/TEAM.md.

- `rust.yml`: fmt, clippy, tests (+ golden), release build, exe size — on PRs to `stage`/`main`/`rust` and pushes
  to `stage`/`main`/`rust`, windows-latest.
- `rust-e2e-windows.yml`: a fresh Windows user end to end (Credential Manager, Task Scheduler starting
  the exe, real `uv sync`, a window on Mesa) — on a push to `rust-qa-func` or by hand. Its tests
  (`desk-app/tests/e2e_windows.rs`) refuse to run outside a GitHub-hosted runner with
  `DESK_E2E_FRESH_VM=1`: they rewrite the account's schedule.
- `rust-release.yml`: the smoke installer — on a push to `rust-release-smoke`
  (`git push -f origin HEAD:rust-release-smoke`) or by hand (`workflow_dispatch` needs the file on `main`).

Windows CI gotchas: CI runs a newer clippy than the cloud (`chunks_exact(N)` with a constant is denied:
`as_chunks::<N>().0`); anything only `#[cfg(target_os = "linux")]` tests use is imported under the same
cfg (else E0432 on Windows); image snapshots compare on Linux only (WARP draws edges differently), and a
new `snapshots*` module repeats the `cfg_attr(not(linux), allow(dead_code, unused_imports))` of `lib.rs`.

## Commands

```
cd rust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --features desk-core/golden      # what "green" means (TEAM.md «Готово — это»)
cargo run -p desk-ui -- --demo                          # the window over the demo vault, no setup
cargo run -p desk-ui -- run --window eu [--date D]      # the headless run, as the scheduler starts it
cargo build --release -p desk-ui                        # target/release/strategy-desk.exe
UPDATE_SNAPSHOTS=1 cargo test -p desk-ui                # refresh kittest snapshots (Linux), then
python3 ../rust/crates/desk-ui/tools/guide-shots.py     # crop them into docs/rust/guide/ (Pillow)
cargo bench -p desk-bench                               # day load, stream parse

scripts/rust/build-installer.ps1 [-Template demo] [-TemplateOnly] [-VaultSrc <vault>]
scripts/rust/smoke-installer.ps1 -Installer <setup.exe>
scripts/rust/bench.ps1 / bench-sim.sh                   # metrics of docs/rust/PERF.md
```

Golden fixtures (`rust/fixtures/golden`, `edge`, `chat/expected`) are the old app's answers, frozen since
0.3.0: a change is a hand edit with its reason in the commit (README there). Nothing runs on the owner's
PC 16:25-18:30 Kyiv (builds, benches, TradingView). On Windows, write files containing backslash paths
with the editor tool, not a Git Bash heredoc (`\\` collapses to `\`). Commit messages end with the
attribution lines the session's system reminder gives.
