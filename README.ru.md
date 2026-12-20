<p align="center">
  <img src="docs/assets/wick.svg" width="112" alt="Маскот wick: пиксельный огонёк свечи на зелёном ростке">
</p>

<h1 align="center">wick</h1>

<p align="center">Маленький агент для кода в терминале. Работает с любой моделью, в том числе локальной.</p>

<p align="center"><a href="README.md">English</a> · <b>Русский</b> · <a href="README.zh-CN.md">简体中文</a></p>

> Версия 0.0.1-a. Пока работает только `wick -p`: дал задачу, получил ответ. Интерактивный режим следующий.

<p align="center">
  <img src="docs/assets/wick-run.svg" width="820" alt="wick -p с локальной моделью в LM Studio: читает test_calc.py и calc.py, первый запуск теста падает, wick убирает лишний + 1 во второй строке, тест проходит">
</p>

## Зачем

- **Локальная модель не тормозит к 20-му ходу.** wick не меняет начало промпта между ходами, поэтому LM Studio, Ollama и llama-server берут его из кеша, а не перечитывают весь разговор. Серверы на стандартных портах wick находит сам. Цифры против других агентов появятся после замеров.
- **Один файл на 2,8 МБ.** Без Node и Python. На том же Mac Codex весит 274 МБ, opencode 100 МБ, Claude Code 322 МБ.
- **Бережно с файлами.** Файл меняется, только если модель его прочитала и с тех пор его никто не трогал. Правку, которая совпала в двух местах, wick отклоняет. Запись атомарная, переводы строк, BOM, права и симлинки сохраняются. `.env` и ключи закрыты, строки, похожие на ключи, в журнал сессии не попадают.

## Установка

```sh
# macOS, Linux
curl -fsSL https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.sh | sh

# Homebrew
brew install DmitriyGolub/tap/wick

# Windows (PowerShell)
irm https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.ps1 | iex

# Из исходников
cargo install --git https://github.com/DmitriyGolub/wick wick-cli
```

## Запуск

```sh
cd your-project
wick
```

<p align="center">
  <img src="docs/assets/wick-start.svg" width="720" alt="Стартовый экран wick: маскот, версия, папка проекта с веткой и найденная локальная модель">
</p>

```sh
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

## Разрешения

wick спрашивает перед всем, что может изменить проект. Чтение файлов и команды вроде `ls`, `git status`, `rg` идут без вопросов. Режимы, правила и `--dangerously-skip-permissions` описаны в [docs/permissions.md](docs/permissions.md).

## Разработка

```sh
cargo xtask hooks    # один раз: формат и линтер перед коммитом, полная проверка перед пушем
cargo xtask check    # то же, что в CI
```

Правила для кода и коммитов в [AGENTS.md](AGENTS.md).

## Лицензия

[Apache-2.0](LICENSE). Если распространяете wick или его код, сохраните [NOTICE](NOTICE) с именем автора и укажите, что изменили.
