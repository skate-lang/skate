#!/usr/bin/env python3
"""Run the web benchmarks: every scenario against every stack.

For each scenario and stack this sets up what the stack needs, starts its
server, checks the page it serves, warms it up, puts it under load with
oha while sampling its memory, and stops it again. The results go to
bench/results/ as JSON and as a readable summary.

Only the standard library is used, so any Python 3.10+ can run it. See
bench/README.md for the options.
"""

import argparse
import datetime
import difflib
import hashlib
import importlib.util
import json
import os
import platform
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

BENCH_DIR = Path(__file__).resolve().parent
SCENARIOS_DIR = BENCH_DIR / "scenarios"
STACKS_DIR = BENCH_DIR / "stacks"
WORK_DIR = BENCH_DIR / ".work"
RESULTS_DIR = BENCH_DIR / "results"
VENV_DIR = BENCH_DIR / ".venv"

DEFAULT_STACKS = ["php", "typescript", "python", "skate"]


class BenchError(Exception):
    """A failure that stops one stack's run, with a message for the user."""


# --- Processes ------------------------------------------------------------

# Every server process the runner started and hasn't stopped yet. Each is
# the leader of its own process group, so stopping the group also stops
# the workers it forked.
_running = []


def spawn(args, *, cwd, env, log):
    """Start a server process in a new process group, logging to log."""
    full_env = {"PATH": os.environ.get("PATH", ""), "HOME": os.environ.get("HOME", "")}
    full_env.update(env)
    with open(log, "ab") as out:
        proc = subprocess.Popen(
            args,
            cwd=cwd,
            env=full_env,
            stdin=subprocess.DEVNULL,
            stdout=out,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
    _running.append(proc)
    return proc


def process_table():
    """Return [(pid, pgid, rss_kib, command)] for every process."""
    out = subprocess.run(
        ["ps", "-A", "-o", "pid=,pgid=,rss=,comm="],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    table = []
    for line in out.splitlines():
        parts = line.split(None, 3)
        if len(parts) >= 3:
            table.append((int(parts[0]), int(parts[1]), int(parts[2]), parts[3] if len(parts) > 3 else ""))
    return table


def group_members(groups):
    return [row for row in process_table() if row[1] in groups]


def stop_all():
    """Stop every running server group: SIGTERM, then SIGKILL if needed.

    Raises BenchError if any process is still alive afterwards."""
    procs = list(reversed(_running))
    groups = {p.pid for p in procs}
    for proc in procs:
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and group_members(groups):
        for proc in procs:
            proc.poll()
        time.sleep(0.1)
    for pgid in {row[1] for row in group_members(groups)}:
        try:
            os.killpg(pgid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    for proc in procs:
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass
    _running.clear()
    time.sleep(0.2)
    left = group_members(groups)
    if left:
        listing = ", ".join(f"{pid} ({cmd})" for pid, _, _, cmd in left)
        raise BenchError(f"processes left behind: {listing}")


def _on_signal(signum, _frame):
    # Turn SIGTERM into the same clean shutdown as Ctrl-C.
    raise KeyboardInterrupt


# --- Stacks ---------------------------------------------------------------


class Stack:
    """How to set up, start and describe one language's server.

    A scenario provides the app for a stack in scenarios/<scenario>/<name>/.
    """

    name = ""
    port = 0

    def unavailable(self, app_dir):
        """Return why this stack can't run the app, or None if it can."""
        if not app_dir.is_dir():
            return f"the scenario has no {self.name} app ({app_dir} is missing)"
        return None

    def setup(self, ctx):
        """Prepare anything the stack needs before starting (idempotent)."""

    def start(self, ctx):
        """Start the server's processes."""
        raise NotImplementedError

    def cleanup(self, ctx):
        """Remove anything temporary, once the server has stopped."""

    def versions(self):
        """Return {component: version} for the results."""
        return {}


def command_output(args):
    try:
        result = subprocess.run(args, capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as err:
        return f"unavailable ({err})"
    lines = (result.stdout + result.stderr).strip().splitlines()
    return lines[0] if lines else ""


def require(program, hint):
    path = shutil.which(program)
    if not path:
        raise BenchError(f"`{program}` was not found on PATH. {hint}")
    return path


def fill_template(source, target, values):
    text = source.read_text()
    for key, value in values.items():
        text = text.replace(f"@{key}@", str(value))
    leftover = re.findall(r"@[A-Z_]+@", text)
    if leftover:
        raise BenchError(f"{source} has unfilled placeholders: {', '.join(sorted(set(leftover)))}")
    target.write_text(text)


class PhpStack(Stack):
    """PHP-FPM (static pool) behind nginx, both run from generated configs."""

    name = "php"
    port = 18081

    def setup(self, ctx):
        require("nginx", "Install it with `brew install nginx`.")
        require("php-fpm", "Install PHP with `brew install php`.")
        work = ctx.work / "php"
        for sub in ("client_body", "fastcgi", "proxy", "scgi", "uwsgi"):
            (work / sub).mkdir(parents=True, exist_ok=True)
        # A Unix socket path must fit in about 100 bytes, which a path
        # under the checkout may not, so the socket lives in a short
        # temporary directory instead.
        self.socket_dir = Path(tempfile.mkdtemp(prefix="skate-bench-"))
        values = {
            "WORK": work,
            "SOCKET": self.socket_dir / "php-fpm.sock",
            "DOCROOT": ctx.app_dir,
            "PORT": self.port,
            "WORKERS": ctx.workers,
            "DB": ctx.db,
        }
        fill_template(STACKS_DIR / "php" / "nginx.conf.in", work / "nginx.conf", values)
        fill_template(STACKS_DIR / "php" / "php-fpm.conf.in", work / "php-fpm.conf", values)

    def start(self, ctx):
        work = ctx.work / "php"
        socket_path = self.socket_dir / "php-fpm.sock"
        spawn(
            ["php-fpm", "--nodaemonize", "--fpm-config", work / "php-fpm.conf",
             "--php-ini", STACKS_DIR / "php" / "php.ini"],
            cwd=work,
            # No extra ini files: the run uses only bench/stacks/php/php.ini.
            env={"PHP_INI_SCAN_DIR": ""},
            log=ctx.log,
        )
        deadline = time.monotonic() + 15
        while not socket_path.exists():
            if time.monotonic() > deadline:
                raise BenchError("php-fpm didn't create its socket within 15 s")
            time.sleep(0.05)
        spawn(
            ["nginx", "-p", work, "-c", work / "nginx.conf", "-e", work / "nginx-error.log",
             "-g", "daemon off;"],
            cwd=work,
            env={},
            log=ctx.log,
        )

    def cleanup(self, ctx):
        if getattr(self, "socket_dir", None):
            shutil.rmtree(self.socket_dir, ignore_errors=True)

    def versions(self):
        return {"php-fpm": command_output(["php-fpm", "-v"]), "nginx": command_output(["nginx", "-v"])}


class TypeScriptStack(Stack):
    """Node running the .ts file directly, one process per worker."""

    name = "typescript"
    port = 18082

    def setup(self, ctx):
        require("node", "Install Node 23.6 or later (it runs .ts files directly).")

    def start(self, ctx):
        spawn(
            ["node", "server.ts"],
            cwd=ctx.app_dir,
            env={
                "PORT": str(self.port),
                "WORKERS": str(ctx.workers),
                "BENCH_DB": str(ctx.db or ""),
                "BENCH_FILES": str(ctx.files or ""),
                "NODE_ENV": "production",
            },
            log=ctx.log,
        )

    def versions(self):
        return {"node": command_output(["node", "--version"])}


class PythonStack(Stack):
    """Flask and Jinja2 under gunicorn, from a virtualenv in bench/.venv."""

    name = "python"
    port = 18083

    def setup(self, ctx):
        requirements = STACKS_DIR / "python" / "requirements.txt"
        stamp = VENV_DIR / ".requirements-sha256"
        digest = hashlib.sha256(requirements.read_bytes()).hexdigest()
        if stamp.exists() and stamp.read_text() == digest:
            return
        print(f"    creating the virtualenv in {VENV_DIR.relative_to(BENCH_DIR.parent)}")
        python = os.environ.get("BENCH_PYTHON", sys.executable)
        subprocess.run([python, "-m", "venv", "--clear", VENV_DIR], check=True)
        subprocess.run(
            [VENV_DIR / "bin" / "pip", "install", "--quiet", "--disable-pip-version-check",
             "-r", requirements],
            check=True,
        )
        stamp.write_text(digest)

    def start(self, ctx):
        spawn(
            [VENV_DIR / "bin" / "gunicorn", "--workers", str(ctx.workers),
             # One thread per worker handles one request at a time, like
             # the other stacks' workers. Unlike the sync worker it keeps
             # connections alive: closing every connection would exhaust
             # the load generator's local ports within seconds.
             "--worker-class", "gthread", "--threads", "1",
             "--bind", f"127.0.0.1:{self.port}",
             "--chdir", ctx.app_dir, "app:app"],
            cwd=ctx.app_dir,
            env={"BENCH_DB": str(ctx.db)},
            log=ctx.log,
        )

    def versions(self):
        python = VENV_DIR / "bin" / "python"
        if not python.exists():
            return {}
        freeze = subprocess.run(
            [python, "-m", "pip", "freeze", "--disable-pip-version-check"],
            capture_output=True, text=True,
        ).stdout.split()
        wanted = ("flask", "gunicorn", "jinja2")
        return {
            "python": command_output([python, "--version"]),
            **{p.split("==")[0]: p.split("==")[1] for p in freeze if p.split("==")[0].lower() in wanted},
        }


class SkateStack(Stack):
    """`skate serve` from this checkout's release build (or the programs
    in BENCH_SKATE, a directory), with a skate.toml the runner writes."""

    name = "skate"
    port = 18084

    def programs(self):
        given = os.environ.get("BENCH_SKATE")
        return Path(given) if given else BENCH_DIR.parent / "target" / "release"

    def unavailable(self, app_dir):
        reason = super().unavailable(app_dir)
        if reason:
            return reason
        if not os.environ.get("BENCH_SKATE") and not shutil.which("cargo"):
            return "`cargo` was not found on PATH to build Skate (or set BENCH_SKATE)"
        return None

    def setup(self, ctx):
        if not os.environ.get("BENCH_SKATE"):
            print("    building skate-serve (release)")
            subprocess.run(
                ["cargo", "build", "--quiet", "--release", "--bin", "skate-serve"],
                cwd=BENCH_DIR.parent, check=True,
            )
        serve = self.programs() / "skate-serve"
        if not serve.exists():
            raise BenchError(f"{serve} is missing")
        # The app opens `data.sqlite` where the server runs: here, linked
        # to the scenario's database.
        run_dir = ctx.work / "skate"
        run_dir.mkdir(parents=True, exist_ok=True)
        data = run_dir / "data.sqlite"
        if data.is_symlink() or data.exists():
            data.unlink()
        if ctx.db:
            data.symlink_to(ctx.db)
        # `embedFile` reads from the folder holding skate.toml and refuses
        # a link, so the scenario's files are copied there.
        if ctx.files:
            shutil.copytree(ctx.files, run_dir, dirs_exist_ok=True)
        (run_dir / "skate.toml").write_text(
            "[project]\n"
            "skate = '0.5'\n"
            f"source = '{ctx.app_dir / 'src'}'\n"
            # The program may open only the files listed, and only reads.
            + ("\n[files]\nread = ['data.sqlite']\n" if ctx.db else "")
            + "\n[profiles.production.server]\n"
            f"address = '127.0.0.1:{self.port}'\n"
            f"workers = {ctx.workers}\n"
        )

    def start(self, ctx):
        run_dir = ctx.work / "skate"
        spawn(
            [self.programs() / "skate-serve", run_dir / "skate.toml"],
            cwd=run_dir,
            env={},
            log=ctx.log,
        )

    def versions(self):
        version = command_output([self.programs() / "skate-serve", "--version"])
        commit = command_output(["git", "-C", str(BENCH_DIR.parent), "rev-parse", "--short", "HEAD"])
        return {"skate": version, "commit": commit}


STACKS = {s.name: s for s in (PhpStack(), TypeScriptStack(), PythonStack(), SkateStack())}


# --- Scenarios ------------------------------------------------------------


def load_scenario(name):
    path = SCENARIOS_DIR / name / "scenario.py"
    if not path.exists():
        raise SystemExit(f"error: no scenario `{name}` ({path} is missing)")
    spec = importlib.util.spec_from_file_location(f"scenario_{name}", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def all_scenarios():
    return sorted(p.parent.name for p in SCENARIOS_DIR.glob("*/scenario.py"))


def ensure_database(scenario, name):
    """Create the scenario's database unless it exists and is up to date,
    or return None for a scenario that has none."""
    if not hasattr(scenario, "create_database"):
        return None
    db = WORK_DIR / name / "data.sqlite"
    source = SCENARIOS_DIR / name / "scenario.py"
    if not db.exists() or db.stat().st_mtime < source.stat().st_mtime:
        db.parent.mkdir(parents=True, exist_ok=True)
        print(f"  creating the database for `{name}`")
        scenario.create_database(str(db))
    return db


def ensure_files(scenario, name):
    """Write the files the scenario's apps serve, if it has any, into a
    fresh directory, and return it (or None)."""
    if not hasattr(scenario, "create_files"):
        return None
    files = WORK_DIR / name / "files"
    if files.exists():
        shutil.rmtree(files)
    files.mkdir(parents=True)
    scenario.create_files(str(files))
    return files


# --- Checking the response ------------------------------------------------

# Equivalent spellings of the quote characters' references: PHP, Jinja2
# and the TypeScript escape function each pick a different one.
_QUOTE_REFS = [
    (re.compile(r"&(?:quot|#34|#0*34|#x0*22);", re.I), "&quot;"),
    (re.compile(r"&(?:apos|#0*39|#x0*27);", re.I), "&#39;"),
]


def normalise(page):
    """Drop whitespace differences, equivalent quote references and the
    `/` that ends a void element (Skate writes `<meta />`, which a
    browser reads as `<meta>`)."""
    for pattern, canonical in _QUOTE_REFS:
        page = pattern.sub(canonical, page)
    page = re.sub(r"\s*/>", ">", page)
    page = re.sub(r">\s+", ">", page)
    page = re.sub(r"\s+<", "<", page)
    page = re.sub(r"\s+", " ", page)
    return page.strip()


def fetch(url, timeout=5, headers=None):
    request = urllib.request.Request(url, headers=headers or {})
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return response.status, response.headers.get("Content-Type", ""), response.read()
    except urllib.error.HTTPError as err:
        # A 304 (or any other status) is an answer to check, not a failure.
        return err.code, err.headers.get("Content-Type", ""), err.read()


def wait_until_ready(url, timeout=30):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        for proc in _running:
            if proc.poll() is not None:
                raise BenchError(f"the server exited early (status {proc.returncode})")
        try:
            status, _, _ = fetch(url, timeout=2)
            if status == 200:
                return
            last = f"status {status}"
        except (urllib.error.URLError, ConnectionError, OSError) as err:
            last = err
        time.sleep(0.1)
    raise BenchError(f"the server didn't answer {url} within {timeout} s (last error: {last})")


def check_response(url, expected, scenario):
    """Check the stack's answer against the scenario's: its STATUS
    (default 200), CONTENT_TYPE (default text/html, always with utf-8;
    None for no body) and page. A page given as bytes must match exactly;
    one given as text is compared after normalise."""
    wanted_status = getattr(scenario, "STATUS", 200)
    wanted_type = getattr(scenario, "CONTENT_TYPE", "text/html")
    status, content_type, body = fetch(url, headers=getattr(scenario, "REQUEST_HEADERS", None))
    if status != wanted_status:
        raise BenchError(f"expected status {wanted_status}, got {status}")
    if wanted_type and (wanted_type not in content_type or "utf-8" not in content_type.lower()):
        raise BenchError(f"expected Content-Type {wanted_type}; charset=utf-8, got `{content_type}`")
    if isinstance(expected, bytes):
        if body != expected:
            raise BenchError(f"the body differs from the expected one ({len(body)} bytes, expected {len(expected)})")
        return len(body)
    actual = normalise(body.decode("utf-8"))
    wanted = normalise(expected)
    if actual == wanted:
        return len(body)
    # Show where they differ, one tag per line so the diff is readable.
    split = lambda s: s.replace("><", ">\n<").splitlines()  # noqa: E731
    diff = list(difflib.unified_diff(split(wanted), split(actual), "expected", "actual", lineterm="", n=1))
    shown = "\n".join(diff[:30]) + ("\n    ..." if len(diff) > 30 else "")
    raise BenchError(f"the page differs from the expected one:\n{shown}")


# --- Load and memory ------------------------------------------------------


class MemorySampler(threading.Thread):
    """Sum the RSS of every process in the given groups, a few times a second."""

    def __init__(self, groups, interval=0.25):
        super().__init__(daemon=True)
        self.groups = set(groups)
        self.interval = interval
        self.samples = []
        self.processes = 0
        self._stop = threading.Event()

    def run(self):
        while not self._stop.is_set():
            members = group_members(self.groups)
            if members:
                self.samples.append(sum(rss for _, _, rss, _ in members))
                self.processes = max(self.processes, len(members))
            self._stop.wait(self.interval)

    def stop(self):
        self._stop.set()
        self.join()

    def summary(self):
        if not self.samples:
            return {"peak_mib": None, "average_mib": None, "samples": 0, "processes": 0}
        return {
            "peak_mib": round(max(self.samples) / 1024, 1),
            "average_mib": round(sum(self.samples) / len(self.samples) / 1024, 1),
            "samples": len(self.samples),
            "processes": self.processes,
        }


def run_oha(url, *, concurrency, duration=None, requests=None, headers=None):
    args = ["oha", "--no-tui", "--output-format", "json", "-c", str(concurrency)]
    for name, value in (headers or {}).items():
        args += ["-H", f"{name}: {value}"]
    if requests:
        args += ["-n", str(requests)]
    else:
        # Wait for requests in flight at the deadline instead of counting
        # them as errors.
        args += ["-z", duration, "-w"]
    result = subprocess.run(args + [url], capture_output=True, text=True)
    if result.returncode != 0:
        raise BenchError(f"oha failed: {result.stderr.strip()}")
    return json.loads(result.stdout)


def summarise_oha(raw, status=200):
    """oha's results, counting any response but the expected status as an
    error."""
    ms = lambda seconds: None if seconds is None else round(seconds * 1000, 3)  # noqa: E731
    latency = raw.get("latencyPercentiles", {})
    first_byte = raw.get("firstBytePercentiles", {})
    statuses = {int(k): v for k, v in raw.get("statusCodeDistribution", {}).items()}
    errors = sum(raw.get("errorDistribution", {}).values())
    not_ok = sum(v for k, v in statuses.items() if k != status)
    return {
        "requests": sum(statuses.values()) + errors,
        "requests_per_second": round(raw["summary"]["requestsPerSec"], 1),
        "errors": errors + not_ok,
        "error_kinds": raw.get("errorDistribution", {}),
        "status_codes": statuses,
        "latency_ms": {
            "p50": ms(latency.get("p50")),
            "p95": ms(latency.get("p95")),
            "p99": ms(latency.get("p99")),
            "max": ms(raw["summary"].get("slowest")),
        },
        "time_to_first_byte_ms": {
            "p50": ms(first_byte.get("p50")),
            "p95": ms(first_byte.get("p95")),
            "p99": ms(first_byte.get("p99")),
            "max": ms(raw.get("details", {}).get("firstByte", {}).get("slowest")),
        },
    }


# --- Running --------------------------------------------------------------


class Context:
    def __init__(self, scenario, scenario_name, stack, db, files, workers):
        # A scenario can serve another's apps (APP), with other requests.
        app = getattr(scenario, "APP", scenario_name)
        self.app_dir = SCENARIOS_DIR / app / stack.name
        self.work = WORK_DIR / scenario_name
        self.db = db
        self.files = files
        self.workers = workers
        self.log = self.work / f"{stack.name}.log"


def port_in_use(port):
    with socket.socket() as s:
        s.settimeout(0.5)
        return s.connect_ex(("127.0.0.1", port)) == 0


def log_tail(path, lines=15):
    try:
        text = path.read_text(errors="replace").splitlines()
    except FileNotFoundError:
        return ""
    return "\n".join("    | " + line for line in text[-lines:])


def run_stack(scenario, scenario_name, stack, db, files, expected, opts):
    ctx = Context(scenario, scenario_name, stack, db, files, opts.workers)
    headers = getattr(scenario, "REQUEST_HEADERS", None)
    url = f"http://127.0.0.1:{stack.port}{scenario.PATH}"
    result = {"stack": stack.name, "url": url, "workers": opts.workers}
    reason = stack.unavailable(ctx.app_dir)
    if reason:
        print(f"  {stack.name}: skipped: {reason}")
        return {**result, "status": "skipped", "reason": reason}
    print(f"  {stack.name}:")
    try:
        stack.setup(ctx)
        result["versions"] = stack.versions()
        if port_in_use(stack.port):
            raise BenchError(f"port {stack.port} is already in use; stop whatever is listening there")
        ctx.log.parent.mkdir(parents=True, exist_ok=True)
        ctx.log.write_text("")
        stack.start(ctx)
        wait_until_ready(url)
        size = check_response(url, expected, scenario)
        print(f"    response check passed ({size} bytes)")
        result["response_bytes"] = size
        if opts.warmup:
            print(f"    warming up for {opts.warmup}")
            run_oha(url, concurrency=opts.concurrency, duration=opts.warmup, headers=headers)
        load = f"{opts.requests} requests" if opts.requests else opts.duration
        print(f"    load: {load} at concurrency {opts.concurrency}")
        sampler = MemorySampler(p.pid for p in _running)
        sampler.start()
        try:
            raw = run_oha(url, concurrency=opts.concurrency, duration=opts.duration, requests=opts.requests,
                          headers=headers)
        finally:
            sampler.stop()
        result.update(status="ok", **summarise_oha(raw, getattr(scenario, "STATUS", 200)),
                      memory=sampler.summary(), oha=raw)
        print(
            f"    {result['requests_per_second']} req/s, p50 {result['latency_ms']['p50']} ms, "
            f"p99 {result['latency_ms']['p99']} ms, {result['errors']} errors, "
            f"peak RSS {result['memory']['peak_mib']} MiB"
        )
    except BenchError as err:
        print(f"    FAILED: {err}")
        tail = log_tail(ctx.log)
        if tail:
            print(f"    last lines of {ctx.log.relative_to(BENCH_DIR.parent)}:\n{tail}")
        result.update(status="failed", reason=str(err))
    finally:
        try:
            stop_all()
        except BenchError as err:
            print(f"    FAILED to stop cleanly: {err}")
            result.update(status="failed", reason=str(err))
        stack.cleanup(ctx)
    return result


def fmt(value, digits=2):
    if value is None:
        return "-"
    if isinstance(value, float):
        return f"{value:.{digits}f}"
    return str(value)


def summary_table(runs):
    headers = ["scenario", "stack", "req/s", "TTFB p50", "p50", "p95", "p99", "max",
               "errors", "RSS peak", "RSS avg"]
    rows = []
    for run in runs:
        if run["status"] != "ok":
            rows.append([run["scenario"], run["stack"], run["status"].upper()] + [""] * 8)
            continue
        lat, ttfb, mem = run["latency_ms"], run["time_to_first_byte_ms"], run["memory"]
        rows.append([
            run["scenario"], run["stack"], fmt(run["requests_per_second"], 0),
            fmt(ttfb["p50"]), fmt(lat["p50"]), fmt(lat["p95"]), fmt(lat["p99"]), fmt(lat["max"]),
            str(run["errors"]), fmt(mem["peak_mib"], 1), fmt(mem["average_mib"], 1),
        ])
    widths = [max(len(h), *(len(r[i]) for r in rows)) for i, h in enumerate(headers)]
    numeric = set(range(2, len(headers)))

    def line(cells):
        return "  ".join(c.rjust(w) if i in numeric else c.ljust(w) for i, (c, w) in enumerate(zip(cells, widths)))

    out = [line(headers), line(["-" * w for w in widths])]
    out += [line(r) for r in rows]
    out.append("")
    out.append("Latencies are in milliseconds (TTFB: time to first byte; the others to the")
    out.append("last byte). RSS is in MiB, summed over all of a stack's processes.")
    for run in runs:
        if run["status"] != "ok":
            out.append(f"{run['scenario']}/{run['stack']}: {run['reason']}")
    return "\n".join(out)


def parse_args():
    env = os.environ.get
    parser = argparse.ArgumentParser(description="Run the web benchmarks.")
    parser.add_argument("--scenarios", default=env("SCENARIOS"),
                        help="comma-separated scenarios (default: all)")
    parser.add_argument("--stacks", default=env("STACKS") or ",".join(DEFAULT_STACKS),
                        help=f"comma-separated stacks from {', '.join(STACKS)} (default: {','.join(DEFAULT_STACKS)})")
    parser.add_argument("--duration", default=env("DURATION") or "30s",
                        help="how long to apply load, as oha takes it: 30s, 2m (default: 30s)")
    parser.add_argument("--requests", type=int, default=env("REQUESTS"),
                        help="send this many requests instead of running for --duration")
    parser.add_argument("--concurrency", type=int, default=int(env("CONCURRENCY") or 16),
                        help="concurrent connections (default: 16)")
    parser.add_argument("--warmup", default=env("WARMUP") or "5s",
                        help="warm-up time before measuring, 0 for none (default: 5s)")
    parser.add_argument("--workers", type=int, default=int(env("WORKERS") or 4),
                        help="server worker processes per stack (default: 4)")
    parser.add_argument("--list", action="store_true", help="list the scenarios and stacks, then exit")
    opts = parser.parse_args()
    if opts.warmup in ("0", "0s", ""):
        opts.warmup = None
    return opts


def main():
    opts = parse_args()
    if opts.list:
        print("scenarios:", ", ".join(all_scenarios()))
        print("stacks:", ", ".join(STACKS))
        return 0
    scenarios = opts.scenarios.split(",") if opts.scenarios else all_scenarios()
    stacks = [s.strip() for s in opts.stacks.split(",") if s.strip()]
    unknown = [s for s in stacks if s not in STACKS]
    if unknown:
        raise SystemExit(f"error: unknown stack {', '.join(unknown)}; choose from {', '.join(STACKS)}")
    if not shutil.which("oha"):
        raise SystemExit("error: `oha` was not found on PATH. Install it with `brew install oha`.")

    signal.signal(signal.SIGTERM, _on_signal)
    started = datetime.datetime.now().astimezone()
    runs = []
    try:
        for name in scenarios:
            scenario = load_scenario(name)
            print(f"scenario `{name}`")
            db = ensure_database(scenario, name)
            files = ensure_files(scenario, name)
            expected = scenario.expected_page(str(db) if db else None)
            for stack_name in stacks:
                run = run_stack(scenario, name, STACKS[stack_name], db, files, expected, opts)
                runs.append({"scenario": name, **run})
    except KeyboardInterrupt:
        print("\ninterrupted; stopping the servers")
        stop_all()
        return 130

    table = summary_table(runs)
    print()
    print(table)

    RESULTS_DIR.mkdir(exist_ok=True)
    stem = started.strftime("%Y-%m-%dT%H-%M-%S")
    meta = {
        "started": started.isoformat(timespec="seconds"),
        "machine": {
            "system": f"{platform.system()} {platform.release()}",
            "machine": platform.machine(),
            "cpus": os.cpu_count(),
        },
        "commit": subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=BENCH_DIR,
                                 capture_output=True, text=True).stdout.strip(),
        "oha": command_output(["oha", "--version"]),
        "options": {
            "duration": None if opts.requests else opts.duration,
            "requests": opts.requests,
            "concurrency": opts.concurrency,
            "warmup": opts.warmup,
            "workers": opts.workers,
        },
    }
    (RESULTS_DIR / f"{stem}.json").write_text(json.dumps({**meta, "runs": runs}, indent=2) + "\n")
    header = (
        f"Benchmark run {meta['started']} on {meta['machine']['system']} "
        f"({meta['machine']['machine']}, {meta['machine']['cpus']} CPUs), commit {meta['commit']}\n"
        f"load: {f'{opts.requests} requests' if opts.requests else opts.duration}, "
        f"concurrency {opts.concurrency}, warm-up {opts.warmup or 'none'}, {opts.workers} workers per stack\n\n"
    )
    (RESULTS_DIR / f"{stem}.txt").write_text(header + table + "\n")
    print(f"\nresults: {(RESULTS_DIR / stem).relative_to(BENCH_DIR.parent)}.{{json,txt}}")
    return 0 if all(r["status"] != "failed" for r in runs) else 1


if __name__ == "__main__":
    sys.exit(main())
