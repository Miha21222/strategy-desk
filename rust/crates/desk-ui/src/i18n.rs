//! Russian UI strings behind stable keys, the Rust twin of `src/renderer/i18n`.
//!
//! `t("macro.gauge")` returns the string; an unknown key returns the key
//! itself (same rule as the TS `t()`), so a typo shows up on screen instead of
//! crashing. The `app`, `tabs`, `macro`, `sidebar`, `home`, `chat`, `composer`
//! `notice` and `md` sections were generated from the TS desk's `ru.ts` into
//! [`crate::i18n_ru`]; since 0.3.0 (no TS desk any more) that file is the
//! source and is edited by hand. Keys new to the Rust desk live here under
//! `desk.*` and `error.*` (desk-app's error keys).
//!
//! [`THESIS`] overrides some `ru.ts` strings. Since 09.12.2026 they follow the
//! owner's plain style (short complete sentences, no « · » chains or dashes as
//! connectors, every fact kept); the name stays from the 25.11 thesis style.

use std::fmt::Display;

use crate::i18n_connect::{CONNECT, CONNECT_OVERRIDE};
use crate::i18n_ru::RU_TS;

/// The Rust desk's wording of strings `ru.ts` also has; looked up first.
pub(crate) static THESIS: &[(&str, &str)] = &[
    ("macro.yourReadAsk.eu", "Окно Европы, {open}–{until}: куда пойдёт?"),
    ("macro.yourReadAsk.us", "Окно США, {open}–{until}: куда пойдёт?"),
    ("macro.yourReadWhy", "Ответь, и откроется обзор. Вечером сверим, кто был прав: ты или шкала."),
    ("macro.whyHint", "Нажми на довод, чтобы увидеть, что он значит и почему он сегодня такой."),
    ("macro.noData", "Обзора не было"),
    ("macro.noReview", "Итог дня будет в 20:00"),
    ("macro.noReviewRegion", "Обзора не было, оценивать нечего"),
    ("macro.noOpinion", "Мнение агента пишется…"),
    ("macro.noReflection", "Разбор агента пишется…"),
    ("macro.groupsNote", "← в Short, в Long →"),
    ("macro.factorNote", "«Дал» = доля × сила сегодня. Перевес равен сумме за Long минус сумма за Short."),
    (
        "macro.statsNote",
        "Довод, который угадывает реже 50 %, кандидат на меньшую долю, от 60 % на большую. Доли меняем раз в месяц и только с твоего «да».",
    ),
    (
        "macro.yourDayWhy",
        "Вечером от тебя нужно только это. Остальное агент свяжет с правилами и запомнит.",
    ),
    ("macro.yourDayQ2", "Что помогло или помешало? Одной строкой."),
    ("macro.agentIdle.eu", "Обзор Европы придёт сам в {at}. Можно запустить сейчас."),
    ("macro.agentIdle.us", "Обзор США придёт сам в {at}. Можно запустить сейчас."),
    ("macro.agentIdle.review", "Итог дня придёт сам в {at}. Можно запустить сейчас."),
    ("macro.agentPartial.eu", "Обзор Европы собирается, мнение агента ещё пишется."),
    ("macro.agentPartial.us", "Обзор США собирается, мнение агента ещё пишется."),
    ("macro.agentPartial.review", "Итог дня собирается, текст агента ещё пишется."),
    ("macro.rerunCost", "Сборка заново займёт несколько минут и потратит токены агента."),
    (
        "macro.demoBanner",
        "Демо: придуманные дни 14–24 сентября. Запуск обзоров и доводы здесь выключены.",
    ),
    ("macro.head.strong-short", "Всё указывает вниз. Ищем Short."),
    ("macro.head.short", "Скорее вниз. Ищем Short."),
    ("macro.head.neutral", "Перевеса нет. По правилам день пропускаем."),
    ("macro.head.long", "Скорее вверх. Ищем Long."),
    ("macro.head.strong-long", "Всё указывает вверх. Ищем Long."),
    (
        "macro.headRed.strong-short",
        "Всё указывает вниз, но сегодня не торгуем, только наблюдаем.",
    ),
    ("macro.headRed.short", "Скорее вниз, но сегодня не торгуем, только наблюдаем."),
    ("macro.headRed.neutral", "Перевеса нет. Сегодня не торгуем."),
    ("macro.headRed.long", "Скорее вверх, но сегодня не торгуем, только наблюдаем."),
    (
        "macro.headRed.strong-long",
        "Всё указывает вверх, но сегодня не торгуем, только наблюдаем.",
    ),
    ("macro.more", "Подробнее: уровни, все доводы, группы, фон дня"),
    ("macro.moreReview", "Подробнее: попадания доводов, статистика, все уроки"),
    ("macro.noVault", "Укажи папку Trading Strategy Assistant: обзоры берутся оттуда."),
    ("macro.factorNoAbout", "Описания пока нет, оно есть в заметке 22."),
    ("macro.factorWeight", "Вес {w} %, сработал на {s} %, дал {p} %"),
];

/// Strings the TS desk does not have. Few, so a linear scan is fine.
pub(crate) static DESK: &[(&str, &str)] = &[
    ("desk.ott.title", "Траектория ОТТ"),
    ("desk.ott.none.eu", "Плана скилла на окно Европы нет. Скилл строит его в 09:30"),
    ("desk.ott.none.us", "Плана скилла на окно США нет. Скилл строит его в 16:00"),
    ("desk.ott.test", "тестовый прогон"),
    ("desk.ott.skipped", "План пропущен: {why}"),
    ("desk.ott.window", "Окно {w}: {side}"),
    ("desk.ott.side.long", "Long"),
    ("desk.ott.side.short", "Short"),
    ("desk.ott.side.neutral", "торговля внутри IB"),
    ("desk.ott.reach", " до {r}"),
    ("desk.ott.poi", ", цель у {poi}"),
    ("desk.ott.outOfAdr", "цель за остатком ADR"),
    ("desk.ott.path", "Путь по точкам"),
    ("desk.ott.why", "Почему жду этот ход"),
    ("desk.ott.trade", "Сделка в окне: {plan}"),
    ("desk.ott.tradeRisk", ". Риск: {why}"),
    ("desk.ott.killers", "Что может сорвать сделку"),
    ("desk.ott.indicator", "Индикатор IB Setups"),
    ("desk.ott.bias", "BIAS"),
    ("desk.ott.biasDay", "на {d}"),
    ("desk.ott.by.skill", "выставил агент"),
    ("desk.ott.by.human", "выставил ты"),
    ("desk.ott.alerts", "Алерты"),
    ("desk.ott.alerts.ok", "созданы"),
    ("desk.ott.alerts.pending", "не созданы"),
    ("desk.ott.alerts.running", "создаю…"),
    ("desk.ott.alerts.rerun", "Создать заново"),
    ("desk.ott.alerts.rerunHint", "Алерт помнит BIAS на момент создания. Кнопка пересоздаёт алерты обоих графиков окна. Окно TradingView должно быть открыто, но не в фокусе."),
    ("desk.ott.alerts.rerunFailed", "Алерты не созданы. Подробности в журнале run-<дата>-alerts.log"),
    ("desk.ott.alerts.fail", "ошибка при создании"),
    ("desk.ott.alerts.none", "нет данных"),
    ("desk.ott.lowConf", "Уверенность низкая"),
    ("desk.ott.lowConfWhy", "Уверенность низкая: {why}"),
    ("desk.ott.ban", "Запрет дня: {b}"),
    ("desk.ott.biasWhy", "Почему «{set}»: {why}"),
    ("desk.ott.biasNoWhy", "Почему «{set}», скилл не написал."),
    (
        "desk.ott.biasDiffers",
        "Шкала Desk показывает «{desk}», в индикаторе «{set}».",
    ),
    ("desk.ott.outcome", "Исход окна"),
    ("desk.ott.out.win", "сделка дошла до цели"),
    ("desk.ott.out.be", "безубыток"),
    ("desk.ott.out.loss", "Stop Loss"),
    ("desk.ott.out.missed", "ход был, сделки не было"),
    ("desk.ott.out.skip_ok", "сделки не было, и это верно"),
    ("desk.ott.potential", "ход окна давал {r} R"),
    ("desk.ott.deadRule", "Сетап сорвался на правиле {r}"),
    ("desk.ott.pathVerdict", "Траектория: {v}"),
    ("desk.ott.lesson", "Урок: {l}"),
    ("desk.ott.runAt", "План построен {at}"),
    ("desk.ott.agentPlan", "План обзора"),
    ("macro.card.title", "Решение на окно"),
    ("macro.card.state", "Рынок:"),
    ("macro.card.where", "Куда:"),
    ("macro.card.how", "Как вхожу:"),
    ("macro.card.planB", "План B:"),
    ("macro.card.cancel", "Отмена:"),
    ("desk.ott.runNow", "Построить план сейчас"),
    ("desk.ott.running", "Скилл работает, это займёт до часа. План появится здесь сам"),
    ("desk.ott.runFailed", "Запуск не получился. Подробности в журнале run-<дата>-plan.log"),
    ("desk.ott.runDone", "Запуск закончен"),
    (
        "desk.ott.schedule",
        "План дня (скилл daily-trading-plan) · 09:30 и 09:40, 16:00 и 16:10, 20:10, будит компьютер",
    ),
    ("desk.soon", "Появится в следующих версиях"),
    ("desk.tab.help", "Справка"),
    ("desk.help.title", "Справка"),
    ("desk.help.toc", "Содержание"),
    ("desk.toTop", "Наверх"),
    ("hint.open", "Пояснение"),
    ("hint.more", "Подробнее в справке"),
    ("hint.read", "Desk сначала спрашивает твой взгляд на окно и только потом показывает шкалу. Так вечером видно, кто был прав: ты или шкала. Ответ, данный после показа обзора, записывается как ответ после шкалы."),
    ("hint.decision", "Вывод обзора на окно в пяти строках: что с рынком, куда смотрим, как входить, план B и что отменяет идею. Это мнение агента по макро-фону. Сделку он не открывает."),
    ("hint.remember", "До трёх строк из памяти, отобранных под это окно: урок прошлых дней, правило дня и похожий день. Их стоит прочитать до входа."),
    ("hint.drift", "Что сдвинулось в поведении рынка и доводов за последние дни: сменилась фаза, довод стал чаще ошибаться. Блок появляется, только когда есть изменения."),
    ("hint.where", "Шкала сводит все доводы в одно число, перевес. Указатель влево значит Short, вправо Long, около нуля перевеса нет. Под шкалой полоса долей и новостной фильтр: торгуем, торгуем осторожно или не торгуем."),
    ("hint.why", "Довод это одно наблюдение за Long или за Short. Доля показывает, сколько довод дал перевесу. Метка «5 из 9» показывает, сколько раз он был прав за последние дни. Нажми на довод, и откроется его описание."),
    ("hint.discussion", "Здесь можно возразить шкале своим доводом. Агент запишет его, пересчитает перевес и покажет, каким он был до обсуждения."),
    ("hint.groups", "Доводы собраны в группы: техника, ликвидность, макро-фон, новости. Полоса показывает, какая группа тянет перевес в Long и какая в Short."),
    ("hint.allFactors", "Полная таблица доводов шкалы с теми, что сегодня молчат. У каждого сторона, доля и то, что он показал сегодня."),
    ("hint.news", "Вывод агента по новостям на окно, события дня по киевскому времени и счётчик заголовков. Новостной фильтр говорит, торговать ли окно: торгуем, торгуем осторожно или не торгуем."),
    ("hint.context", "Макро-фон дня: смежные рынки, доллар, доходности, индекс страха. Это контекст для перевеса, а не сигнал на вход."),
    ("hint.ott", "Технический план скилла на окно: сторона от IB и цель (IB1 или IB2), путь цены по точкам POI и условие отмены. BIAS это сторона, которую скилл выставил в индикатор IB Setups."),
    ("hint.ottFact", "План скилла против того, что сделала цена. На снимке зелёные точки показывают план, фиолетовый пунктир показывает факт. В таблице видно, какие точки цена отработала и почему план и факт разошлись."),
    ("hint.agentPlan", "Что макро-обзор думает о плане скилла: где согласен и где видит риск. Техника остаётся за скиллом, фон за обзором."),
    ("hint.plan", "Уровни, которые обзор считает важными на окно, и Setup, который он ждёт. Key Level это одна цена, от которой ждём реакцию. POI это диапазон цен."),
    ("hint.shots", "Снимки графиков, которые сделал обзор, с уровнями. Нажми на снимок, и он откроется крупно: колёсико меняет масштаб, стрелки листают."),
    ("hint.similar", "Дни из прошлого с похожим набором доводов и то, чем они кончились. Если похожие дни кончались по-разному, перевес слабее, чем выглядит."),
    ("hint.accuracy", "Оценка дня из четырёх частей: сторона окна 30 %, точки траектории 30 %, доводы 25 %, близость перевеса к факту 15 %. Линия показывает день, пунктир показывает среднее за пять дней. Часть без данных не считается."),
    ("hint.summary", "Короткий итог агента: что рынок сделал в обоих окнах и совпало ли это с планом. Полная заметка открывается ссылкой справа."),
    ("hint.change", "Один вывод из дня, который меняет работу с завтрашнего утра. Оценивается процесс, а не результат одной сделки."),
    ("hint.yourDay", "Твоя часть итога: что ты брал в каждом окне и почему. Desk сохраняет ответ в папку проекта, и вечерний разбор сверяет его с планом."),
    ("hint.windowFact", "План окна против факта. Сплошной указатель показывает, куда окно пошло на деле, пунктирный показывает утренний перевес. Ниже утренние доводы: отметка у стороны говорит, пошло ли окно в неё."),
    ("hint.stats", "Сколько раз каждый довод был прав за 30 дней. Доводу, который угадывает реже половины, верить не стоит, какой бы ни была его доля."),
    ("hint.weightIdeas", "Предложения агента изменить доли доводов по статистике. Это идеи на проверку: доли меняются только после теста."),
    ("hint.lessons", "Уроки последних дней из журнала. Из них обзор выбирает строки для блока «Сегодня помни»."),
    ("hint.week", "Пять главных строк недели: что работало, что нет и что меняется на следующей."),
    ("hint.ideas", "Идеи, которые агент проверяет на истории. Пока идея не подтверждена, в план она не попадает."),
    (
        "desk.help.intro",
        "Что показывает каждый блок, как его читать и зачем он нужен",
    ),
    ("desk.chat.loading", "Загружаю разговор…"),
    ("desk.chat.creating", "Создаю чат…"),
    (
        "desk.chat.macroEmpty",
        "Здесь будет разговор с агентом об обзоре этого дня: запусти обзор на экране «Обзор дня».",
    ),
// desk-app's chat keys (chat/model.rs `keys`, claude/mod.rs `keys`).
    (
        "chat.error.no_claude",
        "Не нашли Claude Code на этом компьютере · мастер настройки подключит его в следующей версии",
    ),
    ("chat.error.no_vault", "Папка проекта не указана · агенту негде работать"),
    ("chat.error.spawn", "Claude Code не запустился: {detail}"),
    (
        "chat.error.busy",
        "Агент ещё отвечает в этом чате · дождись конца или нажми «Стоп»",
    ),
    ("chat.error.unknown_chat", "Этого чата больше нет"),
    ("chat.error.store", "Чат не сохранился: {detail}"),
    (
        "chat.error.process_died",
        "Claude Code оборвался посреди ответа · отправь сообщение ещё раз",
    ),
    ("chat.error.process_exited", "Claude Code закрылся с ошибкой: {detail}"),
    ("chat.error.result", "Ответ оборвался с ошибкой: {detail}"),
    (
        "chat.error.resume_missing",
        "Прошлый разговор не нашёлся · агент начнёт его заново",
    ),
    (
        "chat.error.max_turns",
        "Агент дошёл до предела шагов за один ответ · напиши «продолжай», и он закончит",
    ),
    ("chat.error.api", "Claude ответил ошибкой: {detail}"),
    ("chat.notice.stopped", "Остановлено."),
    ("desk.silent", "молчат:"),
    ("desk.noRead", "ответа на это окно не было"),
    ("desk.hitShort", "{h} из {n}"),
    (
        "desk.hitTip",
        "этот довод был прав {h} раз из {n} за последние торговые дни",
    ),
    ("desk.newsCal", "Новости и календарь"),
    ("desk.weekend", "Выходной: окон сегодня нет, обзор сам не придёт."),
    ("desk.weekendNoData", "Выходной: торгов нет."),
    (
        "desk.headlines",
        "Заголовки: {n} · по делу {r} · тон {tone}",
    ),
    ("desk.newsMore", "Причины, риски, источники"),
    ("desk.moreEvents", "Остальные события: {n}"),
    ("desk.pf.accTitle", "Точность анализа"),
    ("desk.pf.accHead", "за месяц в среднем {avg} %, дней: {n}"),
    (
        "desk.pf.accNote",
        "Линия показывает точность дня, пунктир показывает среднее за пять дней. Точность складывается из четырёх частей: сторона окна 30 %, траектория 30 %, доводы 25 %, перевес 15 %. Часть без данных не считается.",
    ),
    ("desk.pf.accOne", "Пока есть один день с оценкой: {v} %. График появится со второго дня."),
    ("desk.pf.accNone", "Точность появится после первого итога дня."),
    ("desk.pf.accTip", "{d}: {v} %"),
    ("desk.pf.accWindow", "точность окна {v} %"),
    ("desk.pf.partSide", "сторона"),
    ("desk.pf.partPath", "траектория"),
    ("desk.pf.partArgs", "доводы"),
    ("desk.pf.partScale", "перевес"),
    ("desk.pf.change", "Что меняю"),
    ("desk.pf.planNeedle", "по плану было {v}"),
    ("desk.pf.needles", "Сплошной указатель показывает факт, пунктирный показывает план."),
    ("desk.pf.noFact", "Указателя факта нет: итог дня не записал ход окна."),
    ("desk.pf.argsTitle", "Почему так: что отработало"),
    ("desk.pf.sideRight", "✓ окно пошло сюда"),
    ("desk.pf.sideWrong", "окно пошло в другую сторону"),
    ("desk.pf.argsHint", "Сторона оценивается целиком: куда пошло окно. Отметка у довода стоит, только когда его оценка отличается от оценки стороны."),
    ("desk.pf.ottTitle", "Траектория ОТТ: план и факт"),
    ("desk.pf.ottLegend", "На снимке план нарисован зелёными точками, факт фиолетовым пунктиром."),
    ("desk.pf.ottNoReview", "Сверки плана с фактом ещё нет: скилл пишет её в 20:10. Ниже план."),
    ("desk.pf.ottNone", "Планов траектории за этот день нет."),
    ("desk.pf.colPoint", "Точка"),
    ("desk.pf.colPlan", "План"),
    ("desk.pf.colFact", "Факт"),
    ("desk.pf.why", "Почему разошлись"),
    ("desk.pf.held", "Отработало строк плана: {ok} из {n}."),
    ("desk.pf.verdict", "Путь: {v}."),
    ("desk.similar.title", "Похожие дни"),
    ("desk.similar.matched", "совпало: {x}"),
    ("desk.similar.day", "день: {x}"),
    ("desk.similar.ib", "от IB: {x}"),
    (
        "desk.similar.args",
        "сегодняшние доводы в тот день: {h} из {n}",
    ),
    ("desk.similar.verdict", "итог дня: {x}"),
    ("desk.ib.IB1", "до IB1"),
    ("desk.ib.IB2", "до IB2"),
    ("desk.ib.IB", "пробой без IB1"),
    ("desk.ib.none", "из IB не вышли"),
    ("desk.theme.title", "Тема"),
    ("desk.theme.system", "Как в системе"),
    ("desk.theme.light", "Светлая"),
    ("desk.theme.dark", "Тёмная"),
    ("desk.loading", "Загружаю день…"),
    ("desk.noReviewPast", "Итога дня не было"),
    (
        "desk.noVaultHint",
        "Пока папку задаёт запуск: --vault <папка> или DESK_VAULT · выбор папки — в настройках",
    ),
    ("desk.days", "Дни"),
    ("desk.markWindow", "есть обзор"),
    ("desk.markReview", "есть итог дня"),
    ("desk.close", "Закрыть"),
    (
        "desk.zoomHint",
        "колёсико — масштаб · тяни — сдвиг · ←/→ — другой снимок · Esc — закрыть",
    ),
    ("desk.zoomReset", "Вписать"),
    ("desk.weekday.1", "понедельник"),
    ("desk.weekday.2", "вторник"),
    ("desk.weekday.3", "среда"),
    ("desk.weekday.4", "четверг"),
    ("desk.weekday.5", "пятница"),
    ("desk.weekday.6", "суббота"),
    ("desk.weekday.7", "воскресенье"),
    ("desk.wd.1", "пн"),
    ("desk.wd.2", "вт"),
    ("desk.wd.3", "ср"),
    ("desk.wd.4", "чт"),
    ("desk.wd.5", "пт"),
    ("desk.wd.6", "сб"),
    ("desk.wd.7", "вс"),
    ("desk.month.1", "января"),
    ("desk.month.2", "февраля"),
    ("desk.month.3", "марта"),
    ("desk.month.4", "апреля"),
    ("desk.month.5", "мая"),
    ("desk.month.6", "июня"),
    ("desk.month.7", "июля"),
    ("desk.month.8", "августа"),
    ("desk.month.9", "сентября"),
    ("desk.month.10", "октября"),
    ("desk.month.11", "ноября"),
    ("desk.month.12", "декабря"),
    // desk-app's `UserError` keys (crates/desk-app/src/app.rs `keys`).
    ("error.not_implemented", "Появится в следующей версии Desk"),
    ("error.vault.not_set", "Папка проекта не указана."),
    (
        "error.vault.read_failed",
        "Папка проекта не читается: {detail}",
    ),
    (
        "error.vault.watch_failed",
        "Не слежу за папкой проекта — обновляй день вручную · {detail}",
    ),
];

/// Looks a key up; an unknown key comes back as itself.
pub fn t(key: &str) -> &str {
    if let Some((_, v)) = THESIS.iter().find(|(k, _)| *k == key) {
        return v;
    }
    if let Some((_, v)) = CONNECT_OVERRIDE.iter().find(|(k, _)| *k == key) {
        return v;
    }
    if let Ok(i) = RU_TS.binary_search_by(|(k, _)| (*k).cmp(key)) {
        return RU_TS[i].1;
    }
    DESK.iter()
        .chain(CONNECT)
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, v)| *v)
}

/// `t()` plus `{name}` placeholders, e.g. `tf("macro.beforeTalk", &[("v", &"+12%")])`.
pub fn tf(key: &str, vars: &[(&str, &dyn Display)]) -> String {
    let mut s = t(key).to_owned();
    for (name, value) in vars {
        s = s.replace(&format!("{{{name}}}"), &value.to_string());
    }
    s
}

/// Every string the desk can show (tests: glyph coverage).
#[cfg(test)]
pub(crate) fn all() -> impl Iterator<Item = &'static str> {
    RU_TS
        .iter()
        .chain(DESK)
        .chain(THESIS)
        .chain(CONNECT)
        .chain(CONNECT_OVERRIDE)
        .map(|(_, v)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_key_is_russian() {
        assert_eq!(t("macro.gauge"), "Перевес Long / Short");
        assert_eq!(t("desk.month.10"), "октября");
    }

    #[test]
    fn unknown_key_is_itself() {
        assert_eq!(t("macro.nope"), "macro.nope");
    }

    #[test]
    fn placeholders_are_filled() {
        assert_eq!(
            tf("macro.splitAria", &[("l", &55), ("u", &15), ("s", &30)]),
            "за Long 55 %, неясно 15 %, за Short 30 %"
        );
        // A variable the string does not use is ignored.
        assert_eq!(tf("macro.long", &[("x", &1)]), "Long");
    }

    fn placeholders(s: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = s;
        while let Some(a) = rest.find('{') {
            let Some(b) = rest[a..].find('}') else { break };
            out.push(rest[a..a + b + 1].to_owned());
            rest = &rest[a + b + 1..];
        }
        out
    }

    #[test]
    fn generated_table_is_sorted_and_unique() {
        assert!(
            RU_TS.windows(2).all(|w| w[0].0 < w[1].0),
            "RU_TS must be sorted"
        );
        let mut keys: Vec<_> = DESK.iter().chain(CONNECT).map(|(k, _)| *k).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len(), "duplicate desk key");
        assert!(DESK
            .iter()
            .chain(CONNECT)
            .all(|(k, _)| RU_TS.binary_search_by(|(x, _)| (*x).cmp(k)).is_err()));
        // A stage-6 rewrite overrides a ru.ts key and brings no placeholder
        // the original does not have (desk-core fills the original's).
        for (k, v) in CONNECT_OVERRIDE {
            let Ok(i) = RU_TS.binary_search_by(|(x, _)| (*x).cmp(k)) else {
                panic!("CONNECT_OVERRIDE key not in ru.ts: {k}")
            };
            for var in placeholders(v) {
                // `{count}` is new in desk-core's scheduler check (the old
                // text named the three jobs instead).
                let known = RU_TS[i].1.contains(&var)
                    || (*k == "preflight.scheduler.ok" && var == "{count}");
                assert!(known, "{k}: {var} is new");
            }
        }
        // An override must override something, and keep the placeholders.
        for (k, v) in THESIS {
            let i = RU_TS.binary_search_by(|(x, _)| (*x).cmp(k));
            let Ok(i) = i else {
                panic!("THESIS key not in ru.ts: {k}")
            };
            for var in ["{r}", "{w}", "{s}", "{p}", "{n}", "{x}"] {
                assert_eq!(RU_TS[i].1.contains(var), v.contains(var), "{k}: {var}");
            }
        }
    }
}
