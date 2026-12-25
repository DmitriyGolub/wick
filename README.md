<p align="center">
  <img src="docs/assets/wick.svg" width="112" alt="wick mascot: a pixel candle flame on a green sprout">
</p>

<h1 align="center">wick</h1>

<p align="center">A lightweight coding agent for the terminal. One file of about 3 MB, any model, local ones included.</p>

<p align="center"><b>English</b> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a></p>

> 0.0.1-a has only `wick -p`. The conversation in the terminal is in main and goes into the next release.

<p align="center">
  <img src="docs/assets/wick-run.svg" width="820" alt="wick -p with a local model in LM Studio: reads test_calc.py and calc.py, a test run fails, wick removes an extra + 1 on line 2, the test passes">
</p>

## Why

A local model and the agent share the same memory: whatever the agent takes, the model and its context don't get. Every token the agent sends costs money in the cloud and prefill time on a local model.

Same task, same model (DeepSeek V4 Flash), clean configs, 3 runs each, median:

| | Size | Memory peak | Input tokens | Time |
|---|---:|---:|---:|---:|
| **wick** 0.0.1-a | **2.8 MB** | **10 MB** | **6.6k** | **18 s** |
| Claude Code | 322 MB | 152 MB | 57k | 24 s |
| Codex CLI | 274 MB | 151 MB | 26k | 39 s |
| opencode | 100 MB | 867 MB | 104k | 29 s |

All four fixed the test in all runs. The task is small, so treat time as noisy. How it was measured, ranges and limits: [bench/](bench/README.md).

One file with no Node or Python installs by copying: to a server, a container, a CI runner.

## What it does with your files

- Changes a file only after the model has read it. If the file changed since, an edit still goes in when its old text is there exactly once.
- Refuses an edit whose text matches in two places.
- Lets an edit through when the old text differs from the file only in indentation (tabs or spaces), quote and dash styles, or line numbers copied from `read`, and indents the new text like the file. When the old text is not there, the answer shows the closest lines with their numbers.
- After a write or edit of a JavaScript or TypeScript file, checks that each relative import names a file that exists; when one does not, the answer names the file that does and the path to write, such as `src/config.ts is '../config' from here`.
- After a write or edit of a check's own config (`eslint.config.*`, `tsconfig*.json`, `vitest.config.*` and the like), tells the model that loosening a check hides what it reports and to fix the code instead.
- When an edit's old text is most of a file of ten lines or more, tells the model to write the file whole next time, so it does not send the old text again.
- Writes atomically and keeps line endings, BOM, permissions and symlinks.
- Doesn't read `.env`, `*.pem`, `*.key`. Key-like strings never reach the session log.

Every rule has a test in [crates/tools](crates/tools/src).

The system prompt names the project folder, the files and folders at its top (up to about 1% of the context window, the rest counted), the shell `bash` runs in, the date and the git state, so the model finds the files the task names without searching around the project. A model on a local server gets no `agent` and `browser` tools, which a small model rarely uses well and whose descriptions it would read with every request; `[tools] small = false` brings them back, `small = true` leaves them out for any model.

## Not proven yet

The main goal: a local model answers as fast on turn 20 as on turn 1. For that, wick never changes the start of the prompt between turns, so the server takes it from cache. Long sessions and cache hits haven't been compared with other agents yet.

## Install

macOS and Linux:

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

From source, needs Rust:

```sh
cargo install --git https://github.com/DmitriyGolub/wick wick-cli
```

Archives for macOS, Linux (x86_64, arm64) and Windows are on the [releases page](https://github.com/DmitriyGolub/wick/releases).

## Start

```sh
cd your-project
wick
```

<p align="center">
  <img src="docs/assets/wick-start.svg" width="720" alt="wick start screen: the mascot, the version, the project folder and branch, and the local model it found">
</p>

```sh
wick                                          # a conversation in the terminal
wick -c                                       # continue the last one in this folder
wick "why do the api tests fail?"             # a conversation that starts with this prompt
wick -p "tests in tests/api fail, find out why and fix"
wick -m ollama/qwen3-coder -p "…"
wick login openrouter                         # saves the key; OPENROUTER_API_KEY works too
wick -m openrouter/qwen/qwen3-coder -p "…"
wick --json -p "…"                            # answer, tokens, cost and session path as JSON
```

Without `-m`, wick takes `model` from `~/.config/wick/config.toml`, then the model you last picked with `/model`, then the first local server it finds. With none of them, wick opens anyway with a list: OpenRouter, OpenAI, Gemini, DeepSeek, Groq, another OpenAI-compatible server, or "I'll start a local server", which waits for one to answer. A cloud provider asks for its key with the input masked, saves it as `wick login` does and opens `/model`.

Started from a desktop app, launchd or cron with only the system folders on `PATH`, wick asks your login shell for its `PATH` once a day and gives it to the commands, hooks and MCP servers it starts, so tools from Homebrew or nvm are found.

In the conversation, type `/` for the list of every command and skill; it narrows as you type, and `/stl` finds `/statusline` too. Tab completes, Enter runs, a typo gets "did you mean". The ones you'll use most:

| Command | What it does |
|---|---|
| `/model [TEXT]` | opens a list of the chat models of every provider you can reach, with context size and which local one is loaded; type to narrow it, ↑ ↓ and Enter to switch. `/model qwen` switches at once when one name matches |
| `/resume` | pick an earlier conversation from the same kind of list; typing searches every prompt, Ctrl+X deletes the picked one |
| `/clear`, `/new` | start a new conversation; `/clear` also empties the screen and shows the start screen again |
| `/fork [NAME]` | continue in a copy of this conversation; the original stays in `/resume` |
| `/effort low\|medium\|high` | how hard a reasoning model thinks |
| `/plan` or Shift+Tab | plan without changing files; after the plan, pick: carry it out in auto-edit, carry it out asking before each edit, or keep planning. Ctrl+G opens the plan in `$EDITOR` first |
| `/mode [ask\|auto-edit\|plan\|yolo]` | shows the mode, or switches to another; Shift+Tab cycles them and only the footer changes |
| `/rewind`, Esc Esc on an empty input | lists your earlier prompts with their age and changed files; pick one, then go back in the code, the conversation or both. The prompt returns to the input; typing `/` there replaces it with a command, so `/redo` still works |
| `/permissions [rm N]` | the mode and every rule with where it came from; `rm N` takes back a grant |
| `/undo [N]` | takes back the last N turns, messages and file changes, and puts the prompt back in the input; alone it opens `/rewind` |
| `/redo` | puts back what the last `/undo` took, if neither the conversation nor the files changed since; type it over the restored prompt |
| `/compact` | folds older turns; wick also does it by itself near the context limit |
| `/status` | model, provider and host, context used, cost, cache, sandbox and MCP servers |
| `/context` | a bar of the context window and what fills it: system prompt, each rule file, skills list, tool specs, MCP tool specs, messages, tool outputs, what is free. Counted as characters / 4, marked `~`. When MCP tools or tool outputs take a quarter or more, one line says what to do |
| `/usage`, `/cost`, `/stats` | tokens, cache, cost, turns, minutes and the lines this conversation changed; then the cost by model and by kind (main, subagents, workflows, `/btw`, media), and today, the last 7 and the last 30 days from the spend ledger. Also the number of model requests, the average prompt and the cache share, which explain the cost: each step sends the whole context again. Replies without a price are counted apart; a local model shows `local · free` unless `[prices]` gives it a price |
| `/jobs` (`/bashes`, `/tasks`, `/ps`) | commands the model left running with `run_in_background` or that went on as a job after their wait, in a list: command, state, age, last line. Enter prints its last 40 lines, `x` stops it after `y`. The footer shows `jobs 2` while any run |
| `/mcp [NAME]` | MCP servers with their state and tool count; `/mcp NAME` lists its tools, `/mcp restart NAME` starts it again |
| `/memory [N]` | the rule files in the prompt, imports included, with their size in tokens; `/memory N` opens one in `$EDITOR` and reloads the rules |
| `/login [PROVIDER]`, `/logout` | the same provider list as a first start: saves a key, then opens `/model`. `/logout` forgets a saved key |
| `/init` | the model studies the project and writes `AGENTS.md`, or updates the one there |
| `/diff [N]` | what this conversation changed in the files, from the `/undo` snapshots; before that, `git diff`. Long ones come in pages |
| `/review [BRANCH]` | the model reviews uncommitted changes, or the branch against BRANCH, without changing anything |
| `/open [FILE\|URL]` | lists the files and addresses the last answer names; Enter opens one. Paths in answers are also links: Cmd+click on macOS, Ctrl+click elsewhere |
| `/copy` | copies the last answer; over SSH through the terminal (OSC 52) |
| `/export [FILE]` | saves the conversation as Markdown, `wick-ID.md` in the project by default |
| `/rename NAME` | names the conversation; `/resume` and `wick -r` show the name |
| `/statusline [ITEM]` | alone, shows the footer setup; `/statusline ` with a space opens the list of footer items: model, context, prompt size of the last request (off by default; `/usage` has the totals), cache, cost, today's cost, time, mode, branch, folder. Enter shows or hides one and saves it in `[statusline] items` |
| `/statusline [WHAT\|COMMAND\|claude\|off]` | your own footer, one to four lines: describe it and the model writes the script, or give a command; `claude` takes your Claude Code status line, which gets the same JSON and runs unchanged |
| `/remote` | drive this session from Telegram |
| `/config` | alone, shows the settings: theme, notifications, the mode and effort wick starts with, when to free the context, footer items. `/config ` with a space opens them as a list; Enter takes the next value and saves it in your config, keeping its comments |
| `/theme [NAME]` | `dark`, `light`, `ansi` (the terminal's own 16 colors), `dark-colorblind`, `light-colorblind` with blue and orange diffs, or `auto`, which reads `COLORFGBG` |
| `/security-review [BRANCH]` | like `/review`, but looks only for vulnerabilities; on a clean tree it compares with the remote's default branch |
| `/pr-comments [PR]` | fetches the review comments of the branch's pull request with `gh`; they go to the model with your next message |
| `/workflows [NAME [TEXT]]` | lists the workflows and runs the one you pick; its steps run as subagents, see [Workflows](#workflows) |
| `/btw QUESTION` | a side question: the model answers from the conversation, the answer is dimmed and stays out of the history |
| `/add-dir [PATH]` | lets the model read and change one more folder for this session, sandbox included |
| `/output-style [STYLE]` | `default`, `concise`, `explanatory` or `learning` answers; wick keeps the choice |
| `/vim` | vim keys in the input: Esc for normal mode, `hjkl w b e 0 $ x dd dw cw i a A I o` |
| `/terminal-setup [TERMINAL]` | makes Shift+Enter a new line: writes the binding for VS Code, Cursor and Alacritty, prints the steps for iTerm2, WezTerm and Terminal.app |
| `/agents`, `/hooks` | the subagent the model can start and the agent files found; the hooks that run and where they come from |
| `/doctor` | checks the config, keys, the model's server, the sandbox, the terminal, git and the version |
| `/release-notes`, `/upgrade [run]` | the notes of this version; how to update, and `run` updates |
| `/feedback [TEXT]` or `/bug` | opens a new GitHub issue with the version and system filled in, never the conversation |
| `/privacy` | what wick sends where, and what stays on this machine |
| `/help` (`/?`) | the keys and every command |
| `/quit` (`/exit`, `/q`) | leave; Ctrl+D twice does the same |

A command shows in the transcript as typed, its name in green, with what it printed under `⎿`. A command that opens a list, such as `/model`, shows once you pick something; Esc closes the list and takes the command out of the input.

## Keys

| Key | What it does |
|---|---|
| Enter / Shift+Enter, Alt+Enter, Ctrl+J, `\` Enter | send / new line |
| Esc | stop the turn |
| `?` on an empty input | show the keys |
| Shift+Tab | ask → auto-edit → plan → yolo (no questions, no sandbox); the prompt mark and the mode in the footer change colour, nothing goes to the transcript |
| `/` and `@` | command list and project files, narrowing as you type |
| `!command` | run it in the shell; its output shows at once and goes to the model with your next message |
| Up / Down, Ctrl+P / Ctrl+N, Ctrl+R | earlier prompts of this project, kept between sessions |
| Up while messages are queued | takes the last queued message back into the input to edit; Enter queues it again |
| Ctrl+C, Esc Esc | clear the input; Up brings it back |
| Ctrl+_, Alt+Z | undo the last word or cut in the input |
| Ctrl+V, or paste or drag a picture's path | attach an image; so does picking a picture from the `@` list |
| Ctrl+G, Ctrl+X Ctrl+E | write the prompt in `$EDITOR` |
| Down on an empty input | moves into the agents panel; see below |
| Ctrl+X Ctrl+K | stop every subagent and workflow step; background commands keep running |
| Ctrl+B under a running command | the command goes on as a `/jobs` entry and the model hears `moved to background as job1`. The hint shows after two seconds |
| Ctrl+T | shows or hides the todo list the model keeps (the `plan` tool) above the input: `☒` done, `◼` running, `☐` left. While a turn runs, one row above the input shows the running step. `[tools] plan = false` leaves the tool out for the smallest models |
| `# text` on its own line | adds `- text` to the nearest `AGENTS.md` (or `CLAUDE.md`) after a `y` |
| Ctrl+O | the whole conversation in `$PAGER` (`less` by default), also during a turn: full tool output and thoughts. Opens at the last output cut to `… +N lines · ctrl+o`; `less` shows `q back to wick` on its last line |
| Alt+T | thoughts whole or one line for this session; `[interface] thinking = "full"` makes whole the default |
| Ctrl+A/E/K/U/W/Y, Alt+B/F/D | readline editing |
| Ctrl+Z | suspend; `fg` brings wick back |
| Ctrl+C twice, Ctrl+D twice | quit; wick prints `wick -r ID` to continue |

Once a subagent, a workflow step or a background command has run, a panel under the footer lists them below `◼ main`: a mark (spinner while it runs, `✓` done, `✗` failed, `◼` stopped, `!` waiting for approval), its name, what it does now (`Running cargo test`), time, tokens and cost. A subagent is named by the `name` the model gives the `agent` tool, else by the first words of its task; a step by its `##` title. Down on an empty input selects a row, Up and Down move, Enter shows that agent's own transcript above the input (`viewing explore · esc back to main`), `x` stops only that one, along with the command it is running, Esc goes back. When a subagent ends, main's transcript gets one line such as `✓ explore finished · 1m 12s · 57.1k tokens`. Finished rows leave 15 minutes later, when the next turn starts. On a local server with a fixed number of slots (or `[limits] parallel_requests`), a request of the conversation you talk to goes before waiting subagent and workflow requests, so a reply to you is not stuck behind helpers.

A long paste shows as `[Pasted 43 lines]`; the model gets all of it. `cat log | wick -p "explain"` adds the piped text to the prompt; with the prompt given, wick waits two seconds for piped text to start and goes on without it, so an open but silent stdin never blocks. `wick -p - ` reads the prompt itself from stdin. Piped into `head`, wick stops quietly when the reader goes away.

## What you see

- Calls that only look around (`read`, `grep`, `glob`, and commands such as `ls`, `cat`, `rg`, `git status`) gather into one block: `explored 7 calls · ctrl+o`, then a line per kind, `List ~/Downloads, /Applications`, `Read src/main.rs`, `Load skill my-text`. `echo`, redirects such as `2>/dev/null` and `head` at the end of a pipe get no row. Other commands show their first two lines of output; a failed one shows its first line that reads as an error and the line after it, or its last two lines. Ctrl+O shows all of it.
- While a turn runs, the status line ticks every second: time, output tokens so far (`↓` is output everywhere) and tokens per second, `Rooting… (1m 08s · ↓ 7.7k tokens · 41 tok/s · esc to stop)`. The rate shows only when the reply streamed in many small pieces; a proxy that sends it in bursts gets no rate. The line under it shows the running call with its time and output lines, `bash  cargo test (12s · 340 lines)`, or a tip. The summary after a turn ends with the same rate.
- Messages typed during a turn wait on the prompt's band under the status, marked `Queued · ↑ edits`.
- Answers render headings, bold, italic, strike, quotes, task lists, rules and tables. Code blocks and diffs are colored by a small built-in highlighter for Rust, Python, JS/TS, Go, C-like languages, shell, Ruby, Lua, SQL, JSON, TOML and YAML; in a line changed in place, the changed words get a brighter background. Links, bare addresses and paths that exist are clickable.
- In the input, a known `/command`, `@path` mentions and `[Image #1]` placeholders are colored as you type.
- A cache miss gets one dim line only when more than half of a prompt over 4k tokens is read again; `/status` keeps every miss.
- Names from other agents work too: `/models`, `/sessions`, `/continue`, `/branch`, `/checkpoint`, `/compress`, `/settings`, `/themes`, `/share` (exports Markdown), `/rc`, `/about`, `/?` and more. `/cd`, `/todos` and a few others say what wick does instead. `/editor` opens `$EDITOR` for the message.

## Models

| Where | How |
|---|---|
| LM Studio, Ollama, llama-server, vLLM | found on default ports, no key |
| OpenRouter, OpenAI, Groq, DeepSeek, Gemini | `wick login provider` or the provider's `*_API_KEY`, then `-m provider/model` |
| Any OpenAI-compatible server or proxy | `[providers.name]` with `base_url` in the config, then `wick login name` |

Keys saved by `wick login` live in `~/.config/wick/auth.json`, readable only by you. The model can't read that file, and wick's keys don't reach shell commands or MCP servers.

The footer shows the session cost when the provider reports it or the price is known; set your own in `[prices."provider/model"]`. When a turn passes 30 requests or $0.10, a dim line says once per session why: each step sends the whole context again. `[limits] turn_requests = 40` or `turn_dollars = 0.5` stops a turn at that point and says which limit it hit. A turn that goes round in circles is caught too: the same call with the same arguments and the same result three times (a write that repeats an earlier one counts too), 15 steps in a row that change no file and bring no output not seen before, or one line of a reply said ten times (the reply is cut there). The model is told what repeats and to change its approach; if it goes on, the turn ends and says why. A turn that has changed eight files without a `plan` is asked once to make one. `[limits] loop_repeated_calls`, `loop_idle_steps` and `loop_repeated_lines` change the counts, 0 turns a check off. Each reply also goes as one line to `spend.jsonl` in wick's state folder (time, session, model, kind, tokens, dollars or null), lines older than 90 days are dropped at start. The `today` footer item and `cost.today_usd` in the status line JSON read today's total from it; the day starts at local midnight (UTC on Windows). Claude models behind a proxy or OpenRouter get prompt-cache marks. wick asks the server for the context size; when it is wrong, set `[models."provider/model"] context = 32768`. Once the size is known, the footer shows what is left, `ctx 34% left`, amber past 80% used and red past 90%; at 80% wick says once when it will fold older turns. Near the limit it first clears old tool outputs and the long arguments of old calls (a whole file given to `write`), so a single long turn fits too, then folds older turns. A server that reports no usage gets an estimate from the text, marked `~`.

The window title reads `wick · project · working`, and `! wick · project · approval` while a question waits. After a turn of 30 seconds or more, and on a question, wick sends a desktop notification with the start of the answer, unless the window has focus. `[interface] notify` picks how: `auto` (OSC 9 in iTerm2, Ghostty, WezTerm, kitty and Windows Terminal, a bell elsewhere), `osc9`, `osc777`, `bel` or `off`.

## Rules

wick reads `AGENTS.md` (or `CLAUDE.md`) in every folder from the repository root down to the current one; the nearest folder has the last word. Before them come your own rules: `~/.config/wick/AGENTS.md`, `~/.codex/AGENTS.md` and `~/.claude/CLAUDE.md`, whichever exist. `[rules] home = false` turns those off. `/memory` lists the files wick read. A rule file can pull in another with `@docs/style.md` or `@~/notes.md`, as in Claude Code: paths are relative to the file, three levels deep at most, and only files in the project or your home folder.

## MCP servers

wick starts the MCP servers from the config and gives their tools to the model as `mcp__server__tool`. Only stdio servers and only tools for now.

```toml
[mcp.servers.time]
command = "uvx"
args = ["mcp-server-time"]
env = { TZ = "UTC" }
startup_timeout_secs = 30   # default
timeout_secs = 600          # one call, default
```

A server that doesn't start in time is marked failed and wick goes on without it. `/status` shows every server. Esc stops a running call.

A project's `.mcp.json` runs programs chosen by whoever wrote the repository, so wick reads it only in a folder you trust (see [Trusted folders](#trusted-folders)).

## Web

`web_fetch` reads a page and turns it into markdown inside wick, without a browser. Given a question, it returns only the passages that answer it, so a small model's context stays small. Private addresses are refused, and wick asks once per domain.

`web_search` appears once a search API is set: Brave, Tavily, Exa, Parallel, Jina or your own SearXNG. One call can search and read the top pages in parallel.

```toml
[web]
search = "brave"    # key: wick login brave, or BRAVE_API_KEY
```

## Browser

When a page needs clicks, a login or a form, the model drives a real browser: your installed Chrome, Chromium, Edge or Brave, over the DevTools protocol, with no Node and no Playwright. wick starts it with its own profile in its state folder, never yours, and with a window, so you can watch and take over.

The model sees the page as short lines with refs, and acts on the refs:

```
page: Sign in — https://example.com/login
# Sign in
[e3] textbox "Email" type=email value="" required
[e4] textbox "Password" type=password value="" required
[e6] button "Sign in"
```

A page takes 50 to 1,500 tokens; a long one is cut to the screen and what follows, with a hint to scroll. After a click or typing the reply holds only the lines that changed. Console logs, errors and warnings the page wrote since the last reply, and uncaught exceptions, come under it as `console warn: …` lines, so a canvas game that shows no text still tells the model what broke. New tabs, dialogs, downloads and file pickers are reported, and a modal dialog hides the page behind it. Small local models such as qwen3.5-9b get through logins, multi-step forms, search, tables, pagination and new tabs with it.

In `ask` mode, going to a site not visited yet and sending a form ask first; the question shows the site and the filled fields, passwords hidden. "Always" covers the site: `browser(domain:example.com)`. Plan mode only opens and reads pages. On a CAPTCHA or a bot check the model is told to stop and ask you to solve it in the window. Downloads go to the project folder.

`/browser` shows the page, `/browser show` opens a window, `/browser headless` hides it, `/browser close` closes it. While it runs, the browser is listed with the background jobs, and `x` closes it. Without a Chromium browser the tool is not offered, and `/doctor` says what to install.

```toml
[browser]
headless = false        # true: no window; /browser show opens one
snapshot_tokens = 1500  # about how much of a page one reply may take
path = "/usr/bin/chromium"  # when the one found is not the one you want
```

## Images and video

Paste a screenshot with Ctrl+V if the model takes images; wick tells you when it doesn't.

The model gets `image_generate` and `video_generate` only when a backend can make that kind. Images come from OpenAI (`gpt-image-*`), Gemini, OpenRouter or Draw Things on your Mac, which wick finds by itself when its API server is on. Video comes from OpenRouter or Gemini Omni, and only from a model you name, since each clip costs dollars. Before a video, the approval shows the model and the price. A missing key or a failed check is one line in `/status`, not an error.

```toml
[media]
image = "openai/gpt-image-2"          # or "drawthings", "gemini", "off"
video = "openrouter/google/veo-3.1"   # off unless set
```

The older `[images]` section still works.

## From your phone

`/remote` connects the session to your own Telegram bot. Create one with @BotFather, run `wick login telegram` with its token, type `/remote` and send the bot `/pair CODE`. Only that chat is listened to. The pairing is saved: `/remote` later, in any project on this computer, connects to the same chat without a code. Only one wick listens at a time, and the newest `/remote` takes the bot over. `/remote off` stops listening and keeps the pairing; `/remote unpair` or `/unpair` in the chat forgets it.

A turn in the chat is your message, one status message and the answer. The bot puts 👀 on your message when the turn starts, 👍 when it ends and 👎 when it fails or is stopped. The status message is edited in place at most once a second: what runs now, time, tokens, context and the last five steps. At the end it folds into one line such as `✓ 6 steps · 1m 12s · $0.03`. The answer streams as a draft, arrives as one message with code blocks and formatting, and is split only past Telegram's 4096 characters; a very long one also comes as a file.

Permission questions come with the command or the diff and Yes, Always and No buttons. After a choice the buttons go away and the message says who answered; the terminal keeps working, and whichever side answers first wins. A long diff is cut in the message and attached whole as a file. The chat menu has `/status`, `/stop`, `/mode`, `/model`, `/new`, `/undo`, `/unpair` and `/help`; `/mode`, `/model` and `/undo` answer with buttons. Tool output stays in the terminal unless you set `[remote] full_output = true`; then short output comes as a message and long output as a file. Telegram's servers see these messages.

## Under hc

[herdr-core](https://github.com/herdrdev/herdr-core) (`hc`) runs programs and agents in terminals that stay alive after you leave. Inside an hc terminal wick reports its status with OSC 7501: `idle` when it is ready, `working` during a turn, `blocked` while an approval waits, `done` when the turn ends. So `hc wait` knows when wick has finished, and an agent that started wick hears that it is done or waits for you.

A template in `~/.config/herdr-core/templates/wick.md` lets any agent give wick a task:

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
hc exec --cwd ~/app wick -p "summarize the last commit"    # one answer, exit code as usual
```

`hc kill` hangs wick up; wick stops the commands it started before it leaves. To keep a dev server after wick exits, have it run through hc (`hc run --bg --name web npm run dev`) instead of `run_in_background`.

## Workflows

A workflow runs several subagents from one Markdown file. Put `NAME.md` in `.wick/workflows` or `.claude/workflows` of the project (a trusted one, as for skills) or in `~/.config/wick/workflows`, and run it with `/workflows NAME text`:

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

`#` stages run one after another, the `##` steps inside a stage run at the same time. A stage without steps is one step. Text under a stage before its first step goes to every step of it, `$ARGUMENTS` is the text after the name, and each step gets the answers of the earlier stages. Steps have the session's model, tools, permissions and hooks; their questions come one at a time. While they run, the list under the conversation shows each step and what it does, and Esc stops them all. When the last stage is done its answers are shown, and all answers join the conversation, so you can ask about them. `/undo` takes back the files the workflow changed.

Claude Code workflows (`.js` in `.claude/workflows` and `~/.claude/workflows`) are listed too. wick cannot run the script itself, so the model carries it out with its `agent` tool.

## Hooks

wick runs hooks in the Claude Code format, so your scripts work unchanged: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `Stop`. Write them under `[hooks]` in the config, or point at an existing file with `hook_files = ["~/.claude/settings.json"]`. Hooks from a project's own files are never run. Esc stops a hook that hangs. Hooks don't see model keys: wick removes variables ending in `_API_KEY`, `_TOKEN` or `_SECRET` and the `api_key_env` of your providers from their environment. Set `pass_keys = true` under `[hooks]` if a hook needs them.

## Permissions

wick asks before anything that can change your project, and the question shows the diff, the new file or the whole command. Reading files and commands like `ls`, `git status` or `rg` run without asking. Commands run in an OS sandbox that writes only inside the project and to known tool caches, with no network except localhost: Seatbelt on macOS, bubblewrap on Linux, none yet on Windows. A sandboxed command can stop only programs it started, so `pkill node` cannot take down your other projects' servers. A question opens a box in place of the input, with the command or the diff and a list: yes, yes and don't ask again this session (`npm run *` for a command, the file for an edit, the host for a fetch), the same saved for this project, switch to auto-edit, or no with a reason. Arrows, digits or `y a p n` pick. Project grants go to your own config, not to the repository. Long commands show their last lines as they run. wick never kills a command for taking long: a `bash` call waits 120 seconds (`[tools] bash_yield_secs`, or the model's own `wait`), then returns the output so far and the command goes on as a `/jobs` entry the model reads with `bash_output`; only a `timeout` the model sets kills it. A recursive `grep`, `rg`, `find` or `du` over `~` or `/` gets a note telling the model to search a narrower folder, and `open` or `xdg-open` with a web address gets one pointing it at the browser tool, since it cannot see the user's browser. On macOS, `sed -i` without the empty `''` suffix gets a note that BSD sed took the next word as a backup suffix. A command the shell cannot find gets a note with the similarly named commands on PATH, such as `python3` and `python3.13` for `python`. `run_in_background` keeps a dev server going, and wick stops it, with whatever it left running, when wick exits, is killed with SIGTERM or loses its terminal. A command first gets SIGTERM and a second to clean up, then SIGKILL; `bash_output` can wait for a line such as `ready` instead of polling, and without an id reads the only job there is. Modes, rules, the sandbox and `--no-ask` are in [docs/permissions.md](docs/permissions.md).

The lists behind these decisions (read-only commands, commands that get the network in the sandbox, programs that run outside it) live in one data file, [`defaults.toml`](crates/agent/src/permissions/defaults.toml). The config adds to them, and `/permissions` shows each entry with its source:

```toml
[permissions]
read_only = ["mytool status"]        # runs without asking; read_only_replace = true drops the built-in list

[sandbox]
network_commands = ["deploy pull"]   # gets the network inside the sandbox
outside_sandbox = ["electron"]       # asks to run outside the sandbox from the first call
```

A program that crashes inside the sandbox (SIGABRT, SIGSEGV and the like) gets the same treatment for the rest of the session: the model is told to retry with `"unsandboxed": true`, and the next call of that program asks to run outside up front.

## Skills

wick reads [Agent Skills](https://agentskills.io/specification): folders with a `SKILL.md`, the same ones Codex, Claude Code and other agents use. It looks in `.agents/skills`, `.wick/skills` and `.claude/skills` of the project, from the current folder up to the repository root, then in `~/.config/wick/skills`, `~/.agents/skills` and `~/.claude/skills`. A project skill wins over a home skill with the same name.

The model sees only names and descriptions. It loads a skill's text with the `skill` tool and reads the files next to it on demand. `/skills` lists what was found, `/name text` starts a skill yourself.

Custom slash commands work as skills you start yourself: Markdown files in `.claude/commands` of the project, `~/.config/wick/commands`, `~/.claude/commands` and `~/.codex/prompts`. `frontend/test.md` becomes `/frontend:test`. In the text, `$ARGUMENTS` is everything after the name and `$1` to `$9` single words. The header is optional and takes `description`, `argument-hint` and `allowed-tools`; a command with a `description` is offered to the model too. A skill wins over a command of the same name.

A skill's `allowed-tools` (`Bash(git tag:*) Read`, in the Claude Code or Agent Skills spelling) lets those calls run without a question from the moment the skill is loaded to the end of the turn. It only answers questions the mode would ask: `deny` rules, plan mode, writes outside the project and commands without the sandbox stay as they are.

### Trusted folders

Project skills, commands and `.mcp.json` come from whoever wrote the repository. The first time wick starts in a project that has any, it asks whether you trust the folder, names what it found and remembers a yes for the whole repository. Until then they are skipped, and `wick -p` skips them with one line on stderr. You can also list folders in your config:

```toml
[trust]
projects = ["~/code/app"]   # [mcp] trusted_projects still works too
```

Hooks never come from a project, trusted or not.

## Development

```sh
cargo xtask hooks    # once: format and lint before commit, full check before push
cargo xtask check    # what CI runs
```

Rules for code and commits are in [AGENTS.md](AGENTS.md).

## License

[Apache-2.0](LICENSE). If you ship wick or code from it, keep [NOTICE](NOTICE) with the author's name and say what you changed.
