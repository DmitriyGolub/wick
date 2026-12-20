<p align="center">
  <img src="docs/assets/wick.svg" width="112" alt="wick 吉祥物：绿色嫩芽上的像素烛火">
</p>

<h1 align="center">wick</h1>

<p align="center">终端里的轻量编程智能体。一个 2.8 MB 的文件，支持任何模型，包括本地模型。</p>

<p align="center"><a href="README.md">English</a> · <a href="README.ru.md">Русский</a> · <b>简体中文</b></p>

> 0.0.1-a 只有 `wick -p`。终端里的对话已在 main 分支，会进入下一个版本。

<p align="center">
  <img src="docs/assets/wick-run.svg" width="820" alt="wick -p 使用 LM Studio 中的本地模型：读取 test_calc.py 和 calc.py，第一次运行测试失败，wick 删除第 2 行多余的 + 1，测试通过">
</p>

## 为什么

本地模型和智能体共用同一块内存：智能体占用的内存，模型和它的上下文就用不上。智能体发送的每个 token，在云端要花钱，在本地模型上要花预填充时间。

同一任务、同一模型（DeepSeek V4 Flash）、干净配置，各跑 3 次，取中位数：

| | 大小 | 内存峰值 | 输入 token | 时间 |
|---|---:|---:|---:|---:|
| **wick** 0.0.1-a | **2.8 MB** | **10 MB** | **6.6k** | **18 s** |
| Claude Code | 322 MB | 152 MB | 57k | 24 s |
| Codex CLI | 274 MB | 151 MB | 26k | 39 s |
| opencode | 100 MB | 867 MB | 104k | 29 s |

四个智能体在所有运行中都修好了测试。任务很小，时间波动较大。测量方法、范围和局限见 [bench/](bench/README.md)。

单个文件，不需要 Node 或 Python，复制即可装到服务器、容器或 CI。

## 如何对待你的文件

- 只有模型读过、且之后没人改过的文件才会被修改。
- 要替换的文本匹配到两处时，拒绝这次编辑。
- 原子写入，保留换行符、BOM、权限和符号链接。
- 不读取 `.env`、`*.pem`、`*.key`。像密钥的字符串不会写入会话日志。

每条规则在 [crates/tools](crates/tools/src) 里都有测试。

## 尚未证明的

主要目标：本地模型在第 20 轮和第 1 轮一样快。为此 wick 在各轮之间不改动提示词的开头，服务端直接用缓存。长会话和缓存命中率还没有与其他智能体比较。

## 安装

macOS 和 Linux：

```sh
curl -fsSL https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.sh | sh
```

Windows：

```powershell
powershell -ExecutionPolicy ByPass -c "irm https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.ps1 | iex"
```

Homebrew：

```sh
brew install DmitriyGolub/tap/wick
```

从源码安装，需要 Rust：

```sh
cargo install --git https://github.com/DmitriyGolub/wick wick-cli
```

macOS、Linux（x86_64、arm64）和 Windows 的压缩包见 [Releases](https://github.com/DmitriyGolub/wick/releases)。

## 开始

```sh
cd your-project
wick
```

<p align="center">
  <img src="docs/assets/wick-start.svg" width="720" alt="wick 启动界面：吉祥物、版本、项目目录和分支，以及找到的本地模型">
</p>

```sh
wick                                          # 在终端里对话
wick -c                                       # 继续这个文件夹里的上一次对话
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

## MCP 服务器

wick 启动配置里的 MCP 服务器，把它们的工具以 `mcp__server__tool` 的名字交给模型。目前只支持 stdio 服务器，只支持工具。

```toml
[mcp.servers.time]
command = "uvx"
args = ["mcp-server-time"]
env = { TZ = "UTC" }
startup_timeout_secs = 30   # 默认值
timeout_secs = 600          # 单次调用，默认值
```

没有按时启动的服务器会被标记为失败，wick 不等它继续工作。`/status` 列出所有服务器。Esc 中止正在进行的调用。

项目里的 `.mcp.json` 会运行仓库作者选的程序，所以 wick 只在你信任的文件夹中读取它。第一次在带有自己的技能或 `.mcp.json` 的项目里启动时，wick 会询问是否信任该文件夹，并为整个仓库记住"是"。`wick -p` 不询问，直接跳过并在 stderr 输出一行。也可以在配置里列出文件夹：`[trust] projects = ["~/code/app"]`，旧的 `[mcp] trusted_projects` 仍然有效。

## 权限

任何可能改动项目的操作，wick 都会先询问。读取文件以及 `ls`、`git status`、`rg` 这类命令不需要确认。模式、规则和 `--no-ask` 见 [docs/permissions.md](docs/permissions.md)（英文）。

## 技能

wick 读取 [Agent Skills](https://agentskills.io/specification)：带 `SKILL.md` 的文件夹，与 Codex、Claude Code 等代理通用。查找顺序：项目里的 `.agents/skills`、`.wick/skills` 和 `.claude/skills`（从当前文件夹一直到仓库根目录），然后是 `~/.config/wick/skills`、`~/.agents/skills` 和 `~/.claude/skills`。同名时项目里的技能优先。

模型只看到名称和描述，需要时用 `skill` 工具加载技能正文，旁边的文件按需读取。`/skills` 列出找到的技能，`/名称 文本` 手动启动一个技能。

## 开发

```sh
cargo xtask hooks    # 一次即可：提交前格式化和检查，推送前完整检查
cargo xtask check    # 与 CI 相同
```

代码和提交规范见 [AGENTS.md](AGENTS.md)。

## 许可证

[Apache-2.0](LICENSE)。分发 wick 或其代码时，请保留含作者姓名的 [NOTICE](NOTICE)，并注明你的改动。
