<p align="center">
  <img src="docs/assets/wick.svg" width="112" alt="Маскот wick: пиксельный огонёк свечи на зелёном ростке">
</p>

<h1 align="center">wick</h1>

<p align="center">Лёгкий агент для кода в терминале. Один файл на 2,8 МБ, любая модель, в том числе локальная.</p>

<p align="center"><a href="README.md">English</a> · <b>Русский</b> · <a href="README.zh-CN.md">简体中文</a></p>

> В 0.0.1-a есть только `wick -p`. Разговор в терминале уже в main и войдёт в следующий релиз.

<p align="center">
  <img src="docs/assets/wick-run.svg" width="820" alt="wick -p с локальной моделью в LM Studio: читает test_calc.py и calc.py, первый запуск теста падает, wick убирает лишний + 1 во второй строке, тест проходит">
</p>

## Зачем

Локальная модель и агент делят одну память: всё, что занял агент, не достанется модели и её контексту. Каждый токен, который агент отправляет, в облаке стоит денег, а на локальной модели времени на чтение.

Одна задача, одна модель (DeepSeek V4 Flash), чистые конфиги, по 3 прогона, медиана:

| | Размер | Пик памяти | Входных токенов | Время |
|---|---:|---:|---:|---:|
| **wick** 0.0.1-a | **2,8 МБ** | **10 МБ** | **6,6 тыс.** | **18 с** |
| Claude Code | 322 МБ | 152 МБ | 57 тыс. | 24 с |
| Codex CLI | 274 МБ | 151 МБ | 26 тыс. | 39 с |
| opencode | 100 МБ | 867 МБ | 104 тыс. | 29 с |

Тест починили все четыре во всех прогонах. Задача маленькая, время сильно скачет. Как мерили, разброс и ограничения: [bench/](bench/README.md).

Один файл без Node и Python ставится копированием: на сервер, в контейнер, в CI.

## Что делает с файлами

- Меняет файл, только если модель его прочитала и с тех пор его никто не трогал.
- Отклоняет правку, если текст совпал в двух местах.
- Пишет атомарно и сохраняет переводы строк, BOM, права и симлинки.
- Не читает `.env`, `*.pem`, `*.key`. Строки, похожие на ключи, не пишет в журнал сессии.

Каждое правило проверяет тест в [crates/tools](crates/tools/src).

## Что ещё не доказано

Главная цель: локальная модель отвечает на 20-м ходу так же быстро, как на первом. Для этого wick не меняет начало промпта между ходами, и сервер берёт его из кеша. Длинные сессии и попадания в кеш с другими агентами ещё не сравнивали.

## Установка

macOS и Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.sh | sh
```

Windows:

```powershell
powershell -ExecutionPolicy ByPass -c "irm https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.ps1 | iex"
```

Homebrew:

```sh
brew install DmitriyGolub/tap/wick
```

Из исходников, нужен Rust:

```sh
cargo install --git https://github.com/DmitriyGolub/wick wick-cli
```

Архивы для macOS, Linux (x86_64, arm64) и Windows лежат в [релизах](https://github.com/DmitriyGolub/wick/releases).

## Запуск

```sh
cd your-project
wick
```

<p align="center">
  <img src="docs/assets/wick-start.svg" width="720" alt="Стартовый экран wick: маскот, версия, папка проекта с веткой и найденная локальная модель">
</p>

```sh
wick                                          # разговор в терминале
wick -c                                       # продолжить последний в этой папке
wick -p "тесты в tests/api падают, найди причину и почини"
wick -m ollama/qwen3-coder -p "…"
wick -m openrouter/qwen/qwen3-coder -p "…"    # нужен OPENROUTER_API_KEY
wick --json -p "…"                            # ответ, токены и путь к сессии в JSON
```

Без `-m` wick берёт `model` из `~/.config/wick/config.toml` или первый найденный локальный сервер.

## Модели

| Где | Как |
|---|---|
| LM Studio, Ollama, llama-server, vLLM | находятся на стандартных портах, ключ не нужен |
| OpenRouter, OpenAI, Groq, DeepSeek, Gemini | `-m провайдер/модель` и `*_API_KEY` провайдера |
| Любой OpenAI-совместимый сервер | `[providers.имя]` с `base_url` в конфиге |

## MCP-серверы

wick запускает MCP-серверы из конфига и отдаёт их инструменты модели как `mcp__server__tool`. Пока только серверы на stdio и только инструменты.

```toml
[mcp.servers.time]
command = "uvx"
args = ["mcp-server-time"]
env = { TZ = "UTC" }
startup_timeout_secs = 30   # по умолчанию
timeout_secs = 600          # на один вызов, по умолчанию
```

Сервер, который не поднялся вовремя, помечается как упавший, и wick работает без него. `/status` показывает все серверы. Esc прерывает идущий вызов.

`.mcp.json` проекта запускает программы, которые выбрал автор репозитория, поэтому wick читает его только в папках из вашего конфига: `[mcp] trusted_projects = ["~/code/app"]`.

## Разрешения

wick спрашивает перед всем, что может изменить проект. Чтение файлов и команды вроде `ls`, `git status`, `rg` идут без вопросов. Режимы, правила и `--no-ask` в [docs/permissions.md](docs/permissions.md).

## Скиллы

wick читает [Agent Skills](https://agentskills.io/specification): папки с `SKILL.md`, те же, что у Codex, Claude Code и других агентов. Ищет в `.agents/skills`, `.wick/skills` и `.claude/skills` проекта, от текущей папки до корня репозитория, потом в `~/.config/wick/skills`, `~/.agents/skills` и `~/.claude/skills`. Скилл проекта важнее домашнего с тем же именем.

Модель видит только имена и описания. Текст скилла она берёт инструментом `skill`, файлы рядом с ним читает по мере надобности. `/skills` показывает найденное, `/имя текст` запускает скилл вручную.

## Разработка

```sh
cargo xtask hooks    # один раз: формат и линтер перед коммитом, полная проверка перед пушем
cargo xtask check    # то же, что в CI
```

Правила для кода и коммитов в [AGENTS.md](AGENTS.md).

## Лицензия

[Apache-2.0](LICENSE). Если распространяете wick или его код, сохраните [NOTICE](NOTICE) с именем автора и укажите, что изменили.
