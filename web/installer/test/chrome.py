"""Drives headless Chrome over its debugging pipe. Python and Chrome are enough."""
import base64
import json
import os
import pathlib
import queue
import shutil
import subprocess
import threading
import time

PLACES = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "google-chrome", "google-chrome-stable", "chromium", "chromium-browser",
]


def executable():
    named = os.environ.get("CHROME")
    found = [shutil.which(p) for p in ([named] if named else PLACES)]
    return next((p for p in found if p), None)


class Chrome:
    def __init__(self, profile):
        to_chrome, self.output = os.pipe()
        self.input, from_chrome = os.pipe()
        options = [
            "--headless=new", "--remote-debugging-pipe", f"--user-data-dir={profile}",
            "--no-first-run", "--no-default-browser-check", "--disable-background-networking",
            "--disable-component-update", "--disable-sync", "--disable-extensions",
            "--hide-scrollbars", "--force-color-profile=srgb",
        ]
        # Chrome reads from descriptor 3 and writes to descriptor 4.
        script = f'exec "$0" "$@" 3<&{to_chrome} 4>&{from_chrome}'
        self.process = subprocess.Popen(
            ["/bin/bash", "-c", script, executable(), *options],
            pass_fds=(to_chrome, from_chrome),
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        os.close(to_chrome)
        os.close(from_chrome)
        self.count = 0
        self.answers = {}
        self.listeners = {}
        self.lock = threading.Condition()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        buffer = b""
        while chunk := os.read(self.input, 1 << 20):
            buffer += chunk
            *messages, buffer = buffer.split(b"\0")
            for message in map(json.loads, messages):
                if "id" in message:
                    with self.lock:
                        self.answers[message["id"]] = message
                        self.lock.notify_all()
                elif listener := self.listeners.get(message.get("sessionId")):
                    listener(message["method"], message["params"])

    def call(self, method, session=None, **params):
        with self.lock:
            self.count += 1
            number = self.count
            message = {"id": number, "method": method, "params": params}
            if session:
                message["sessionId"] = session
            data = json.dumps(message).encode() + b"\0"
            while data:
                data = data[os.write(self.output, data):]
            if not self.lock.wait_for(lambda: number in self.answers, 30):
                raise TimeoutError(method)
            answer = self.answers.pop(number)
        if "error" in answer:
            raise RuntimeError(f"{method}: {answer['error']['message']}")
        return answer["result"]

    def close(self):
        try:
            self.call("Browser.close")
        except (RuntimeError, TimeoutError, OSError):
            self.process.terminate()
        self.process.wait(10)


class Page:
    """A page in a browser context of its own. `board` is on the other side of its port."""

    def __init__(self, chrome, address, board=None, width=1280, height=900, dark=False,
                 calm=True, scale=1, serial=True, picker=False):
        self.chrome, self.board = chrome, board
        self.requests, self.messages, self.events = [], [], queue.Queue()
        self.closed = False
        self.context = chrome.call("Target.createBrowserContext")["browserContextId"]
        target = chrome.call("Target.createTarget", url="about:blank",
                             browserContextId=self.context)["targetId"]
        self.session = chrome.call("Target.attachToTarget", targetId=target,
                                   flatten=True)["sessionId"]
        chrome.listeners[self.session] = self.hear
        origin = "/".join(address.split("/")[:3])
        chrome.call("Browser.grantPermissions", browserContextId=self.context, origin=origin,
                    permissions=["clipboardReadWrite", "clipboardSanitizedWrite"])
        for domain in ("Page", "Runtime", "Network", "Log", "DOM"):
            self.call(f"{domain}.enable")
        self.call("Emulation.setDeviceMetricsOverride", width=width, height=height,
                  deviceScaleFactor=scale, mobile=width < 640)
        self.call("Emulation.setEmulatedMedia", features=[
            {"name": "prefers-color-scheme", "value": "dark" if dark else "light"},
            {"name": "prefers-reduced-motion", "value": "reduce" if calm else "no-preference"}])
        self.call("Runtime.addBinding", name="toBoard")
        here = pathlib.Path(__file__)
        for script in (
                here.with_name("serial.js").read_text() if serial
                else "delete Navigator.prototype.serial;",
                here.with_name("files.js").read_text() if picker
                else "delete window.showSaveFilePicker;"):
            self.call("Page.addScriptToEvaluateOnNewDocument", source=script)
        if board:
            board.receive = self.receive
            threading.Thread(target=self.serve, daemon=True).start()
        self.call("Page.navigate", url=address)

    def call(self, method, **params):
        return self.chrome.call(method, self.session, **params)

    def hear(self, method, params):
        if method == "Runtime.bindingCalled":
            self.events.put(json.loads(params["payload"]))
        elif method == "Network.requestWillBeSent":
            self.requests.append(params["request"]["url"])
        elif method == "Page.fileChooserOpened":
            self.chooser = params["backendNodeId"]
        elif method == "Log.entryAdded":
            self.messages.append(params["entry"]["text"])
        elif method == "Runtime.consoleAPICalled":
            self.messages.append(" ".join(str(a.get("value")) for a in params["args"]))
        elif method == "Runtime.exceptionThrown":
            self.messages.append(str(params["exceptionDetails"]))

    # The port.

    def serve(self):
        while event := self.events.get():
            what = event.pop("what")
            number = event.pop("id")
            if what == "write":
                self.board.write(base64.b64decode(event["data"]))
            else:
                getattr(self.board, what)(**event)
            try:
                self.run(f"fakeSerial.done({number})")
            except RuntimeError:
                if not self.closed:
                    raise

    def receive(self, data):
        self.run(f"fakeSerial.port.receive('{base64.b64encode(data).decode()}')")

    def unplug(self):
        self.run("fakeSerial.port.lose()")

    def plug_in(self):
        self.run("fakeSerial.plugIn()")

    # What a person sees and does.

    def run(self, expression):
        answer = self.call("Runtime.evaluate", expression=expression, awaitPromise=True,
                           returnByValue=True, userGesture=False)
        if "exceptionDetails" in answer:
            raise RuntimeError(answer["exceptionDetails"])
        return answer["result"].get("value")

    @property
    def title(self):
        # The page keeps some words together with a mark that nobody sees.
        return self.run(r"document.querySelector('h1')?.textContent.replaceAll('\u2060', '')")

    @property
    def text(self):
        return self.run("document.querySelector('main').innerText")

    def wait(self, title, seconds=20):
        """Waits for a heading that starts like this, or like one of these."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if (self.title or "").startswith(title):
                return
            time.sleep(0.03)
        raise AssertionError(f"waited for {title!r}, got:\n{self.text}\n{self.messages}")

    def point(self, find):
        """Scrolls to an element and returns its middle."""
        place = self.run(f"""(() => {{
            const e = {find};
            if (!e || e.disabled) return null;
            e.scrollIntoView({{ block: 'nearest', behavior: 'instant' }});
            const b = e.getBoundingClientRect();
            return [b.x + b.width / 2, b.y + b.height / 2];
        }})()""")
        if not place:
            raise AssertionError(f"nothing to press, {find}:\n{self.text}")
        return place

    def press(self, label):
        name = json.dumps(label)
        x, y = self.point("[...document.querySelectorAll('button, a, summary, label.choice')]"
                          f".find((e) => [e.textContent, e.querySelector('b')?.textContent]"
                          f".includes({name}))")
        for kind in ("mousePressed", "mouseReleased"):
            self.call("Input.dispatchMouseEvent", type=kind, x=x, y=y, button="left",
                      clickCount=1)

    def key(self, key, code):
        for kind in ("keyDown", "keyUp"):
            self.call("Input.dispatchKeyEvent", type=kind, key=key, code=key,
                      windowsVirtualKeyCode=code, text="\r" if key == "Enter" else "")

    def fill(self, **fields):
        for name, value in fields.items():
            self.run(f"document.querySelector('[name={name}]').select()")
            self.call("Input.insertText", text=value)

    def choose_file(self, label, path, press=None):
        self.chooser = None
        self.call("Page.setInterceptFileChooserDialog", enabled=True)
        (press or self.press)(label)
        end = time.monotonic() + 5
        while not self.chooser and time.monotonic() < end:
            time.sleep(0.02)
        self.call("DOM.setFileInputFiles", files=[str(path)], backendNodeId=self.chooser)

    def objects(self, kind):
        """All objects of a kind that the page still holds, as a list in the page."""
        prototype = self.call("Runtime.evaluate", expression=f"{kind}.prototype")
        return self.call("Runtime.queryObjects",
                         prototypeObjectId=prototype["result"]["objectId"])["objects"]

    def copies(self, size):
        """How many blobs of this size the page holds."""
        blobs = self.objects("Blob")["objectId"]
        count = self.call(
            "Runtime.callFunctionOn", objectId=blobs, returnByValue=True,
            arguments=[{"value": size}],
            functionDeclaration="""function (size) {
                const own = this.filter((b) => b !== File.prototype);
                return own.filter((b) => b.size === size).length;
            }""")["result"]["value"]
        # The list would keep them.
        self.call("Runtime.releaseObject", objectId=blobs)
        return count

    def remembers(self, *secrets):
        """Which of these bytes are in the memory of the rules."""
        memories = self.objects("WebAssembly.Memory")
        answer = self.call(
            "Runtime.callFunctionOn", objectId=memories["objectId"], returnByValue=True,
            arguments=[{"value": [s.decode("latin-1") for s in secrets]}],
            functionDeclaration="""function (secrets) {
                if (this.length !== 1) throw new Error(`${this.length} memories`);
                const text = new TextDecoder('latin1').decode(this[0].buffer);
                return secrets.map((s) => text.includes(s));
            }""")
        assert "exceptionDetails" not in answer, answer
        return [s for s, held in zip(secrets, answer["result"]["value"]) if held]

    def picture(self, path, whole=False):
        data = self.call("Page.captureScreenshot", format="png", captureBeyondViewport=whole)
        pathlib.Path(path).write_bytes(base64.b64decode(data["data"]))

    def close(self):
        self.closed = True
        if self.board:
            self.board.receive = lambda data: None
        self.events.put(None)
        self.chrome.listeners.pop(self.session, None)
        self.chrome.call("Target.disposeBrowserContext", browserContextId=self.context)
