"""The page of `sprout web` in Chrome, against the simulated boards of `examples/web.rs`."""
import os
import pathlib
import re
import shlex
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time
import unittest

from chrome import Chrome, Page, executable

ROOT = pathlib.Path(__file__).resolve().parents[2]
TARGET = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
# A private address, as every shared device has to have
HOST = ".".join(["10", "0", "0", "2"])


class Sprout:
    """The program with a board on USB that is simulated like this"""

    def __init__(self, *arguments):
        self.boards = subprocess.Popen([TARGET / "examples/web", *arguments],
                                       stdout=subprocess.PIPE, text=True)
        folder, command = re.fullmatch(r"cd (.*?) && (.*)\n",
                                       self.boards.stdout.readline()).groups()
        self.folder = folder
        words = shlex.split(command)
        first = next(i for i, word in enumerate(words) if "=" not in word)
        settings, program = words[:first], words[first:]
        self.program = subprocess.Popen(
            [*program, "--no-browser"], cwd=folder, stdout=subprocess.PIPE, text=True,
            env={**os.environ, **dict(s.split("=", 1) for s in settings)})
        entry = [self.program.stdout.readline() for _ in range(3)][-1].strip()
        self.address = re.search(r'url=([^"]+)', pathlib.Path(entry).read_text())[1]

    def close(self):
        self.program.send_signal(signal.SIGINT)
        self.program.wait(10)
        self.boards.kill()
        self.boards.wait()
        for process in (self.program, self.boards):
            process.stdout.close()
        shutil.rmtree(self.folder)


def answer_as_board(listener):
    """What a board says through its tunnel about itself, in the format of `serve.rs`"""
    while True:
        try:
            connection, _ = listener.accept()
        except OSError:
            return
        with connection:
            operation = connection.recv(5)[:1]
            if operation == b"I":
                connection.sendall(bytes([4, 192, 0, 2, 17]) + bytes(12)
                                   + (-60).to_bytes(1, "big", signed=True) + bytes(8))
            elif operation == b"N":
                connection.sendall(b"portsprout_air".ljust(32, b"\0"))


@unittest.skipUnless(executable(), "needs Chrome")
class Web(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        profile = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        cls.addClassCleanup(profile.cleanup)
        cls.chrome = Chrome(profile.name)
        cls.addClassCleanup(cls.chrome.close)

    def start(self, *arguments):
        sprout = Sprout(*arguments)
        self.addCleanup(sprout.close)
        page = Page(self.chrome, sprout.address)
        self.addCleanup(page.close)
        self.addCleanup(lambda: self.assertEqual(page.messages, []))
        page.wait("Your boards.")
        return page

    def open(self, *arguments):
        page = self.start(*arguments)
        page.press("Set up a board")
        page.wait("Connect the board.")
        page.wait("How do you want to reach it?")
        return page

    def open_wifi(self, *arguments):
        page = self.open(*arguments)
        page.press("Continue")
        page.wait("Which Wi-Fi will it use?")
        return page

    def open_board(self, page, name):
        page.press(name)
        page.wait(f"{name} is connected.", 10)

    def home(self, page):
        page.press("Your boards")
        page.wait("Your boards.")

    def refresh(self, page):
        """Waits until the page has asked for the state three times and drawn it."""
        page.run("performance.clearResourceTimings()")
        asked = ("performance.getEntriesByType('resource')"
                 ".filter((e) => e.name.endsWith('/api/state')).length")
        end = time.monotonic() + 15
        while page.run(asked) < 3:
            self.assertLess(time.monotonic(), end)
            time.sleep(0.05)
        page.run("new Promise((done) => setTimeout(done, 100))")

    def test_the_address_of_a_board_can_be_copied(self):
        page = self.start("blank")
        # The clipboard of the computer stays as it is.
        page.run("window.copied = []; navigator.clipboard.writeText = async (text) => {"
                 "if (window.refuse) throw new Error(); window.copied.push(text); }")
        self.open_board(page, "Home")
        address = page.run("decodeURIComponent(location.hash)").rsplit("/", 1)[1]
        said = "document.querySelector('.copying [role=status]').textContent"
        page.press(f"Copy {address}")
        self.assertEqual(page.run(said), "Copied")
        self.assertEqual(page.run("document.activeElement.ariaLabel"), f"Copy {address}")
        self.refresh(page)
        time.sleep(1)
        self.assertEqual(page.run(said), "")
        self.assertEqual(page.run("window.copied"), [address])
        page.run("window.refuse = true")
        page.press(f"Copy {address}")
        self.refresh(page)
        self.assertIn("Select the text instead.", page.text)
        self.assertEqual(page.run(said), "")
        self.home(page)

    def test_a_board_learns_the_network_of_another_place(self):
        page = self.start("blank")
        self.open_board(page, "Workshop")
        page.press("Take it to another place")
        page.wait("Which Wi-Fi is there?")
        page.fill("name", "example-cabin")
        page.fill("passphrase", "short")
        page.press("Continue")
        page.wait_text("8 to 63")
        self.assertEqual(page.run("document.querySelector('[name=name]').value"), "example-cabin")
        # Chrome notes the refusal.
        self.assertIn("status of 400", page.messages.pop())
        page.fill("passphrase", "not a secret")
        page.press("Continue")
        page.wait("Workshop is ready to move.")
        self.assertIn("Shared services stay closed there", page.text)
        page.press("The Wi-Fi there")
        page.wait("Which Wi-Fi is there?")
        self.assertIn("example-cabin", page.text)
        self.assertEqual(page.run("document.querySelector('[name=passphrase]').value"), "")
        page.press("It knows the Wi-Fi there")
        page.wait("Workshop is ready to move.")
        page.press("Done")
        page.wait("Workshop is connected.")

        # A board that cannot share anything says nothing about it.
        self.home(page)
        self.open_board(page, "Home")
        page.press("Take it to another place")
        page.wait("Which Wi-Fi is there?")
        page.press("It knows the Wi-Fi there")
        page.wait("Home is ready to move.")
        self.assertNotIn("service", page.text)

    def test_the_protection_of_the_tunnel_is_described(self):
        page = self.start("blank")
        self.open_board(page, "Home")
        page.press("Technical details")
        page.wait_text("Hybrid (X25519 and ML-KEM-768)")
        page.wait_text("Only hybrid key exchange")
        self.home(page)
        self.open_board(page, "Garage")
        page.press("Technical details")
        page.wait_text("Key exchange not known")
        self.assertNotIn("Only hybrid", page.text)

    def test_a_service_is_shared_after_a_question(self):
        page = self.start("blank")
        # A board that cannot share anything does not offer it.
        self.open_board(page, "Home")
        self.refresh(page)
        self.assertNotIn("service", page.text)
        self.home(page)
        self.open_board(page, "Workshop")
        self.assertIn("The newest version.", page.text)
        self.assertRegex(page.text, r"Running for \d+ minutes?\.")

        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Home Assistant")
        page.wait("Where is Home Assistant?")
        page.wait_text("Address of the device")
        page.fill("host", "192.0.2.10")
        page.press("Continue")
        page.wait_text("not one of a private network")
        self.assertEqual(page.run("document.querySelector('[name=host]').value"), "192.0.2.10")
        # Chrome notes the refusal.
        self.assertIn("status of 400", page.messages.pop())
        page.fill("host", HOST)
        page.press("Continue")
        page.wait("Share Home Assistant?")
        for text in ("Through Workshop", HOST, "TCP port 8123", "network example-wifi"):
            page.wait_text(text)
        # Until a person agrees, nothing is open.
        page.press("Cancel")
        page.wait("Workshop is connected.")
        page.wait_text("Nothing on the network of the board is shared.")

        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Printer")
        page.wait("Where is the printer?")
        page.wait_text("Address of the device")
        page.fill("host", HOST)
        page.press("Continue")
        page.wait("Share Printer?")
        page.wait_text("TCP port 631")
        page.press("Share")
        page.wait("Workshop is connected.", 60)
        page.wait_text("Open to everybody whom the rules of the VPN admit.")
        page.wait_text("On any other network than example-wifi they stay closed.")
        # Open says nothing about the device.
        page.wait_text("Nothing has come from")

        # Taking something away needs no question, and the switch keeps the keyboard.
        switch = ("[document.activeElement.ariaLabel, document.activeElement.ariaChecked,"
                  " document.activeElement.ariaDisabled]")
        page.press("Share Printer")
        page.wait_text("Nothing can be reached.")
        self.refresh(page)
        self.assertEqual(page.run(switch), ["Share Printer", "false", None])
        # Opening it again does, next to the switch.
        page.press("Share Printer")
        page.wait_text("others in your VPN can then reach Printer")
        self.assertIn("Turned off", page.text)
        page.press("Cancel")
        self.refresh(page)
        self.assertNotIn("can then reach", page.text)
        page.press("Share Printer")
        page.wait_text("others in your VPN can then reach Printer")
        page.press("Share")
        page.wait_text("Open to everybody")
        self.refresh(page)
        self.assertNotIn("can then reach", page.text)
        self.assertEqual(page.run(switch), ["Share Printer", "true", None])

        # Another device takes the place of the first.
        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Custom service")
        page.wait("Which service?")
        page.wait_text("Address of the device")
        self.assertEqual(page.run("document.querySelector('[name=host]').value"), HOST)
        page.fill("host", HOST + "1")
        page.fill("port", "udp:53")
        page.press("Continue")
        page.wait("Share UDP port 53?")
        page.wait_text("whose services are removed")
        # The answers of the pages before do not appear on the next one.
        page.press("Cancel")
        page.wait("Workshop is connected.")
        page.wait_text("Printer")

        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Web interface")
        page.wait("Where is the web interface?")
        page.wait_text("Address of the device")
        page.press("Continue")
        page.wait("Share these?")
        page.press("Share")
        page.wait("Workshop is connected.")
        page.wait_text("Open to everybody")
        # From now on the board is slow, except with changes.
        page.run("window.quick = window.fetch; window.fetch = async (path, ...rest) => {"
                 "if (path.endsWith('/access')) await new Promise((go) => setTimeout(go, 4000));"
                 "return window.quick(path, ...rest); }")
        page.press("Turn all off")
        page.wait_text("Nothing can be reached.", 2)
        self.assertEqual(page.run("document.querySelectorAll('[aria-checked=true]').length"), 0)
        page.press("Share Printer")
        page.wait_text("others in your VPN can then reach Printer (TCP port 631) on")
        page.press("Share")
        page.wait_text("Open to everybody")
        # Nothing else gets the focus of a service that is gone.
        page.press("Printer")
        page.wait_text("Address")
        self.assertIn(f"{HOST}:631", page.text)
        page.press("Remove Printer")
        page.wait_text("Nothing can be reached.", 2)
        self.assertNotIn("Printer", page.text)
        self.assertEqual(page.focus, "Workshop is connected.")

        # An error says where it belongs if the person is somewhere else by then.
        page.run("window.fetch = async (path, ...rest) => {"
                 "if (!path.endsWith('/share')) return window.quick(path, ...rest);"
                 "await new Promise((go) => setTimeout(go, 1500));"
                 "return new Response(JSON.stringify({ error: 'No answer.' }),"
                 "{ status: 400, headers: { 'Content-Type': 'application/json' } }); }")
        page.press("Remove all")
        self.home(page)
        page.wait_text("Workshop is connected. No answer.")
        page.run("window.fetch = window.quick")
        self.open_board(page, "Workshop")
        page.wait_text("Web interface")

        page.press("Remove all")
        page.wait("Remove all services?")
        page.press("Remove all")
        page.wait("Workshop is connected.")
        page.wait_text("Nothing on the network of the board is shared.")

    def test_nothing_moves_when_a_board_answers(self):
        page = self.start("blank")
        page.run("window.quick = window.fetch; window.fetch = async (path, ...rest) => {"
                 "if (path.endsWith('/access')) await new Promise((go) => setTimeout(go, 1200));"
                 "return window.quick(path, ...rest); }")
        address = page.run("[...document.querySelectorAll('a.tell')]"
                           ".find((a) => a.querySelector('b').textContent === 'Workshop').hash")
        # The list has asked already, so this page has the answer of before at once.
        seen = ("[...document.querySelectorAll('#page a, #page button, #page summary')]"
                ".filter((e) => e.checkVisibility({ visibilityProperty: true }))"
                ".map((e) => [e.textContent, e.offsetLeft, e.offsetTop])")
        page.run(f"location.hash = '#/add'; location.hash = '{address}'")
        page.wait("Workshop is connected.", 10)
        before = page.run(seen)
        self.refresh(page)
        time.sleep(1)
        after = page.run(seen)
        self.assertTrue([e for e in after if e[0].startswith("Add a service")])
        self.assertEqual([e for e in after if e in before], before)

    def test_the_way_to_a_service_fits_in_a_low_window(self):
        page = self.start("blank")
        self.open_board(page, "Workshop")
        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Printer")
        page.wait("Where is the printer?")
        # A picture that stays while the page scrolls has to be in view as a whole.
        outside = ("[...document.querySelectorAll('#stops .stop, h1')]"
                   ".map((e) => [e.textContent.trim(), e.getBoundingClientRect()])"
                   ".filter(([, box]) => box.top < 0 || box.bottom > innerHeight)"
                   ".map(([text]) => text)")
        self.assertEqual(page.run("document.querySelectorAll('#stops .stop').length"), 3)
        for width, height in ((1280, 720), (1280, 420), (1000, 360), (844, 390), (320, 480)):
            page.call("Emulation.setDeviceMetricsOverride", width=width, height=height,
                      deviceScaleFactor=1, mobile=width < 1000)
            page.run("scrollTo(0, 0)")
            with self.subTest(width=width, height=height):
                self.assertEqual(page.run(outside), [])

    def test_a_signal_that_is_not_known_is_not_weak(self):
        page = self.start()
        weak = "import('/board.js').then((m) => [null, 2, 3].map((bars) => m.isWeak({ bars })))"
        self.assertEqual(page.run(weak), [False, True, False])

    def test_a_visible_password_stays_visible(self):
        page = self.open_wifi("blank")

        def state():
            return page.run("""(() => {
                const input = document.querySelector('[name=passphrase]');
                const button = input.nextElementSibling;
                return [input.type, button.textContent, button.getAttribute('aria-label'),
                    input.value];
            })()""")

        hidden = ["password", "Show", "Show password", "example-1"]
        visible = ["text", "Hide", "Hide password", "example-1"]
        page.fill("passphrase", "example-1")
        for label, expected in [("Show", visible), ("Hide", hidden), ("Show", visible)]:
            page.press(label)
            self.assertEqual(state(), expected)
            self.refresh(page)
            self.assertEqual(state(), expected)
        # An answer that is refused draws the page again as well.
        page.press("Continue")
        self.refresh(page)
        self.assertEqual(page.focus, "name")
        self.assertEqual(state(), visible)
        # A field on another page starts hidden.
        page.press("Back")
        page.wait("How do you want to reach it?")
        page.press("Continue")
        page.wait("Which Wi-Fi will it use?")
        self.assertEqual(state()[:3], hidden[:3])

    def test_an_error_is_shown_and_gets_the_focus_once(self):
        page = self.open_wifi("blank")
        section = "document.querySelector('[name=managers]').closest('details').open"
        values = "[...document.querySelectorAll('.entry input')].map((i) => i.value)"
        page.fill("name", "example-wifi")
        page.fill("passphrase", "not a secret")
        page.press("Who may manage the board")
        page.fill("managers", "x")
        page.press("Who may manage the board")
        self.assertFalse(page.run(section))
        page.press("Continue")
        self.refresh(page)
        self.assertTrue(page.run(section))
        self.assertEqual(page.focus, "managers")
        self.assertIn("Enter up to four IPv4 addresses", page.text)
        self.assertEqual(page.run(values), ["example-wifi", "not a secret", "x"])

        # The person goes on, and closes the section again.
        page.run("document.querySelector('[name=passphrase]').focus()")
        page.press("Who may manage the board")
        page.run("document.querySelector('[name=passphrase]').focus()")
        self.refresh(page)
        self.assertEqual(page.focus, "passphrase")
        self.assertFalse(page.run(section))

        # The first error counts, and the Enter key works like the button.
        page.fill("name", "")
        page.enter()
        self.refresh(page)
        self.assertEqual(page.focus, "name")
        self.assertEqual(page.run(values), ["", "not a secret", "x"])

    def test_a_program_is_replaced_only_with_the_button(self):
        page = self.open_wifi("other")
        page.fill("name", "example-wifi")
        page.fill("passphrase", "not a secret")
        page.press("Continue")
        page.wait("Save a backup first?")
        page.press("Continue without one")
        page.wait("Replace what is on the board?")
        self.assertIn("There is no backup, so you cannot undo it.", page.text)
        page.fill("label", "Living room")
        page.enter()
        self.refresh(page)
        page.wait("Replace what is on the board?", 0.5)
        page.press("Replace and install")
        page.wait("Installing Portsprout.")

    def test_only_an_answer_of_the_board_means_connected(self):
        page = self.open_wifi("blank", "silent")
        page.fill("name", "example-wifi")
        page.fill("passphrase", "not a secret")
        page.press("Continue")
        page.wait("Ready to install.")
        page.press("Install")
        # One page shows all parts, from the first block until the board is in the network.
        page.wait("Installing Portsprout.")
        parts = "[...document.querySelectorAll('.phase')].map((p) => p.className.split(' ')[1])"
        self.assertEqual(page.run(parts), ["now", "later", "later", "later"])
        page.wait("Not reachable yet.", 60)
        for text in ("is installed", "Signed in", "Does not reach it",
                     "Open Tailscale on this computer"):
            self.assertIn(text, page.text)
        for text in ("Portsprout Air is connected", "Go to"):
            self.assertNotIn(text, page.text)
        page.run("[...document.querySelectorAll('button')]"
                 ".find((b) => b.textContent === 'Finish').focus()")
        with socket.create_server(("127.0.0.1", 7777)) as listener:
            threading.Thread(target=answer_as_board, args=[listener], daemon=True).start()
            page.wait("Portsprout Air is connected.", 45)
        self.assertIn("Reaches it", page.text)
        self.assertNotIn("Open Tailscale", page.text)
        # The button for the way on keeps the keyboard, whatever it says.
        self.assertEqual(page.focus, "Go to Portsprout Air")
        # The address in the tunnel, and the page of the board
        for text in ("127.0.0.1", "stay closed until you share one"):
            self.assertIn(text, page.text)
        page.press("Go to Portsprout Air")
        page.wait_text("Your boards")
        self.assertEqual(page.run("location.hash"), "#/board/127.0.0.1")


if __name__ == "__main__":
    unittest.main()
