# Пересылка отчётов об ошибках (Cloudflare Worker)

Strategy Desk 0.4.0 умеет отправлять отчёт об ошибке: тема, текст, скриншоты, журнал работы
(через редактор: без cookie TradingView и без текстов чатов). Отчёт уходит одним запросом на этот
Worker, а Worker отправляет письмо через [Resend](https://resend.com) на `mihavitrik@gmail.com`.

Ключ Resend живёт **только** в секретах Worker. В exe, в git и в `wrangler.toml` его нет.

## Что проверяет Worker

- только `POST /report`, заголовок `X-Desk-Version` обязателен;
- обязательны `subject` и `body`; `reply_to` — похожий на e-mail адрес или пусто;
- всего не больше 20 МБ и не больше 6 файлов;
- не больше 5 отчётов в час и 20 в сутки с одного IP (счётчики в KV);
- тело запроса нигде не логируется; в логе Worker бывает только код ответа Resend.

Ответы: `200 {"id"}`, `400 bad_request`, `413 too_large`, `429 rate_limited`, `502 mail_failed`.

## Развернуть (один раз)

Нужен Node 18+ (для `npx`) и бесплатный аккаунт Cloudflare.

1. **Resend.** Зарегистрируйся на resend.com **с адресом `mihavitrik@gmail.com`**: тестовый
   отправитель `onboarding@resend.dev` доставляет письма только на адрес владельца аккаунта.
   В разделе API Keys создай ключ с правом «Sending access». Скопируй его (`re_…`).
2. **Вход в Cloudflare** (откроется браузер):

   ```
   cd relay/bug-report
   npx wrangler login
   ```

3. **KV для счётчиков:**

   ```
   npx wrangler kv namespace create RATE
   ```

   Команда напечатает `id = "…"`. Вставь его в `wrangler.toml` вместо
   `PUT_THE_KV_NAMESPACE_ID_HERE`.
4. **Ключ Resend** (вставь ключ, когда спросит; в файлы он не попадает):

   ```
   npx wrangler secret put RESEND_API_KEY
   ```

5. **Развернуть:**

   ```
   npx wrangler deploy
   ```

   В конце будет адрес вида `https://strategy-desk-bug-report.<твоё-имя>.workers.dev`.
6. **Адрес в Desk.** В `rust/packaging/pins.toml` впиши
   `report_url = "https://strategy-desk-bug-report.<твоё-имя>.workers.dev/report"`
   и собери установщик как обычно (`scripts/rust/build-installer.ps1`). Пока адрес пуст,
   Desk не отправляет отчёты, а предлагает «Сохранить в файл» (zip).

## Проверить

Без сети и без Resend (Worker против поддельного Resend и KV в памяти):

```
node relay/bug-report/test.mjs
```

После развёртывания — настоящее письмо (подставь свой адрес Worker):

```
curl -F subject=Проверка -F body=Тест -H "X-Desk-Version: 0.4.0" https://strategy-desk-bug-report.<твоё-имя>.workers.dev/report
```

Ответ `{"id":"…"}` и письмо «[Strategy Desk] Проверка» во входящих.

## Поменять

- Другой получатель: `REPORT_TO` в `wrangler.toml`, затем `npx wrangler deploy`.
- Свой домен отправителя: подтверди домен в Resend и поменяй `FROM` в `worker.js`.
- Новый ключ Resend: снова `npx wrangler secret put RESEND_API_KEY` (старый удали в Resend).
