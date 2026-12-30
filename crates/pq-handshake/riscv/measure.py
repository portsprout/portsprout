"""Runs the linked riscv32imc image in the Unicorn emulator (pip: unicorn).

  python measure.py <pq-s.elf> [--no-trace]

Reports, for each handshake step:
  stack   lowest stack byte written, from the entry of the C step
  instr   executed instructions (not cycles)
  secrets key material found in the dead stack after the step
Then repeats the handshake with other secrets and reports the functions whose
sequence of instruction or data addresses depends on them.
"""
import bisect
import collections
import hashlib
import subprocess
import sys

from unicorn import (UC_ARCH_RISCV, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE,
                     UC_MODE_RISCV32, Uc)
from unicorn.riscv_const import (UC_RISCV_REG_A0, UC_RISCV_REG_GP, UC_RISCV_REG_PC,
                                 UC_RISCV_REG_RA, UC_RISCV_REG_SP)

TOOL = "riscv32-esp-elf-"
BASE, SIZE = 0x10000, 0x40000
STACK, STACK_SIZE = 0x80000, 0x20000
RETURN = 0x70000
PAINT = 0xA5
STEPS = ["identity", "identity_bob", "peer", "peer_alice", "start", "receive",
         "authenticate", "respond", "finish"]


class Image:
    def __init__(self, path):
        self.symbols = {}
        functions = []
        for line in subprocess.check_output([TOOL + "nm", "-C", "-S", path], text=True).splitlines():
            fields = line.split(None, 3)  # address, size, type, name
            if len(fields[1]) == 1:  # no size, as for some assembly
                fields = [fields[0], "", fields[1], " ".join(fields[2:])]
            address, name = int(fields[0], 16), fields[3]
            self.symbols[name] = address
            if fields[2] in "tTW":
                functions.append((address, name))
        functions.sort()
        self.starts = [f[0] for f in functions]
        self.names = [f[1] for f in functions]
        flat = path + ".bin"
        subprocess.check_call([TOOL + "objcopy", "-O", "binary", path, flat])
        self.code = open(flat, "rb").read()

    def function(self, address):
        return self.names[bisect.bisect_right(self.starts, address) - 1]


class Machine:
    def __init__(self, image, secrets, trace=False):
        self.image = image
        self.uc = Uc(UC_ARCH_RISCV, UC_MODE_RISCV32)
        self.uc.mem_map(BASE, SIZE)
        self.uc.mem_map(RETURN, 0x1000)
        self.uc.mem_map(STACK, STACK_SIZE)
        self.uc.mem_write(BASE, image.code)
        for name, value in secrets.items():
            self.uc.mem_write(image.symbols[name], value)
        self.count = 0
        self.lowest = 0
        self.hashes = collections.defaultdict(hashlib.sha256)
        self.uc.hook_add(UC_HOOK_CODE, self.on_code_trace if trace else self.on_code)
        self.uc.hook_add(UC_HOOK_MEM_WRITE | (UC_HOOK_MEM_READ if trace else 0),
                         self.on_memory_trace if trace else self.on_memory)
        self.current = None
        self.trace = trace

    def on_code(self, uc, address, size, _):
        self.count += 1

    def on_code_trace(self, uc, address, size, _):
        self.count += 1
        self.current = self.hashes[self.image.function(address)]
        self.current.update(address.to_bytes(4, "little"))

    def on_memory(self, uc, access, address, size, value, _):
        if STACK <= address < self.lowest:
            self.lowest = address

    def on_memory_trace(self, uc, access, address, size, value, _):
        self.current.update(address.to_bytes(5, "big"))

    def step(self, name):
        top = STACK + STACK_SIZE - 256
        self.uc.mem_write(STACK, bytes([PAINT]) * STACK_SIZE)
        self.count, self.lowest = 0, top
        self.uc.reg_write(UC_RISCV_REG_SP, top)
        self.uc.reg_write(UC_RISCV_REG_RA, RETURN)
        self.uc.reg_write(UC_RISCV_REG_GP, self.image.symbols["__global_pointer$"])
        self.uc.emu_start(self.image.symbols["step_" + name], RETURN)
        assert self.uc.reg_read(UC_RISCV_REG_PC) == RETURN
        result = self.uc.reg_read(UC_RISCV_REG_A0)
        assert result == 0, f"{name} failed: {result - 2**32}"
        return top - self.lowest

    def read(self, name, size):
        return bytes(self.uc.mem_read(self.image.symbols[name], size))


def pattern(seed, size):
    return hashlib.shake_128(seed.encode()).digest(size)


def secrets(**changes):
    values = {
        "alice_private": pattern("alice", 32),
        "bob_private": pattern("bob", 32),
        "psk": pattern("psk", 32),
        "initiation_random": pattern("initiation", 96),
        "response_random": pattern("response", 64),
    }
    values.update(changes)
    return values


def measure(image):
    values = secrets()
    machine = Machine(image, values)
    known = {f"{name}[{i}]": value[i:i + 32] for name, value in values.items()
             for i in range(0, len(value), 32)}
    chains = {}
    print(f"{'step':14}{'stack':>8}{'instr':>12}  secrets")
    for name in STEPS:
        stack = machine.step(name)
        count = machine.count
        for state, label in (("initiator", "initiator chain"), ("responder", "responder chain")):
            chains[f"{label} after {name}"] = machine.read(state, 32)
        for owner in ("alice_session", "bob_session"):
            chains[owner + " key 1"] = machine.read(owner, 32)
            chains[owner + " key 2"] = machine.read(owner, 64)[32:]
        for peer in ("to_bob", "to_alice"):
            chains[peer + " static-static"] = machine.read(peer, 96)[64:]
        memory = bytes(machine.uc.mem_read(STACK, STACK_SIZE))
        found = []
        for label, value in {**known, **chains}.items():
            if len(set(value)) < 8:
                continue
            for mask, note in ((0, ""), (0x36, " ^ ipad"), (0x5C, " ^ opad")):
                if bytes(b ^ mask for b in value[:16]) in memory:
                    found.append(label + note)
        print(f"{name:14}{stack:8}{count:12}  {', '.join(sorted(set(found))) or 'none found'}")
    assert machine.read("alice_session", 32) == machine.read("bob_session", 64)[32:]
    assert machine.read("alice_session", 64)[32:] == machine.read("bob_session", 32)
    print("both sides derived the same keys")


def traces(image, values):
    result = {}
    for_state = Machine(image, values, trace=True)
    for name in STEPS:
        for_state.hashes.clear()
        for_state.step(name)
        result[name] = {f: h.digest() for f, h in for_state.hashes.items()}
    return result


def compare(image):
    random = secrets()["initiation_random"]
    reply = secrets()["response_random"]
    cases = {
        "static keys": dict(alice_private=pattern("a2", 32), bob_private=pattern("b2", 32)),
        "PSK": dict(psk=pattern("p2", 32)),
        "ephemeral X25519 keys": dict(initiation_random=pattern("e2", 32) + random[32:],
                                      response_random=pattern("e3", 32) + reply[32:]),
        "ML-KEM message m": dict(response_random=reply[:32] + pattern("m2", 32)),
        "ML-KEM rejection secret z": dict(initiation_random=random[:64] + pattern("z2", 32)),
        "ML-KEM key seed d (also changes the public matrix)":
            dict(initiation_random=random[:32] + pattern("d2", 32) + random[64:]),
    }
    reference = traces(image, secrets())
    for label, change in cases.items():
        other = traces(image, secrets(**change))
        different = {}
        for step in STEPS:
            names = [f for f in reference[step].keys() | other[step].keys()
                     if reference[step].get(f) != other[step].get(f)]
            if names:
                different[step] = sorted(names)
        print(f"changed {label}: {'identical trace' if not different else ''}")
        for step, names in different.items():
            print(f"  {step}: {', '.join(names)}")


image = Image(sys.argv[1])
measure(image)
if "--no-trace" not in sys.argv:
    compare(image)
