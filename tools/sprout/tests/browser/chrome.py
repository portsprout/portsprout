"""Drives headless Chrome over its debugging pipe. Python and Chrome are enough."""
import json
import os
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
    """A page in a browser context of its own."""

    def __init__(self, chrome, address, width=1280, height=900):
        self.chrome = chrome
        self.messages = []
        self.context = chrome.call("Target.createBrowserContext")["browserContextId"]
        target = chrome.call("Target.createTarget", url="about:blank",
                             browserContextId=self.context)["targetId"]
        self.session = chrome.call("Target.attachToTarget", targetId=target,
                                   flatten=True)["sessionId"]
        chrome.listeners[self.session] = self.hear
        for domain in ("Page", "Runtime", "Log"):
            self.call(f"{domain}.enable")
        self.call("Emulation.setDeviceMetricsOverride", width=width, height=height,
                  deviceScaleFactor=1, mobile=width < 640)
        self.call("Page.navigate", url=address)

    def call(self, method, **params):
        return self.chrome.call(method, self.session, **params)

    def hear(self, method, params):
        if method == "Log.entryAdded":
            # Advice for pages with a login
            if "not contained in a form" in params["entry"]["text"]:
                return
            self.messages.append(params["entry"]["text"])
        elif method == "Runtime.exceptionThrown":
            self.messages.append(str(params["exceptionDetails"]))

    def run(self, expression):
        answer = self.call("Runtime.evaluate", expression=expression, awaitPromise=True,
                           returnByValue=True)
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

    @property
    def focus(self):
        """The name or the text of what has the focus"""
        return self.run("document.activeElement.name || document.activeElement.textContent")

    def wait(self, title, seconds=30):
        """Waits for a heading that starts like this."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if (self.title or "").startswith(title):
                return
            time.sleep(0.03)
        raise AssertionError(f"waited for {title!r}, got:\n{self.text}\n{self.messages}")

    def wait_text(self, text, seconds=15):
        end = time.monotonic() + seconds
        while text not in self.text:
            if time.monotonic() > end:
                raise AssertionError(f"waited for {text!r}, got:\n{self.text}\n{self.messages}")
            time.sleep(0.03)

    def press(self, label):
        """Clicks in the middle of what has this text or name, when it can be used."""
        name = json.dumps(label)
        find = f"""(() => {{
            const all = [...document.querySelectorAll('a, button, summary, label.choice')];
            const e = all.find((e) => e.ariaDisabled !== 'true'
                && [e.textContent, e.querySelector('b')?.textContent, e.ariaLabel].includes({name}));
            if (!e) return null;
            e.scrollIntoView({{ block: 'nearest', behavior: 'instant' }});
            const b = e.getBoundingClientRect();
            return [b.x + b.width / 2, b.y + b.height / 2];
        }})()"""
        end = time.monotonic() + 5
        while not (place := self.run(find)):
            if time.monotonic() > end:
                raise AssertionError(f"nothing to press, {label!r}:\n{self.text}")
            time.sleep(0.03)
        for kind in ("mousePressed", "mouseReleased"):
            self.call("Input.dispatchMouseEvent", type=kind, x=place[0], y=place[1],
                      button="left", clickCount=1)

    def enter(self):
        for kind in ("keyDown", "keyUp"):
            self.call("Input.dispatchKeyEvent", type=kind, key="Enter", code="Enter",
                      windowsVirtualKeyCode=13, text="\r")

    def fill(self, name, value):
        self.run(f"document.querySelector('[name={name}]').select()")
        if value:
            self.call("Input.insertText", text=value)
        else:
            self.run("document.execCommand('delete')")

    def close(self):
        self.chrome.listeners.pop(self.session, None)
        self.chrome.call("Target.disposeBrowserContext", browserContextId=self.context)
