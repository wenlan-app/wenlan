"""A terminal program in a window of its own, read as a person sees it."""
import os, pathlib, pty, select, struct, sys, time, fcntl, termios
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "lib"))
import pyte
KEYS = {"Enter": "\r", "Down": "\x1b[B", "Up": "\x1b[A", "Left": "\x1b[D", "Right": "\x1b[C", "Esc": "\x1b", "Space": " ", "Tab": "\t"}
class Screen:
    def __init__(self, command, cwd, env, columns=80, rows=48):
        self.screen = pyte.Screen(columns, rows); self.stream = pyte.ByteStream(self.screen); self.last = time.time()
        self.pid, self.fd = pty.fork()
        if self.pid == 0: os.chdir(cwd); os.execvpe(command[0], command, env)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
    def text(self): return "\n".join(line.rstrip() for line in self.screen.display).strip("\n")
    def read(self, seconds):
        end = time.time() + seconds
        while time.time() < end:
            if select.select([self.fd], [], [], 0.1)[0]:
                try: data = os.read(self.fd, 65536)
                except OSError: return False
                if not data: return False
                self.stream.feed(data); self.last = time.time()
        return True
    def press(self, *keys, pause=0.6):
        for key in keys: os.write(self.fd, KEYS.get(key, key).encode()); self.read(pause)
