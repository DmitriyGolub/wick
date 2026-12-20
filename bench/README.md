# Benchmark

Four agents get the same task and the same model: `python3 test_calc.py` fails because `average` adds `+ 1`, fix it and run the test. Each agent runs with a clean default config and skips its permission questions.

- `peak.py` runs an agent and samples the memory of its whole process tree every 0.2 s.
- `meter.py` sits between the agent and the API and records what each request sent and the token usage it got back.
- `bench.py` runs the rounds and prints one JSON line per run.

```sh
export BENCH_API_KEY=...
python3 bench/bench.py deepseek-v4-flash https://api.example.com 3 wick,claude,codex,opencode
```

Any provider with Chat Completions, Responses and Messages APIs on one base URL works. Codex needs Responses, Claude Code needs Messages.

## 2026-12-20

MacBook, Apple Silicon. Model `deepseek-v4-flash`. 3 rounds, median and range. Raw runs in [results-2026-12-20.json](results-2026-12-20.json).

| Agent | Fixed | Memory peak | Time | Requests | Sent | Input tokens |
|---|---:|---:|---:|---:|---:|---:|
| wick 0.0.1-a | 3/3 | 10 MB (9–14) | 18 s (10–33) | 5 | 24 KB | 6.6k |
| Claude Code 2.1.353 | 3/3 | 152 MB (150–164) | 24 s (22–29) | 5 | 249 KB | 57k |
| Codex CLI 0.177.1 | 3/3 | 151 MB (150–156) | 39 s (38–61) | 4 | 162 KB | 26k |
| opencode 1.14.40 | 3/3 | 867 MB (808–887) | 29 s (23–47) | 6 | 424 KB | 104k |

Limits:

- One small task. On long sessions the gap in input tokens will change, not measured yet.
- The provider reported no cache hits for this model, so cache isn't compared here.
- The first opencode run after a clean install peaked at 9.7 GB while it installed packages; that run isn't counted.
- Codex 0.177.1 doesn't work with LM Studio out of the box: it sends `namespace` tools that LM Studio rejects.

## First request

What each agent sends before the model has done anything: instructions plus tool descriptions. Captured with an empty `HOME`, so no user skills or rules are added. Tokens are estimated as bytes / 4.

| Agent | Total | Instructions | Tools | Largest tools |
|---|---:|---:|---:|---|
| wick 0.0.1-a | 3.2 KB, ~0.8k tokens | 1.1 KB | 6, 1.9 KB | bash, grep, edit, read: 0.3 KB each |
| Codex CLI 0.177.1 | 37 KB, ~9.5k tokens | 18 KB | 8, 17 KB | multi_agent_v1 9.0, goals 3.3 |
| opencode 1.14.40 | 44 KB, ~11k tokens | 9.2 KB | 10, 35 KB | bash 10.8 (git commit and PR guide), todowrite 9.5 |
| Claude Code 2.1.353 | 78 KB, ~20k tokens | 16 KB | 21, 60 KB | Monitor 7.4, SendMessage 6.1, Workflow 5.7, Agent 5.3 |

LM Studio loads a model with a 4096-token context unless told otherwise. On that default only wick runs: the other three fail on the first request because the prompt doesn't fit. With a 32k context on a 24 GB Mac, opencode's first request ran LM Studio out of GPU memory with Qwen3 Coder 30B.

## What made wick faster

Each change was run 3 times on the fix task (DeepSeek V4 Flash) and the 12-file task (Qwen3 Coder 30B in LM Studio), against the build before it. Kept only what helped and hurt nothing.

| Change | Fix task | 12-file task | Kept |
|---|---|---|---|
| Four rules in the system prompt: batch independent calls, don't reread after edit, fix the cause, check libraries | no change: 5 requests | no change: 27 requests | no, 260 bytes for nothing |
| `read` takes several `paths`; branch, changed files and last 5 commits go into the environment | 5 → 4 requests, 4.9k → 3.3k input tokens | no change: 27 requests | yes |

Qwen3 Coder reads and edits one file per response whatever the prompt says. DeepSeek reads both files in one call once it can, and skips `ls` when the changed files are already in the prompt.

## Local model, 2026-12-20

Qwen3.5 9B (MLX 4-bit) in LM Studio with a 64k context, on the same 24 GB MacBook. One run per agent. Codex goes through `meter.py drop`, which removes the `namespace` tools LM Studio rejects; without it Codex fails on the first request.

| Agent | Fix task | 12-file task |
|---|---|---|
| wick | done, 27 s, 4 requests, 5.2k input tokens, 8 MB | done, 88 s, 4 requests, 10k input tokens, 9 MB |
| Codex CLI | done, 25 s, 5 requests, 33k, 151 MB | done, 172 s, 27 requests, 258k, 147 MB |
| Claude Code | done, 54 s, 8 requests, 98k, 159 MB | done, 138 s, 8 requests, 106k, 149 MB |
| opencode | done, 388 s, 5 requests, 83k, 934 MB | missed one file, 589 s, 9 requests, 185k, 845 MB |

On a 24 GB Mac, Qwen3.5 9B answered a 167k-token prompt correctly with a 200k context, but free system memory fell to 7%. 128k is the safe ceiling there.
