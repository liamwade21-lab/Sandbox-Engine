"""Exercise real Windows player launches, with a disposable APPDATA for each profile."""

import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def launch(exe, results, profile, name, *args, safe=False):
    # The --run driver skips player settings, so use a real window. Only the
    # child sees the new APPDATA. Keep every console log for failure diagnosis.
    env = dict(os.environ, APPDATA=str(profile), SE_NO_MUSIC="1",
               NO_COLOR="1", RUST_LOG="warn,spaceengine_rs=info")
    env.pop("SE_SOLID_RES", None)
    user = profile / "SpaceEngine-rs-v2"
    cfg = user / "settings.cfg"
    log = results / (name + ".log")
    with log.open("xb") as output:
        child = subprocess.Popen([exe, *args], cwd=exe.parent, env=env,
                                 stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 120
            while True:
                require(child.poll() is None, f"{name} closed before reaching the first view")
                require(time.monotonic() < deadline, f"{name} did not finish loading")
                if cfg.is_file() and b"splash: the first view loaded" in log.read_bytes():
                    break
                time.sleep(0.25)
            time.sleep(3)
            require(child.poll() is None, f"{name} closed after loading")
            # Ask only this test window to close so the normal settings save runs.
            script = f"$p = Get-Process -Id {child.pid} -ErrorAction Stop; " + (
                "if ($p.ProcessName -ne 'spaceengine-rs' -or !$p.CloseMainWindow()) { exit 1 }")
            subprocess.run(["powershell.exe", "-NoProfile", "-Command", script],
                           check=True, timeout=10)
            require(child.wait(timeout=30) == 0, f"{name} returned an error")
        finally:
            if child.poll() is None:
                child.terminate()
                child.wait(timeout=10)
    trace = log.read_text(errors="replace")
    require(not re.search(" ERROR |panicked at|Validation Error", trace), f"See {log}")
    require(not (user / "gpu-recovery.flag").exists(), f"{name} left a recovery marker")
    saved = cfg.read_bytes()
    if safe:
        require(re.search(rb'(?m)^\s*Preset\s+"Potato"', saved), f"{name} lost the safe preset")
        require("Scene 640x360 on 1280x720" in trace, f"{name} missed the safe window")
    print("PASS", name, flush=True)
    return saved


def main():
    require(sys.platform == "win32", "Run this test on Windows")
    root = Path(__file__).resolve().parents[2]
    exe = (Path(sys.argv[1]) if len(sys.argv) > 1 else root / "target/release/spaceengine-rs.exe").resolve()
    require(exe.is_file() and exe.name.lower() == "spaceengine-rs.exe", "Expected spaceengine-rs.exe")
    scratch = root / ".optimize/scratch"
    scratch.mkdir(exist_ok=True)
    results = Path(tempfile.mkdtemp(prefix="startup.", dir=scratch))
    print("Logs and test profiles in", results, flush=True)
    profile = results / "player"
    user = profile / "SpaceEngine-rs-v2"
    profile.mkdir()
    original = launch(exe, results, profile, "fresh")
    (user / "gpu-recovery.flag").write_text("Test graphics failure\n")
    launch(exe, results, profile, "recover", safe=True)
    require((user / "settings.before-gpu-recovery.cfg").read_bytes() == original, "Backup changed")
    launch(exe, results, profile, "restart", safe=True)
    manual = results / "manual"
    manual.mkdir()
    launch(exe, results, manual, "manual", "--safe-gpu", safe=True)
    legacy = results / "legacy"
    old = legacy / "SpaceEngine-rs-v2"
    old.mkdir(parents=True)
    failure = "ERROR: Error in Device::create_texture: Not enough memory left."
    (old / "se.log").write_text("[09] " + failure + "\n")
    launch(exe, results, legacy, "legacy", safe=True)
    require(failure in (old / "se-crash.log").read_text(), "Lost the original graphics error")


if __name__ == "__main__":
    main()
