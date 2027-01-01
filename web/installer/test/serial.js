// Stands in for navigator.serial. The other side of the port is a board in boards.py. It
// fails where the browser would, with the same errors.
(() => {
  const ESPRESSIF = { usbVendorId: 0x303a, usbProductId: 0x1001 };
  const waiting = new Map();
  let count = 0;

  function call(what, more = {}) {
    count += 1;
    const id = count;
    return new Promise((resolve) => {
      waiting.set(id, resolve);
      window.toBoard(JSON.stringify({ id, what, ...more }));
    });
  }
  const error = (name, message) => new DOMException(message, name);
  const base64 = (bytes) => btoa(Array.from(bytes, (b) => String.fromCharCode(b)).join(''));

  class Port extends EventTarget {
    connected = true;
    #open = false;
    #size = 0;
    #queue = [];
    #broken = null;
    #readable = null;
    #writable = null;
    #wake = () => {};

    getInfo() {
      return { ...ESPRESSIF };
    }

    async open({ baudRate, bufferSize = 255 } = {}) {
      if (this.#open) throw error('InvalidStateError', 'The port is already open.');
      if (!(baudRate > 0)) throw new TypeError('Requested baud rate must be greater than zero.');
      if (!this.connected || serial.busy) {
        throw error('NetworkError', 'Failed to open serial port.');
      }
      this.#open = true;
      this.#size = bufferSize;
      this.#queue = [];
      this.#broken = null;
      await call('open');
    }

    get readable() {
      if (!this.#open || !this.connected) return null;
      this.#readable ??= new ReadableStream({
        pull: async (controller) => {
          while (this.#queue.length === 0 && !this.#broken) {
            await new Promise((resolve) => { this.#wake = resolve; });
          }
          if (this.#broken) {
            controller.error(this.#broken);
            this.#readable = null;
            this.#broken = null;
          } else {
            controller.enqueue(this.#queue.shift());
          }
        },
        cancel: () => { this.#readable = null; },
      }, { highWaterMark: 0 });
      return this.#readable;
    }

    get writable() {
      if (!this.#open || !this.connected) return null;
      this.#writable ??= new WritableStream({
        write: (bytes) => {
          if (!this.connected) throw error('NetworkError', 'The device has been lost.');
          if (!(bytes instanceof Uint8Array)) throw new TypeError('No bytes');
          return call('write', { data: base64(bytes) });
        },
        close: () => { this.#writable = null; },
        abort: () => { this.#writable = null; },
      });
      return this.#writable;
    }

    async setSignals({ dataTerminalReady, requestToSend }) {
      if (!this.#open) throw error('InvalidStateError', 'The port is closed.');
      if (!this.connected) throw error('NetworkError', 'Failed to set control signals.');
      await call('signals', { dtr: dataTerminalReady, rts: requestToSend });
    }

    async close() {
      if (!this.#open) throw error('InvalidStateError', 'The port is already closed.');
      if (this.#readable?.locked || this.#writable?.locked) {
        throw new TypeError('Cannot cancel a locked stream');
      }
      this.#open = false;
      this.#readable = null;
      this.#writable = null;
      await call('close');
    }

    receive(data) {
      if (!this.#open) return;
      this.#queue.push(Uint8Array.from(atob(data), (c) => c.charCodeAt(0)));
      if (this.#queue.reduce((sum, b) => sum + b.length, 0) > this.#size) {
        this.#fail(error('BufferOverrunError', 'Buffer overrun'));
      }
      this.#wake();
    }

    #fail(reason) {
      this.#queue = [];
      this.#broken = reason;
      this.#wake();
    }

    lose() {
      this.#fail(error('NetworkError', 'The device has been lost.'));
      this.connected = false;
      this.dispatchEvent(new Event('disconnect', { bubbles: true }));
    }
  }

  class Serial extends EventTarget {
    /** What the user does in the list of the browser. */
    cancels = false;
    /** Another program has the port. */
    busy = false;
    port = new Port();
    #granted = new Set();

    async requestPort({ filters = [] } = {}) {
      if (!navigator.userActivation.isActive) {
        throw error('SecurityError', 'Must be handling a user gesture to show a permission request.');
      }
      const { usbVendorId, usbProductId } = this.port.getInfo();
      const shown = this.port.connected && (filters.length === 0 || filters.some((f) => (
        f.usbVendorId === usbVendorId && (f.usbProductId ?? usbProductId) === usbProductId)));
      if (!shown || this.cancels) throw error('NotFoundError', 'No port selected by the user.');
      this.#granted.add(this.port);
      return this.port;
    }

    async getPorts() {
      return [...this.#granted].filter((p) => p.connected);
    }

    done(id) {
      waiting.get(id)?.();
      waiting.delete(id);
    }

    /** The browser gives a board that comes back a new port with the old permission. */
    plugIn() {
      const known = this.#granted.has(this.port);
      this.port = new Port();
      if (known) this.#granted.add(this.port);
      this.dispatchEvent(new Event('connect'));
    }
  }

  const serial = new Serial();
  window.fakeSerial = serial;
  Object.defineProperty(navigator, 'serial', { value: serial, configurable: true });
})();
