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

    def open(self, *arguments):
        sprout = Sprout(*arguments)
        self.addCleanup(sprout.close)
        page = Page(self.chrome, sprout.address)
        self.addCleanup(page.close)
        self.addCleanup(lambda: self.assertEqual(page.messages, []))
        page.wait("Your boards.")
        page.press("Set up a board")
        page.wait("Let’s set up")
        page.press("Connect device")
        page.wait("How would you like to connect?")
        return page

    def open_wifi(self, *arguments):
        page = self.open(*arguments)
        page.press("Continue")
        page.wait("Connect to your Wi-Fi.")
        return page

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
        sprout = Sprout("blank")
        self.addCleanup(sprout.close)
        page = Page(self.chrome, sprout.address)
        self.addCleanup(page.close)
        self.addCleanup(lambda: self.assertEqual(page.messages, []))
        page.wait("Your boards.")
        # The clipboard of the computer stays as it is.
        page.run("window.copied = []; navigator.clipboard.writeText = async (text) => {"
                 "if (window.refuse) throw new Error(); window.copied.push(text); }")
        page.press("Home")
        page.wait("Home is connected.", 10)
        place = page.run("location.hash")
        address = page.run("decodeURIComponent(location.hash)").rsplit("/", 1)[1]
        said = "document.querySelector('.copying [role=status]').textContent"
        for base in ("", "/advanced"):
            page.run(f"location.hash = '{place}{base}'")
            page.wait("Home")
            page.press(f"Copy {address}")
            self.assertEqual(page.run(said), "Copied")
            self.assertEqual(page.run("document.activeElement.ariaLabel"), f"Copy {address}")
            self.refresh(page)
            time.sleep(1)
            self.assertEqual(page.run(said), "")
        self.assertEqual(page.run("window.copied"), [address, address])
        page.run("window.refuse = true")
        page.press(f"Copy {address}")
        self.refresh(page)
        self.assertIn("Select the text instead.", page.text)
        self.assertEqual(page.run(said), "")
        page.press("Your boards")
        page.wait("Your boards.")

    def test_a_board_learns_the_network_of_another_place(self):
        sprout = Sprout("blank")
        self.addCleanup(sprout.close)
        page = Page(self.chrome, sprout.address)
        self.addCleanup(page.close)
        self.addCleanup(lambda: self.assertEqual(page.messages, []))
        page.wait("Your boards.")
        page.press("Workshop")
        page.wait("Workshop is connected.", 10)
        page.press("Take it to another place")
        page.wait("Take Workshop to another place.")
        page.fill("name", "example-cabin")
        page.fill("passphrase", "short")
        page.press("Add network")
        page.wait_text("8 to 63")
        self.assertEqual(page.run("document.querySelector('[name=name]').value"), "example-cabin")
        # Chrome notes the refusal.
        self.assertIn("status of 400", page.messages.pop())
        page.fill("passphrase", "not a secret")
        page.press("Add network")
        page.wait("Workshop can move.")
        self.assertIn("Shared services stay closed there", page.text)
        page.press("Network")
        page.wait("Take Workshop to another place.")
        self.assertIn("example-cabin", page.text)
        self.assertEqual(page.run("document.querySelector('[name=passphrase]').value"), "")
        page.press("It knows the Wi-Fi there")
        page.wait("Workshop can move.")
        page.press("Done")
        page.wait("Workshop is connected.")

        # A board that cannot share anything says nothing about it.
        page.press("Your boards")
        page.wait("Your boards.")
        page.press("Home")
        page.wait("Home is connected.", 10)
        page.press("Take it to another place")
        page.wait("Take Home to another place.")
        page.press("It knows the Wi-Fi there")
        page.wait("Home can move.")
        self.assertNotIn("service", page.text)

    def test_a_service_is_shared_after_a_question(self):
        sprout = Sprout("blank")
        self.addCleanup(sprout.close)
        page = Page(self.chrome, sprout.address)
        self.addCleanup(page.close)
        self.addCleanup(lambda: self.assertEqual(page.messages, []))
        page.wait("Your boards.")
        # A board that cannot share anything does not offer it.
        page.press("Home")
        page.wait("Home is connected.", 10)
        self.refresh(page)
        self.assertNotIn("service", page.text)
        page.press("Your boards")
        page.wait("Your boards.")
        page.press("Workshop")
        page.wait("Workshop is connected.", 10)
        # The buttons do not move when the answer of the board comes.
        places = ("[...document.querySelectorAll('main .actions > *')]"
                  ".map((e) => [e.textContent, e.offsetLeft, e.offsetTop])")
        page.run("window.quick = window.fetch; window.fetch = async (path, ...rest) => {"
                 "if (path.endsWith('/access')) await new Promise((go) => setTimeout(go, 1000));"
                 "return window.quick(path, ...rest); }")
        page.press("Your boards")
        page.wait("Your boards.")
        page.press("Workshop")
        page.wait_text("Asking the board")
        before = page.run(places)
        self.assertEqual(before[0][0], "Add a service")
        page.wait_text("None")
        self.assertEqual(page.run(places), before)
        page.run("window.fetch = window.quick")
        self.assertIn("The newest version.", page.text)
        self.assertRegex(page.text, r"Running for \d+ \w+\. Read through the tunnel")

        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Home Assistant")
        page.wait("Home Assistant.")
        page.wait_text("Address of the device")
        page.fill("host", "192.0.2.10")
        page.press("Continue")
        page.wait_text("not one of a private network")
        self.assertEqual(page.run("document.querySelector('[name=host]').value"), "192.0.2.10")
        # Chrome notes the refusal.
        self.assertIn("status of 400", page.messages.pop())
        page.fill("host", HOST)
        page.press("Continue")
        page.wait("Share this?")
        for text in ("Through Workshop", HOST, "TCP port 8123", "network example-wifi"):
            page.wait_text(text)
        # Until a person agrees, nothing is open.
        page.press("Cancel")
        page.wait("Shared through Workshop.")
        page.wait_text("Nothing on the network of the board is shared.")

        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Printer")
        page.wait("Printer.")
        page.wait_text("Address of the device")
        page.fill("host", HOST)
        page.press("Continue")
        page.wait("Share this?")
        page.wait_text("TCP port 631")
        page.press("Share")
        page.wait("Shared through Workshop.", 60)
        page.wait_text("Open to everybody whom the rules of the VPN admit.")
        page.wait_text("On any other network the services stay closed.")
        # Open says nothing about the device.
        page.wait_text("Nothing has come from")

        # Taking something away needs no question.
        page.press("Turn off Printer")
        page.wait_text("Nothing can be reached.")
        self.assertEqual(page.focus, "Turn on")
        page.press("Turn on Printer")
        page.wait("Share this?")
        page.press("Share")
        page.wait("Shared through Workshop.")
        page.wait_text("Open to everybody")

        # Another device takes the place of the first.
        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Custom service")
        page.wait("Custom service.")
        page.wait_text("Address of the device")
        self.assertEqual(page.run("document.querySelector('[name=host]').value"), HOST)
        page.fill("host", HOST + "1")
        page.fill("port", "udp:53")
        page.press("Continue")
        page.wait("Share this?")
        page.wait_text("whose services are removed")
        page.wait_text("UDP port 53")
        # The answers of the pages before do not appear on the next one.
        page.press("Cancel")
        page.wait("Shared through Workshop.")
        page.wait_text("Printer")

        page.press("Add a service")
        page.wait("What do you want to reach?")
        page.press("Web interface")
        page.wait("Web interface.")
        page.wait_text("Address of the device")
        page.press("Continue")
        page.wait("Share this?")
        page.press("Share")
        page.wait("Shared through Workshop.")
        page.wait_text("Open to everybody")
        # From now on the board is slow, except with changes.
        page.run("window.quick = window.fetch; window.fetch = async (path, ...rest) => {"
                 "if (path.endsWith('/access')) await new Promise((go) => setTimeout(go, 4000));"
                 "return window.quick(path, ...rest); }")
        page.press("Turn all off")
        page.wait_text("Nothing can be reached.", 2)
        self.assertNotIn("Turned on", page.text)
        page.press("Turn on Printer")
        page.wait("Share this?")
        self.assertNotIn("Web interface", page.text)
        page.press("Share")
        page.wait("Shared through Workshop.")
        page.wait_text("Open to everybody")
        # The focus does not go to the same button of the next service.
        page.press("Remove Printer")
        page.wait_text("Nothing can be reached.", 2)
        self.assertNotIn("Printer", page.text)
        self.assertEqual(page.focus, "Shared through Workshop.")

        # An error says where it belongs if the person is somewhere else by then.
        page.run("window.fetch = async (path, ...rest) => {"
                 "if (!path.endsWith('/share')) return window.quick(path, ...rest);"
                 "await new Promise((go) => setTimeout(go, 1500));"
                 "return new Response(JSON.stringify({ error: 'No answer.' }),"
                 "{ status: 400, headers: { 'Content-Type': 'application/json' } }); }")
        page.press("Remove Web interface")
        page.press("Workshop")
        page.wait("Workshop is connected.")
        page.wait_text("Shared through Workshop. No answer.")
        page.run("window.fetch = window.quick")
        page.press("Shared services")
        page.wait("Shared through Workshop.")
        page.wait_text("Web interface")

        page.press("Remove all")
        page.wait("Remove all services?")
        page.press("Remove all")
        page.wait("Shared through Workshop.")
        page.wait_text("Nothing on the network of the board is shared.")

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
        page.wait("How would you like to connect?")
        page.press("Continue")
        page.wait("Connect to your Wi-Fi.")
        self.assertEqual(state()[:3], hidden[:3])

    def test_an_error_is_shown_and_gets_the_focus_once(self):
        page = self.open_wifi("blank")
        section = "document.querySelector('[name=managers]').closest('details').open"
        values = "[...document.querySelectorAll('.field input')].map((i) => i.value)"
        page.fill("name", "example-wifi")
        page.fill("passphrase", "not a secret")
        page.press("Advanced")
        page.fill("managers", "x")
        page.press("Advanced")
        self.assertFalse(page.run(section))
        page.press("Continue")
        self.refresh(page)
        self.assertTrue(page.run(section))
        self.assertEqual(page.focus, "managers")
        self.assertIn("Enter up to four IPv4 addresses", page.text)
        self.assertEqual(page.run(values), ["example-wifi", "not a secret", "x"])

        # The person goes on, and closes the section again.
        page.run("document.querySelector('[name=passphrase]').focus()")
        page.press("Advanced")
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
        page.press("Install Portsprout")
        page.wait("Not reachable yet.", 60)
        for text in ("Installed", "Signed in", "Not reached", "Open Tailscale on this computer"):
            self.assertIn(text, page.text)
        for text in ("You’re connected", "Manage this board"):
            self.assertNotIn(text, page.text)
        page.run("[...document.querySelectorAll('button')]"
                 ".find((b) => b.textContent === 'Finish').focus()")
        with socket.create_server(("127.0.0.1", 7777)) as listener:
            threading.Thread(target=answer_as_board, args=[listener], daemon=True).start()
            page.wait("You’re connected.", 45)
        self.assertIn("Reached", page.text)
        self.assertNotIn("Open Tailscale", page.text)
        self.assertEqual(page.focus, "Finish")
        # The name in the list, the address in the tunnel, and the page of the board
        for text in ("Portsprout Air", "127.0.0.1", "does not set up access to other devices"):
            self.assertIn(text, page.text)
        page.press("Manage this board")
        page.wait("Portsprout Air")
        self.assertEqual(page.run("location.hash"), "#/board/127.0.0.1")


if __name__ == "__main__":
    unittest.main()
