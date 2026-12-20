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
