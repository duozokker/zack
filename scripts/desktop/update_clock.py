"""How long an update takes for the person in front of it. For prove-update.py and prove-update-windows.py.

It only measures and prints. Whether the update was right is decided there.
"""
import atexit
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading
import time


def eyes():
    """Whether one of these processes has a window on the screen, or None if nobody can say here."""
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes
        user = ctypes.windll.user32
        each = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

        def windows(pids):
            found = []

            def look(window, _):
                pid = wintypes.DWORD()
                user.GetWindowThreadProcessId(window, ctypes.byref(pid))
                box = wintypes.RECT()
                user.GetWindowRect(window, ctypes.byref(box))
                if pid.value in pids and user.IsWindowVisible(window) and box.right - box.left > 200:
                    found.append(window)
                return True

            user.EnumWindows(each(look), 0)
            return bool(found)
        return windows
    if sys.platform == "darwin":
        at = tempfile.mkdtemp(prefix="zack-desk-")
        atexit.register(shutil.rmtree, at, True)
        source, tool = pathlib.Path(__file__).with_name("desk.swift"), pathlib.Path(at) / "desk"
        if subprocess.run(["swiftc", "-O", source, "-o", tool], capture_output=True).returncode:
            return None
        ask = [str(tool), "window"]
    elif shutil.which("xdotool"):
        ask = ["xdotool", "search", "--onlyvisible", "--pid"]
    else:
        return None
    return lambda pids: any(subprocess.run([*ask, str(p)], capture_output=True).stdout.strip() for p in pids)


class Clock:
    """Starts with the first process. `said` is its log, `others` finds the processes of the new version."""

    def __init__(self, look, first, said, others):
        self.click = self.runs = self.last = self.back = None
        self.look, self.first, self.said, self.others = look, first, pathlib.Path(said), others
        self.end = threading.Event()
        self.thread = threading.Thread(target=self.watch, daemon=True)
        self.thread.start()

    def watch(self):
        while not self.end.is_set() and not self.back:
            now = time.time()
            # The app says this in the moment it does what a click on "Restart to update" does.
            if not self.click and "offer: Some(Restart(" in self.said.read_text(encoding="utf-8", errors="replace"):
                self.click = now
            new = self.others()
            # A process before that only tried out whether the new version starts.
            if new and self.click and not self.runs:
                self.runs = now
            if self.look and self.look([self.first]):
                self.last = time.time()
            if self.look and new and self.look(new):
                self.back = time.time()
            time.sleep(0.1)

    def tell(self, name):
        """Waits a moment for the new window, then says it."""
        self.thread.join(30 if self.look else 0)
        self.end.set()
        self.thread.join()

        def gap(a, b):
            return "not measured" if a is None or b is None else f"{max(0, b - a):.1f} s"
        print(f"{name}: from the click until the new version runs {gap(self.click, self.runs)}, until the next window is there "
              f"{gap(self.click, self.back)}, no window of Zack at all for {gap(self.last, self.back)}", flush=True)
