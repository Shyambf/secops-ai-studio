# SecOps Studio

Локальное десктопное приложение для анализа сетевых захватов (PCAP), работы с файлами в изолированной рабочей папке и общения с локальными LLM через **Ollama** (включая сквозной журнал диагностики и подключаемые модули из папки `modules/`).

---

## Быстрый запуск готовой сборки

### Общие требования (для всех ОС)

- Внешние утилиты (например, **Wireshark/TShark**) **не входят в комплект** с приложением — программа ищет их рядом с исполняемым файлом, в системном `PATH`, в стандартных каталогах установки или по пути, указанному в разделе **Настройки**.
- На сервере (этом или другом ПК в сети) должна работать **Ollama** (`http://127.0.0.1:11434` или адрес в локальной сети).

### Windows

1. Распакуйте архив `SecOps-Studio-win-x64-vX.Y.Z.zip` (внутри лежат `SecOps Studio.exe` и папка `modules/`).
2. Запустите `SecOps Studio.exe`.

### Linux (`.AppImage`)

1. Скачайте `SecOps-Studio-linux-x64-vX.Y.Z.AppImage`.
2. Выдайте права на запуск и откройте приложение:
   ```bash
   chmod +x SecOps-Studio-linux-x64-vX.Y.Z.AppImage
   ./SecOps-Studio-linux-x64-vX.Y.Z.AppImage
   ```
   *(На Ubuntu 22.04+ при необходимости установите `sudo apt install libfuse2`. Пользовательские модули лежат в `~/.local/share/com.secopsstudio.app/modules` или в папке `modules/` рядом с `.AppImage`.)*

### macOS (Universal `.dmg` для Intel и Apple Silicon)

1. Откройте `SecOps-Studio-macos-universal-vX.Y.Z.dmg` и перетащите **SecOps Studio** в **Программы** (`Applications`).
2. Поскольку тестовые сборки не подписаны сертификатом Apple Developer, при первом запуске снимите карантин командой:
   ```bash
   xattr -cr "/Applications/SecOps Studio.app"
   ```
   *(Пользовательские модули хранятся в `~/Library/Application Support/com.secopsstudio.app/modules` или в `modules/` рядом с `.app`.)*

### Первая настройка

В разделе **Настройки**:
- укажите адрес сервера Ollama;
- нажмите **«Проверить связь»** и выберите модель (например, `eriktonon/qwen3.8-uncensored:9b`);
- нажмите **«Сохранить»** (новые чаты используют выбранные модель, температуру, размер контекста и длину ответа).

### Горячие возможности в чате

- `/compact` в поле сообщения — сжимает историю в краткое резюме, сохраняя полную переписку в базе данных.
- **«+ PCAP»** — разрешает модели read-only анализ выбранного `.pcap` / `.pcapng` / `.cap` файла.
- **«Рабочая папка»** — открывает песочницу для чтения, поиска и подтверждаемого создания/изменения текстовых UTF-8 файлов до 128 КБ.
- **«Журнал»** в шапке — открывает живую консоль с запросами к Ollama, задержками, причинами пустых ответов и ошибками модулей.

Данные и логи хранятся в `%APPDATA%\com.secopsstudio.app`:
- база чатов и настроек: `studio.sqlite`
- диагностический лог: `logs\secops-studio.log`

---

## Что нужно для сборки с нуля (Windows)

### 1. Системные инструменты разработчика

1. **Node.js (LTS, 18+ или 20+)** — нужен для сборки фронтенда (TypeScript, React, Vite) и CLI Tauri.  
   Скачать: https://nodejs.org/
2. **Microsoft Visual Studio C++ Build Tools** — без MSVC-линковщика и Windows SDK компилятор Rust не сможет собрать `.exe`.  
   Скачать Build Tools for Visual Studio (https://visualstudio.microsoft.com/ru/visual-cpp-build-tools/), в установщике выбрать рабочий набор **«Разработка классических приложений на C++»** (*Desktop development with C++*).
3. **Rust (rustup + cargo)** — нужен для сборки бэкенда Tauri.  
   Скачать: https://rustup.rs/ (на Windows используется toolchain по умолчанию `x86_64-pc-windows-msvc`).
4. **Microsoft Edge WebView2 Runtime** — в Windows 10/11 почти всегда уже установлен; при отсутствии берётся с сайта Microsoft.

### 2. Внешние программы для работы функций (в рантайме)

- **Ollama** — локальный сервер LLM: https://ollama.com/
- **Wireshark / TShark** (для анализа PCAP): https://www.wireshark.org/download.html

> **Подсказка для PowerShell на Windows:** если при запуске `npm` возникает ошибка политики выполнения скриптов (`npm.ps1 cannot be loaded`), используйте `npm.cmd` вместо `npm` (например, `npm.cmd run build`) или один раз разрешите локальные скрипты:
> ```powershell
> Set-ExecutionPolicy -Scope CurrentUser RemoteSigned
> ```

---

## Установка зависимостей и запуск в режиме разработки

Из корня проекта:

```powershell
# 1. Установить JS-зависимости фронтенда
npm install

# 2. Запустить приложение в dev-режиме (поднимает Vite на localhost:1420 и окно Tauri)
npm run tauri dev
```

При первом запуске `cargo` скачает и скомпилирует Rust-крейты из `src-tauri/Cargo.toml` — это займёт несколько минут, последующие сборки будут быстрыми.

---

## Проверка кода и тесты

```powershell
# Проверка типов TypeScript и сборка фронтенда в dist/
npm run build

# Модульные тесты Rust-бэкенда (БД, URL, движок модулей, TShark, песочница)
cargo test --manifest-path "src-tauri/Cargo.toml"

# Статический анализатор Rust без предупреждений
cargo clippy --manifest-path "src-tauri/Cargo.toml" --all-targets -- -D warnings
```

---

## Сборка `.exe`

### Быстрая отладочная сборка без установщика (как тестовые `.exe` в проекте)

```powershell
npm run tauri build -- --debug --no-bundle
```

Готовый файл появится по пути:
`src-tauri\target\debug\secops-studio.exe`

### Релизная сборка без установщика (оптимизированная и без консольного окна)

```powershell
npm run tauri build -- --no-bundle
```

Готовый файл появится по пути:
`src-tauri\target\release\secops-studio.exe`

### Автоматическая сборка и выпуск релиза на GitHub

В репозитории настроены GitHub Actions (оптимизированы под лимит приватного репозитория):
- `.github/workflows/ci.yml` — при `push` / PR (кроме правок только `.md` и `docs/`) прогоняет `npm run build`, `cargo test` и `cargo clippy` на одном Linux-раннере (`ubuntu-22.04`, множитель `1x`), с автоотменой устаревших прогонов (`concurrency`);
- `.github/workflows/release.yml` — при пуше тега вида `v*` (или ручном запуске **Actions → Build & Release (Win / macOS / Linux)** с выбором конкретной платформы `platforms`) собирает сразу три артефакта (промежуточные артефакты удаляются через 1 день) и прикрепляет их к релизу:
  - `SecOps-Studio-win-x64-<tag>.zip` (`SecOps Studio.exe` + `modules/` + документация и примеры);
  - `SecOps-Studio-linux-x64-<tag>.AppImage` (универсальная сборка для Linux);
  - `SecOps-Studio-macos-universal-<tag>.dmg` (Universal Binary для M1–M4 и Intel).

Проверить остаток бесплатных минут GitHub Actions (`2 000` мин/мес на тарифе Free): **GitHub → ваш профиль → Settings → Billing and licensing → Usage** (раздел *Actions*).

> [!IMPORTANT]
> При копировании собранного `.exe` в другую папку **скопируйте рядом и папку `modules/`** (либо положите модули в `%APPDATA%\com.secopsstudio.app\modules`), иначе при запуске список инструментов будет пустым.

---

## Подключаемые модули (`modules/`)

Все инструменты приложения вынесены из кода в папку [modules/](modules/README.md). Каждый модуль — это папка `modules/<id>/module.json`.  
После редактирования или добавления нового модуля нажмите **«Перезагрузить модули»** в разделе **Настройки** — перекомпилировать `.exe` не нужно.

---

## Как React-приложение попадает внутрь `.exe`

В проектах на **Tauri v2** (в отличие от Electron) в `.exe` **не упаковывается** отдельный браузер Chromium или Node.js. Сборка проходит в два этапа:

1. **Сборка фронтенда (`npm run build` → `dist/`)**:  
   Компилятор `tsc` проверяет типы TypeScript, а сборщик **Vite** (`vite.config.ts`) превращает весь React-код (`src/`), стили и библиотеки (`react-markdown`, `PrismLight`, иконки) в обычные статические файлы в папке `dist/` (`index.html`, `.js`-чанки и `.css`).
2. **Вшивание `dist/` прямо в бинарник Rust**:  
   В `src-tauri/tauri.conf.json` указано:
   - `"beforeBuildCommand": "npm run build"` — перед компиляцией Rust автоматически запускает сборку фронтенда;
   - `"frontendDist": "../dist"` — откуда брать собранный сайт.
   
   Во время компиляции Rust сборочный скрипт `src-tauri/build.rs` (`tauri_build::build()`) и макрос `tauri::generate_context!()` в `src-tauri/src/main.rs` сжимают все файлы из `dist/` и **встраивают их как байтовые ресурсы внутрь самого `.exe`**.
3. **Запуск у пользователя**:  
   При запуске `.exe` стартует нативный процесс Rust (SQLite, логгер, движок модулей, HTTP-клиент для Ollama) и открывает системный компонент Windows **Edge WebView2**. Когда WebView2 запрашивает страницу интерфейса, Tauri отдаёт вшитые HTML/JS/CSS-файлы прямо из памяти `.exe` по внутреннему протоколу, а вызовы `invoke(...)` из React передаются в функции Rust по локальному IPC-мосту без сети.

В режиме `npm run tauri dev` вшивание пропускается: `beforeDevCommand` поднимает dev-сервер Vite на `http://localhost:1420`, и WebView2 загружает интерфейс оттуда с мгновенным обновлением при правке кода.
