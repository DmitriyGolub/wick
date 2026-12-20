# Permissions

wick decides for every tool call whether to run it, ask you first, or refuse. The decision comes from a mode and from your rules.

## Modes

| Mode | Runs without asking | Asks | Refuses |
|---|---|---|---|
| `plan` | `read`, `grep`, `glob` | nothing | edits, writes, commands |
| `ask` (default) | the above and read-only commands | edits, writes, other commands | nothing |
| `auto-edit` | the above and edits inside the project | commands that can change something | nothing |
| `yolo` | everything | writes outside the project | `deny` rules |

MCP tools have no mode of their own: they ask in `ask` and `auto-edit` and run in `yolo`. In `plan` they are refused, except tools the server marks with `readOnlyHint`; those ask, because the hint comes from the server and wick can't check it.

Read-only commands are `ls`, `cat`, `head`, `tail`, `wc`, `rg`, `grep`, `pwd`, `echo`, `which`, `file`, `stat`, `find` without `-exec` and `-delete`, and `git status`, `git diff`, `git log`, `git show`, `git branch`.

Set the mode per run:

```sh
wick --mode auto-edit -p "rename the config loader"
```

or for good in `~/.config/wick/config.toml`:

```toml
[permissions]
mode = "auto-edit"
```

## Rules

A rule is `tool(pattern)` or just `tool`. Three lists:

```toml
[permissions]
allow = ["bash(cargo test*)", "bash(npm run lint*)", "edit(src/**)"]
ask   = ["edit(Cargo.toml)"]
deny  = ["bash(git push*)", "read(secrets/**)"]
```

- For `bash` the pattern is the command. A trailing `*` means "and anything after it": `bash(git status*)` matches `git status -s` but not `git push`.
- For `read`, `write` and `edit` the pattern is a path inside the project. A `read` of several files is checked file by file, and one denied file denies the whole call. `*` stays within one folder, `**` crosses folders: `edit(src/**)` covers `src/a/b.rs`.
- MCP tools are written `mcp__server__tool`, or `mcp.server.tool`. `mcp__server` and `mcp__server__*` cover every tool of a server. The pattern is matched against the call's arguments as compact JSON, and `*` stands for any text: `mcp__github__search({"query":"repo:me/*})`.

Order:

1. A `deny` rule always wins, in every mode.
2. Otherwise the last matching rule from `allow` and `ask` decides.
3. Otherwise the mode decides.

## Command chains

`cargo test && rm -rf dist` is split at `&&`, `||`, `;`, `|` and `&`, and every part is checked on its own. The chain runs without asking only if every part would. A command with `$(…)`, backticks, `>` or a line break can't be checked by parts, so wick asks.

## Always on

- `read` of `.env*`, `*.pem`, `*.key` and `id_*` files is refused. Your own `deny` rules are added on top.
- Writing outside the project always asks, `yolo` included.
- Variables ending in `_API_KEY`, `_TOKEN` or `_SECRET` are not passed to shell commands.

## Answering a question

```
│ bash  rm -rf dist
⣿ run this?   y yes · a always · n no, say why
```

- `y` runs this call once.
- `a` allows calls with the same first two words for the rest of the session: after `npm run build`, `npm run lint` runs without asking.
- `n` refuses. Anything you type after `n` goes to the model as the reason, so it can pick another way.

## --no-ask

```sh
wick --no-ask -p "upgrade all dependencies and fix the build"
```

The same as `--mode yolo`. Every call runs without a question, except writes outside the project and your `deny` rules.

Use it in a container, a throwaway checkout or CI, where a wrong command costs nothing. On your own machine the model can still delete files inside the project or push with your git credentials. Add `deny` rules for what must never happen:

```toml
[permissions]
deny = ["bash(git push*)", "bash(rm -rf*)", "bash(curl*)"]
```

## Without a terminal

With `wick -p` and no terminal on stdin (CI, scripts, pipes) nobody can answer, so every question becomes a refusal. The model gets the reason and can try another way. Allow what the job needs with `allow` rules, or use `--no-ask` inside a container.
