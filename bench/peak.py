import os, subprocess, sys, time

def tree_rss_kb(root_pid):
    output = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,rss=,comm="], capture_output=True, text=True).stdout
    children, rss = {}, {}
    global names
    names = {}
    for line in output.split("\n"):
        parts = line.split(None, 3)
        if len(parts) != 4:
            continue
        pid, parent, size = map(int, parts[:3])
        names[pid] = parts[3].rsplit("/", 1)[-1]
        children.setdefault(parent, []).append(pid)
        rss[pid] = size
    total, stack, members = 0, [root_pid], []
    while stack:
        pid = stack.pop()
        total += rss.get(pid, 0)
        members.append((rss.get(pid, 0), names.get(pid, "?")))
        stack.extend(children.get(pid, []))
    return total, members

workdir, log = sys.argv[1], sys.argv[2]
command = sys.argv[3:]
started = time.time()
with open(log, "w") as output:
    process = subprocess.Popen(command, cwd=workdir, stdout=output, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, start_new_session=True)
    peak, peak_members = 0, []
    while process.poll() is None:
        total, members = tree_rss_kb(process.pid)
        if total > peak:
            peak, peak_members = total, members
        time.sleep(0.2)
top = ", ".join(f"{name} {size/1024:.0f}" for size, name in sorted(peak_members, reverse=True)[:4])
print(f"[{top}]  ", end="")
print(f"peak {peak/1024:.1f} MB  time {time.time()-started:.0f}s  exit {process.returncode}")
