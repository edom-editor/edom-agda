#!/usr/bin/env python3
"""Record an `agda --interaction` session for edom-agda's fixtures.

usage: record.py PROGRAM SCENARIO OUTDIR [ARG...]

Runs PROGRAM --interaction ARG... in a fresh directory (ragda's `--rich-messages` for the
`rich` scenario), writes the scenario's files there, sends
its commands (as agda2-mode would: IOTCM FILE LEVEL Indirect (CMD)), and writes
  OUTDIR/SCENARIO.out   Agda's standard output, prompts included, paths made /proj, the
                        temporary files' directory made @TMP@
  OUTDIR/SCENARIO.in    the lines sent, paths made /proj
A step's `files` ({NAME: TEXT}) are written into the directory before it: the modules
the file imports.
  OUTDIR/SCENARIO.hl    each highlighting file Agda named: NAME TAB CONTENT, one a line
The temporary files are deleted after they are copied, as agda2-mode deletes them.
"""
import os, re, select, shutil, subprocess, sys, tempfile, time

PROMPT = b"Agda2> "


def haskell_quote(s):
    out = ['"']
    for c in s:
        if c == '"':
            out.append('\\"')
        elif c == '\\':
            out.append('\\\\')
        elif c == '\n':
            out.append('\\n')
        elif ord(c) < 128:
            out.append(c)
        else:
            out.append('\\x%x\\&' % ord(c))
    out.append('"')
    return ''.join(out)


def holes(text):
    return [(m.start(), m.end()) for m in re.finditer(r"\{!.*?!\}", text, re.S)]


def pn(text, i):
    line = text.count('\n', 0, i)
    col = i - (text.rfind('\n', 0, i) + 1)
    return f"(Pn () {i + 1} {line + 1} {col + 1})"


def rng(path, text, k):
    s, e = holes(text)[k]
    return (f"(intervalsToRange (Just (mkAbsolute {haskell_quote(path)})) "
            f"[Interval () {pn(text, s + 2)} {pn(text, e - 2)}])")


def goal_text(text, k):
    s, e = holes(text)[k]
    return text[s + 2:e - 2]


class Session:
    def __init__(self, program, dirname, args=()):
        self.dir = dirname
        self.p = subprocess.Popen([program, "--interaction", *args], cwd=dirname,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE)
        self.out = bytearray()
        self.sent = []
        self.files = []
        self.read_until_prompt(first=True)

    def read_until_prompt(self, first=False, timeout=300):
        got = bytearray()
        end = time.time() + timeout
        fd = self.p.stdout.fileno()
        while True:
            if (first and got == PROMPT) or got.endswith(b"\n" + PROMPT):
                break
            r, _, _ = select.select([fd], [], [], max(0, end - time.time()))
            if not r:
                raise SystemExit(f"timed out; got {bytes(got)[-500:]!r}")
            chunk = os.read(fd, 65536)
            if not chunk:
                raise SystemExit(f"Agda ended; got {bytes(got)[-500:]!r}; stderr "
                                 f"{self.p.stderr.read()[-2000:]!r}")
            got += chunk
        self.out += got
        for m in re.finditer(rb'agda2-highlight-load-and-delete-action "([^"]*)"', got):
            path = m.group(1).decode()
            with open(path, encoding="utf-8") as f:
                content = f.read()
            assert "\n" not in content, path
            self.files.append((os.path.basename(path), content))
            os.remove(path)
        return got.decode()

    def send(self, line):
        self.sent.append(line)
        self.p.stdin.write((line + "\n").encode())
        self.p.stdin.flush()
        return self.read_until_prompt()

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=30)


def run(program, scenario, outdir, args=()):
    steps = SCENARIOS[scenario]
    d = os.path.realpath(tempfile.mkdtemp(prefix="agda-rec-", dir=os.path.dirname(os.path.abspath(__file__))))
    try:
        s = Session(program, d, args)
        texts = {}
        for step in steps:
            name = step["file"]
            path = os.path.join(d, name)
            # Other files of the scenario (modules the file imports), written as they are.
            for other, content in step.get("files", {}).items():
                with open(os.path.join(d, other), "w", encoding="utf-8") as f:
                    f.write(content)
            if "text" in step:
                texts[name] = step["text"]
            if "edit" in step:
                texts[name] = step["edit"](texts[name])
            text = texts[name]
            if step.get("save", True):
                with open(path, "w", encoding="utf-8") as f:
                    f.write(text)
            cmd = step["cmd"](path, text)
            level = step.get("level", "NonInteractive")
            line = f"IOTCM {haskell_quote(path)} {level} Indirect ({cmd})"
            got = s.send(line)
            sys.stderr.write(f"--- {cmd[:100]}\n{got[:4000]}\n")
            if "after" in step:
                texts[name] = step["after"](texts[name])
        s.close()
        tmp = os.path.realpath(tempfile.gettempdir())
        tmp_env = os.environ.get("TMPDIR", "/tmp").rstrip("/")
        # Agda's data directory, when the environment names it, is made /agda-data.
        data = os.environ.get("Agda_datadir", "").rstrip("/")
        def replace(t):
            t = t.replace(d, "/proj")
            t = t.replace(d.replace("/private/", "/", 1), "/proj")
            for prefix in [tmp_env, tmp]:
                t = t.replace(prefix + "/", "@TMP@/")
            if data:
                t = t.replace(data + "/", "/agda-data/")
            return t
        def fix(t):
            return "".join(fix_info_line(l, replace) for l in t.splitlines(keepends=True))
        os.makedirs(outdir, exist_ok=True)
        with open(os.path.join(outdir, scenario + ".out"), "w", encoding="utf-8") as f:
            f.write(fix(s.out.decode()))
        with open(os.path.join(outdir, scenario + ".in"), "w", encoding="utf-8") as f:
            f.write("".join(fix(l) + "\n" for l in s.sent))
        with open(os.path.join(outdir, scenario + ".hl"), "w", encoding="utf-8") as f:
            f.write("".join(f"{n}\t{fix(c)}\n" for n, c in s.files))
    finally:
        shutil.rmtree(d, ignore_errors=True)


def lisp_string(line, i):
    """The Lisp string literal starting at line[i] (a `"`): its characters, each with the
    index in `line` it starts at, and the index after its closing quote."""
    assert line[i] == '"'
    chars, j = [], i + 1
    while line[j] != '"':
        if line[j] == '\\':
            chars.append((line[j:j + 2], j))
            j += 2
        else:
            chars.append((line[j], j))
            j += 1
    return chars, j + 1


def fix_info_line(line, replace):
    """`line` with `replace` applied; in an `agda2-info-action` line, the annotations'
    character offsets into TEXT moved with what `replace` changed in it, so that they
    stay on the characters Agda put them on."""
    m = re.match(r'\((agda2-info-action(?:-and-copy)?) ', line)
    if not m:
        return replace(line)
    _, after_title = lisp_string(line, m.end())
    chars, after_text = lisp_string(line, after_title + 1)
    # The new offset of each old offset: replace the text piece by piece, from the start
    # of each character, and count what it became.
    raw = line[after_title + 2:after_text - 1]
    starts = [j - (after_title + 2) for _, j in chars] + [len(raw)]
    fixed = replace(raw)
    if fixed == raw:
        return replace(line)
    def chars_of(r):
        n, k = 0, 0
        while k < len(r):
            k += 2 if r[k] == '\\' else 1
            n += 1
        return n
    def new_offset(old):
        return chars_of(replace(raw[:starts[old]]))
    rest = line[after_text:]
    rest = re.sub(r"'\((\d+) (\d+) ",
                  lambda a: f"'({new_offset(int(a.group(1)))} {new_offset(int(a.group(2)))} ",
                  rest)
    return replace(line[:after_text]) + replace(rest)


q = haskell_quote

if __name__ == "__main__":
    SCENARIOS = {}
    exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "scenarios.py")).read())
    run(sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:])
