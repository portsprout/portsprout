"""Boards for the other side of the port: the simulated one of tools/sprout, and QEMU with
the ROM code of the ESP32-C3. Both stand behind the reset logic of its USB serial port."""
import os
import pathlib
import select
import subprocess
import tempfile
import termios
import threading
import time
import tty

END, ESC = 0xc0, 0xdb
STUB_ONLY = range(0xd0, 0xd4)
WATCHDOG = 0x60008090


class Refused(Exception):
    """A real chip would not do this."""


class Loader:
    """Checks the commands of the download mode as the ROM code and the stub do."""

    def __init__(self):
        self.buffer = b""
        self.stub = False
        self.watchdog = False
        self.reading = False
        self.sequence = 0
        self.writes = []

    def feed(self, data):
        self.buffer += data
        while (end := self.buffer.find(bytes([END]), 1)) > 0:
            frame, self.buffer = self.buffer[:end + 1], self.buffer[end + 1:]
            if frame[0] != END:
                raise Refused("bytes between two frames")
            body = frame[1:-1].replace(b"\xdb\xdc", b"\xc0").replace(b"\xdb\xdd", b"\xdb")
            self.frame(body)

    def frame(self, body):
        if self.reading and len(body) == 4:
            return  # The acknowledgement of a block that was read
        self.reading = False
        if len(body) < 8 or body[0] != 0:
            raise Refused(f"no command: {body[:16].hex()}")
        operation, size = body[1], int.from_bytes(body[2:4], "little")
        checksum, data = int.from_bytes(body[4:8], "little"), body[8:]
        if len(data) != size:
            raise Refused(f"command {operation:#x} has {len(data)} bytes and says {size}")
        words = [int.from_bytes(data[i:i + 4], "little") for i in range(0, len(data) & ~3, 4)]
        if operation in STUB_ONLY and not self.stub:
            raise Refused(f"command {operation:#x} without the stub")
        if operation in (0x03, 0x07, 0x11):
            found = 0xef
            for byte in data[16:]:
                found ^= byte
            if words[0] != len(data) - 16 or found != checksum & 0xff:
                raise Refused("a block with a wrong size or checksum")
            if words[1] != self.sequence:
                raise Refused("a block out of order")
            self.sequence += 1
        elif operation in (0x02, 0x05, 0x10):
            self.sequence = 0
        elif operation == 0x06:
            if not self.watchdog:
                raise Refused("the watchdog would stop the board")
            self.stub = True
        elif operation == 0x09:
            self.watchdog |= words[0] == WATCHDOG and words[1] == 0
        elif operation == 0xd2:
            self.reading = True
        if operation in (0x02, 0x10, 0xd1):
            offset = words[3] if operation != 0xd1 else words[0]
            if offset % 0x1000:
                raise Refused("a write that does not start at a sector")
            self.writes.append(offset)


class Board:
    """The reset logic of the USB serial port. Subclasses start the board."""

    def __init__(self):
        self.receive = lambda data: None
        self.lines = (False, False)
        self.flag = False
        self.opened = False
        self.loader = None
        self.log = []
        self.sent = b""
        self.resets = 0
        self.problems = []

    def open(self):
        self.opened = True
        self.lines = (True, True)

    def close(self):
        self.opened = False
        self.lines = (False, False)

    def signals(self, dtr=None, rts=None):
        old = self.lines
        self.lines = tuple(o if n is None else n for o, n in zip(old, (dtr, rts)))
        if self.lines == (False, False):
            self.flag = False
        elif self.lines == (True, False):
            self.flag = True
        elif self.lines == (False, True) and old != self.lines:
            self.resets += 1
            if self.loader:
                self.log += self.loader.writes
            self.loader = Loader() if self.flag else None
            self.reset(self.flag)

    def unplug(self):
        """The board loses its power."""
        self.close()
        self.flag, self.loader = False, None
        self.reset(False)

    def write(self, data):
        if self.loader:
            try:
                self.loader.feed(data)
            except Refused as e:
                self.problems.append(str(e))
                return
        elif data.startswith(b"\xc0\x00"):
            return  # A program does not know the commands of the ROM code.
        else:
            self.sent += data
        self.send(data)

    def hear(self, data):
        if self.opened:
            self.receive(data)


class Terminal(Board):
    """A board on a pseudo-terminal."""

    def __init__(self):
        super().__init__()
        self.port = None
        self.quiet = False
        self.spoke = False
        self.ended = False
        self.lock = threading.Lock()
        threading.Thread(target=self.read, daemon=True).start()

    def connect(self, path):
        with self.lock:
            if self.ended:
                return  # The next board can have the same path.
            self.port = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
            tty.setraw(self.port, termios.TCSANOW)

    def disconnect(self):
        with self.lock:
            if self.port is not None:
                os.close(self.port)
            self.port = None

    def read(self):
        while not self.ended:
            data = b""
            with self.lock:
                if self.port is not None and select.select([self.port], [], [], 0)[0]:
                    try:
                        data = os.read(self.port, 1 << 16)
                    except OSError:
                        pass  # Linux reports the end of the other side like this.
            self.spoke |= bool(data)
            if data and not self.quiet:
                self.hear(data)
            elif not data:
                time.sleep(0.002)

    def send(self, data):
        self.quiet = False
        while data:
            # Another thread closes the port when the cable is pulled out.
            with self.lock:
                if self.port is None:
                    return
                try:
                    data = data[os.write(self.port, data):]
                    continue
                except BlockingIOError:
                    pass  # The board writes too and has to be read first.
            time.sleep(0.002)

    def end(self):
        self.ended = True
        self.disconnect()
        if self.process:
            self.process.kill()
            self.process.communicate()


class Simulated(Terminal):
    """`tools/sprout/examples/bench.rs`. Arguments as there."""

    def __init__(self, program, *arguments):
        super().__init__()
        self.process = subprocess.Popen([program, *arguments], text=True,
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.path = self.process.stdout.readline().strip()
        self.connect(self.path)

    def reset(self, download):
        # The simulated board starts again when nobody has its port open, which it notices
        # only after a while. Its program goes on until the first command of a tool.
        for _ in range(3):
            self.disconnect()
            time.sleep(0.2)
            self.quiet, self.spoke = download, False
            self.connect(self.path)
            end = time.monotonic() + 0.5
            while not download and not self.spoke and time.monotonic() < end:
                time.sleep(0.01)
            if download or self.spoke:
                return

    @property
    def flash(self):
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder) / "flash"
            self.process.stdin.write(f"{path}\n")
            self.process.stdin.flush()
            self.process.stdout.readline()
            return path.read_bytes()


class Emulated(Terminal):
    """QEMU. `replace` changes the flash before the program starts, because QEMU cannot
    run the radio of the real one."""

    def __init__(self, qemu, folder, replace=lambda flash: flash):
        super().__init__()
        self.qemu, self.replace = qemu, replace
        self.file = pathlib.Path(folder) / "flash.bin"
        self.file.write_bytes(b"\xff" * (4 << 20))
        self.process = None
        self.flash = None

    def stop(self):
        self.disconnect()
        if self.process:
            self.process.kill()
            self.process.communicate()

    def reset(self, download):
        self.stop()
        if download:
            mode = ["-global", "driver=esp32c3.gpio,property=strap_mode,value=0x02"]
        else:
            self.flash = self.file.read_bytes()
            self.file.write_bytes(self.replace(self.flash))
            mode = ["-nic", "user,model=open_eth,restrict=on"]
        # The emulated chip loses bytes that come through a pipe, but none of a terminal.
        self.process = subprocess.Popen(
            [self.qemu, "-nographic", "-machine", "esp32c3", "-monitor", "none", *mode,
             "-drive", f"file={self.file},if=mtd,format=raw", "-serial", "pty"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        for line in self.process.stdout:
            if b"/dev/" in line:
                path = next(w for w in line.decode().split() if w.startswith("/dev/"))
                self.connect(path)
                return
        self.problems.append("QEMU has ended")
