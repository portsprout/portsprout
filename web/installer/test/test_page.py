"""The page in headless Chrome with simulated boards, see README.md."""
import base64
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
import chrome  # noqa: E402
import serve  # noqa: E402

SPROUT = HERE.parent.parent.parent / "tools" / "sprout"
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
    global folder, program, browser, builds, site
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
    subprocess.run([program, "images", builds], check=True)
    site = build(folder / "site", *sorted(builds.iterdir()))
    browser = chrome.Chrome(folder / "profile")


def tearDownModule():
    browser.close()
    shutil.rmtree(folder, ignore_errors=True)


def build(place, *images):
    subprocess.run([sys.executable, HERE.parent / "build.py", place, *images], check=True,
                   stdout=subprocess.DEVNULL)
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

    def enter_wifi(self, page, password=PASSWORD):
        page.wait("Connect to your Wi-Fi.")
        page.fill(name=SSID, passphrase=password)
        page.press("Continue")

    def enter_tunnel(self, page, text=TUNNEL):
        path = folder / "tunnel.conf"
        path.write_text(text)
        page.choose_file("Choose file", path)

    def installed(self, board, name, slot=SLOT):
        """The flash holds the files of the image and nothing else in the slot."""
        built = builds / name
        flash = board.flash
        image = (built / f"{name}.bin").read_bytes()
        self.assertEqual(flash[slot:slot + len(image)], image)
        for path, offset in (("bootloader/bootloader.bin", 0),
                             ("partition_table/partition-table.bin", 0x8000)):
            data = (built / path).read_bytes()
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
        page.press("Continue")
        self.enter_wifi(page)
        page.wait("Ready to install.")
        self.assertIn(SSID, page.text)
        page.press("Install Portsprout")
        page.wait("Sign in to Tailscale.")
        link = page.run("document.querySelector('.actions a').href")
        self.assertEqual(link, "https://login.example.com/a/1f2e3d4c5b6a")
        page.wait("Your Portsprout is online.")
        self.assertIn("Not tried yet", page.text)
        page.press("Finish")
        page.wait("You can unplug the board.")

        flash = self.installed(board, "portsprout_air")
        settings = flash[SETTINGS:SETTINGS + 0x6000]
        self.assertIn(SSID.encode() + PASSWORD.encode(), settings)
        # The slot comes first and the choice of the slot last.
        slot = [SLOT + i * 0x10000 for i in range(17)]
        self.assertEqual(board.log[:17], slot)
        self.assertIn(board.log[-1], (0x10000, 0x11000))
        self.assertEqual(page.requests[before:], [], "nothing is loaded after the start")

    def test_without_a_network_after_loading(self):
        board = self.board("blank")
        page = self.open(board)
        page.run("new Promise((r) => setTimeout(r, 300))")
        page.call("Network.emulateNetworkConditions", offline=True, latency=0,
                  downloadThroughput=0, uploadThroughput=0)
        self.found(page)
        page.press("Continue")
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
        page.wait("You’re connected.")
        flash = self.installed(board, "portsprout_air", OTHER_SLOT)
        self.assertEqual(flash[SETTINGS:SETTINGS + 0x6000], before[SETTINGS:SETTINGS + 0x6000])
        self.assertEqual(flash[SLOT:SLOT + 0x100000], before[SLOT:SLOT + 0x100000])

    def test_another_network_on_the_same_board(self):
        board = self.board("tailscale")
        page = self.open(board)
        self.found(page, "This board already runs")
        page.press("Continue")
        page.press("Continue")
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
        self.assertIn("All settings on the board are erased.",
                      page.run("document.querySelector('main').textContent"))
        page.press("Install Portsprout")
        page.wait("Your Portsprout is online.")
        self.assertNotIn(b"example-wifi", board.flash[SETTINGS:SETTINGS + 0x6000])

    def test_a_backup(self):
        board = self.board("other")
        flash = board.flash
        page = self.open(board)
        self.found(page, "This board has another program.")
        page.press("Save a backup")
        page.wait("The backup is ready.")
        downloads = folder / "downloads"
        page.chrome.call("Browser.setDownloadBehavior", behavior="allow",
                         browserContextId=page.context, downloadPath=str(downloads))
        page.press("Save the file")
        saved = downloads / "portsprout-backup.bin"
        end = time.monotonic() + 10
        while not saved.exists() and time.monotonic() < end:
            time.sleep(0.05)
        self.assertEqual(saved.read_bytes(), flash)
        page.press("Continue")
        page.wait("How would you like to connect?")
        # The program of the board runs again when the user gives up.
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

    def test_a_damaged_image(self):
        place = folder / "damaged"
        shutil.copytree(site, place)
        self.addCleanup(shutil.rmtree, place)
        image = next(place.glob("images/image-*.bin"))
        data = bytearray(image.read_bytes())
        data[-1000] ^= 1
        image.write_bytes(data)
        board = self.board("blank")
        page = self.open(board, place, "The downloaded software is damaged.")
        data[-1000] ^= 1
        image.write_bytes(data)
        page.press("Download again")
        page.wait("Let’s set up")
        self.assertEqual(board.resets, 0)

    def test_an_image_that_the_rules_refuse(self):
        # The checksum of the manifest is right, but the image itself is not sound.
        import hashlib
        place = folder / "unsound"
        shutil.copytree(site, place)
        self.addCleanup(shutil.rmtree, place)
        manifest = json.loads((place / "manifest.json").read_text())
        entry = manifest["images"][0]["image"]
        data = bytearray((place / entry["path"]).read_bytes())
        data[-1000] ^= 1
        (place / entry["path"]).write_bytes(data)
        entry["sha256"] = hashlib.sha256(data).hexdigest()
        (place / "manifest.json").write_text(json.dumps(manifest))
        self.open(place=place, start="The downloaded software is damaged.")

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
        page.fill(name="ä" * 17, passphrase="long enough")
        page.press("Continue")
        self.assertIn("at most 32 bytes", page.text)
        page.fill(name=SSID, passphrase="short")
        page.press("Continue")
        self.assertIn("at least 8 characters", page.text)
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
        for _ in range(3):
            page.press("Continue")
        page.press("Install Portsprout")
        page.press("Stop")
        page.wait("Stop the installation?")
        self.assertIn("The previous version stays", page.text)
        page.press("Stop")
        page.wait("You stopped the installation.")
        self.assertIn("The previous version still starts.", page.text)
        page.press("Continue installing")
        page.wait("You’re connected.")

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
        page.fill(passphrase=PASSWORD)
        time.sleep(0.3)  # The board repeats its report, and the field keeps its value.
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
        page.wait("Connect your WireGuard server." if wireguard else "Connecting to", 900)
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
