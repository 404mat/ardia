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


class StationFlags(ctypes.Structure):
    _fields_ = [("inherit", wintypes.BOOL), ("reserved", wintypes.BOOL), ("flags", wintypes.DWORD)]


def report_desktop(pid):
    user32.GetProcessWindowStation.restype = wintypes.HANDLE
    user32.GetUserObjectInformationW.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD, ctypes.POINTER(wintypes.DWORD)]
    flags = StationFlags()
    needed = wintypes.DWORD()
    if not user32.GetUserObjectInformationW(user32.GetProcessWindowStation(), 1, ctypes.byref(flags), ctypes.sizeof(flags), ctypes.byref(needed)):
        raise ctypes.WinError(ctypes.get_last_error())
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    for process_id in (os.getpid(), pid):
        session = wintypes.DWORD()
        if not kernel32.ProcessIdToSessionId(process_id, ctypes.byref(session)):
            raise ctypes.WinError(ctypes.get_last_error())
        print(f"pid={process_id} session={session.value}", flush=True)
    print(f"launcher station flags={flags.flags} visible={bool(flags.flags & 1)}", flush=True)


def main():
    executable = Path(sys.argv[1]).resolve()
    profile = Path(os.environ["ARDIA_DATA_DIR"])
    with (profile / "process.log").open("w") as output:
        process = subprocess.Popen(
            [str(executable), "--ardia-shell=rnw", "--no-first-run", "--no-default-browser-check", "--disable-sync", "--mute-audio", "--enable-logging=stderr"],
            cwd=executable.parent, stdout=output, stderr=subprocess.STDOUT,
        )
        seen = set()
        try:
            report_desktop(process.pid)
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
            output.flush()
            for path in (profile / "Logs" / "launch.log", profile / "process.log"):
                if path.is_file():
                    with path.open("rb") as trace:
                        trace.seek(max(0, path.stat().st_size - 20000))
                        print(path.name, trace.read().decode("utf-8", errors="replace"), flush=True)


if __name__ == "__main__":
    main()
