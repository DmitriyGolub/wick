<p align="center">
  <img src="docs/assets/wick.svg" width="112" alt="wick 吉祥物：绿色嫩芽上的像素烛火">
</p>

<h1 align="center">wick</h1>

<p align="center">终端里的小型编程智能体。支持任何模型，包括本地模型。</p>

<p align="center"><a href="README.md">English</a> · <a href="README.ru.md">Русский</a> · <b>简体中文</b></p>

> 版本 0.0.1-a。目前只有 `wick -p` 可用：给出任务，得到结果。交互模式是下一步。

<p align="center">
  <img src="docs/assets/wick-run.svg" width="820" alt="wick -p 使用 LM Studio 中的本地模型：读取 test_calc.py 和 calc.py，第一次运行测试失败，wick 删除第 2 行多余的 + 1，测试通过">
</p>

## 为什么用 wick

- **本地模型多轮之后依然快。** wick 在各轮之间不改动提示词的开头，LM Studio、Ollama 和 llama-server 可以复用缓存，而不必每轮重读整段对话。wick 会在默认端口上自动找到这些服务。与其他智能体的对比数据会在实测后补上。
- **一个 2.8 MB 的文件。** 不需要 Node 或 Python。同一台 Mac 上：Codex 274 MB，opencode 100 MB，Claude Code 322 MB。
- **谨慎对待你的文件。** 只有模型读过、且之后没人改过的文件才会被修改。匹配到两处的编辑会被拒绝。写入是原子的，保留换行符、BOM、权限和符号链接。`.env` 和密钥默认不可读，像密钥的字符串不会写入会话日志。

## 安装

```sh
# macOS, Linux
curl -fsSL https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.sh | sh

# Homebrew
brew install DmitriyGolub/tap/wick

# Windows (PowerShell)
irm https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.ps1 | iex

# 从源码
cargo install --git https://github.com/DmitriyGolub/wick wick-cli
```

## 开始

```sh
cd your-project
wick
```

<p align="center">
  <img src="docs/assets/wick-start.svg" width="720" alt="wick 启动界面：吉祥物、版本、项目目录和分支，以及找到的本地模型">
</p>

```sh
wick -p "tests/api 里的测试失败了，找出原因并修复"
wick -m ollama/qwen3-coder -p "…"
wick -m openrouter/qwen/qwen3-coder -p "…"    # 需要 OPENROUTER_API_KEY
wick --json -p "…"                            # 以 JSON 输出回答、token 用量和会话路径
```

不加 `-m` 时，wick 使用 `~/.config/wick/config.toml` 里的 `model`，或第一个找到的本地服务。

## 模型

| 位置 | 方式 |
|---|---|
| LM Studio、Ollama、llama-server、vLLM | 默认端口自动发现，无需密钥 |
| OpenRouter、OpenAI、Groq、DeepSeek、Gemini | `-m provider/model` 加上对应的 `*_API_KEY` |
| 任何兼容 OpenAI 的服务 | 在配置中添加 `[providers.名称]` 和 `base_url` |

## 权限

任何可能改动项目的操作，wick 都会先询问。读取文件以及 `ls`、`git status`、`rg` 这类命令不需要确认。模式、规则和 `--dangerously-skip-permissions` 见 [docs/permissions.md](docs/permissions.md)（英文）。

## 开发

```sh
cargo xtask hooks    # 一次即可：提交前格式化和检查，推送前完整检查
cargo xtask check    # 与 CI 相同
```

代码和提交规范见 [AGENTS.md](AGENTS.md)。

## 许可证

[Apache-2.0](LICENSE)。分发 wick 或其代码时，请保留含作者姓名的 [NOTICE](NOTICE)，并注明你的改动。
