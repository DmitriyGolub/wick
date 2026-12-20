<p align="center">
  <img src="docs/assets/wick.svg" width="112" alt="wick mascot: a pixel candle flame on a green sprout">
</p>

<h1 align="center">wick</h1>

<p align="center">A small coding agent for the terminal. Works with any model, local ones included.</p>

<p align="center"><b>English</b> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a></p>

> Version 0.0.1-a. Only `wick -p` works so far: give it a task, get the answer. The interactive mode is next.

<p align="center">
  <img src="docs/assets/wick-run.svg" width="820" alt="wick -p with a local model in LM Studio: reads test_calc.py and calc.py, a test run fails, wick removes an extra + 1 on line 2, the test passes">
</p>

## Why wick

- **Local models stay fast.** wick never changes the start of the prompt between turns, so LM Studio, Ollama or llama-server reuse their cache instead of reading the whole conversation again. It finds these servers on their default ports by itself. Numbers against other agents will be here once measured.
- **One 2.8 MB file.** No Node or Python. For comparison on the same Mac: Codex 274 MB, opencode 100 MB, Claude Code 322 MB.
- **Careful with your files.** A file changes only after the model has read it and nobody touched it since. An edit that matches two places is refused. Writes are atomic and keep line endings, encoding marks, permissions and symlinks. `.env` and keys are off limits, and key-like strings never reach the session log.

## Install

```sh
# macOS, Linux
curl -fsSL https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.sh | sh

# Homebrew
brew install DmitriyGolub/tap/wick

# Windows (PowerShell)
irm https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.ps1 | iex

# From source
cargo install --git https://github.com/DmitriyGolub/wick wick-cli
```

## Start

```sh
cd your-project
wick
```

<p align="center">
  <img src="docs/assets/wick-start.svg" width="720" alt="wick start screen: the mascot, the version, the project folder and branch, and the local model it found">
</p>

```sh
wick -p "tests in tests/api fail, find out why and fix"
wick -m ollama/qwen3-coder -p "…"
wick -m openrouter/qwen/qwen3-coder -p "…"    # needs OPENROUTER_API_KEY
wick --json -p "…"                            # answer, token usage and session path as JSON
```

Without `-m`, wick takes `model` from `~/.config/wick/config.toml` or the first local server it finds.

## Models

| Where | How |
|---|---|
| LM Studio, Ollama, llama-server, vLLM | found on default ports, no key |
| OpenRouter, OpenAI, Groq, DeepSeek, Gemini | `-m provider/model` and the provider's `*_API_KEY` |
| Any OpenAI-compatible server | `[providers.name]` with `base_url` in the config |

## Permissions

wick asks before anything that can change your project. Reading files and commands like `ls`, `git status` or `rg` run without asking. Modes, rules and `--dangerously-skip-permissions` are described in [docs/permissions.md](docs/permissions.md).

## Development

```sh
cargo xtask hooks    # once: format and lint before commit, full check before push
cargo xtask check    # what CI runs
```

Rules for code and commits are in [AGENTS.md](AGENTS.md).

## License

[Apache-2.0](LICENSE). If you ship wick or code from it, keep [NOTICE](NOTICE) with the author's name and say what you changed.
