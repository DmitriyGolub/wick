import json, os, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
S = os.environ.get("BENCH_DIR", "/tmp/wick-bench")
PEAK = f"{HERE}/peak.py"
METER = f"{HERE}/meter.py"
FIXTURE = f"{HERE}/" + {"fix": "fixture", "long": "fixture-long"}[os.environ.get("BENCH_TASK", "fix")]
TASKS = {
    "fix": ("fixture", "python3 test_calc.py fails. Fix the bug and run the test."),
    "long": ("fixture-long", "Add a one-line docstring to the function in each of the 12 .py files here (not test_all.py), then run python3 test_all.py."),
}
TASK = os.environ.get("BENCH_TASK", "fix")
PROMPT = TASKS[TASK][1]
if len(sys.argv) < 5:
    raise SystemExit("usage: bench.py MODEL UPSTREAM_URL ROUNDS AGENTS  (agents: wick,opencode,codex,claude; key in BENCH_API_KEY)")
model, upstream, rounds = sys.argv[1], sys.argv[2], int(sys.argv[3])
agents = sys.argv[4].split(",")
tag = TASK
os.makedirs(S, exist_ok=True)
drop_tools = upstream.startswith("http://localhost")

def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    open(path, "w").write(text)

def setup(agent, port):
    home = f"{S}/{tag}-{agent}-home"
    shutil.rmtree(home, ignore_errors=True)
    key_env = {"BENCH_API_KEY": os.environ.get("BENCH_API_KEY", "local")}
    if agent == "wick":
        write(f"{home}/config/config.toml", f'[providers.bench]\nbase_url = "http://localhost:{port}/v1"\napi_key_env = "BENCH_API_KEY"\n')
        return [os.environ.get("BENCH_WICK", "wick"), "--no-ask", "-m", f"bench/{model}", "-p", PROMPT], {**key_env, "WICK_HOME": home}
    if agent == "opencode":
        config = {"$schema": "https://opencode.ai/config.json", "permission": "allow", "provider": {"bench": {"npm": "@ai-sdk/openai-compatible", "name": "bench", "options": {"baseURL": f"http://localhost:{port}/v1", "apiKey": "{env:BENCH_API_KEY}"}, "models": {model: {"name": model}}}}}
        write(f"{home}/config/opencode/opencode.json", json.dumps(config))
        shared_data = f"{S}/opencode-data"
        return ["opencode", "run", "-m", f"bench/{model}", PROMPT], {**key_env, "XDG_CONFIG_HOME": f"{home}/config", "XDG_DATA_HOME": shared_data}
    if agent == "codex":
        write(f"{home}/config.toml", f'model_provider = "bench"\n\n[model_providers.bench]\nname = "bench"\nbase_url = "http://localhost:{port}/v1"\nenv_key = "BENCH_API_KEY"\nwire_api = "responses"\n')
        return ["codex", "exec", "-m", model, "--dangerously-bypass-approvals-and-sandbox", "--skip-git-repo-check", PROMPT], {**key_env, "CODEX_HOME": home}
    if agent == "claude":
        os.makedirs(home, exist_ok=True)
        return ["claude", "-p", "--dangerously-skip-permissions", "--model", model, PROMPT], {"CLAUDE_CONFIG_DIR": home, "ANTHROPIC_BASE_URL": f"http://localhost:{port}", "ANTHROPIC_AUTH_TOKEN": key_env["BENCH_API_KEY"], "ANTHROPIC_SMALL_FAST_MODEL": model}
    raise SystemExit(agent)

results = []
for round_index in range(rounds):
    for offset, agent in enumerate(agents):
        port = 1260 + offset
        meter_log = f"{S}/{tag}-{agent}-{round_index}.meter"
        if os.path.exists(meter_log):
            os.remove(meter_log)
        meter = subprocess.Popen([sys.executable, "-I", METER, str(port), upstream, meter_log, "bodies"] + (["drop"] if drop_tools and agent == "codex" else []))
        time.sleep(0.8)
        command, extra = setup(agent, port)
        workdir = f"{S}/{tag}-{agent}-{round_index}"
        shutil.rmtree(workdir, ignore_errors=True)
        shutil.copytree(FIXTURE, workdir)
        subprocess.run(["git", "init", "-q"], cwd=workdir)
        environment = {**os.environ, **extra}
        peak_line = subprocess.run([sys.executable, "-I", PEAK, workdir, workdir + ".log"] + command, env=environment, capture_output=True, text=True, timeout=1800).stdout.strip()
        meter.terminate()
        test_file = "test_calc.py" if TASK == "fix" else "test_all.py"
        passed = subprocess.run(["python3", test_file], cwd=workdir, capture_output=True, text=True).stdout.strip() == "ok" and (TASK == "fix" or all('"""' in open(os.path.join(workdir, name)).read() or "\'\'\'" in open(os.path.join(workdir, name)).read() for name in os.listdir(workdir) if name.endswith(".py") and name != "test_all.py"))
        requests = [json.loads(line) for line in open(meter_log)] if os.path.exists(meter_log) else []
        row = {
            "agent": agent, "round": round_index, "passed": passed,
            "peak_mb": float(peak_line.split("peak ")[1].split(" MB")[0]),
            "seconds": int(peak_line.split("time ")[1].split("s")[0]),
            "requests": len(requests),
            "sent_kb": round(sum(r["sent"] for r in requests) / 1024, 1),
            "input": sum(r["input"] for r in requests),
            "cached": sum(r["cached"] for r in requests),
            "cache_write": sum(r["cache_write"] for r in requests),
            "output": sum(r["output"] for r in requests),
            "first_byte_ms": [r.get("first_byte_ms", 0) for r in requests],
            "top": peak_line.split("]")[0].lstrip("["),
        }
        results.append(row)
        print(json.dumps(row), flush=True)
json.dump(results, open(f"{S}/{tag}-results.json", "w"), indent=1)
