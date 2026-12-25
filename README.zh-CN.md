<p align="center">
  <img src="docs/assets/wick.svg" width="112" alt="wick 吉祥物：绿色嫩芽上的像素烛火">
</p>

<h1 align="center">wick</h1>

<p align="center">终端里的轻量编程智能体。一个约 3 MB 的文件，支持任何模型，包括本地模型。</p>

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

- 只有模型读过的文件才会被修改。读过之后文件又变了的话，只要要替换的文本在文件里恰好出现一次，编辑照样生效。
- 要替换的文本匹配到两处时，拒绝这次编辑。
- 要替换的文本和文件只差在缩进（制表符或空格）、引号和破折号的写法，或是从 `read` 复制来的行号时，编辑照样生效，新文本按文件的缩进写入。找不到要替换的文本时，回复里给出最相近的几行和行号。
- 写入或编辑 JavaScript、TypeScript 文件后，检查每个相对导入指向的文件是否存在；不存在时，回复会给出实际的文件和应写的路径，如 `src/config.ts is '../config' from here`。
- 编辑检查本身的配置（`eslint.config.*`、`tsconfig*.json`、`vitest.config.*` 等）后，告诉模型放宽检查只会掩盖问题，应当修改代码。
- 编辑要替换的旧文本占了一个十行以上文件的大部分时，提示模型下次直接整文件写入，不必再发送旧文本。
- 原子写入，保留换行符、BOM、权限和符号链接。
- 不读取 `.env`、`*.pem`、`*.key`。像密钥的字符串不会写入会话日志。

每条规则在 [crates/tools](crates/tools/src) 里都有测试。

系统提示词写明项目文件夹、其顶层的文件和文件夹（最多约占上下文窗口的 1%，其余只给数量）、`bash` 所用的 shell、日期和 git 状态，让模型不用在项目里四处搜索就能找到任务提到的文件。本地服务器上的模型拿不到 `agent` 和 `browser` 工具：小模型很少用好它们，却要在每次请求里读它们的说明。`[tools] small = false` 恢复这两个工具，`small = true` 则对任何模型都去掉。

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
wick "为什么 api 测试失败？"                    # 以这条提示开始的对话
wick -p "tests/api 里的测试失败了，找出原因并修复"
wick -m ollama/qwen3-coder -p "…"
wick login openrouter                         # 保存密钥；也可以用 OPENROUTER_API_KEY
wick -m openrouter/qwen/qwen3-coder -p "…"
wick --json -p "…"                            # 以 JSON 输出回答、token、费用和会话路径
```

不加 `-m` 时，wick 依次使用 `~/.config/wick/config.toml` 里的 `model`、上次用 `/model` 选的模型、第一个找到的本地服务。都没有时，wick 照样打开，并给出一个列表：OpenRouter、OpenAI、Gemini、DeepSeek、Groq、其他 OpenAI 兼容服务，或“我来启动本地服务”，选它后 wick 会等服务响应。选云服务商时，输入框隐藏输入的密钥，像 `wick login` 一样保存，然后打开 `/model`。

从桌面应用、launchd 或 cron 启动、`PATH` 里只有系统目录时，wick 每天向登录 shell 询问一次 `PATH`，并交给它启动的命令、钩子和 MCP 服务器，这样 Homebrew 和 nvm 安装的工具都能找到。

在对话中输入 `/` 会弹出全部命令和技能，边输入边筛选，`/stl` 也能找到 `/statusline`。Tab 补全，Enter 执行，输错时会提示最接近的命令。常用的几个：

| 命令 | 作用 |
|---|---|
| `/model [TEXT]` | 打开所有可用服务的对话模型列表，显示上下文大小以及哪个本地模型已加载；输入文字可筛选，↑ ↓ 加 Enter 切换。`/model qwen` 只匹配一个时直接切换 |
| `/resume` | 从同样的列表中选择以前的对话；输入的文字会搜索所有提问，Ctrl+X 删除选中的对话 |
| `/clear`、`/new` | 开始新对话；`/clear` 还会清空屏幕并重新显示启动画面 |
| `/fork [NAME]` | 在这个对话的副本中继续；原对话仍在 `/resume` 中 |
| `/effort low\|medium\|high` | 推理模型思考的力度 |
| `/plan` 或 Shift+Tab | 只做计划、不改文件；计划给出后可选：在 auto-edit 下执行、每次修改前询问地执行，或继续计划。Ctrl+G 先在 `$EDITOR` 里修改计划 |
| `/mode [ask\|auto-edit\|plan\|yolo]` | 显示当前模式，或切换到另一个；Shift+Tab 依次切换，只有底栏变化 |
| `/rewind`、空输入时 Esc Esc | 列出之前的提问，附带时间和改动的文件数；选中一条，再选择回退代码、对话或两者。提问会回到输入框；在它上面输入 `/` 会换成命令，所以 `/redo` 照样能用 |
| `/permissions [rm N]` | 显示模式和所有规则及其来源；`rm N` 撤销一条授权 |
| `/undo [N]` | 撤销最近 N 轮：消息和文件改动，并把提问放回输入框；不带数字时打开 `/rewind` |
| `/redo` | 恢复上一次 `/undo` 撤销的内容，前提是之后对话和文件都没有变化；直接在放回的提问上输入即可 |
| `/compact` | 折叠较早的轮次；接近上下文上限时 wick 会自动做 |
| `/status` | 模型、服务商和主机、已用上下文、费用、缓存、沙箱和 MCP 服务器 |
| `/context` | 上下文窗口的占用条和各部分：系统提示词、每个规则文件、技能列表、工具说明、MCP 工具说明、消息、工具输出、剩余空间。按字符数 / 4 估算，标 `~`。MCP 工具或工具输出占到四分之一以上时，会多一行建议 |
| `/usage`、`/cost`、`/stats` | token、缓存、费用、轮数、分钟数，以及本次对话改动的行数；然后按模型和类别（主对话、子代理、workflow、`/btw`、媒体）列出费用，再从花费账本给出今天、最近 7 天和 30 天的合计。还有模型请求次数、平均提示大小和缓存比例，用来解释费用：每一步都会重新发送整个上下文。没有价格的回复单独计数；本地模型在 `[prices]` 没给价格时显示 `local · free` |
| `/jobs`（`/bashes`、`/tasks`、`/ps`） | 模型用 `run_in_background` 留在后台、或等待时间到后转入后台的命令列表：命令、状态、运行时长、最后一行。Enter 打印最后 40 行，`x` 再按 `y` 停止。有命令在跑时，底栏显示 `jobs 2` |
| `/mcp [NAME]` | MCP 服务器的状态和工具数；`/mcp NAME` 列出它的工具，`/mcp restart NAME` 重启它 |
| `/memory [N]` | 提示词里的规则文件（含引入的文件）及其 token 数；`/memory N` 在 `$EDITOR` 中打开并重新读取规则 |
| `/login [PROVIDER]`、`/logout` | 和首次启动相同的服务商列表：保存密钥后打开 `/model`。`/logout` 删除已保存的密钥 |
| `/init` | 模型研究项目并写出 `AGENTS.md`，已有的则更新它 |
| `/diff [N]` | 本次对话对文件做的改动，来自 `/undo` 快照；还没有改动时显示 `git diff`。内容长时分页显示 |
| `/review [BRANCH]` | 模型审查未提交的改动，或当前分支相对 BRANCH 的改动，不做任何修改 |
| `/open [文件\|URL]` | 列出最后一条回答中的文件和地址，回车打开所选项。回答里的路径也是链接：macOS 上 Cmd+点击，其他系统 Ctrl+点击 |
| `/copy` | 复制最后一条回答；SSH 下通过终端（OSC 52） |
| `/export [FILE]` | 把对话保存为 Markdown，默认是项目里的 `wick-ID.md` |
| `/rename NAME` | 给对话命名；`/resume` 和 `wick -r` 会显示这个名字 |
| `/statusline [项目]` | 不带参数时显示底栏设置；`/statusline ` 加空格打开底栏项目列表：模型、上下文、上一次请求的提示大小（默认不显示，总数见 `/usage`）、缓存、费用、今日费用、时间、模式、分支、目录。按 Enter 显示或隐藏一项，并保存到 `[statusline] items` |
| `/statusline [内容\|命令\|claude\|off]` | 自定义底栏，一到四行：描述想显示什么，模型会写好脚本，或直接给命令；`claude` 沿用 Claude Code 的状态栏，它收到同样的 JSON，无需修改 |
| `/remote` | 用 Telegram 操作这个会话 |
| `/config` | 不带参数时显示设置：主题、通知、启动时的模式和 effort、何时释放上下文、底栏项目。`/config ` 加空格以列表打开；按 Enter 换到下一个值并写入你的配置，注释保持不变 |
| `/theme [NAME]` | `dark`、`light`、`ansi`（终端自己的 16 色）、`dark-colorblind`、`light-colorblind`（diff 用蓝色和橙色），或 `auto`，按 `COLORFGBG` 选择 |
| `/security-review [BRANCH]` | 和 `/review` 一样只读，但只找安全漏洞；工作区干净时与远端默认分支比较 |
| `/pr-comments [PR]` | 用 `gh` 取当前分支 pull request 的评审意见，随你的下一条消息交给模型 |
| `/workflows [NAME [TEXT]]` | 列出工作流并运行选中的一个，每一步作为子代理运行，见[工作流](#工作流) |
| `/btw QUESTION` | 旁问：模型根据当前对话回答，答案以灰色显示，不进入历史 |
| `/add-dir [PATH]` | 本次会话中让模型读写另一个文件夹，沙箱内也可写 |
| `/output-style [STYLE]` | 回答风格 `default`、`concise`、`explanatory` 或 `learning`，选择会保存 |
| `/vim` | 输入框里的 vim 按键：Esc 进入 normal，`hjkl w b e 0 $ x dd dw cw i a A I o` |
| `/terminal-setup [TERMINAL]` | 让 Shift+Enter 换行：为 VS Code、Cursor 和 Alacritty 写入按键绑定，为 iTerm2、WezTerm 和 Terminal.app 打印步骤 |
| `/agents`, `/hooks` | 模型能启动的子代理和找到的代理文件；正在运行的钩子及其来源 |
| `/doctor` | 检查配置、密钥、模型服务器、沙箱、终端、git 和版本 |
| `/release-notes`, `/upgrade [run]` | 这个版本的更新说明；如何更新，`run` 直接更新 |
| `/feedback [TEXT]` 或 `/bug` | 打开一个预填版本和系统信息的 GitHub issue，从不包含对话 |
| `/privacy` | wick 把什么发到哪里，什么留在本机 |
| `/help`（`/?`） | 按键和所有命令 |
| `/quit`（`/exit`、`/q`） | 退出；连按两次 Ctrl+D 也一样 |

命令按输入的样子留在对话里，名称为绿色，输出显示在 `⎿` 下面。会打开列表的命令（如 `/model`）在选中一项后才显示；Esc 关闭列表并把命令从输入框清掉。

## 按键

| 按键 | 作用 |
|---|---|
| Enter / Shift+Enter、Alt+Enter、Ctrl+J、`\` Enter | 发送 / 换行 |
| Esc | 停止当前一轮 |
| 输入框为空时按 `?` | 显示按键 |
| Shift+Tab | ask → auto-edit → plan → yolo（不再询问，也不用沙箱）；输入提示符和底栏里的模式会变色，对话里不写任何内容 |
| `/` 和 `@` | 命令列表和项目文件，边输入边筛选 |
| `!命令` | 在 shell 中运行；输出立即显示，并随下一条消息交给模型 |
| 上 / 下、Ctrl+P / Ctrl+N、Ctrl+R | 本项目以前的输入，跨会话保存 |
| 有排队消息时按上 | 把最后一条排队消息取回输入框修改；Enter 重新排队 |
| Ctrl+C、Esc Esc | 清空输入框；按上可找回 |
| Ctrl+_、Alt+Z | 撤销输入框里最后一个词或一次剪切 |
| Ctrl+V，或粘贴、拖入图片路径 | 附加图片；在 `@` 列表里选中图片也一样 |
| Ctrl+G、Ctrl+X Ctrl+E | 在 `$EDITOR` 中编写输入 |
| 输入为空时按 Down | 进入代理面板，见下文 |
| Ctrl+X Ctrl+K | 停止所有子代理和 workflow 步骤；后台命令继续运行 |
| 命令运行时按 Ctrl+B | 命令转为 `/jobs` 里的一项继续运行，模型收到 `moved to background as job1`。运行两秒后会出现提示 |
| Ctrl+T | 在输入框上方显示或隐藏模型维护的待办列表（`plan` 工具）：`☒` 完成、`◼` 进行中、`☐` 未做。一轮进行时，输入框上方一行显示当前步骤。`[tools] plan = false` 为最小的模型去掉这个工具 |
| 单独一行 `# 文字` | 按 `y` 后把 `- 文字` 追加到最近的 `AGENTS.md`（或 `CLAUDE.md`） |
| Ctrl+O | 在 `$PAGER`（默认 `less`）中查看整个对话，一轮进行中也可以：完整的工具输出和思考过程。打开时定位到最后一个被截成 `… +N lines · ctrl+o` 的输出；`less` 最后一行写着 `q back to wick` |
| Alt+T | 本次会话中思考过程完整显示或只显示一行；`[interface] thinking = "full"` 默认完整显示 |
| Ctrl+A/E/K/U/W/Y、Alt+B/F/D | readline 式编辑 |
| Ctrl+Z | 挂起；`fg` 恢复 |
| 按两次 Ctrl+C 或 Ctrl+D | 退出；wick 会打印 `wick -r ID` 以便继续 |

会话中只要运行过子代理、workflow 步骤或后台命令，底栏下方就会出现一个面板：第一行是 `◼ main`，下面是其余各项。每行有状态标记（运行中转圈，`✓` 完成，`✗` 失败，`◼` 已停止，`!` 等待批准）、名称、当前在做什么（`Running cargo test`）、耗时、token 和费用。子代理的名称取自模型传给 `agent` 工具的 `name`，没有时取任务的前几个词；workflow 步骤用它的 `##` 标题。输入为空时按 Down 选中一行，Up 和 Down 移动，Enter 在输入框上方显示该代理自己的记录（`viewing explore · esc back to main`），`x` 只停止这一个，连同它正在运行的命令，Esc 返回。子代理结束时，主记录里会多一行，例如 `✓ explore finished · 1m 12s · 57.1k tokens`。已结束的行在 15 分钟后、下一轮开始时移除。在槽位数量有限的本地服务器上（或设置了 `[limits] parallel_requests` 时），你正在对话的主会话请求优先于正在等待的子代理和 workflow 步骤请求，回复不会排在助手后面。

长段粘贴显示为 `[Pasted 43 lines]`，模型会收到完整内容。`cat log | wick -p "解释"` 会把管道里的文本附加到输入中；已给出提问时，wick 最多等两秒让管道开始输出，没有就继续，所以打开却没有数据的 stdin 不会卡住它。`wick -p -` 从 stdin 读取提问本身。输出接到 `head` 这类程序、读取方提前关闭时，wick 安静退出。

## 屏幕上显示什么

- 只查看不修改的调用（`read`、`grep`、`glob`，以及 `ls`、`cat`、`rg`、`git status` 这类命令）合并成一个块：`explored 7 calls · ctrl+o`，下面每类动作一行，如 `List ~/Downloads, /Applications`、`Read src/main.rs`、`Load skill my-text`。`echo`、`2>/dev/null` 这类重定向和管道末尾的 `head` 不单独占一行。其他命令显示输出的前两行；失败的命令显示第一行像错误的输出及其下一行，或最后两行。Ctrl+O 查看全部输出。
- 一轮运行时，状态行每秒更新：时间、已生成的输出 token（`↓` 在各处都表示输出）和每秒 token 数，`Rooting… (1m 08s · ↓ 7.7k tokens · 41 tok/s · esc to stop)`。只有回复以许多小块流式到达时才显示速度；成批发送的代理没有速度。下面一行是正在运行的调用及其时间和输出行数，`bash  cargo test (12s · 340 lines)`，没有调用时显示提示。一轮结束的汇总行也带上速度。
- 运行中输入的消息排在状态行下面，底色和提示相同，标注 `Queued · ↑ edits`。
- 回答中的标题、粗体、斜体、删除线、引用、任务列表、分隔线和表格都会渲染。代码块和 diff 由内置的小型高亮器着色，支持 Rust、Python、JS/TS、Go、类 C 语言、shell、Ruby、Lua、SQL、JSON、TOML 和 YAML；原地修改的行里，改动的词用更亮的背景标出。链接、裸地址和存在的路径都可以点击。
- 输入时，已知的 `/命令`、`@路径` 提及和 `[Image #1]` 占位符会着色。
- 只有当超过 4k token 的提示有一半以上被重新读取时，缓存未命中才显示一行暗色提示；所有未命中都在 `/status` 里。
- 其他工具的命令名也能用：`/models`、`/sessions`、`/continue`、`/branch`、`/checkpoint`、`/compress`、`/settings`、`/themes`、`/share`（导出 Markdown）、`/rc`、`/about`、`/?` 等。输入 `/cd`、`/todos` 等时，wick 会说明用什么代替。`/editor` 在 `$EDITOR` 中编写消息。

## 模型

| 位置 | 方式 |
|---|---|
| LM Studio、Ollama、llama-server、vLLM | 默认端口自动发现，无需密钥 |
| OpenRouter、OpenAI、Groq、DeepSeek、Gemini | `wick login provider` 或对应的 `*_API_KEY`，然后 `-m provider/model` |
| 任何兼容 OpenAI 的服务或代理 | 在配置中添加 `[providers.名称]` 和 `base_url`，然后 `wick login 名称` |

`wick login` 保存的密钥在 `~/.config/wick/auth.json`，只有你能读。模型读不到这个文件，wick 的密钥也不会传给 shell 命令和 MCP 服务器。

服务商返回费用或价格已知时，底栏会显示本次会话的花费；可以在 `[prices."provider/model"]` 里自己设置价格。一轮超过 30 次请求或 $0.10 时，wick 每次会话用一行暗色文字说明一次原因：每一步都会重新发送整个上下文。`[limits] turn_requests = 40` 或 `turn_dollars = 0.5` 会在达到时停止这一轮，并说明触发了哪个限制。原地打转的一轮也会被发现：同一个调用以相同参数、相同结果出现三次（重复之前的写入也算），连续 15 步没有改动文件、也没有新的输出，或回复中同一行出现十次（回复在此截断）。wick 会告诉模型什么在重复，并要求换个做法；如果它继续，这一轮结束并说明原因。`[limits] loop_repeated_calls`、`loop_idle_steps` 和 `loop_repeated_lines` 可修改次数，设为 0 关闭该检查。改动了八个文件却没有 `plan` 的一轮，会被要求做一次计划。每次回复还会在 wick 状态目录的 `spend.jsonl` 里记一行（时间、会话、模型、类别、token、美元或 null），启动时删除 90 天前的记录。底栏项 `today` 和状态栏 JSON 里的 `cost.today_usd` 从这里读取今天的合计，按本地时间零点计日（Windows 上按 UTC）。通过代理或 OpenRouter 使用的 Claude 模型会带上提示缓存标记。上下文大小由 wick 向服务器查询；不准确时可设置 `[models."provider/model"] context = 32768`。知道大小后，底栏显示剩余量 `ctx 34% left`，用量超过 80% 变黄，超过 90% 变红；到 80% 时 wick 会提示一次何时折叠旧的轮次。接近上限时，它先清掉旧的工具输出和旧调用的长参数（如交给 `write` 的整个文件），让单个很长的一轮也放得下，然后才折叠旧的轮次。服务器不返回用量时，wick 按文本估算，并标上 `~`。

窗口标题为 `wick · 项目 · working`，等待回答问题时为 `! wick · 项目 · approval`。一轮超过 30 秒结束或出现问题时，如果窗口不在焦点上，wick 会发出带回答开头的桌面通知。方式由 `[interface] notify` 决定：`auto`（iTerm2、Ghostty、WezTerm、kitty 和 Windows Terminal 用 OSC 9，其他终端响铃）、`osc9`、`osc777`、`bel` 或 `off`。

## 规则

wick 读取从仓库根目录到当前目录每一层的 `AGENTS.md`（或 `CLAUDE.md`），离得最近的说了算。在它们之前是你自己的规则：`~/.config/wick/AGENTS.md`、`~/.codex/AGENTS.md` 和 `~/.claude/CLAUDE.md`，存在哪个读哪个。`[rules] home = false` 关掉它们。`/memory` 列出 wick 读到的文件。规则文件可以用 `@docs/style.md` 或 `@~/notes.md` 引入其他文件，和 Claude Code 一样：路径相对于该文件，最多三层，只限项目或主目录里的文件。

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

## 网页

`web_fetch` 读取网页并在 wick 内部转成 markdown，不需要浏览器。给出问题时，只返回回答它的段落，小模型的上下文不会被撑满。私有地址会被拒绝，每个域名 wick 只问一次。

配置了搜索 API 后才会出现 `web_search`：Brave、Tavily、Exa、Parallel、Jina 或自建的 SearXNG。一次调用就能搜索并并行读取前几个页面。

```toml
[web]
search = "brave"    # 密钥：wick login brave 或 BRAVE_API_KEY
```

## 浏览器

页面需要点击、登录或填写表单时，模型会操作真实的浏览器：你已安装的 Chrome、Chromium、Edge 或 Brave，通过 DevTools 协议，不需要 Node 或 Playwright。wick 用自己状态目录里的独立配置文件启动它，不碰你的配置文件，默认带窗口，你可以旁观并随时接手。

模型看到的页面是带引用的短行，并按引用操作：

```
page: Sign in — https://example.com/login
# Sign in
[e3] textbox "Email" type=email value="" required
[e4] textbox "Password" type=password value="" required
[e6] button "Sign in"
```

一个页面占 50 到 1500 个 token；长页面只保留当前屏幕和下方内容，并提示滚动。点击或输入之后，回复里只有变化的行。下面附上 `console warn: …` 行：页面自上次回复以来写到控制台的日志、错误和警告，以及未捕获的异常。这样即使是不显示文字的 canvas 游戏，也能告诉模型哪里出了问题。新标签页、对话框、下载和文件选择都会告诉模型，模态对话框会遮住后面的页面。像 qwen3.5-9b 这样的小型本地模型也能完成登录、多步表单、搜索、表格、翻页和新标签页。

在 `ask` 模式下，访问还没去过的网站和提交表单会先询问；问题里显示网站和已填写的字段，密码隐藏。“总是允许”覆盖整个网站：`browser(domain:example.com)`。plan 模式下浏览器只能打开和阅读页面。遇到 CAPTCHA 或机器人检测时，模型会停下来请你在窗口里完成。下载的文件放在项目目录。

`/browser` 显示当前页面，`/browser show` 打开窗口，`/browser headless` 隐藏窗口，`/browser close` 关闭浏览器。浏览器运行时会出现在后台任务列表里，按 `x` 关闭。没有 Chromium 系浏览器时不提供这个工具，`/doctor` 会说明该装什么。

```toml
[browser]
headless = false        # true：无窗口；/browser show 打开窗口
snapshot_tokens = 1500  # 一次回复大约能放多少页面内容
path = "/usr/bin/chromium"  # 找到的不是你想要的浏览器时
```

## 图片和视频

如果模型能看图，可以用 Ctrl+V 粘贴截图；不能时 wick 会告诉你。

只有当某个后端能生成对应内容时，模型才会拿到 `image_generate` 和 `video_generate`。图片来自 OpenAI（`gpt-image-*`）、Gemini、OpenRouter，或你 Mac 上的 Draw Things（打开其 API 服务后 wick 会自动发现）。视频来自 OpenRouter 或 Gemini Omni，并且只用你明确指定的模型，因为每段视频都要花几美元。生成视频前，确认提示里会显示模型和价格。缺少密钥或检查失败只会在 `/status` 里显示一行，不会在启动时报错。

```toml
[media]
image = "openai/gpt-image-2"          # 或 "drawthings"、"gemini"、"off"
video = "openrouter/google/veo-3.1"   # 不设置则不生成视频
```

旧的 `[images]` 配置仍然有效。

## 用手机操作

`/remote` 把会话连到你自己的 Telegram 机器人。先在 @BotFather 创建机器人，用它的 token 运行 `wick login telegram`，输入 `/remote`，再给机器人发送 `/pair 验证码`。只监听这一个聊天。配对会保存：之后在这台电脑上任何项目里输入 `/remote`，都会直接连到同一个聊天，不需要验证码。同一时间只有一个 wick 监听，最新的 `/remote` 会接管机器人。`/remote off` 停止监听但保留配对；`/remote unpair` 或在聊天里发 `/unpair` 会忘掉它。

每一轮在聊天里是三样东西：你的消息、一条状态消息和回答。轮次开始时机器人在你的消息上加 👀，结束时加 👍，失败或被停止时加 👎。状态消息原地编辑，每秒最多一次：正在做什么、用时、token、上下文占用和最近五步。结束时它收成一行，例如 `✓ 6 steps · 1m 12s · $0.03`。回答先以草稿流式显示，最后作为一条带代码块和格式的消息发出，超过 Telegram 的 4096 字符才拆分；特别长的回答还会附上文件。

权限询问会带上命令或 diff，以及 Yes、Always、No 按钮。选择后按钮消失，消息里写明是谁回答的；终端照常可用，先到的回答生效。长 diff 在消息里截断，完整内容作为文件附上。聊天菜单里有 `/status`、`/stop`、`/mode`、`/model`、`/new`、`/undo`、`/unpair` 和 `/help`；`/mode`、`/model` 和 `/undo` 用按钮回答。工具输出默认只留在终端，设置 `[remote] full_output = true` 后，短输出作为消息发送，长输出作为文件发送。Telegram 的服务器能看到这些消息。

## 在 hc 下运行

[herdr-core](https://github.com/herdrdev/herdr-core)（`hc`）把程序和代理放在终端里运行，你离开后它们照样活着。在 hc 终端里，wick 通过 OSC 7501 报告状态：准备好时是 `idle`，一轮进行中是 `working`，等待批准时是 `blocked`，一轮结束是 `done`。这样 `hc wait` 知道 wick 何时完成，启动 wick 的代理也能得知它已完成或在等你。

在 `~/.config/herdr-core/templates/wick.md` 放一个模板，任何代理都能给 wick 派任务：

```markdown
---
description: wick, a light coding agent. Give it one task and the files.
command: wick
---
Work only on the task below. When you are done, say what you changed.
```

```sh
hc run --bg --name fix --cwd ~/app wick "tests in tests/api fail, find out why"
hc wait fix
hc read fix --lines 60
hc exec --cwd ~/app wick -p "summarize the last commit"    # 一个回答，退出码照常
```

`hc kill` 会给 wick 发 hangup 信号，wick 退出前会停止它启动的命令。想让开发服务器在 wick 退出后继续运行，就让模型通过 hc 启动它（`hc run --bg --name web npm run dev`），而不是用 `run_in_background`。

## 工作流

工作流用一个 Markdown 文件运行多个子代理。把 `NAME.md` 放进项目的 `.wick/workflows` 或 `.claude/workflows`（项目需受信任，和技能一样），或放进 `~/.config/wick/workflows`，然后运行 `/workflows NAME 文本`：

```markdown
---
description: Review the change from two sides
---

# Review
Read `git diff HEAD` first.

## Security
Look for injection in $ARGUMENTS.

## Tests
Check that the tests cover $ARGUMENTS.

# Report
Merge the findings above into one list, most important first.
```

`#` 阶段依次运行，同一阶段内的 `##` 步骤同时运行。没有步骤的阶段本身就是一个步骤。阶段中第一个步骤之前的文字会给到该阶段的每个步骤，`$ARGUMENTS` 是名字后面的文本，每个步骤都能看到之前阶段的回答。步骤使用会话的模型、工具、权限和钩子，确认问题逐个出现。运行时，对话下方列出每个步骤及其正在做的事，Esc 停止全部步骤。结束后显示最后一个阶段的回答，所有回答都进入对话，可以继续追问。`/undo` 可以撤销工作流改动的文件。

Claude Code 的工作流（`.claude/workflows` 和 `~/.claude/workflows` 中的 `.js`）也会列出。wick 不能直接运行脚本，由模型用 `agent` 工具执行。

## 钩子

wick 运行 Claude Code 格式的钩子，现有脚本无需修改：`SessionStart`、`UserPromptSubmit`、`PreToolUse`、`PostToolUse`、`PostToolUseFailure`、`Stop`。可以写在配置的 `[hooks]` 里，或引用已有文件：`hook_files = ["~/.claude/settings.json"]`。项目自身文件里的钩子永远不会运行。卡住的钩子可以用 Esc 停止。钩子看不到模型密钥：wick 会从它们的环境中去掉以 `_API_KEY`、`_TOKEN`、`_SECRET` 结尾的变量以及各提供商的 `api_key_env`。如果钩子需要密钥，在 `[hooks]` 下设置 `pass_keys = true`。

## 权限

任何可能改动项目的操作，wick 都会先询问，并在提问中显示 diff、新文件内容或完整命令。读取文件以及 `ls`、`git status`、`rg` 这类命令不需要确认。命令在操作系统沙箱中运行，只能写项目内的文件和已知的工具缓存，除 localhost 外无网络：macOS 用 Seatbelt，Linux 用 bubblewrap，Windows 暂无。沙箱中的命令只能停止它自己启动的程序，所以 `pkill node` 不会关掉你其他项目的服务器。提问会以边框对话框取代输入框，显示命令或 diff，以及一个列表：是；是，并在本次会话中不再询问（命令按 `npm run *`，修改按文件，抓取按域名）；同样的规则永久保存到本项目；切换到 auto-edit；否并说明原因。用方向键、数字或 `y a p n` 选择。项目授权写进你自己的配置，而不是仓库。长命令运行时会显示最后几行输出。wick 不会因为运行时间长而杀掉命令：`bash` 调用等待 120 秒（`[tools] bash_yield_secs`，或模型自己的 `wait`），然后返回目前的输出，命令作为 `/jobs` 条目继续运行，模型用 `bash_output` 读取；只有模型设置的 `timeout` 才会杀掉它。对 `~` 或 `/` 递归运行的 `grep`、`rg`、`find` 或 `du` 会收到提示，让模型换个更小的目录。带网址的 `open` 或 `xdg-open` 会收到提示，指向浏览器工具，因为模型看不到用户的浏览器。在 macOS 上，不带空后缀 `''` 的 `sed -i` 会收到提示：BSD sed 把下一个词当成了备份后缀。shell 找不到命令时，wick 会列出 PATH 里名字相近的命令，例如对 `python` 给出 `python3` 和 `python3.13`。`run_in_background` 可让开发服务器在后台运行；wick 退出、收到 SIGTERM 或失去终端时，会停止它以及它留下的进程。命令先收到 SIGTERM，有一秒清理时间，然后是 SIGKILL。`bash_output` 可以等待 `ready` 这样的行，不必轮询；不带 id 时读取唯一的那个任务。模式、规则、沙箱和 `--no-ask` 见 [docs/permissions.md](docs/permissions.md)（英文）。

这些判断所依据的列表（只读命令、在沙箱内可联网的命令、需要在沙箱外运行的程序）放在同一个数据文件 [`defaults.toml`](crates/agent/src/permissions/defaults.toml) 中。配置可以追加条目，`/permissions` 会列出每一项及其来源：

```toml
[permissions]
read_only = ["mytool status"]        # 无需确认；read_only_replace = true 会去掉内置列表

[sandbox]
network_commands = ["deploy pull"]   # 在沙箱内获得网络
outside_sandbox = ["electron"]       # 第一次调用就请求在沙箱外运行
```

程序在沙箱中崩溃（SIGABRT、SIGSEGV 等）时，模型会收到提示，用 `"unsandboxed": true` 重试；本次会话中该程序之后的调用会直接请求在沙箱外运行。

## 技能

wick 读取 [Agent Skills](https://agentskills.io/specification)：带 `SKILL.md` 的文件夹，与 Codex、Claude Code 等代理通用。查找顺序：项目里的 `.agents/skills`、`.wick/skills` 和 `.claude/skills`（从当前文件夹一直到仓库根目录），然后是 `~/.config/wick/skills`、`~/.agents/skills` 和 `~/.claude/skills`。同名时项目里的技能优先。

模型只看到名称和描述，需要时用 `skill` 工具加载技能正文，旁边的文件按需读取。`/skills` 列出找到的技能，`/名称 文本` 手动启动一个技能。

自定义斜杠命令就是你自己启动的技能：项目的 `.claude/commands`、`~/.config/wick/commands`、`~/.claude/commands` 和 `~/.codex/prompts` 里的 Markdown 文件。`frontend/test.md` 变成 `/frontend:test`。正文里 `$ARGUMENTS` 是名字后的全部内容，`$1` 到 `$9` 是单个词。头部可选，支持 `description`、`argument-hint` 和 `allowed-tools`；带 `description` 的命令模型也能看到。同名时技能优先。技能生效期间，其 `allowed-tools` 无需确认，但禁止规则和 plan 模式优先。

## 开发

```sh
cargo xtask hooks    # 一次即可：提交前格式化和检查，推送前完整检查
cargo xtask check    # 与 CI 相同
```

代码和提交规范见 [AGENTS.md](AGENTS.md)。

## 许可证

[Apache-2.0](LICENSE)。分发 wick 或其代码时，请保留含作者姓名的 [NOTICE](NOTICE)，并注明你的改动。
