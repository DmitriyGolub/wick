# Permissions

wick decides for every tool call whether to run it, ask you first, or refuse. The decision comes from a mode and from your rules.

## Modes

| Mode | Runs without asking | Asks | Refuses |
|---|---|---|---|
| `plan` | `read`, `grep`, `glob` | nothing | edits, writes, commands |
| `ask` (default) | the above and read-only commands | edits, writes, other commands | nothing |
| `auto-edit` | the above and edits inside the project | commands that can change something | nothing |
| `yolo` | everything, commands without the sandbox | nothing | `deny` rules |

MCP tools have no mode of their own: they ask in `ask` and `auto-edit` and run in `yolo`. In `plan` they are refused, except tools the server marks with `readOnlyHint`; those ask, because the hint comes from the server and wick can't check it.

Read-only commands are `ls`, `cat`, `head`, `tail`, `wc`, `rg`, `grep`, `find` without `-exec` and `-delete`, `git status`, `git diff`, `git log`, `git show`, `git branch` without flags, the reading `gh` commands, `jq`, `sort` without `-o`, `pdftotext` that prints to `-` and a few more. A command that names a secret file (`.env`, `id_rsa`, `*.pem`, anything under `.ssh/` or `.aws/`) is never read-only. The full lists are in [`crates/agent/src/permissions/defaults.toml`](../crates/agent/src/permissions/defaults.toml); see "Command lists" below to add your own.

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
- For `browser` the pattern is the site the call acts on: `browser(domain:example.com)`, or `browser(domain:*.example.com)` for its subdomains too.
- MCP tools are written `mcp__server__tool`, or `mcp.server.tool`. `mcp__server` and `mcp__server__*` cover every tool of a server. The pattern is matched against the call's arguments as compact JSON, and `*` stands for any text: `mcp__github__search({"query":"repo:me/*})`.

Order:

1. A `deny` rule always wins, in every mode.
2. Otherwise the last matching rule from `allow` and `ask` decides. Project grants and grants of this session come after the config's rules.
3. Otherwise the mode decides. If the mode would ask and a skill loaded in this turn lists the call in its `allowed-tools`, the call runs without asking.

## Browser

The `browser` tool looks at pages without asking: `snapshot`, `read`, `scroll`, `wait`, `tabs`, `screenshot`. Clicking and typing on a site already visited don't ask either. These ask in `ask` and `auto-edit`:

- `open`, or a click on a link, to a site not visited in this session;
- sending a form: a click on its submit button, Enter in one of its fields, `submit: true`;
- a click on a download link (the file goes to the project folder);
- typing a path into a file field, which uploads the file.

wick learns which a call is from the page before it runs, and the question shows the site and the form's filled fields, with passwords as `•••`. A `browser(domain:…)` rule covers all of these on that site. `yolo` asks nothing. In `plan` the browser only opens pages and reads them; clicks and typing are refused.

The browser runs with wick's own profile under its state folder, outside the sandbox, as wick itself does. It never sees your own browser profile, its cookies or saved passwords.

## Command lists

Which commands only read, which get the network inside the sandbox and which run outside it are data, not code: [`defaults.toml`](../crates/agent/src/permissions/defaults.toml) is built into wick and explains each list. The config adds to three of them:

```toml
[permissions]
read_only = ["mytool status", "make -n"]   # run without asking, like `git status`
read_only_replace = false                  # true: only your list, no built-in commands

[sandbox]
network_commands = ["deploy pull"]         # get the network inside the sandbox
network_commands_replace = false
outside_sandbox = ["electron"]             # ask to run outside the sandbox from the start
outside_sandbox_replace = false
```

An entry matches a command that equals it or starts with it and a space: `mytool status` covers `mytool status --all`, not `mytool statusbar`. The flags that make a reading command write (`-exec`, `--output`, `sort -o`) still apply to your entries. `outside_sandbox` entries are matched anywhere in the command, case ignored. `/permissions` shows every list with its source: `built in`, `config` or `this session`.

## Command chains

`cargo test && rm -rf dist` is split at `&&`, `||`, `;`, `|` and `&`, and every part is checked on its own. The chain runs without asking only if every part would. A command with `$(…)`, backticks, `>` or a line break can't be checked by parts, so wick asks.

## Always on

- `read` of `.env*`, `*.pem`, `*.key` and `id_*` files is refused. Your own `deny` rules are added on top.
- Writing outside the project asks in every mode but `yolo`.
- Variables ending in `_API_KEY`, `_TOKEN` or `_SECRET` are not passed to shell commands or hooks. Hooks and MCP servers also lose the key variables of the providers, built-in and from `api_key_env`. `[hooks] pass_keys = true` gives hooks everything back.
- Shell commands run in a sandbox: see below.

## Answering a question

```
╭─ Bash command ─────────────────────────────────────────────────╮
│ npm run build                                                  │
│                                                                │
│ Do you want to proceed?                                        │
│ ❯ 1. Yes                                                       │
│   2. Yes, and don't ask again for `npm run *` this session     │
│   3. Yes, and always allow `npm run *` in this project         │
│   4. No, and tell wick what to do differently                  │
│                                                                │
│ ↑↓ Enter or 1-4 · y a p n · Esc: no, and stop the turn         │
╰────────────────────────────────────────────────────────────────╯
```

The box takes the place of the input until you answer, and the footer shows only the mode. Its title names the kind of call: `Bash command`, `Edit file`, `Create file`, `Fetch`, `Generate image`. Inside is the command once, or the file and its diff, the page or the prompt, and why the call is made when the model said so. Once answered, the box leaves one dim line in the transcript: `✓ allowed · bash npm run build` or `✗ declined · bash npm run build · use make`.

Pick with the arrows and Enter, a digit or the letter.

- `y` runs this call once.
- `a` adds a rule for the rest of the session. The row says what it covers: a command by its first two words (`npm run *`), an `edit` or a `write` by its file, a `web_fetch` or a `browser` call by its host, any other tool as a whole.
- `p` adds the same rule and saves it for this project. It goes to the user config, not to the repository, so a cloned repository can't grant itself anything:

  ```toml
  [projects."/home/me/app".permissions]
  allow = ["bash(npm run *)"]
  ```

  The key is the repository's top folder. wick changes only this table and leaves the rest of the file alone; when it can't do that safely (say, the table is written inline), it says so and the rule holds for the session only.
- On an `edit` or a `write` in `ask` mode, Shift+Tab or the row "allow all edits for the rest of the session" runs this call and switches to `auto-edit`, so the next edits of the same turn don't ask.
- `n` refuses. Anything you type after `n` goes to the model as the reason, so it can pick another way. Esc refuses and stops the turn.

A command outside the sandbox and a write outside the project offer only yes and no: no rule can skip those questions.

`/permissions` shows the mode and every rule, numbered, with where it came from: `built in`, `config`, `project grant` or `this session`. `/permissions rm N` takes back a project grant (from the config file too) or a grant of this session. Rules from `[permissions]` are changed in the config file.

## Showing the mode

The prompt mark and the mode in the footer take the mode's colour: `ask` green, `auto-edit` amber, `plan` light green, `yolo` red. While wick is idle, `⇧tab` after the mode reminds you how to switch. A mode picked while a turn runs applies from the turn's next tool call.

After an answer in `plan` mode, a list asks how to go on: carry out the plan in `auto-edit`, carry it out asking before each edit, or keep planning. Typing closes the list and refines the plan. Ctrl+G opens the plan in `$EDITOR`; the edited text goes to the model as the plan to carry out.

## Sandbox

Every `bash` command runs in an OS sandbox. It reads everything, but writes only in the project, the temp folders (`/tmp`, `$TMPDIR` and the compiler cache next to it on macOS), wick's folder for long outputs and the caches build tools write to even when nothing new is installed. `.git/hooks` and `.git/config` stay read-only even inside the project: a hook written there would later run outside the sandbox.

The caches are named one by one in `defaults.toml`, and only those that already exist open: `~/Library/Caches/com.apple.python`, and `pip`, `pypoetry`, `Yarn`, `pnpm`, `go-build`, `deno` and `node-gyp` under `~/Library/Caches` and `~/.cache`; `~/.cache/uv` and `~/.cache/pre-commit`; `~/.npm`, `~/.bun/install/cache`, `~/.cargo/registry`, `~/.cargo/git`, `~/.cargo/.package-cache`, `~/.gradle/caches` and `~/.m2/repository`. The rest of `~/.cache` and `~/Library`, `~/.cargo` itself (its config and credentials), `~/.ssh`, `~/.aws` and `~/.config` stay closed.

The network is off, but loopback stays open: a command can start a dev server on `127.0.0.1` or `::1` and the tests can reach it. That is the one opening, chosen so `npm run dev`, `cargo test` with a local server and similar work without leaving the sandbox. On macOS the Seatbelt profile allows binding any port and connections from and to this machine, as Codex does, so a command can also reach servers that already run here: a local model server, a database, and a local proxy, if you run one, which can lead further out. On Linux `--unshare-net` gives each command its own loopback: servers the same command starts answer, the machine's own don't, and a server started with `run_in_background` can't be reached from a later command. `network = true` opens everything.

A few commands get the network inside the sandbox because reaching out is their whole job (`[sandbox] network_commands` adds more): `gh`, `git fetch`, `pull`, `push`, `clone`, `ls-remote` and `submodule update`, and package downloads (`npm install` and `ci`, `pnpm`, `yarn` and `bun install`, `pip install`, `uv sync` and `add`, `cargo fetch`, `go mod download`). Their writes still stay in the project. Every part of the command has to be one of them, so `npm install && npm test` stays offline, and code they could run, such as tests, never gets the network this way. Read-only `gh` commands (`gh pr view`, `list`, `diff`, `checks`, `gh issue view`, `gh run view` and the like) run without asking, as `git status` does; `gh pr create` and other writes still ask.

```toml
[sandbox]
mode = "workspace-write"   # or "read-only", or "off"
network = false
```

| wick | Codex | Writes |
|---|---|---|
| `workspace-write` (default) | `workspace-write` | project and temp folders |
| `read-only` | `read-only` | nowhere |
| `off` | `danger-full-access` (also accepted) | everywhere, no sandbox |

How it works on each system:

- **macOS**: `/usr/bin/sandbox-exec` with a generated Seatbelt profile. Unlike Codex, the profile starts from "allow" and closes writes, the network beyond loopback, the terminal (`/dev/tty`) and Launch Services, so `open` and `osascript` can't start apps outside the sandbox. Other system services stay reachable.
- **Linux**: `bwrap` (bubblewrap) with `/` mounted read-only, the project and temp folders writable, a fresh `/dev` and `/proc`, and `--unshare-net` when the network is off. Without `bwrap`, or when the kernel forbids user namespaces, commands run without a sandbox and the first command's output says so. Landlock would need `unsafe` code between `fork` and `exec` or a helper process, so it waits.
- **Windows**: no sandbox yet. Commands run with your rights, only the permission questions protect you.

When a sandboxed command fails with "Operation not permitted", "Read-only file system" or a network error, the output tells the model the sandbox may have blocked it. The model can call `bash` again with `"unsandboxed": true`. Such a call asks you even when `allow` rules or "always" answers match; only `yolo` runs it without asking; `plan` refuses it and `deny` rules still apply. The question shows the command with `(without sandbox)`.

Some programs crash in the sandbox instead of failing cleanly: browsers and app bundles need services it closes. When a sandboxed command dies by a crash signal (SIGABRT, SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGTRAP), by itself or as a shell exit code such as 134 or 139, the output tells the model so and suggests `"unsandboxed": true`. wick also remembers the program (`npx playwright`, `./render`) for the session: its next calls ask to run outside the sandbox up front, and `/permissions` lists them under `this session`.

On macOS a crashing app bundle also opens the system crash dialog. No Seatbelt rule or environment variable stops it: the kernel hands the crash to ReportCrash outside the sandboxed process. So commands that start a browser or an app bundle (`.app/Contents/MacOS/`, `google-chrome`, `chromium`, `playwright`, `puppeteer`) ask to run outside the sandbox from the first call. Add your own with `[sandbox] outside_sandbox`.

The sandbox doesn't change which commands ask. Codex runs any command without asking in its auto mode once it is sandboxed; wick keeps asking in `auto-edit`, because the sandbox still lets a command delete or rewrite files in the project, and on Linux without `bwrap` and on Windows there is no sandbox at all.

## --no-ask

```sh
wick --no-ask -p "upgrade all dependencies and fix the build"
```

The same as `--mode yolo`, like Claude Code's bypass mode and Codex's `--yolo`: every call runs without a question and commands run without the sandbox. Only your `deny` rules and the built-in rules for secrets still hold. Shift+Tab reaches `yolo` after `plan`; for safety stay in `ask` or `auto-edit`, where the sandbox applies.

Use it in a container, a throwaway checkout or CI, where a wrong command costs nothing. On your own machine the model can still delete files inside the project or push with your git credentials. Add `deny` rules for what must never happen:

```toml
[permissions]
deny = ["bash(git push*)", "bash(rm -rf*)", "bash(curl*)"]
```

## Without a terminal

With `wick -p` and no terminal on stdin (CI, scripts, pipes) nobody can answer, so every question becomes a refusal. The model gets the reason and can try another way. Allow what the job needs with `allow` rules, or use `--no-ask` inside a container.
