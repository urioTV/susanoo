#!/usr/bin/env python3
"""A stub `adb` for the device-free half of tests/android-ui.

Copied onto `PATH` as `adb` by `tests/android-ui/selftest.sh`. It answers the
calls `check.sh`, `game.sh` and `uia.sh` make from files in `$ADB_STUB`, and
records every call, so the selftest can assert what a run would send — including
that a refusal happened before adb was touched at all.

State in `$ADB_STUB`:

    packages            what `pm list packages` prints
    resolve             what `cmd package resolve-activity` prints
    run-as-ok           `0`/`1`: whether `run-as` may run as the app
    appop               the MANAGE_EXTERNAL_STORAGE value (allow/deny/default)
    window.xml          the dump `uiautomator dump` + `exec-out cat` return
    app-files.json      the app's file store: {absolute path: content}
    files               the same paths, one absolute path per line (a mirror
                        the older scenarios read)
    pushed/             what `adb push` put on the device, by remote path
    poison              a path whose `cat` prints the platform's error line
                        while `test -f` still says it exists (the misread the
                        backup/restore helpers must refuse)
    resumed             the activity `dumpsys activity activities` reports
    logcat              what `logcat -d` prints; `logcat -c` empties it
    ignore-extra        present: the launcher pretends to accept the debug extra
                        but never starts the engine (the "extra not honoured" case)
    calls.log           every call, one joined line each

It is a device simulator, not a launcher: the screens are the sample dumps in
this directory, and a call it does not understand succeeds silently. That is
enough for the preflight, fixture, cleanup, refusal and app-file paths; the real
screens are the emulator's.

`exec-out run-as <app> cat <missing>` on the device exits 0 and prints the
`cat: …: No such file or directory` line on stdout; the stub reproduces that,
so a bare `cat > backup` records the error as content unless the helper asks
about existence first.
"""

import hashlib
import json
import os
import shlex
import sys

# The package under test: the allowlisted SUSANOO_TEST_PACKAGE (the default
# dev.susanoo.app, or the emulator-only clone dev.susanoo.app.parity). The
# classes stay in dev.susanoo.app; the platform prints a class inside its
# package as the ".x" shorthand and any other class in full.
APP = os.environ.get("ADB_STUB_APP", "dev.susanoo.app")
NAMESPACE = "dev.susanoo.app"
DATA_DIR = f"/data/user/0/{APP}"


def brief(component_class):
    if component_class.startswith(APP + "."):
        return f"{APP}/.{component_class[len(APP) + 1:]}"
    return f"{APP}/{component_class}"


ENGINE_RESUMED = brief(NAMESPACE + ".engine.GameActivity") + "\n"
STATE = os.environ["ADB_STUB"]


def state_path(name):
    return os.path.join(STATE, name)


def read(name, default=""):
    try:
        with open(state_path(name), encoding="utf-8") as handle:
            return handle.read()
    except OSError:
        return default


def write(name, text):
    with open(state_path(name), "w", encoding="utf-8") as handle:
        handle.write(text)


def files():
    return [line for line in read("files").splitlines() if line]


def save_files(lines):
    write("files", "".join(f"{line}\n" for line in lines))


def store():
    try:
        with open(state_path("app-files.json"), encoding="utf-8") as handle:
            return json.load(handle)
    except (OSError, ValueError):
        return {}


def save_store(contents):
    with open(state_path("app-files.json"), "w", encoding="utf-8") as handle:
        json.dump(contents, handle)
    save_files(sorted(contents))


def absolute(path):
    return path if path.startswith("/") else os.path.join(DATA_DIR, path)


def exists(path):
    return absolute(path) in store()


def read_file(path):
    return store().get(absolute(path), "")


def write_file(path, content):
    contents = store()
    contents[absolute(path)] = content
    save_store(contents)


def remove_file(path):
    target = absolute(path)
    contents = store()
    for key in [key for key in contents if key == target or key.startswith(target.rstrip("/") + "/")]:
        del contents[key]
    save_store(contents)


def poisoned(path):
    return read("poison", "").strip() in (absolute(path), "*")


def record(argv):
    with open(state_path("calls.log"), "a", encoding="utf-8") as handle:
        handle.write(" ".join(argv) + "\n")


def pushed_content(path):
    name = hashlib.sha1(path.encode()).hexdigest()
    try:
        with open(state_path(f"pushed/{name}"), encoding="utf-8") as handle:
            return handle.read()
    except OSError:
        return ""


def run_inner(inner):
    """One `sh -c` command as the app: the file operations the helpers use."""
    for part in inner.split("&&"):
        run_one(part)


def run_one(command):
    try:
        words = shlex.split(command)
    except ValueError:
        return
    if not words:
        return
    if words[0] == "mkdir":
        return
    if words[0] == "cp" and len(words) >= 3:
        write_file(words[-1], pushed_content(words[-2]))
        return
    if words[0] == "rm":
        for target in words[1:]:
            if not target.startswith("-"):
                remove_file(target)
        return
    if words[0] == "test" and len(words) >= 3 and words[1].startswith("-f"):
        return 0 if exists(words[2]) else 1
    if words[0] == "md5sum" and len(words) >= 2:
        if not exists(words[-1]) or poisoned(words[-1]):
            return 1
        digest = hashlib.md5(read_file(words[-1]).encode()).hexdigest()
        print(f"{digest}  {words[-1]}")
        return 0
    if words[0] == "cat" and len(words) >= 2:
        if exists(words[-1]) and not poisoned(words[-1]):
            sys.stdout.write(read_file(words[-1]))
        else:
            print(f"cat: {words[-1]}: No such file or directory")
        return 0
    return 0


def main(argv):
    record(argv)
    if "shell" in argv:
        index = argv.index("shell")
        command = " ".join(argv[index + 1 :])
        try:
            words = shlex.split(command)
        except ValueError:
            words = command.split()
        if words[:3] == ["pm", "list", "packages"]:
            sys.stdout.write(read("packages"))
            return 0
        if words[:3] == ["cmd", "package", "resolve-activity"]:
            sys.stdout.write(read("resolve"))
            return 0
        if words[:3] == ["run-as", APP, "pwd"]:
            print(DATA_DIR)
            return 0
        if words[:3] == ["run-as", APP, "am"]:
            write("resumed", ENGINE_RESUMED)
            return 0
        if words[:3] == ["run-as", APP, "test"] and len(words) >= 4 and words[3].startswith("-f"):
            return 0 if exists(words[4]) else 1
        if words[:3] == ["run-as", APP, "md5sum"]:
            if not exists(words[3]) or poisoned(words[3]):
                return 1
            digest = hashlib.md5(read_file(words[3]).encode()).hexdigest()
            print(f"{digest}  {words[3]}")
            return 0
        if words[:3] == ["run-as", APP, "rm"]:
            for target in words[3:]:
                if not target.startswith("-"):
                    remove_file(target)
            return 0
        if words[:4] == ["run-as", APP, "sh", "-c"] and len(words) >= 5:
            if read("run-as-ok", "0").strip() != "0":
                return 1
            inner = words[4]
            if "pwd -P" in inner:
                # `cd <path> && pwd -P`: Android resolves /data/user/0 to
                # /data/data for the app's own directory, as the launcher's
                # canonicalFile does.
                target = inner.split("cd ", 1)[1].split(" &&", 1)[0].strip("'\"")
                print(target.replace("/data/user/0/", "/data/data/"))
                return 0
            return run_inner(inner)
        if words[:2] == ["appops", "get"]:
            print(f"MANAGE_EXTERNAL_STORAGE: {read('appop', 'allow').strip() or 'allow'}")
            return 0
        if words[:2] == ["appops", "set"]:
            write("appop", words[-1] + "\n")
            return 0
        if words[:2] == ["am", "force-stop"]:
            write("resumed", "")
            return 0
        if words[:2] == ["am", "start"]:
            if "dev.susanoo.app.extra.DEBUG_GAME_DIR" in words:
                if os.path.exists(state_path("ignore-extra")):
                    return 0
                path = words[words.index("dev.susanoo.app.extra.DEBUG_GAME_DIR") + 1]
                with open(state_path("logcat"), "a", encoding="utf-8") as handle:
                    handle.write(f"I SusanooLauncher: debug: direct game {path}\n")
                write("resumed", ENGINE_RESUMED)
            return 0
        if words[:2] == ["dumpsys", "activity"]:
            resumed = read("resumed").strip()
            if resumed:
                print(f"  topResumedActivity=ActivityRecord{{abc u0 {resumed} t12}}")
            return 0
        if words[:2] == ["uiautomator", "dump"]:
            print(f"UI hierchary dumped to: {words[-1]}")
            return 0
        return 0
    if "push" in argv:
        index = argv.index("push")
        local, remote = argv[index + 1], argv[index + 2]
        name = hashlib.sha1(remote.encode()).hexdigest()
        os.makedirs(state_path("pushed"), exist_ok=True)
        try:
            with open(local, encoding="utf-8") as handle:
                write(f"pushed/{name}", handle.read())
        except OSError:
            pass
        return 0
    if "logcat" in argv:
        if "-c" in argv:
            write("logcat", "")
            return 0
        sys.stdout.write(read("logcat"))
        return 0
    if "exec-out" in argv:
        index = argv.index("exec-out")
        rest = argv[index + 1 :]
        if rest[:3] == ["run-as", APP, "cat"]:
            target = rest[3]
            if exists(target) and not poisoned(target):
                sys.stdout.write(read_file(target))
            else:
                print(f"cat: {target}: No such file or directory")
            return 0
        sys.stdout.write(read("window.xml"))
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
