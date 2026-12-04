import ctypes
from ctypes import wintypes
import os
from pathlib import Path
import subprocess
import sys
import time

user32 = ctypes.WinDLL("user32", use_last_error=True)
enumerator = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
user32.EnumWindows.argtypes = [enumerator, wintypes.LPARAM]
user32.EnumChildWindows.argtypes = [wintypes.HWND, enumerator, wintypes.LPARAM]
user32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]


def owned_windows(pid):
    windows = []

    @enumerator
    def collect(window, unused):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(window, ctypes.byref(owner))
        if owner.value == pid:
            name = ctypes.create_unicode_buffer(256)
            user32.GetClassNameW(window, name, len(name))
            windows.append((window, name.value))
        return True

    user32.EnumWindows(collect, 0)
    top = list(windows)
    for window, name in top:
        if name == "Zed::Window":
            user32.EnumChildWindows(window, collect, 0)
    return windows


def main():
    executable = Path(sys.argv[1]).resolve()
    profile = Path(os.environ["ARDIA_DATA_DIR"])
    with (profile / "process.log").open("w") as output:
        process = subprocess.Popen(
            [str(executable), "--ardia-shell=rnw", "--no-first-run", "--no-default-browser-check", "--disable-sync", "--mute-audio"],
            cwd=executable.parent, stdout=output, stderr=subprocess.STDOUT,
        )
        seen = set()
        try:
            deadline = time.monotonic() + 75
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(f"Windows browser exited with {process.returncode}")
                classes = {name for _, name in owned_windows(process.pid)}
                seen.update(classes)
                if "Zed::Window" in classes:
                    time.sleep(2)
                    if process.poll() is None and "Zed::Window" in {name for _, name in owned_windows(process.pid)}:
                        print(f"Windows browser PID {process.pid} created and retained a GPUI window under the test profile.")
                        return
                time.sleep(0.5)
            raise RuntimeError("Timed out waiting for a GPUI top-level window")
        finally:
            print("Observed window classes:", sorted(seen))
            if process.poll() is None:
                subprocess.run(["taskkill", "/T", "/F", "/PID", str(process.pid)], check=False)
            launch_log = profile / "Logs" / "launch.log"
            if launch_log.is_file():
                print(launch_log.read_text(encoding="utf-8", errors="replace")[-6000:])


if __name__ == "__main__":
    main()
