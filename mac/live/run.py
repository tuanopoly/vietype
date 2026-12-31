#!/usr/bin/python3
"""Live typing suite runner, called by run-suite.sh (which builds, takes the lock
and kills leftovers). Every path is relative to this folder or passed in.

  run.py session <name> --out DIR --bin BIN [--quick] [--tap-args "..."] [--budget S]
  run.py cleanup <name> --out DIR      close what a session opened (idempotent)
  run.py report --out DIR              write DIR/results.md, print the summary,
                                       exit 0 only if every case passed

Sessions: textedit, terminal, safari, chrome, switch. Each opens its own window,
measures the held-key baseline with no tap, starts the tap (with a kill timer),
runs its cases, stops the tap and closes the window. `switch` opens a TextEdit
document and a Chrome page and checks the per-app EN/VI memory and the reset on
an app switch. P2 additions: the TextEdit session ends with a fake wake
(VIETYPE_FAKE_WAKE_S), the Terminal session with a no-echo `Password:` prompt
(a script started by `open`, that only appends each key it reads to a file and
is ended with Ctrl+C; no Return is ever typed), the browser sessions with a
second password case.
"""
import json, os, shlex, signal, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
DRV = os.path.join(HERE, "drv")
PAGE_TITLE = "vietype suite"

# ---------------------------------------------------------------- targets
TARGETS = {
    "textedit":    dict(bundle="com.apple.TextEdit", clear="cmda", kind="text", norm="cap"),
    "terminal":    dict(bundle="com.apple.Terminal", clear="ctrlu", kind="term", norm="rstrip", extra=["--term"]),
    "safari-ta":   dict(bundle="com.apple.Safari", clear="cmda", kind="web", focus="vs-ta"),
    "safari-txt":  dict(bundle="com.apple.Safari", clear="cmda", kind="web", focus="vs-txt"),
    "safari-addr": dict(bundle="com.apple.Safari", clear="cmdl", kind="addr", after="{esc}{esc}"),
    "chrome-ta":   dict(bundle="com.google.Chrome", clear="cmda", kind="web", focus="vs-ta"),
    "chrome-txt":  dict(bundle="com.google.Chrome", clear="cmda", kind="web", focus="vs-txt"),
    "chrome-addr": dict(bundle="com.google.Chrome", clear="cmdl", kind="addr", after="{esc}{esc}"),
    # P2: the no-echo password prompt (results come from the script's file).
    "terminal-pw": dict(bundle="com.apple.Terminal", clear="none", kind="termpw"),
}
APP = {  # session -> process name, app name for open -a
    "textedit": ("TextEdit", "TextEdit"),
    "terminal": ("Terminal", "Terminal"),
    "safari": ("Safari", "Safari"),
    "chrome": ("Google Chrome", "Google Chrome"),
    "switch": ("TextEdit", "TextEdit"),  # and Chrome: see SwitchSession
}
SESSIONS = {
    "textedit": dict(targets=["textedit"], vni=True),
    "terminal": dict(targets=["terminal"]),
    "safari": dict(targets=["safari-ta", "safari-txt", "safari-addr"], fields=True, nofiller="safari-addr"),
    "chrome": dict(targets=["chrome-ta", "chrome-txt", "chrome-addr"], fields=True, nofiller="chrome-addr"),
    "switch": dict(targets=["textedit", "chrome-ta"]),
}
# A long shortcut expansion (P3's report).
LONG_SHORTCUT = "vt=vietype"
LONG_SHORTCUT_CASES = [("vt ", 4), ("ok vt ", 3), ("xin chaof vt ", 2)]
# The no-echo prompt: keys typed into it, and what the script must read
# (exactly the keys: vietype leaves them alone).
PW_PROMPT_CASES = [
    ("tieengs vieejt ", "human"),
    ("w ko dc ", "human"),
    ("dd aa{flip} ", "human"),
    ("Vieejt Nam laf nuwowcs tooi ", "fast"),
]
PW_SCRIPT = """#!/bin/bash
# vietype live suite: a no-echo password prompt. It only appends each key it
# reads to a file; it runs nothing. Ctrl+C ends it.
echo $$ > %(pidf)s
stty -echo
printf 'Password:'
while IFS= read -r -s -n1 c; do printf '%%s' "$c" >> %(keys)s; done
"""
MAIN_WORDS = ["tieengs vieejt ", "hello world ", "I want to hast ", "Vieejt Nam laf nuwowcs tooi ", "ko dc "]
QUICK = ["tieengs vieejt", "hello world", "ko dc", "hold a ~1s"]
HOLD = "{hold:a:1000} "

PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>%s</title>
<style>body{font:16px -apple-system;margin:20px} textarea,input{font:16px Menlo;margin:6px 0;width:520px}</style></head><body>
<!-- spellcheck/autocorrect off so the browser's own autocorrect cannot change typed words -->
<textarea id="vs-ta" rows="4" spellcheck="false" autocorrect="off" autocapitalize="off"></textarea><br>
<input id="vs-txt" type="text" spellcheck="false" autocorrect="off" autocapitalize="off" autocomplete="off"><br>
<input id="vs-pw" type="password" autocomplete="off">
<!-- a readonly input, not a span: Safari's AX tree drops the DOM id of a text-only span -->
<input id="vs-mirror" readonly tabindex="-1" value="PW[]"><br>
<input id="vs-ml" type="text" maxlength="10" spellcheck="false" autocorrect="off" autocomplete="off">
<input id="vs-short" type="text" maxlength="3" spellcheck="false" autocorrect="off" autocomplete="off">
<script>
const pw = document.getElementById('vs-pw'), m = document.getElementById('vs-mirror');
pw.addEventListener('input', () => { m.value = 'PW[' + pw.value + ']'; });
</script></body></html>
"""


# ---------------------------------------------------------------- helpers
def log(*a):
    print(*a, flush=True)


def drv(*a, timeout=60):
    try:
        return subprocess.run([DRV, *a], capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired as e:
        return subprocess.CompletedProcess(e.cmd, 124, e.stdout or "", "drv timeout")


def pid_of(proc):
    r = subprocess.run(["pgrep", "-x", proc], capture_output=True, text=True)
    p = r.stdout.split()
    return p[0] if p else None


def window_titles(pid):
    return [l for l in drv("windows", pid).stdout.splitlines() if l.strip()]


def wait_for(pred, secs, step=0.2):
    t = time.time()
    while time.time() - t < secs:
        v = pred()
        if v:
            return v
        time.sleep(step)
    return None


def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


class Dry:
    """Expected text: mac-proto --dry-run with the same keys (cached)."""

    def __init__(self, binary):
        self.bin, self.cache = binary, {}

    def __call__(self, keys, method="telex", filler=True, env=None):
        k = (keys, method, filler, tuple(sorted((env or {}).items())))
        if k not in self.cache:
            a = [self.bin, "--" + method] + ([] if filler else ["--no-filler"]) + ["--dry-run", keys]
            e = dict(os.environ)
            e.update(env or {})
            out = subprocess.run(a, capture_output=True, text=True, env=e).stdout
            self.cache[k] = out[:-1] if out.endswith("\n") else out
        return self.cache[k]


def main_cases(target, dry, quick):
    """The main typing cases. exp: str, or a rule resolved after the run."""
    kind = TARGETS[target]["kind"]
    c = [dict(name=k.strip(), keys=k, exp=dry(k)) for k in MAIN_WORDS]
    if kind in ("text", "web"):
        for pace in ("human", "fast"):
            c.append(dict(name="tone placement " + pace, keys="em zaayj ", exp="em zậy ", pace=pace))
    c.append(dict(name="flip (double Shift)", keys="tieengs{flip}", exp=dry("tieengs{flip}")))
    c.append(dict(name="toggle off + tieengs", keys="{toggle}tieengs {toggle}", exp=dry("{toggle}tieengs {toggle}")))
    pre, ins = dry("tieeng"), dry("s ")
    if kind == "term":  # Terminal leaves the insertion point at the end.
        c.append(dict(name="click in Terminal", keys="tieeng{click:2}s ", exp=dry("tieengs ")))
    else:  # caret where the click actually landed (AXSelectedTextRange), then dry("s ")
        c.append(dict(name="click mid-word", keys="tieeng{click:2}s ", rule=("click", pre, ins)))
        if kind == "web":
            c.append(dict(name="click at word end", keys="tieeng{click:%d}s " % len(pre),
                          caret=len(pre), exp=dry("tieengs ")))
    c.append(dict(name="left arrow in word", keys="tieeng{left}s ", exp=pre[:-1] + ins + pre[-1:]))
    c.append(dict(name="cmd+z after word", keys="tieengs {cmd+z}", exp=None))  # recorded, not judged
    c.append(dict(name="caps lock VIEEJT", keys="{capslock}VIEEJT {capslock}", exp=dry("VIEEJT ")))
    c.append(dict(name="fast 10ms", keys="Vieejt Nam laf nuwowcs tooi ", pace="fast",
                  exp=dry("Vieejt Nam laf nuwowcs tooi ")))
    c.append(dict(name="hold a ~1s", keys=HOLD, rule=("baseline",)))
    if quick:
        c = [x for x in c if x["name"] in QUICK]
    return c


def strip_completion(target, got, sel):
    """Address bars select their inline completion after the caret: drop it."""
    if TARGETS.get(target, {}).get("kind") != "addr" or not got or not sel or len(sel) != 2:
        return None
    loc, n = sel
    units = got.encode("utf-16-le")
    if n > 0 and 0 <= loc and (loc + n) * 2 == len(units):
        return units[: loc * 2].decode("utf-16-le")
    return None


def verdict(target, exp, got, sel=None):
    if exp is None:
        return "INFO"
    if got is None:
        return "FAIL"
    if got == exp:
        return "PASS"
    if strip_completion(target, got, sel) == exp:
        return "ac"
    norm = TARGETS.get(target, {}).get("norm")
    if norm == "cap" and exp and got == exp[:1].upper() + exp[1:]:
        return "cap"
    if norm == "rstrip" and got.rstrip(" ") == exp.rstrip(" "):
        return "t"
    return "FAIL"


# ---------------------------------------------------------------- session
class Session:
    def __init__(self, name, out, binary, quick, tap_args, budget):
        self.name, self.out, self.bin, self.quick = name, out, binary, quick
        self.tap_args, self.budget = tap_args, budget
        self.t0 = time.time()
        self.dry = Dry(binary)
        self.kind = name  # which app: stays when a SwitchSession renames it
        self.proc, self.app = APP[name]
        self.pid = None
        self.tap = None
        self.watch = None
        self.tapmode = None
        self.baseline = {}
        self.state_path = os.path.join(out, ".state-%s.json" % name)
        self.state = dict(session=name, kind=name, proc=self.proc, title=None, quit=False, tmp=None, tap_pid=None)
        self.focused_target = None
        self.log_offset = 0

    # -- state for cleanup after a crash
    def save(self):
        with open(self.state_path, "w") as f:
            json.dump(self.state, f)

    def left(self):
        return self.budget - (time.time() - self.t0)

    # -- tap
    def tap_log(self):
        return os.path.join(self.out, "tap-%s.log" % self.name)

    def log_since_start(self):
        """The tap log written since the last start_tap."""
        try:
            with open(self.tap_log(), encoding="utf-8", errors="replace") as f:
                f.seek(self.log_offset)
                return f.read()
        except OSError:
            return ""

    def start_tap(self, method="telex", filler=True, env=None, extra=()):
        self.stop_tap()
        args = [self.bin, "--" + method] + ([] if filler else ["--no-filler"]) + self.tap_args + list(extra) + ["--run"]
        logf = open(self.tap_log(), "a")
        envs = " ".join("%s=%s" % kv for kv in (env or {}).items())
        logf.write("=== %s %s%s\n" % (time.strftime("%H:%M:%S"), " ".join(args[1:]), " (" + envs + ")" if envs else ""))
        logf.flush()
        self.log_offset = logf.tell()
        e = dict(os.environ)
        e.update(env or {})
        self.tap = subprocess.Popen(args, stdout=logf, stderr=logf, start_new_session=True, env=e)
        # Kill timer: the tap never outlives the session budget.
        secs = max(5, int(self.left()) + 15)
        self.watch = subprocess.Popen(["/bin/sh", "-c", "sleep %d; kill %d 2>/dev/null" % (secs, self.tap.pid)],
                                      start_new_session=True)
        self.state["tap_pid"] = self.tap.pid
        self.save()
        time.sleep(0.8)
        if self.tap.poll() is not None:
            raise RuntimeError("tap exited at start (rc %s); see tap-%s.log" % (self.tap.returncode, self.name))
        self.tapmode = (method, filler)
        log("  tap started: %s (pid %d, kill timer %ds)" % (" ".join(args[1:]), self.tap.pid, secs))

    def stop_tap(self):
        if self.tap and self.tap.poll() is None:
            self.tap.terminate()
            try:
                self.tap.wait(3)
            except subprocess.TimeoutExpired:
                self.tap.kill()
                self.tap.wait()
        if self.watch and self.watch.poll() is None:
            os.killpg(self.watch.pid, signal.SIGTERM)
        self.tap = self.watch = None
        self.tapmode = None
        self.state["tap_pid"] = None
        self.save()

    # -- windows
    def open_window(self):
        was_running = pid_of(self.proc) is not None
        tmp = tempfile.mkdtemp(prefix="vietype-suite-")
        self.state["tmp"] = tmp
        self.save()
        if self.kind == "textedit":
            path = os.path.join(tmp, "vietype-suite-%d.txt" % os.getpid())
            open(path, "w").close()
            self.state["title"] = os.path.basename(path)
            self.state["quit"] = not was_running
            self.save()
            subprocess.run(["open", "-a", self.app, path], check=True)
        elif self.kind == "terminal":
            if was_running and window_titles(pid_of(self.proc)):
                raise RuntimeError("Terminal already has windows; not touching them (close them and rerun)")
            self.state["title"] = ""  # we own every Terminal window
            self.state["quit"] = True
            self.save()
            subprocess.run(["open", "-a", self.app], check=True)
        else:
            title = "%s %d" % (PAGE_TITLE, os.getpid())
            path = os.path.join(tmp, "suite.html")
            with open(path, "w") as f:
                f.write(PAGE % title)
            self.state["title"] = title
            self.save()
            subprocess.run(["open", "-a", self.app, path], check=True)
        self.pid = wait_for(lambda: pid_of(self.proc), 15)
        if not self.pid:
            raise RuntimeError("%s did not start" % self.app)
        title = self.state["title"]
        if not wait_for(lambda: [t for t in window_titles(self.pid) if title in t], 15):
            raise RuntimeError("no %s window titled %r" % (self.app, title))
        self.raise_window()
        if self.kind == "chrome":
            # The window title can appear before Chrome publishes the page to AX.
            drv("manual", self.pid)
            if not wait_for(lambda: drv("readid", self.pid, "vs-ta", timeout=2).returncode == 0, 8):
                raise RuntimeError("Chrome did not expose the test field")
        time.sleep(0.5)

    def raise_window(self):
        subprocess.run(["open", "-a", self.app])  # activates; with no file it opens nothing new
        time.sleep(0.3)
        title = self.state["title"]
        if title:
            r = drv("raise", self.pid, title)
            if "notfound" in r.stdout:
                raise RuntimeError("lost the %s window %r" % (self.app, title))
        bundle = TARGETS[SESSIONS[self.kind]["targets"][0]]["bundle"]
        ok = wait_for(lambda: json.loads(drv("front").stdout or "{}").get("bundle") == bundle, 5)
        if not ok:
            raise RuntimeError("%s is not frontmost" % self.app)
        self.focused_target = None

    def focus(self, target, domid=None):
        t = TARGETS[target]
        domid = domid or t.get("focus")
        if domid:
            r = drv("focusid", self.pid, domid)
            if "focused=%s" % domid not in r.stdout:
                self.raise_window()
                r = drv("focusid", self.pid, domid)
                if "focused=%s" % domid not in r.stdout:
                    raise RuntimeError("could not focus #%s: %s" % (domid, r.stdout.strip()))
        self.focused_target = (target, domid)

    # -- one case
    def run_case(self, target, case, tag, method="telex", filler=True, readid=None, domid=None):
        if self.left() < 8:
            raise RuntimeError("session time budget used up")
        t = TARGETS[target]
        if self.focused_target != (target, domid or t.get("focus")):
            self.focus(target, domid)
        exp = case.get("exp")
        rule = case.get("rule")
        if rule and rule[0] == "baseline":
            exp = self.baseline.get(target)
        pace = case.get("pace", "human")
        a = ["type", "--expect-bundle", t["bundle"], "--clear", case.get("clear", t["clear"]), "--pace", pace] + t.get("extra", [])
        if exp is not None and not readid:
            a += ["--expect", exp]
            if t.get("norm"):
                a += ["--norm", t["norm"]]
        if t.get("after"):
            a += ["--after", t["after"]]
        a.append(case["keys"])
        edits0 = self.log_since_start().count("\nedit: ") if case.get("en") else 0
        r = drv(*a)
        try:
            res = json.loads(r.stdout.strip().splitlines()[-1])
        except Exception:
            res = {"error": (r.stdout + r.stderr).strip() or "drv rc %d" % r.returncode}
        got = res.get("got")
        note = ""
        if rule and rule[0] == "click":
            _, pre, ins = rule
            pos = res.get("click_caret", -1)
            if isinstance(pos, int) and 0 < pos < len(pre):
                exp = pre[:pos] + ins + pre[pos:]
                if pos != 2:
                    note = "click landed at %d, not 2 (AXBoundsForRange)" % pos
            else:
                note = "click missed word interior (caret %s)" % pos
                res["error"] = note
        if "caret" in case and res.get("click_caret") != case["caret"]:
            note = "click missed word end (caret %s)" % res.get("click_caret")
            res["error"] = note
        if rule and rule[0] == "baseline":
            note = "expected = same keys with no tap"
        if readid:
            time.sleep(0.3)
            res["field_value"] = got
            rr = drv("readid", self.pid, readid)
            try:
                got = json.loads(rr.stdout.strip())
            except Exception:
                got = None
        if case.get("readfile"):
            time.sleep(0.3)
            res["field_value"] = got
            try:
                with open(case["readfile"], encoding="utf-8", errors="replace") as f:
                    got = f.read()
            except OSError:
                got = ""
        v = verdict(target, exp, got, None if (readid or case.get("readfile")) else res.get("sel")) if "error" not in res else "FAIL"
        if case.get("en") and v == "FAIL" and "error" not in res:
            # EN in TextEdit: with vietype off, TextEdit's own autocorrect may
            # change the typed word (tieengs -> Teens, vieejt -> viert). What
            # counts is that vietype posted no edit during the case.
            time.sleep(0.2)
            edits = self.log_since_start().count("\nedit: ") - edits0
            if edits == 0:
                v = "noedit"
                note = "TextEdit autocorrect changed the text; vietype posted 0 edits"
        note = (note + " " + case.get("note", "")).strip()
        rec = self.record(target, tag, case["name"], case["keys"], exp, got, v, method=method, filler=filler, pace=pace,
                          lag_ms=res.get("lag_ms"), type_ms=res.get("type_ms"), sel=res.get("sel"), note=note,
                          error=res.get("error"), drv_stderr=r.stderr.strip())
        if r.returncode == 9 or "ABORT" in r.stderr:
            raise RuntimeError("wrong app in front: " + r.stderr.strip())
        time.sleep(0.3)
        return rec

    def record(self, target, tag, name, keys, exp, got, v, method="telex", filler=True, pace="human", lag_ms=None,
               type_ms=None, sel=None, note="", error=None, drv_stderr=""):
        rec = dict(session=self.name, target=target, tag=tag, method=method, filler=filler, case=name,
                   keys=keys, pace=pace, expected=exp, got=got, verdict=v,
                   passed=v in ("PASS", "cap", "t", "ac", "noedit"), lag_ms=lag_ms, type_ms=type_ms,
                   sel=sel, note=note, error=error, drv_stderr=drv_stderr,
                   ts=time.strftime("%H:%M:%S"))
        with open(os.path.join(self.out, "results.jsonl"), "a") as f:
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")
        log("  %-4s %-12s %-28s exp=%r got=%r lag=%s %s" % (v, target, name, exp, got, lag_ms, note))
        return rec

    def measure_baseline(self, target):
        """Held key with no tap: what the app itself makes of the repeats."""
        t = TARGETS[target]
        if self.focused_target != (target, t.get("focus")):
            self.focus(target)
        a = ["type", "--expect-bundle", t["bundle"], "--clear", t["clear"]] + t.get("extra", [])
        if t.get("after"):
            a += ["--after", t["after"]]
        r = drv(*(a + [HOLD]))
        try:
            got = json.loads(r.stdout.strip().splitlines()[-1]).get("got")
        except Exception:
            got = None
        self.baseline[target] = got
        log("  baseline (no tap) %-12s hold a ~1s -> %r" % (target, got))
        time.sleep(0.3)

    # -- the whole session
    def run(self):
        cfg = SESSIONS[self.kind]
        log("== session %s (%s)" % (self.name, "quick" if self.quick else "full"))
        self.open_window()
        targets = cfg["targets"][:1] if self.quick else cfg["targets"]
        for tg in targets:
            self.measure_baseline(tg)
        self.start_tap()
        for tg in targets:
            for c in main_cases(tg, self.dry, self.quick):
                self.run_case(tg, c, "main")
        if self.quick:
            return
        if cfg.get("fields"):
            tg = targets[0]
            pw = dict(name="password tieengs123", keys="tieengs123 ", exp="PW[tieengs123 ]")
            self.run_case(tg, pw, "password", readid="vs-mirror", domid="vs-pw")
            # P2: a word that is an edit without backspaces (w), one whose
            # edit has them (dd), and a shortcut (ko).
            pw2 = dict(name="password wddw ko", keys="wddw ko ", exp="PW[wddw ko ]")
            self.run_case(tg, pw2, "password", readid="vs-mirror", domid="vs-pw")
            # Leave the password field empty so closing the window asks nothing.
            drv("type", "--expect-bundle", TARGETS[tg]["bundle"], "--clear", "cmda", "")
            for k in ["abcdefghitieengs", "abcdefgh tieengs", "abcdefg tieengs"]:
                ml = dict(name="maxlength " + k, keys=k, exp=self.dry(k)[:10])
                self.run_case(tg, ml, "maxlength", domid="vs-ml")
            # Same short field as the Windows real-window suite. A dropped
            # letter must not cause a later edit to delete the start of a word.
            for k, expected in [("toois", "tối"), ("vieetj", "viê"), ("nguoiwf", "ngu"),
                                ("ddi", "đi"), ("tas", "tá")]:
                ml = dict(name="maxlength 3 " + k, keys=k, exp=expected)
                self.run_case(tg, ml, "maxlength", domid="vs-short")
        if cfg.get("nofiller"):
            tg = cfg["nofiller"]
            self.start_tap(filler=False)
            for k in ["tieengs vieejt ", "hello world ", "Vieejt Nam laf nuwowcs tooi "]:
                self.run_case(tg, dict(name="no-filler " + k.strip(), keys=k, exp=self.dry(k, filler=False)),
                              "no-filler", filler=False)
        if cfg.get("vni"):
            self.start_tap(method="vni")
            for k in ["tie61ng vie65t ", "d9i ho5c "]:
                self.run_case("textedit", dict(name="vni " + k.strip(), keys=k, exp=self.dry(k, method="vni")),
                              "vni", method="vni")
        if self.kind == "textedit":
            self.run_long_shortcut()
            self.run_wake()
        if self.kind == "terminal":
            self.run_password_prompt()

    def run_long_shortcut(self):
        """P2 (from P3): a shortcut with a long text (`vt = vietype`, given
        through VIETYPE_TEST_SHORTCUTS) at the start of the document and
        mid-sentence, several times: P3 saw `Vwietype` in TextEdit."""
        env = {"VIETYPE_TEST_SHORTCUTS": LONG_SHORTCUT}
        self.start_tap(env=env)
        for keys, n in LONG_SHORTCUT_CASES:
            for i in range(n):
                self.run_case("textedit", dict(name="shortcut %s #%d" % (keys.strip(), i + 1), keys=keys,
                                               exp=self.dry(keys, env=env)), "shortcut")

    def run_wake(self):
        """P2: a fake NSWorkspaceDidWakeNotification (posted inside the tap's
        own process) must re-create the tap, and typing must go on working."""
        self.start_tap(env={"VIETYPE_FAKE_WAKE_S": "2"})
        line = wait_for(lambda: [l for l in self.log_since_start().splitlines() if "DidWake:" in l], 10)
        got = line[0].split("DidWake: ", 1)[1] if line else None
        self.record("textedit", "wake", "fake wake re-creates the tap", "(VIETYPE_FAKE_WAKE_S=2)", "tap re-created",
                    got, "PASS" if got == "tap re-created" else "FAIL", note="from the tap log")
        for k, pace in [("tieengs vieejt ", "human"), ("ko dc ", "human"), ("Vieejt Nam laf nuwowcs tooi ", "fast")]:
            self.run_case("textedit", dict(name="after wake " + k.strip(), keys=k, exp=self.dry(k), pace=pace), "wake")

    def run_password_prompt(self):
        """P2: a no-echo `Password:` prompt in Terminal (like sudo or ssh with
        Secure Keyboard Entry off): vietype must leave every key alone. The
        script is started by `open` (nothing is typed to start it), reads one
        key at a time into a file and is ended with Ctrl+C."""
        tmp = self.state["tmp"]
        keys = os.path.join(tmp, "pw-keys.txt")
        pidf = os.path.join(tmp, "pw.pid")
        script = os.path.join(tmp, "vietype-pw-%d.command" % os.getpid())
        with open(script, "w") as f:
            f.write(PW_SCRIPT % dict(pidf=shlex.quote(pidf), keys=shlex.quote(keys)))
        os.chmod(script, 0o700)
        self.state["pw_pidfile"] = pidf
        self.save()
        subprocess.run(["open", "-a", self.app, script], check=True)
        pid = wait_for(lambda: open(pidf).read().strip() if os.path.exists(pidf) else None, 10)
        if not pid:
            raise RuntimeError("the password prompt script did not start")
        bundle = TARGETS["terminal-pw"]["bundle"]
        if not wait_for(lambda: json.loads(drv("front").stdout or "{}").get("bundle") == bundle, 5):
            raise RuntimeError("Terminal is not frontmost after opening the prompt")
        # Wait until the prompt is on screen: the text before the caret ends with it.
        wait_for(lambda: "Password:" in (json.loads(drv("read").stdout or "{}").get("value") or ""), 5)
        time.sleep(0.5)
        self.focused_target = ("terminal-pw", None)
        before = len([l for l in self.log_since_start().splitlines() if "password prompt" in l])
        for k, pace in PW_PROMPT_CASES:
            open(keys, "w").close()
            exp = k.replace("{flip}", "")
            self.run_case("terminal-pw", dict(name="no-echo prompt " + k.strip(), keys=k, exp=exp, pace=pace,
                                              readfile=keys), "password")
        hits = len([l for l in self.log_since_start().splitlines() if "password prompt" in l]) - before
        log("  password prompt: %d edits left alone by the terminal rule" % hits)
        # Control (recorded, not judged): with --no-ax there is no probe, so no
        # prompt rule, and vietype edits the hidden keys.
        self.start_tap(extra=["--no-ax"])
        open(keys, "w").close()
        self.run_case("terminal-pw", dict(name="control: --no-ax w ko", keys="w ko ", exp=None, readfile=keys,
                                          note="no prompt rule without AX"), "password")
        self.stop_tap()
        drv("key", "--expect-bundle", bundle, "{ctrl+c}")
        gone = wait_for(lambda: not pid_alive(int(pid)), 5)
        self.record("terminal-pw", "password", "Ctrl+C ends the prompt script", "{ctrl+c}", "ended",
                    "ended" if gone else "still running", "PASS" if gone else "FAIL",
                    note="%d edits dropped by the prompt rule (tap log)" % hits)
        if not gone:
            os.kill(int(pid), signal.SIGTERM)


def cleanup(name, out):
    """Stop the tap, empty and close our windows, quit what we started."""
    if name == "switch":
        for sub in ("switch-te", "switch-ch"):
            cleanup_state(os.path.join(out, ".state-%s.json" % sub), out)
        return
    cleanup_state(os.path.join(out, ".state-%s.json" % name), out)


def cleanup_state(path, out):
    if not os.path.exists(path):
        return
    st = json.load(open(path))
    name = st.get("session", "?")
    kind = st.get("kind", name)
    msgs = []
    tp = st.get("tap_pid")
    if tp:
        try:
            os.kill(tp, signal.SIGTERM)
            msgs.append("killed tap %d" % tp)
        except ProcessLookupError:
            pass
    drv("caps", "off")
    # The Terminal password prompt script (ours): never leave it running.
    pf = st.get("pw_pidfile")
    if pf and os.path.exists(pf):
        try:
            ppid = int(open(pf).read().strip())
            if pid_alive(ppid):
                os.kill(ppid, signal.SIGTERM)
                msgs.append("stopped prompt script %d" % ppid)
        except (ValueError, OSError):
            pass
    pid = pid_of(st["proc"])
    title = st.get("title")
    if pid and title is not None:
        bundle = TARGETS[SESSIONS[kind]["targets"][0]]["bundle"]
        if kind == "textedit":
            if [t for t in window_titles(pid) if title in t]:
                drv("raise", pid, title)
                drv("key", "--expect-bundle", bundle, "{esc}{cmd+a}{cmd+a}{bs}{cmd+s}")
                time.sleep(0.5)
                msgs.append("closewin: " + drv("closewin", pid, title).stdout.strip())
        elif kind == "terminal":
            subprocess.run(["open", "-a", "Terminal"])
            time.sleep(0.3)
            drv("key", "--expect-bundle", bundle, "{ctrl+u}")
        else:
            msgs.append("closewin: " + drv("closewin", pid, title).stdout.strip())
        if st.get("quit"):
            menu = {"textedit": ("TextEdit", "Quit TextEdit"), "terminal": ("Terminal", "Quit Terminal")}.get(kind)
            if menu:
                time.sleep(0.3)
                drv("menu", pid, *menu)
                gone = wait_for(lambda: pid_of(st["proc"]) is None, 5)
                msgs.append("quit %s: %s" % (st["proc"], "ok" if gone else "STILL RUNNING"))
        elif pid:
            left = [t for t in window_titles(pid) if title and title in t]
            if left:
                msgs.append("WINDOW STILL OPEN: %r" % left)
    tmp = st.get("tmp")
    if tmp and os.path.isdir(tmp) and os.path.basename(tmp).startswith("vietype-suite-"):
        for f in os.listdir(tmp):
            os.remove(os.path.join(tmp, f))
        os.rmdir(tmp)
        msgs.append("removed " + tmp)
    os.remove(path)
    log("  cleanup %s: %s" % (name, "; ".join(msgs) or "nothing to do"))
    bad = [m for m in msgs if any(w in m for w in ("stillopen", "notfront", "STILL"))]
    if bad:
        with open(os.path.join(out, "errors.txt"), "a") as f:
            f.write("%s cleanup: %s\n" % (name, "; ".join(bad)))


class SwitchSession:
    """P2: per-app EN/VI memory and the composer reset on an app switch.
    One tap; a TextEdit document and a Chrome page, raised in turn (by `open`
    and AX, so no key or click reaches the tap between apps)."""

    def __init__(self, out, binary, budget, tap_args):
        self.name = "switch"
        self.te = Session("textedit", out, binary, False, tap_args, budget)
        self.ch = Session("chrome", out, binary, False, tap_args, budget)
        for sub, tag in ((self.te, "switch-te"), (self.ch, "switch-ch")):
            sub.name = "switch"  # results, tap log and state belong to this session
            sub.state["session"] = tag
            sub.state_path = os.path.join(out, ".state-%s.json" % tag)
        self.ch.t0 = self.te.t0
        self.ch.log_since_start = self.te.log_since_start  # one tap, one log

    def stop_tap(self):
        self.te.stop_tap()

    def run(self):
        log("== session switch (TextEdit and Chrome)")
        te, ch = self.te, self.ch
        te.open_window()
        ch.open_window()
        te.raise_window()
        te.start_tap()
        vi = te.dry
        steps = [
            # Not "tieengs" alone: with vietype off, TextEdit's own autocorrect
            # may turn it into "Teens" (seen in phase 2 and here).
            (te, "TextEdit: EN by Ctrl+Shift", "{toggle}vieejt nam ", "vieejt nam "),
            (ch, "Chrome: new app keeps EN", "tieengs ", "tieengs "),
            (ch, "Chrome: VI by Ctrl+Shift", "{toggle}tieengs ", vi("tieengs ")),
            (te, "TextEdit again: EN restored", "nam vieejt ", "nam vieejt "),
            (ch, "Chrome again: VI restored", "tieengs vieejt ", vi("tieengs vieejt ")),
            (te, "TextEdit third time: EN", "vieejt ", "vieejt "),
            (ch, "Chrome third time: VI", "vieejt ", vi("vieejt ")),
        ]
        for sess, name, keys, exp in steps:
            sess.raise_window()
            time.sleep(0.3)
            tg = "textedit" if sess is te else "chrome-ta"
            sess.run_case(tg, dict(name=name, keys=keys, exp=exp, en=sess is te), "switch")
        # The hook discards the old app's history. It can still pick up the
        # word at the new caret. Give each window a different unfinished word.
        te.raise_window()
        te.run_case("textedit", dict(name="TextEdit starts its word", keys="{toggle}dduowc",
                                     exp=vi("dduowc")), "switch")
        ch.raise_window()
        ch.run_case("chrome-ta", dict(name="word before a switch", keys="tiee", exp=vi("tiee")), "switch")
        te.raise_window()
        time.sleep(0.5)
        ch.raise_window()
        time.sleep(0.3)
        ch.focused_target = ("chrome-ta", "vs-ta")  # no refocus: it would not reset, but keep it exact
        ch.run_case("chrome-ta", dict(name="Chrome resumes its word", keys="ngs ", clear="none",
                                      exp=vi("tieengs ")), "switch")
        te.raise_window()
        te.run_case("textedit", dict(name="TextEdit resumes its word", keys="j ", clear="none",
                                     exp=vi("dduowcj ")), "switch")


# ---------------------------------------------------------------- report
def esc(s):
    if s is None:
        return "–"
    return "`" + s.replace("\n", "⏎").replace("`", "'").replace("|", "\\|") + "`"


def report(out):
    recs = []
    p = os.path.join(out, "results.jsonl")
    if os.path.exists(p):
        recs = [json.loads(l) for l in open(p) if l.strip()]
    errs = []
    pe = os.path.join(out, "errors.txt")
    if os.path.exists(pe):
        errs = [l.rstrip("\n") for l in open(pe) if l.strip()]
    judged = [r for r in recs if r["verdict"] != "INFO"]
    fails = [r for r in judged if not r["passed"]]
    counts = {}
    for r in recs:
        counts[r["verdict"]] = counts.get(r["verdict"], 0) + 1
    lags = sorted(r["lag_ms"] for r in recs if r["passed"] and isinstance(r.get("lag_ms"), int))
    L = []
    L.append("# vietype live suite: %s" % time.strftime("%Y-%m-%d %H:%M"))
    meta = {}
    pm = os.path.join(out, "meta.json")
    if os.path.exists(pm):
        meta = json.load(open(pm))
    if meta:
        L.append("")
        L.append("- code: `%s` (%s)" % (meta.get("commit", "?"), meta.get("tree", "?")))
        L.append("- options: %s" % (meta.get("options") or "full"))
        if meta.get("runtime_s"):
            L.append("- runtime: %.0f s, of which %.0f s waiting for the lock and %.0f s holding it (per lock: %s)" % (
                meta["runtime_s"], meta.get("lock_wait_s", 0), meta.get("lock_held_s", 0), meta.get("sessions", "")))
    L.append("")
    L.append("**%d judged cases: %d passed, %d failed** (%s); %d recorded only (INFO)." % (
        len(judged), len(judged) - len(fails), len(fails),
        ", ".join("%s %d" % (k, v) for k, v in sorted(counts.items()) if k != "INFO"), counts.get("INFO", 0)))
    if errs:
        L.append("")
        L.append("**Session errors (count as failures):**")
        L += ["- " + e for e in errs]
    if lags:
        L.append("")
        L.append("Latency, last key to final text, passing cases: median %d ms, max %d ms." % (
            lags[len(lags) // 2], lags[-1]))
    L.append("")
    L.append("Latency (lag ms) is the time from the last posted key until the field showed the expected text, polled "
             "every 10 ms; for a failing case it is the time of the last change (0 = already final at the last key).")
    L.append("")
    L.append("Verdicts: PASS = exact match with `--dry-run`; cap = TextEdit capitalized the first letter "
             "(its own auto-capitalization, normalized); t = Terminal kept trailing blanks after Ctrl+U "
             "(compared with trailing blanks stripped); ac = an address bar showed the typed text plus its own inline "
             "completion, selected after the caret (compared without the selected part); noedit = an EN step in TextEdit whose text TextEdit's own autocorrect changed, while vietype posted no edit (tap log); INFO = recorded, not judged (Cmd+Z, controls). cap, t, ac and noedit count as passes.")
    L.append("")
    L.append("Expected text: `--dry-run` with the same keys. Click mid-word: the caret where the click actually "
             "landed (AXSelectedTextRange) with dry(\"s \") inserted there. A click at the end or in Terminal "
             "reopens the existing word. Left arrow: dry(\"tieeng\") with "
             "dry(\"s \") before its last letter. Held key: the same keys typed with no tap at the start of the "
             "session. The 10-character fields use the first 10 characters of the dry run. The 3-character "
             "fields use the Windows test cases. Web fields have spellcheck and "
             "autocorrect off.")
    # matrix of the main cases
    main = [r for r in recs if r["tag"] == "main"]
    tcols = [t for t in TARGETS if any(r["target"] == t for r in main)]
    rows = []
    for r in main:
        if r["case"] not in rows:
            rows.append(r["case"])
    if main:
        L.append("")
        L.append("## Phase 2 cases")
        L.append("")
        L.append("| case | expected (dry run) | " + " | ".join(tcols) + " |")
        L.append("|---|---|" + "---|" * len(tcols))
        for c in rows:
            cells, exps = [], []
            for t in tcols:
                m = [r for r in main if r["target"] == t and r["case"] == c]
                if not m:
                    cells.append("")
                    continue
                r = m[-1]
                if r["expected"] not in exps:
                    exps.append(r["expected"])
                if r["verdict"] in ("PASS", "cap", "t", "ac", "noedit"):
                    cells.append(r["verdict"])
                elif r["verdict"] == "INFO":
                    cells.append("INFO " + esc(r["got"]))
                else:
                    cells.append("**FAIL** " + esc(r["got"]))
            ex = " / ".join(esc(e) for e in exps if e is not None) or "–"
            if c == "hold a ~1s":
                ex = "no-tap baseline"
            L.append("| %s | %s | %s |" % (c, ex, " | ".join(cells)))
    other = [r for r in recs if r["tag"] != "main"]
    if other:
        L.append("")
        L.append("## Other fields and passes")
        L.append("")
        L.append("| target | pass | case | expected | got | verdict | lag ms |")
        L.append("|---|---|---|---|---|---|---|")
        for r in other:
            L.append("| %s | %s | %s | %s | %s | %s | %s |" % (r["target"], r["tag"], r["case"], esc(r["expected"]),
                                                              esc(r["got"]), r["verdict"], r.get("lag_ms")))
    L.append("")
    L.append("## Every case")
    L.append("")
    L.append("| session | target | pass | case | keys | expected | got | verdict | lag ms | note |")
    L.append("|---|---|---|---|---|---|---|---|---|---|")
    for r in recs:
        L.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            r["session"], r["target"], r["tag"], r["case"], esc(r["keys"]), esc(r["expected"]), esc(r["got"]),
            r["verdict"], r.get("lag_ms"), (r.get("note") or "") + (" " + r["error"] if r.get("error") else "")))
    with open(os.path.join(out, "results.md"), "w") as f:
        f.write("\n".join(L) + "\n")
    # console summary
    log("")
    log("SUMMARY: %d judged, %d passed, %d failed, %d info%s" % (
        len(judged), len(judged) - len(fails), len(fails), counts.get("INFO", 0),
        ", %d session errors" % len(errs) if errs else ""))
    for r in fails:
        log("  FAIL %-12s %-10s %-28s exp=%r got=%r" % (r["target"], r["tag"], r["case"], r["expected"], r["got"]))
    for e in errs:
        log("  ERROR " + e)
    log("report: " + os.path.join(out, "results.md"))
    return 0 if (recs and not fails and not errs) else 1


# ---------------------------------------------------------------- main
def main():
    argv = sys.argv[1:]
    if not argv:
        print(__doc__)
        return 2
    cmd = argv.pop(0)
    name = argv.pop(0) if cmd in ("session", "cleanup") else None
    out, binary, quick, tap_args, budget = None, None, False, ["-v"], 660
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--out":
            i += 1; out = os.path.abspath(argv[i])
        elif a == "--bin":
            i += 1; binary = os.path.abspath(argv[i])
        elif a == "--quick":
            quick = True
        elif a == "--tap-args":
            i += 1; tap_args = shlex.split(argv[i])
        elif a == "--budget":
            i += 1; budget = float(argv[i])
        else:
            print("unknown argument " + a); return 2
        i += 1
    if not out:
        print("--out is required"); return 2
    os.makedirs(out, exist_ok=True)
    if cmd == "report":
        return report(out)
    if name not in SESSIONS:
        print("unknown session %r" % name); return 2
    if cmd == "cleanup":
        cleanup(name, out)
        return 0
    if name == "switch":
        s = SwitchSession(out, binary, budget, tap_args)
    else:
        s = Session(name, out, binary, quick, tap_args, budget)

    def on_term(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, on_term)
    rc = 0
    try:
        s.run()
    except (Exception, KeyboardInterrupt) as e:
        msg = "%s: %s" % (name, e if str(e) else type(e).__name__)
        log("  SESSION ERROR " + msg)
        with open(os.path.join(out, "errors.txt"), "a") as f:
            f.write(msg + "\n")
        rc = 1
    finally:
        s.stop_tap()
        cleanup(name, out)
    log("== session %s done in %.0f s" % (name, time.time() - (s.te.t0 if name == "switch" else s.t0)))
    return rc


if __name__ == "__main__":
    sys.exit(main())
