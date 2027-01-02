"""The page in headless Chrome with simulated boards, see README.md."""
import base64
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent)]
import boards  # noqa: E402
import build as page_build  # noqa: E402
import chrome  # noqa: E402
import serve  # noqa: E402

TOOLS = HERE.parent.parent.parent / "tools"
SPROUT = TOOLS / "sprout"
# release.py and sprout read them in their tests too.
EXAMPLES = TOOLS / "release" / "examples"
SSID, PASSWORD = "Example Home", "not a secret"
SLOT, OTHER_SLOT, SETTINGS = 0x20000, 0x200000, 0x9000
KEYS = [base64.b64encode(bytes([n]) * 32).decode() for n in (1, 2)]
TUNNEL = f"""[Interface]
Address = 198.51.100.2/32

[Peer]
PublicKey = {KEYS[0]}
PresharedKey = {KEYS[1]}
Endpoint = vpn.example.com:51820
AllowedIPs = 198.51.100.1/32
"""


def setUpModule():
    global folder, program, browser, builds, versions, site
    if not chrome.executable():
        raise RuntimeError("Chrome was not found. CHROME can name it.")
    folder = pathlib.Path(tempfile.mkdtemp(prefix="installer-"))
    answer = subprocess.run(
        ["cargo", "build", "--locked", "--example", "bench", "--message-format=json"],
        cwd=SPROUT, check=True, stdout=subprocess.PIPE, text=True).stdout
    made = [json.loads(line) for line in answer.splitlines()]
    program = next(m["executable"] for m in made
                   if m.get("target", {}).get("name") == "bench" and m.get("executable"))
    builds = folder / "builds"
    subprocess.run([program, "images", builds, "build=2882400001", "version=0.2.0-dev"],
                   check=True)
    versions = [release("0.1.0", 1, "2026-11-02"), release("0.2.0", 2, "2027-01-15"),
                release("0.3.0-rc.1", 2, "2027-02-01")]
    site = build(folder / "site", *versions, *sorted(builds.iterdir()))
    browser = chrome.Chrome(folder / "profile")


def tearDownModule():
    browser.close()
    shutil.rmtree(folder, ignore_errors=True)


def build(place, *folders):
    subprocess.run([sys.executable, HERE.parent / "build.py", place, *folders], check=True,
                   stdout=subprocess.DEVNULL)
    return place


def release(version, security, date, options=8):
    """A folder with the files of an invented release."""
    place = folder / f"release-{version}"
    made = folder / f"made-{version}"
    number = int(hashlib.sha256(version.encode()).hexdigest()[:8], 16)
    subprocess.run([program, "images", made, f"version={version}", f"age={security}",
                    f"options={options}", f"build={number}"], check=True)
    place.mkdir()
    images = []
    for name in ("portsprout_air", "portsprout_air_wireguard"):
        about = {"service": name, "build": f"{number:08x}", "security": security,
                 "options": options}
        for part, path in (("image", f"{name}.bin"), ("bootloader", "bootloader/bootloader.bin"),
                           ("table", "partition_table/partition-table.bin")):
            data = (made / name / path).read_bytes()
            file = f"{part}-{name}-{version}.bin"
            (place / file).write_bytes(data)
            about[part] = {"file": file, "size": len(data),
                           "sha256": hashlib.sha256(data).hexdigest()}
        images.append(about)
    (place / "NOTICES.txt").write_text("Invented\n")
    (place / "release.json").write_text(json.dumps({
        "format": 1, "version": version, "date": date, "images": images,
        "notes": f"https://example.com/releases/{version}"}))
    return place


class Case(unittest.TestCase):
    # Advice of the browser. The field is in no form, so that nothing can submit it.
    expected = ("Password field is not contained in a form",)

    def open(self, board=None, place=None, start="Let’s set up", **more):
        server = serve.server(place or site)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.server = server
        self.origin = f"http://localhost:{server.server_address[1]}"
        self.page = chrome.Page(browser, f"{self.origin}/", board, **more)
        self.addCleanup(self.page.close)
        self.page.wait(start)
        return self.page

    def board(self, *arguments):
        board = boards.Simulated(program, *arguments)
        self.addCleanup(board.end)
        self.addCleanup(lambda: self.assertEqual(board.problems, []))
        return board

    def tearDown(self):
        page = getattr(self, "page", None)
        if not page:
            return
        self.assertEqual([m for m in page.messages if not any(e in m for e in self.expected)], [])
        self.assertEqual([r for r in page.requests if not r.startswith((self.origin, "blob:"))], [])
        kept = """(async () => [document.cookie, localStorage.length, sessionStorage.length,
            (await indexedDB.databases()).length, (await caches.keys()).length].join())()"""
        self.assertEqual(page.run(kept), ",0,0,0,0")
        for message in page.messages + page.requests:
            self.assertNotIn(PASSWORD, message)

    # Parts of the way that several tests take.

    def found(self, page, title="Portsprout Air detected"):
        page.press("Connect device")
        page.wait(title)

    def go(self, page, name):
        """Presses a button with the keyboard."""
        for _ in range(8):
            page.key("Tab", 9)
            if page.run("document.activeElement.textContent") == name:
                page.key("Enter", 13)
                return
        self.fail(f"{name} cannot be reached:\n{page.text}")

    def copy_of_the_site(self):
        place = folder / "changed"
        shutil.copytree(site, place)
        self.addCleanup(shutil.rmtree, place)
        return place

    def enter_wifi(self, page, password=PASSWORD):
        page.wait("Connect to your Wi-Fi.")
        page.fill(name=SSID, passphrase=password)
        page.press("Continue")

    def enter_tunnel(self, page, text=TUNNEL):
        page.wait("Add your WireGuard file.")
        path = folder / "tunnel.conf"
        path.write_text(text)
        page.choose_file("Choose file", path)

    def installed(self, board, name, slot=SLOT, version="0.2.0"):
        """The flash holds the files of the version."""
        flash = board.flash
        for part, offset in (("image", slot), ("bootloader", 0), ("table", 0x8000)):
            data = (folder / f"release-{version}" / f"{part}-{name}-{version}.bin").read_bytes()
            self.assertEqual(flash[offset:offset + len(data)], data)
        return flash


class Installation(Case):
    def test_an_empty_board_with_tailscale(self):
        board = self.board("blank")
        page = self.open(board)
        self.found(page)
        before = len(page.requests)
        page.press("Continue")
        page.wait("How would you like to connect?")
        self.assertIn("Version 0.2.0.", page.text)
        self.assertNotIn("0.1.0", page.text)
        page.press("Continue")
        page.wait("Connect to your Wi-Fi.")
        self.assertIn("2.4 GHz", page.text)
        # Only the chosen image is loaded, and nothing after it.
        files = [f"{self.origin}/images/0.2.0/{part}-portsprout_air-0.2.0.bin"
                 for part in ("bootloader", "table", "image")]
        self.assertEqual(sorted(page.requests[before:]), sorted(files))
        self.enter_wifi(page)
        page.wait("Ready to install.")
        self.assertIn(SSID, page.text)
        self.assertIn("Version 0.2.0", page.text)
        page.press("Install Portsprout")
        page.wait("Sign in to Tailscale.")
        link = page.run("document.querySelector('.actions a').href")
        self.assertEqual(link, "https://login.example.com/a/1f2e3d4c5b6a")
        page.wait("Your Portsprout is online.")
        self.assertIn("Not tried yet", page.text)
        self.assertNotIn("connected.", page.text)
        page.press("Copy the address")
        address = page.run("navigator.clipboard.readText()")
        self.assertRegex(address, r"^192\.0\.2\.\d+$")
        self.assertIn(address, page.text)
        page.press("Finish")
        page.wait("You can unplug the board.")

        flash = self.installed(board, "portsprout_air")
        settings = flash[SETTINGS:SETTINGS + 0x6000]
        self.assertIn(SSID.encode() + PASSWORD.encode(), settings)
        # The slot comes first and the choice of the slot last.
        slot = [SLOT + i * 0x10000 for i in range(17)]
        self.assertEqual(board.log[:17], slot)
        self.assertIn(board.log[-1], (0x10000, 0x11000))
        self.assertEqual(len(page.requests), before + len(files))

    def test_without_a_network_after_loading(self):
        board = self.board("blank")
        page = self.open(board)

        def network(offline):
            page.call("Network.emulateNetworkConditions", offline=offline, latency=0,
                      downloadThroughput=-1, uploadThroughput=-1)
        network(True)
        self.found(page)
        page.press("Continue")
        page.press("Continue")
        page.wait("The software could not be downloaded.")
        self.assertIn("Nothing on the board was changed.", page.text)
        self.assertTrue(all("DISCONNECTED" in m for m in page.messages))
        page.messages.clear()
        network(False)
        page.press("Download again")
        page.wait("Connect to your Wi-Fi.")
        network(True)
        page.press("Back")
        page.press("Continue")
        self.enter_wifi(page)
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")

    def test_wireguard(self):
        board = self.board("blank", "signal=-83")
        page = self.open(board)
        self.assertIn(f"{self.origin}/mono.ttf", page.requests)
        self.found(page)
        page.press("Continue")
        page.press("WireGuard")
        page.press("Continue")
        page.wait("Add your WireGuard file.")
        self.enter_tunnel(page, TUNNEL.replace("[Peer]", "DNS = 192.0.2.53\n[Peer]"))
        page.wait("Change one line")
        self.assertIn("Line 4:", page.text)
        path = folder / "tunnel.conf"
        path.write_text(TUNNEL)
        page.choose_file("Choose the file again", path)
        page.wait("Your file works.")
        self.assertIn("vpn.example.com:51820", page.text)
        self.assertNotIn(KEYS[1], page.run("document.documentElement.outerHTML"))
        page.press("Continue")
        self.enter_wifi(page)
        page.wait("Ready to install.")
        secrets = (PASSWORD.encode(), b"\x02" * 32)
        # The rules hold the file from the start, and get the password when the board asks.
        self.assertEqual(page.remembers(*secrets), [secrets[1]])
        page.press("Install Portsprout")
        page.wait("Connect your WireGuard server.")
        self.assertEqual(page.remembers(*secrets), [])
        self.assertRegex(page.text, r"PublicKey = [\w+/]{43}=")
        page.press("Copy")
        page.wait("Your Portsprout is online.")
        self.assertIn("weak", page.text)
        flash = self.installed(board, "portsprout_air_wireguard")
        self.assertIn(b"\x02" * 32, flash[SETTINGS:SETTINGS + 0x6000])

    def test_an_update_keeps_the_settings(self):
        board = self.board("tailscale")
        before = board.flash
        page = self.open(board)
        self.found(page, "This board already runs")
        page.press("Continue")
        page.press("Continue")
        page.wait("Which network should the board use?")
        self.assertIn("Stays on example-wifi.", page.text)
        page.press("Continue")
        page.wait("Ready to install.")
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")
        flash = self.installed(board, "portsprout_air", OTHER_SLOT)
        self.assertEqual(flash[SETTINGS:SETTINGS + 0x6000], before[SETTINGS:SETTINGS + 0x6000])
        self.assertEqual(flash[SLOT:SLOT + 0x100000], before[SLOT:SLOT + 0x100000])

    def test_with_the_keyboard(self):
        page = self.open(self.board("blank"))

        def go(name):
            self.go(page, name)
        go("Connect device")
        page.wait("Portsprout Air detected")
        self.assertEqual(page.run("document.activeElement.tagName"), "H1")
        go("Continue")
        page.wait("How would you like to connect?")
        page.key("Tab", 9)
        page.key("ArrowDown", 40)
        self.assertEqual(page.run("document.querySelector(':checked').value"), "1")
        page.key("ArrowUp", 38)
        page.key("Enter", 13)
        self.enter_wifi(page)
        page.wait("Ready to install.")
        go("Install Portsprout")
        page.wait("Your Portsprout is online.")

    def test_another_network_on_the_same_board(self):
        board = self.board("tailscale")
        page = self.open(board)
        self.found(page, "This board already runs")
        page.press("Continue")
        page.press("Continue")
        page.wait("Which network should the board use?")
        page.press("Change")
        page.press("Continue")
        self.enter_wifi(page)
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")
        self.assertIn(SSID.encode(), board.flash[SETTINGS:SETTINGS + 0x6000])

    def test_another_service_needs_consent(self):
        board = self.board("wireguard")
        page = self.open(board)
        self.found(page, "This board already runs")
        page.press("Continue")
        page.press("Tailscale")
        page.press("Continue")
        page.wait("Change to Tailscale?")
        page.press("Keep WireGuard")
        page.wait("How would you like to connect?")
        page.press("Tailscale")
        page.press("Continue")
        page.press("Change to Tailscale")
        self.enter_wifi(page)
        page.wait("Ready to install.")
        self.assertIn("This erases all settings on the board. You have not saved a backup here.", page.text)
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")
        self.assertNotIn(b"example-wifi", board.flash[SETTINGS:SETTINGS + 0x6000])

    def test_the_program_runs_again_after_giving_up(self):
        board = self.board("other")
        flash = board.flash
        page = self.open(board)
        self.found(page, "This board has another program.")
        page.press("Continue without one")
        page.wait("How would you like to connect?")
        resets = board.resets
        page.press("Cancel")
        page.wait("Let’s set up")
        end = time.monotonic() + 5
        while board.resets == resets and time.monotonic() < end:
            time.sleep(0.05)
        self.assertEqual(board.resets, resets + 1)
        self.assertIsNone(board.loader)
        self.assertEqual(board.flash, flash)

    def test_a_new_start_while_the_board_restarts(self):
        board = self.board("other")
        page = self.open(board)
        self.found(page, "This board has another program.")
        page.press("Cancel")
        self.found(page, "This board has another program.")


class Backup(Case):
    """What the page says about a backup, and what it knows."""
    NAME = "portsprout-backup.bin"
    NONE = "You have not saved a backup here."
    SKIPPED = "You chose to continue without a backup."
    ASKED = "asked your browser to save a backup, but cannot see whether it did."
    VERIFIED = "Your backup was saved and checked."

    def says(self, page, state=None):
        """The page says this about the backup, and nothing else."""
        for words in (self.NONE, self.SKIPPED, self.ASKED, self.VERIFIED):
            (self.assertIn if words == state else self.assertNotIn)(words, page.text)

    def foreign(self, **more):
        """A board with another program."""
        self.page = self.open(self.board("other"), **more)
        self.flash = self.page.board.flash
        self.found(self.page, "This board has another program.")
        self.says(self.page)
        return self.page

    def read(self, page):
        page.press("Save a backup")
        page.wait("The backup is ready to save.")
        self.assertIn("It is not in a file yet.", page.text)
        self.assertEqual(page.copies(len(self.flash)), 1)

    def downloads(self, allowed):
        """What the user or the browser does with a download. Returns the folder."""
        place = pathlib.Path(tempfile.mkdtemp(dir=folder))
        behavior = "allow" if allowed else "deny"
        self.page.chrome.call("Browser.setDownloadBehavior", behavior=behavior,
                              browserContextId=self.page.context, downloadPath=str(place))
        return place

    def downloaded(self, page):
        """The file that the browser has saved."""
        place = self.downloads(True)
        page.press("Save the file")
        page.wait("Check that your backup was saved.")
        path = place / self.NAME
        end = time.monotonic() + 10
        while not path.exists() and time.monotonic() < end:
            time.sleep(0.05)
        self.assertEqual(path.read_bytes(), self.flash)
        return path

    def shows(self, page, text):
        end = time.monotonic() + 10
        while text not in page.text and time.monotonic() < end:
            time.sleep(0.03)
        self.assertIn(text, page.text)

    def to_the_review(self, page):
        page.wait("How would you like to connect?")
        page.press("Continue")
        self.enter_wifi(page)
        page.wait(("Another program left settings", "Ready to install."))
        if page.title != "Ready to install.":
            page.press("Continue")
        page.wait("Ready to install.")
        self.assertIn("This erases the program", page.text)

    def installs(self, page):
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")
        self.installed(page.board, "portsprout_air")

    def test_skipped_at_the_start(self):
        page = self.foreign()
        page.press("Continue without one")
        self.to_the_review(page)
        self.says(page, self.SKIPPED)
        self.installs(page)

    def test_read_but_never_saved(self):
        page = self.foreign()
        self.read(page)
        page.press("Continue without a backup")
        self.to_the_review(page)
        self.says(page, self.SKIPPED)
        self.assertEqual(page.copies(len(self.flash)), 0)

    def test_a_download_that_does_not_happen(self):
        page = self.foreign()
        self.read(page)
        place = self.downloads(False)
        page.press("Save the file")
        page.wait("Check that your backup was saved.")
        self.assertIn("This page cannot see whether your browser saved", page.text)
        page.press("Save it again")
        self.shows(page, "Your browser was asked to save it again.")
        page.press("Continue without checking")
        self.to_the_review(page)
        self.says(page, self.ASKED)
        self.assertEqual(list(place.iterdir()), [])
        self.assertEqual(page.copies(len(self.flash)), 0)

        # Reading it again is the only way to a backup now.
        page.press("Check the backup")
        page.wait("Check that your backup was saved.")
        self.assertIn("This page no longer has a copy of its own.", page.text)
        self.assertNotIn("Save it again", page.text)
        page.press("Read the board again")
        page.wait("The backup is ready to save.")
        path = self.downloaded(page)
        page.choose_file("Choose the file", path)
        page.wait("Your backup is saved and correct.")
        page.press("Continue")
        page.wait("Ready to install.")
        self.says(page, self.VERIFIED)
        self.assertNotIn("Check the backup", page.text)
        self.installs(page)

    def test_a_file_that_is_checked(self):
        page = self.foreign()
        self.read(page)
        path = self.downloaded(page)
        self.says(page)
        page.choose_file("Choose the file", path)
        page.wait("Your backup is saved and correct.")
        self.assertEqual(page.copies(len(self.flash)), 0)
        page.press("Continue")
        self.to_the_review(page)
        self.says(page, self.VERIFIED)

        # It belongs to this board. The next one starts without.
        page.press("Cancel")
        self.found(page, "This board has another program.")
        self.assertIn("A backup lets you put it back later.", page.text)
        page.press("Continue without one")
        self.to_the_review(page)
        self.says(page, self.SKIPPED)

    def test_a_check_after_the_page_has_forgotten_its_copy(self):
        page = self.foreign()
        self.read(page)
        path = self.downloaded(page)
        page.press("Continue without checking")
        page.wait("How would you like to connect?")
        page.press("Back")
        page.wait("This board has another program.")
        self.says(page, self.ASKED)
        page.press("Check the backup")
        page.wait("Check that your backup was saved.")
        page.choose_file("Choose the file", path)
        page.wait("Your backup is saved and correct.")
        page.press("Continue")
        self.to_the_review(page)
        self.says(page, self.VERIFIED)

    def test_files_that_are_not_the_backup(self):
        page = self.foreign()
        self.read(page)
        path = self.downloaded(page)
        size = len(self.flash)
        middle = size // 2
        changed = bytes([self.flash[middle] ^ 1])
        wrong = path.with_name("wrong.bin")
        for data, words in (
                (self.flash[:-1], f"has {size - 1:,} bytes, but the backup has {size:,}."),
                (self.flash[:size // 3], f"has {size // 3:,} bytes"),
                (self.flash + b"x", f"has {size + 1:,} bytes"),
                (b"", "has 0 bytes"),
                (self.flash[:middle] + changed + self.flash[middle + 1:], "the right size")):
            with self.subTest(words):
                wrong.write_bytes(data)
                page.choose_file("Choose the file", wrong)
                self.shows(page, words)
                self.assertTrue(page.title.startswith("Check that your backup was saved."))
                self.assertEqual(page.run("document.querySelectorAll('[role=alert]').length"), 1)
                self.assertEqual(page.run("document.activeElement.textContent"),
                                 "Choose the file")
        page.press("Continue without checking")
        self.to_the_review(page)
        self.says(page, self.ASKED)
        page.press("Check the backup")
        page.wait("Check that your backup was saved.")
        self.assertNotIn("the right size", page.text)
        page.choose_file("Choose the file", path)
        page.wait("Your backup is saved and correct.")

    def slowly(self, page):
        """Gives the test time while the board is read."""
        send = page.board.send

        def later(data):
            time.sleep(0.02)
            send(data)
        page.board.send = later
        page.press("Save a backup")
        page.wait("Saving a backup.")
        end = time.monotonic() + 20
        while page.run("document.querySelector('progress').value") == 0:
            self.assertLess(time.monotonic(), end)
            time.sleep(0.05)
        page.board.send = send

    def test_a_cable_that_is_pulled_out_while_the_board_is_read(self):
        page = self.foreign()
        self.slowly(page)
        page.unplug()
        page.wait("The board stopped answering.")
        page.board.unplug()
        self.assertIn("The backup is not complete, so this page did not keep it.", page.text)
        self.assertNotIn("Save the file", page.text)
        self.assertEqual(page.copies(len(self.flash)), 0)
        page.plug_in()
        page.press("Try again")
        page.wait("This board has another program.")
        page.press("Continue without one")
        self.to_the_review(page)
        self.says(page, self.SKIPPED)

    def test_a_stop_while_the_board_is_read(self):
        page = self.foreign()
        self.slowly(page)
        page.press("Stop")
        page.wait("This board has another program.")
        self.says(page)
        self.assertNotIn("Save the file", page.text)
        self.assertEqual(page.copies(len(self.flash)), 0)
        self.read(page)

    def test_a_board_that_is_read_with_errors(self):
        page = self.foreign()
        hear = page.board.hear
        page.board.hear = lambda data: hear(data.replace(b"\xff" * 64, b"\xff" * 63 + b"\xfe"))
        page.press("Save a backup")
        page.wait("The board could not be read correctly.")
        self.assertIn("The backup is not complete, so this page did not keep it.", page.text)

    def test_before_the_change_to_another_service(self):
        page = self.open(self.board("wireguard"))
        self.flash = page.board.flash
        self.found(page, "This board already runs")

        def to_the_change():
            page.wait("How would you like to connect?")
            page.press("Tailscale")
            page.press("Continue")
            page.wait("Change to Tailscale?")
        page.press("Continue")
        to_the_change()
        self.assertIn("Only a backup can bring them back.", page.text)
        self.read(page)
        path = self.downloaded(page)
        page.press("Continue without checking")
        page.wait("Change to Tailscale?")
        self.says(page, self.ASKED)
        page.press("Check the backup")
        page.wait("Check that your backup was saved.")
        page.choose_file("Choose the file", path)
        page.wait("Your backup is saved and correct.")
        page.press("Continue")
        page.wait("Change to Tailscale?")
        self.says(page, self.VERIFIED)
        self.assertNotIn("Save a backup", page.text)

    def test_with_the_keyboard(self):
        page = self.foreign()

        def go(name):
            self.go(page, name)
        go("Save a backup")
        page.wait("The backup is ready to save.")
        self.assertEqual(page.run("document.activeElement.tagName"), "H1")
        place = self.downloads(True)
        go("Save the file")
        page.wait("Check that your backup was saved.")
        self.assertEqual(page.run("document.activeElement.tagName"), "H1")
        path = place / self.NAME
        end = time.monotonic() + 10
        while not path.exists() and time.monotonic() < end:
            time.sleep(0.05)
        page.choose_file("Choose the file", path, press=go)
        page.wait("Your backup is saved and correct.")
        self.assertEqual(page.run("document.activeElement.tagName"), "H1")
        go("Continue")
        page.wait("How would you like to connect?")

    # Chrome and Edge let the page write the file and read it back.

    def test_a_file_that_the_page_writes(self):
        page = self.foreign(picker=True)
        self.read(page)
        page.press("Save the file")
        page.wait("Your backup is saved and correct.")
        saved = page.run(f"""(async () => {{
            const folder = await navigator.storage.getDirectory();
            const file = await (await folder.getFileHandle('{self.NAME}')).getFile();
            const hash = await crypto.subtle.digest('SHA-256', await file.arrayBuffer());
            return [file.size, new Uint8Array(hash).join()];
        }})()""")
        self.assertEqual(saved, [len(self.flash),
                                 ",".join(map(str, hashlib.sha256(self.flash).digest()))])
        self.assertEqual(page.copies(len(self.flash)), 0)
        page.press("Continue")
        self.to_the_review(page)
        self.says(page, self.VERIFIED)

    def test_a_file_that_the_page_cannot_write(self):
        page = self.foreign(picker=True)
        self.read(page)
        page.run("fakePicker.does = 'cancel'")
        page.press("Save the file")
        self.shows(page, "No file was saved.")
        for does in ("fill", "cut", "change"):
            with self.subTest(does):
                page.run(f"fakePicker.does = '{does}'")
                used = page.run("fakePicker.used")
                page.press("Save the file")
                self.shows(page, "The file could not be saved completely.")
                self.assertNotIn("No file was saved.", page.text)
                self.assertEqual(page.run("fakePicker.used"), used + 1)
        page.press("Continue without a backup")
        self.to_the_review(page)
        self.says(page, self.SKIPPED)

    def test_a_browser_that_does_not_let_the_page_write(self):
        page = self.foreign(picker=True)
        self.read(page)
        page.run("fakePicker.does = 'refuse'")
        page.choose_file("Choose the file", self.downloaded(page))
        page.wait("Your backup is saved and correct.")

    def test_on_a_narrow_screen(self):
        for dark in (False, True):
            with self.subTest(dark=dark):
                page = self.foreign(width=320, height=640, dark=dark)

                def fits():
                    self.assertLessEqual(page.run("document.documentElement.scrollWidth"), 320)
                self.read(page)
                fits()
                path = self.downloaded(page)
                fits()
                page.choose_file("Choose the file", __file__)
                self.shows(page, "It is another file")
                fits()
                page.choose_file("Choose the file", path)
                page.wait("Your backup is saved and correct.")
                fits()


class Versions(Case):
    def to_the_versions(self, *arguments, service="Tailscale", place=None):
        page = self.open(self.board(*arguments), place)
        page.press("Connect device")
        page.wait("Portsprout Air detected" if arguments[0] == "blank" else "This board")
        page.press("Continue")
        page.press(service)
        page.press("Choose another version")
        page.wait(f"Which version for {service}?")
        return page

    def names(self, page):
        return page.run("[...document.querySelectorAll('.choice b')].map((b) => b.textContent)")

    def test_an_older_version(self):
        page = self.to_the_versions("blank", service="WireGuard")
        self.assertEqual(self.names(page), ["Pre-release 0.3.0-rc.1", "Version 0.2.0",
                                            "Version 0.1.0", "Local build abcdef01"])
        self.assertEqual(page.run("document.querySelector(':checked').value"), "1")
        self.assertIn("It lacks what 0.2.0 has fixed.", page.text)
        page.press("Version 0.1.0")
        page.press("Continue")
        self.enter_tunnel(page)
        page.wait("Your file works.")
        page.press("Continue")
        self.enter_wifi(page)
        page.wait("Ready to install.")
        self.assertIn("Version 0.1.0", page.text)
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")
        self.installed(page.board, "portsprout_air_wireguard", version="0.1.0")

    def test_a_local_build(self):
        place = build(folder / "local", *sorted(builds.iterdir()))
        self.addCleanup(shutil.rmtree, place)
        page = self.open(self.board("blank"), place)
        self.found(page)
        page.press("Continue")
        page.wait("How would you like to connect?")
        self.assertIn("Local build abcdef01.", page.text)
        self.assertNotIn("Choose another version", page.text)
        page.press("Continue")
        self.enter_wifi(page)
        page.wait("Ready to install.")
        text = page.run("document.querySelector('main').textContent")
        self.assertIn("Local build abcdef01", text)
        self.assertNotIn("0.2.0", text)

    def test_versions_that_the_board_refuses(self):
        page = self.to_the_versions("tailscale", "age=2")
        self.assertEqual(self.names(page), ["Pre-release 0.3.0-rc.1", "Version 0.2.0"])
        self.assertIn("Not listed: 2, because the board refuses them.", page.text)

    def test_a_board_that_refuses_all_versions(self):
        page = self.open(self.board("tailscale", "age=3"))
        self.found(page, "This board already runs")
        page.press("Continue")
        page.wait("This page has no version for your board.")

    def test_settings_of_a_newer_version(self):
        page = self.to_the_versions("tailscale", "version=0.2.0")
        page.press("Version 0.1.0")
        page.press("Continue")
        page.wait("Which network should the board use?")
        self.assertIn("The board has version 0.2.0, which is newer than 0.1.0.", page.text)
        page.press("Back")
        page.press("Continue")
        page.wait("Which network should the board use?")

    def test_the_order_of_versions(self):
        page = self.open()
        examples = json.loads((EXAMPLES / "versions.json").read_text())["releases"]
        for order in (examples, [
                "0.1.0-alpha", "0.1.0-alpha.1", "0.1.0-alpha.beta", "0.1.0-beta.2",
                "0.1.0-beta.11", "0.1.0-rc-1.1", "0.1.0", "0.2.0", "0.10.0",
                "1.0.0-9007199254740992", "1.0.0-9007199254740993", "1.0.0"]):
            got = page.run(f"""import('./images.js').then(({{ compare }}) => {{
                const all = {json.dumps(order)};
                return all.map((a) => all.map((b) => Math.sign(compare(a, b))));
            }})""")
            size = range(len(order))
            self.assertEqual(got, [[(a > b) - (a < b) for b in size] for a in size])
            self.assertEqual(sorted(order[::-1], key=page_build.order), order)

    def test_which_versions_are_releases(self):
        examples = json.loads((EXAMPLES / "versions.json").read_text())
        page = self.open()
        for kind, versions in examples.items():
            right = [kind == "releases"] * len(versions)
            self.assertEqual(page.run(f"""import('./images.js').then(({{ isRelease }}) =>
                {json.dumps(versions)}.map((v) => isRelease(v)))"""), right, versions)
            self.assertEqual([page_build.is_release(v) for v in versions], right, versions)

    def test_the_example_of_a_release(self):
        example = page_build.description(EXAMPLES / "release.json")
        place = self.copy_of_the_site()
        (place / "releases.json").write_text(json.dumps(
            {"format": 1, "releases": [example], "local": []}))
        page = self.open(place=place)
        got = page.run("""(async () => {
            const [{ list }, { Rules }] = await Promise.all(
                [import('./images.js'), import('./rules.js')]);
            return list(await Rules.load(await (await fetch('rules.wasm')).arrayBuffer()));
        })()""")
        self.assertEqual(len(got), 2)
        for image, said in zip(got, example["images"]):
            self.assertEqual(
                [image[k] for k in ("project", "build", "security", "version", "date", "notes")],
                [*(said[k] for k in ("service", "build", "security")),
                 *(example[k] for k in ("version", "date", "notes"))])
            self.assertEqual(image["files"], [
                {"path": f"images/0.2.0/{said[part]['file']}", "size": said[part]["size"],
                 "sha256": said[part]["sha256"]} for part in ("bootloader", "table", "image")])


class Build(unittest.TestCase):
    def refused(self, reason, change, version="0.1.0"):
        place = pathlib.Path(tempfile.mkdtemp(dir=folder))
        shutil.copytree(folder / f"release-{version}", place / "release")
        about = json.loads((place / "release" / "release.json").read_text())
        change(about, place / "release")
        (place / "release" / "release.json").write_text(json.dumps(about))
        answer = subprocess.run(
            [sys.executable, HERE.parent / "build.py", place / "site", place / "release"],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.assertNotEqual(answer.returncode, 0)
        self.assertIn(reason, answer.stdout)
        self.assertFalse((place / "site").exists())

    def test_a_release_that_is_not_what_it_says(self):
        image = "image-portsprout_air-0.1.0.bin"
        for reason, change in [
            ("format 2", lambda a, _: a.update(format=2)),
            ("no version of a release", lambda a, _: a.update(version="0.1.0-dev")),
            ("no version of a release", lambda a, _: a.update(version="0.1.0-rc.1-dev")),
            ("another form", lambda a, _: a.update(date="20270115")),
            ("does not say how", lambda a, _: a["images"][0].pop("options")),
            ("an option that no release", lambda a, _: a["images"][0].update(options=9)),
            ("not what its release.json says", lambda a, _: a["images"][0].update(options=0)),
            ("not what its release.json says", lambda a, _: a.update(version="0.1.1")),
            ("not what its release.json says", lambda a, _: a["images"][0].update(security=2)),
            ("not what its release.json says", lambda a, _: a["images"][0].update(build="0" * 8)),
            ("a file outside", lambda a, _: a["images"][0]["table"].update(file="../table.bin")),
            ("not the file of", lambda _, p: (p / image).write_bytes(b"other")),
        ]:
            with self.subTest(reason):
                self.refused(reason, change)

    def test_an_image_with_an_option_that_belongs_to_one_owner(self):
        release("0.1.1", 1, "2026-11-03", options=9)
        self.refused("an option that no release", lambda *_: None, "0.1.1")
        # It does not help to say something else.
        self.refused("not what its release.json says",
                     lambda a, _: [i.update(options=8) for i in a["images"]], "0.1.1")


class Refusals(Case):
    def unchanged(self, title, *arguments, start="blank"):
        board = self.board(start, *arguments)
        flash = board.flash
        page = self.open(board)
        self.found(page, title)
        self.assertIn("Nothing on the board was changed.", page.text)
        self.assertEqual((board.log, board.flash), ([], flash))
        # The program on the board runs again.
        self.assertIsNone(board.loader)
        return page

    def test_a_wrong_chip(self):
        page = self.unchanged("This board is not supported.", "chip=13")
        self.assertIn("ESP32-C6", page.run("document.querySelector('main').textContent"))

    def test_an_unknown_chip(self):
        self.unchanged("This board is not supported.", "chip=99")

    def test_secure_boot(self):
        self.unchanged("This board is locked.", "security=1")

    def test_secure_download_mode(self):
        self.unchanged("This board is locked.", "security=4")

    def test_a_cancelled_choice(self):
        page = self.open(self.board("blank"))
        page.run("fakeSerial.cancels = true")
        self.found(page, "No device was chosen.")
        page.run("fakeSerial.cancels = false")
        self.found(page)

    def test_a_port_in_use(self):
        page = self.open(self.board("blank"))
        page.run("fakeSerial.busy = true")
        self.found(page, "Another program is using the board.")
        page.run("fakeSerial.busy = false")
        page.press("Try again")
        page.wait("Portsprout Air detected")

    def refused_image(self, place, title):
        board = self.board("blank")
        page = self.open(board, place)
        self.found(page)
        page.press("Continue")
        page.press("Continue")
        page.wait(title)
        self.assertEqual(board.log, [])
        return page

    def test_a_damaged_image(self):
        place = self.copy_of_the_site()
        image = place / "images" / "0.2.0" / "image-portsprout_air-0.2.0.bin"
        good = image.read_bytes()
        image.write_bytes(good[:-1000] + bytes([good[-1000] ^ 1]) + good[-999:])
        page = self.refused_image(place, "The downloaded software is damaged.")
        self.assertIn("Nothing on the board was changed.".lower(), page.text.lower())
        page.press("Back")
        page.wait("How would you like to connect?")
        page.press("Continue")
        page.wait("The downloaded software is damaged.")
        image.write_bytes(good)
        page.press("Download again")
        page.wait("Connect to your Wi-Fi.")

    def test_an_image_that_the_rules_refuse(self):
        # The checksum of the list is right, but the image itself is not sound.
        place = self.copy_of_the_site()
        image = place / "images" / "0.2.0" / "image-portsprout_air-0.2.0.bin"
        data = bytearray(image.read_bytes())
        data[-1000] ^= 1
        image.write_bytes(data)
        listed = place / "releases.json"
        old = hashlib.sha256((versions[1] / image.name).read_bytes()).hexdigest()
        new = hashlib.sha256(data).hexdigest()
        self.assertIn(old, listed.read_text())
        listed.write_text(listed.read_text().replace(old, new))
        self.refused_image(place, "The downloaded software is damaged.")

    def test_an_image_that_differs_from_the_list(self):
        place = self.copy_of_the_site()
        listed = json.loads((place / "releases.json").read_text())
        for change in ({"version": "0.2.1"}, {"images": [
                {**i, "security": 3} for i in listed["releases"][1]["images"]]}):
            with self.subTest(change):
                releases = [listed["releases"][0], {**listed["releases"][1], **change}]
                (place / "releases.json").write_text(json.dumps({**listed, "releases": releases}))
                (place / "images" / "0.2.1").mkdir(exist_ok=True)
                for path in (place / "images" / "0.2.0").iterdir():
                    shutil.copy(path, place / "images" / "0.2.1")
                page = self.refused_image(place, "The downloaded software is damaged.")
                self.assertIn("not what the list says",
                              page.run("document.querySelector('main').textContent"))

    def test_lists_that_the_page_refuses(self):
        place = self.copy_of_the_site()
        listed = place / "releases.json"
        good = json.loads(listed.read_text())
        elsewhere = json.loads(listed.read_text())
        elsewhere["releases"][0]["images"][0]["image"]["file"] = "../../image.bin"
        for text, title in [
            (json.dumps({**good, "format": 2}), "This page is out of date."),
            (json.dumps(elsewhere), "The downloaded software is damaged."),
            ("[", "The downloaded software is damaged."),
        ]:
            with self.subTest(title):
                listed.write_text(text)
                self.open(place=place, start=title)

    def test_no_images(self):
        place = build(folder / "empty")
        self.addCleanup(shutil.rmtree, place)
        self.open(place=place, start="There is no software to install here yet.")

    def test_a_browser_without_web_serial(self):
        page = self.open(start="This browser cannot install Portsprout.", serial=False)
        self.assertNotIn("Connect device", page.text)

    def test_wifi_that_cannot_work(self):
        page = self.open(self.board("blank"))
        self.found(page)
        page.press("Continue")
        page.press("Continue")
        page.wait("Connect to your Wi-Fi.")
        page.fill(passphrase="short")
        page.press("Continue")
        self.assertIn("Enter the name of the network.", page.text)
        self.assertEqual(page.run("document.activeElement.name"), "name")
        page.fill(name="ä" * 17, passphrase="long enough")
        page.press("Continue")
        self.assertIn("at most 32 bytes", page.text)
        page.fill(name=SSID, passphrase="short")
        page.press("Continue")
        self.assertIn("at least 8 characters", page.text)
        self.assertEqual(page.run("document.activeElement.name"), "passphrase")
        page.fill(passphrase="x" * 64)
        page.press("Continue")
        self.assertIn("at most 63 characters", page.text)


class Trouble(Case):
    def to_the_installation(self, page):
        self.found(page)
        page.press("Continue")
        page.press("Continue")
        self.enter_wifi(page)
        page.wait("Ready to install.")
        page.press("Install Portsprout")

    def test_a_cable_that_is_pulled_out(self):
        board = self.board("blank", "block=100")
        page = self.open(board)
        self.to_the_installation(page)
        page.wait("Installing Portsprout.")
        while len(board.loader.writes) < 5:
            time.sleep(0.02)
        page.unplug()
        page.wait("The installation stopped.", 3)
        board.unplug()
        self.assertIn("The board may not start until this is done.", page.text)
        page.plug_in()
        page.press("Continue installing")
        page.wait("Your Portsprout is online.")
        flash = self.installed(board, "portsprout_air")
        self.assertIn(PASSWORD.encode(), flash[SETTINGS:SETTINGS + 0x6000])

    def test_a_cable_that_is_pulled_out_during_the_questions(self):
        board = self.board("blank")
        page = self.open(board)
        self.found(page)
        page.unplug()
        board.unplug()
        page.press("Continue")
        page.press("Continue")
        page.plug_in()
        self.enter_wifi(page)
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")
        self.installed(board, "portsprout_air")

    def test_a_flash_that_loses_data(self):
        board = self.board("blank")
        page = self.open(board)
        self.found(page)
        page.press("Continue")
        page.press("Continue")
        self.enter_wifi(page)
        page.wait("Ready to install.")
        hear = board.hear

        def changed(data):
            # The answer to the question for the checksum of a block
            if data.startswith(b"\xc0\x01\x13"):
                data = data[:9] + bytes([data[9] ^ 1]) + data[10:]
            hear(data)
        board.hear = changed
        page.press("Install Portsprout")
        page.wait("The board does not hold what was written.")
        board.hear = hear
        page.press("Continue installing")
        page.wait("Your Portsprout is online.")

    def test_a_stop(self):
        board = self.board("tailscale", "block=100")
        page = self.open(board)
        self.found(page, "This board already runs")
        page.press("Continue")
        page.press("Continue")
        page.wait("Which network should the board use?")
        page.press("Continue")
        page.press("Install Portsprout")
        page.press("Stop")
        page.wait("Stop the installation?")
        self.assertIn("The previous version stays", page.text)
        page.press("Stop")
        page.wait("You stopped the installation.")
        self.assertIn("The previous version still starts.", page.text)
        page.press("Continue installing")
        page.wait("Your Portsprout is online.")

    def test_a_refused_password(self):
        board = self.board("blank")
        page = self.open(board)
        self.found(page)
        page.press("Continue")
        page.press("Continue")
        self.enter_wifi(page, "wrong password")
        page.press("Install Portsprout")
        page.wait(f"The board could not join {SSID}.")
        self.assertIn("The password is probably wrong.", page.text)
        page.press("Show")
        page.run("document.activeElement.blur()")
        page.fill(passphrase=PASSWORD)
        page.run("document.querySelector('h1').focus()")
        time.sleep(0.6)  # The board repeats its report, and the page draws itself again.
        state = page.run("""(() => {
            const button = document.querySelector('.entry button');
            const field = document.querySelector('[name=passphrase]');
            return [button.ariaLabel, field.type, field.value, document.activeElement.tagName];
        })()""")
        self.assertEqual(state, ["Hide password", "text", PASSWORD, "H1"])
        page.press("Try again")
        page.wait("Your Portsprout is online.")
        self.assertIn(PASSWORD.encode(), board.flash[SETTINGS:SETTINGS + 0x6000])

    def test_a_cable_that_is_pulled_out_while_the_board_connects(self):
        board = self.board("blank")
        page = self.open(board)
        self.to_the_installation(page)
        page.wait("Sign in to Tailscale.")
        page.unplug()
        board.unplug()
        end = time.monotonic() + 6
        while "The cable was removed." not in page.text and time.monotonic() < end:
            time.sleep(0.05)
        self.assertIn("The cable was removed.", page.text)
        page.plug_in()
        page.wait("Your Portsprout is online.")

    def test_a_board_that_does_not_answer(self):
        board = self.board("blank")
        board.send = lambda data: None
        page = self.open(board)
        self.found(page, "The board does not answer.")
        self.assertIn("BOOT", page.text)


@unittest.skipUnless("QEMU" in os.environ, "needs QEMU and two builds of the firmware")
class Emulator(Case):
    """The ROM code of the ESP32-C3 gets the image of AIR_BUILD. QEMU has no radio, so that
    the image and the bootloader of AIR_EMULATED take their place before the board starts."""

    def test_a_real_image(self):
        built, emulated = (pathlib.Path(os.environ[n]) for n in ("AIR_BUILD", "AIR_EMULATED"))
        image, stand_in = (next(b.glob("portsprout_*.bin")).read_bytes()
                           for b in (built, emulated))
        wireguard = b"portsprout_air_wireguard" in image[:512]

        def replace(flash):
            if flash[SLOT:SLOT + len(image)] != image:
                return flash
            boot = (emulated / "bootloader" / "bootloader.bin").read_bytes()
            whole = stand_in.ljust(OTHER_SLOT - SLOT, b"\xff")
            return boot + flash[len(boot):SLOT] + whole + flash[OTHER_SLOT:]

        place = build(folder / "real", built)
        self.addCleanup(shutil.rmtree, place)
        board = boards.Emulated(os.environ["QEMU"], folder, replace)
        self.addCleanup(board.end)
        page = self.open(board, place)
        self.found(page)
        page.press("Continue")
        page.press("Continue")
        if wireguard:
            self.enter_tunnel(page)
            page.wait("Your file works.")
            page.press("Continue")
        self.enter_wifi(page)
        page.press("Install Portsprout")
        # The emulator needs minutes to write, and reaches neither service.
        page.wait("Connect your WireGuard server." if wireguard
                  else ("Connecting to", "The board has no connection."), 900)
        self.assertEqual(board.problems, [])
        flash = board.flash
        self.assertEqual(flash[SLOT:SLOT + len(image)], image)
        bootloader = (built / "bootloader" / "bootloader.bin").read_bytes()
        self.assertEqual(flash[:len(bootloader)], bootloader)
        board.stop()
        settings = board.file.read_bytes()[SETTINGS:SETTINGS + 0x6000]
        self.assertIn(SSID.encode() + PASSWORD.encode(), settings)


if __name__ == "__main__":
    unittest.main()
