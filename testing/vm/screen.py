#!/usr/bin/python3
# SPDX-License-Identifier: MIT
"""Tests BlackWind on a real kernel's display and input, in a virtual machine with
Ubuntu 24.04:

    cargo build --release --workspace
    testing/vm/screen.py [FOLDER]

It logs in at a greeter, uses the keyboard and mouse, changes to a text console and
back, does gestures on a touchpad, locks the screen, stops bw-screen, unplugs the monitor,
changes its size, plugs in another one and arranges them in Settings, updates BlackWind,
logs out, and sleeps. Pictures of them go to FOLDER, or else target/vm/pictures.

Needs qemu-system-x86_64, Python, and the network once: the image (about 600 MB) stays
in target/vm. No root. Being allowed to use /dev/kvm makes it about ten times faster.
"""
import hashlib, json, os, re, shutil, socket, struct, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

URL = "https://cloud-images.ubuntu.com/noble/current/"
IMAGE = "noble-server-cloudimg-amd64.img"
ROOT = Path(__file__).resolve().parents[2]
CACHE = ROOT / "target/vm"
PICTURES = Path(sys.argv[1]) if len(sys.argv) > 1 else CACHE / "pictures"
KVM = os.access("/dev/kvm", os.R_OK | os.W_OK)
PATIENCE = 60 if KVM else 300
ACCENT = (0x8B, 0x6C, 0xFF)

SETUP = """#cloud-config
hostname: vm
ssh_pwauth: false
users:
  - {name: me, shell: /bin/bash, lock_passwd: false, plain_text_passwd: me}
write_files:
  - path: /etc/systemd/system/serial-getty@ttyS0.service.d/a.conf
    content: |
      [Service]
      ExecStart=
      ExecStart=-/sbin/agetty --autologin root --keep-baud 115200 %I dumb
bootcmd:
  - systemctl mask --now --no-block snapd.service snapd.socket snapd.seeded.service unattended-upgrades.service
package_update: true
packages: [libseat1, libinput10, libxkbcommon0, fontconfig, fonts-dejavu-core, foot, greetd]
runcmd:
  - mkdir -p /share && mount -t 9p -o ro,trans=virtio share /share
  - cp -r /share/blackwind /opt/
  - sed -i 's|^command = .*|command = "agreety --cmd /opt/blackwind/bin/blackwind"|' /etc/greetd/config.toml
  - systemctl restart greetd
  - systemctl daemon-reload && systemctl restart serial-getty@ttyS0
"""


def image():
    """The image, whole and checked."""
    file = CACHE / IMAGE
    if not file.exists():
        print("getting", URL + IMAGE, flush=True)
        part = file.with_suffix(".part")
        with urllib.request.urlopen(URL + IMAGE) as r, part.open("wb") as f:
            shutil.copyfileobj(r, f, 1 << 20)
        with urllib.request.urlopen(URL + "SHA256SUMS") as r:
            sums = r.read().decode()
        with part.open("rb") as f:
            digest = hashlib.file_digest(f, "sha256").hexdigest()
        if f"{digest} *{IMAGE}" not in sums:
            sys.exit(f"{part} isn't what Ubuntu published")
        part.rename(file)
    return file


def stage(share):
    """The files that install.sh would install."""
    (share / "bin").mkdir(parents=True)
    (share / "lib").mkdir()
    (share / "sessions").mkdir()
    programs = {"systemb"}
    for s in (ROOT / "sessions").glob("*.yaml"):
        shutil.copy(s, share / "sessions")
        programs |= set(re.findall(r"^ *run: *(\S+)", s.read_text(), re.M))
    for p in programs:
        shutil.copy(ROOT / "target/release" / p, share / "bin")
    for abi in [p for of in ["libs/*", "layers/*", "compat/*/messages", "knight/core", "knight/layers/*"] for p in ROOT.glob(of + "/src/abi.rs")]:
        for name in re.findall(r'const NAME: .*"(.*)";', abi.read_text()):
            shutil.copy(ROOT / f"target/release/lib{name}.so", share / "lib")
    shutil.copy(ROOT / "sessions/start.sh", share / "bin/blackwind")
    # For the test itself.
    shutil.copy(ROOT / "testing/vm/touchpad.py", share.parent)
    shutil.copy(ROOT / "target/release/bw-test-gestures-wayland", share.parent)


class Machine:
    def __init__(self, folder):
        self.folder = folder
        (folder / "seed").mkdir()
        (folder / "seed/user-data").write_text(SETUP)
        (folder / "seed/meta-data").write_text("instance-id: blackwind\n")
        stage(folder / "share/blackwind")
        disk = folder / "disk.qcow2"
        make = ["qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", image(), disk, "8G"]
        subprocess.run(make, check=True)
        # A plain processor: with newer ones, emulated Mesa crashes.
        kind = ["-accel", "kvm", "-cpu", "host"] if KVM else ["-accel", "tcg,thread=multi", "-cpu", "Nehalem"]
        self.process = subprocess.Popen(
            ["qemu-system-x86_64", *kind, "-smp", "3", "-m", "2G", "-vga", "none"]
            + ["-device", "virtio-gpu-pci,id=gpu,max_outputs=2,xres=1024,yres=768", "-device", "virtio-keyboard-pci"]
            + ["-device", "virtio-mouse-pci", "-nic", "user,model=virtio-net-pci"]
            + ["-drive", f"file={disk},if=virtio,cache=unsafe"]
            + ["-drive", f"driver=vvfat,dir={folder}/seed,label=CIDATA,if=virtio,readonly=on"]
            + ["-virtfs", f"local,path={folder}/share,mount_tag=share,security_model=none,readonly=on"]
            + ["-vnc", f"unix:{folder}/vnc,display=gpu,head=0", "-vnc", f"unix:{folder}/vnc-2,display=gpu,head=1"]
            + ["-qmp", f"unix:{folder}/qmp,server,nowait"]
            + ["-chardev", f"socket,id=s,path={folder}/serial,server=on,wait=off,logfile={CACHE}/serial.log"]
            + ["-serial", "chardev:s"]
        )
        self.control = until(lambda: self.connect("qmp"), "the machine starts")
        self.answers = self.control.makefile()
        self.answers.readline()
        self.qmp("qmp_capabilities")
        self.serial = self.connect("serial")
        self.said = ""

    def connect(self, name):
        s = socket.socket(socket.AF_UNIX)
        try:
            s.connect(str(self.folder / name))
            return s
        except OSError:
            if self.process.poll() is not None:
                sys.exit("QEMU ended")

    def qmp(self, command, **arguments):
        self.control.sendall(json.dumps({"execute": command, "arguments": arguments}).encode())
        while True:
            answer = json.loads(self.answers.readline())
            if "error" in answer:
                raise RuntimeError(answer)
            if "return" in answer:
                return answer["return"]

    def hear(self, pattern, seconds):
        """What the serial console says up to this."""
        end = time.monotonic() + seconds
        while not (m := re.search(pattern, self.said)):
            self.serial.settimeout(max(0.01, end - time.monotonic()))
            try:
                self.said += self.serial.recv(4096).decode(errors="replace").replace("\r", "")
            except TimeoutError:
                sys.exit(f"waited too long for {pattern}, see {CACHE}/serial.log")
        before, self.said = self.said[: m.start()], self.said[m.end() :]
        return before

    def root(self, command):
        """Run something as root, beside the desktop."""
        self.serial.sendall(f"{command} > /tmp/out 2>&1; echo '<'b; cat /tmp/out; echo '>'e\n".encode())
        self.hear("<b\n", PATIENCE)
        return self.hear(">e\n", PATIENCE).strip()

    def events(self, *events):
        self.qmp("input-send-event", events=events)
        time.sleep(0.02 if KVM else 0.06)

    def key(self, *names):
        for down in True, False:
            for n in names if down else names[::-1]:
                self.events({"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": n}}})

    def type(self, text):
        names = {" ": "spc", "\n": "ret"}
        for c in text:
            self.key(names.get(c, c))

    def move(self, x, y):
        self.events(*({"type": "rel", "data": {"axis": a, "value": v}} for a, v in (("x", x), ("y", y))))

    def click(self, button):
        for down in True, False:
            self.events({"type": "btn", "data": {"down": down, "button": button}})

    def picture(self, name, monitor=0):
        """What a monitor shows: its size, and the color at a place."""
        file = self.folder / "picture"
        which = {"device": "gpu", "head": monitor}
        self.qmp("screendump", filename=str(file), **which)
        data = file.read_bytes()
        if name:
            self.qmp("screendump", filename=str(PICTURES / f"{name}.png"), format="png", **which)
        size, start = re.match(rb"P6\n(\d+) (\d+)\n255\n", data), 0
        w, h, start = int(size[1]), int(size[2]), size.end()
        return (w, h), lambda x, y: tuple(data[start + (y % h * w + x % w) * 3 :][:3])

    def shows_desktop(self, size, name=None, monitor=0):
        """The Apps button is at the bottom left."""
        now, color = self.picture(name, monitor)
        return now == size and max(abs(a - b) for a, b in zip(color(12, -20), ACCENT)) < 8

    def resize(self, w, h, vnc="vnc"):
        """Ask for another size like a viewer would, so that the monitor changes. The
        second one is there as soon as it has a size."""
        s = self.connect(vnc)
        read = lambda n: s.recv(n, socket.MSG_WAITALL)
        read(12)
        s.sendall(b"RFB 003.008\n")
        read(read(1)[0])
        s.sendall(b"\1")
        read(4)
        s.sendall(b"\1")
        read(struct.unpack(">20xI", read(24))[0])
        s.sendall(struct.pack(">BxHi", 2, 1, -308) + struct.pack(">BBHHHH", 3, 0, 0, 0, 16, 16))
        read(1)
        s.sendall(struct.pack(">BxHHBx", 251, w, h, 1) + struct.pack(">IHHHHI", 0, 0, 0, w, h, 0))
        return s


def pointer(m):
    """Where the graphics card shows a pointer of its own, if it does."""
    state = m.root("cat /sys/kernel/debug/dri/*/state")
    # Its plane is the only one this small.
    place = re.search(r"crtc-pos=(?:64x64|128x128|256x256)([+-]\d+)([+-]\d+)", state)
    return place and (int(place[1]), int(place[2]))


def until(check, what):
    end = time.monotonic() + PATIENCE
    while not (result := check()):
        if time.monotonic() > end:
            sys.exit(f"FAIL  {what}")
        time.sleep(0.5)
    print(f"ok    {what}", flush=True)
    return result


def test(m):
    m.hear(r"root@vm:~# ", 600 if KVM else 1500)
    print("ok    Ubuntu is set up", flush=True)
    small, large = (1024, 768), (1600, 900)
    number = lambda: m.root("pgrep -x bw-screen")
    active = lambda: m.root("cat /sys/class/tty/tty0/active")

    def typed(word, what):
        """The terminal is there and gets what is typed."""
        m.type(f"touch {word}\n")
        until(lambda: m.root(f"ls /home/me/{word}") == f"/home/me/{word}", what)

    until(lambda: active() == "tty7" and m.root("pgrep -x agreety"), "a greeter")
    time.sleep(2)
    m.type("me\n")
    time.sleep(2)
    m.type("me\n")
    until(lambda: m.shows_desktop(small, "desktop"), "logging in there shows the desktop")
    user = m.root("ps -o user= -C bw-screen").strip()
    assert user == "me", user

    time.sleep(3)  # for the installed apps
    m.key("meta_l")
    time.sleep(2)
    m.type("foot")
    time.sleep(2)
    m.key("ret")
    until(lambda: m.root("pgrep -x foot"), "the launcher starts a terminal")
    time.sleep(2 if KVM else 6)
    typed("one", "typing in it")
    m.picture("terminal")

    m.root("export $(tr '\\0' '\\n' < /proc/$(pgrep -x foot)/environ | grep -E '^(WAYLAND_DISPLAY|XDG_RUNTIME_DIR)=')")
    m.root("(setsid runuser -u me /share/bw-test-gestures-wayland -- --listen < /dev/null > /tmp/heard 2>&1 &)")
    until(lambda: "listens" in m.root("cat /tmp/heard"), "an app for gestures")
    # The pointer is still in the corner. Its window is all around the middle.
    m.move(400, 400)
    time.sleep(1 if KVM else 4)
    wrong = m.root("python3 /share/touchpad.py")
    assert not wrong, wrong
    heard = m.root("cat /tmp/heard").split("\n")
    print(*heard, sep="\n", file=(PICTURES / "gestures.txt").open("w"))
    m.picture("gestures")

    def gesture(first):
        """How far it went in all, and what it said last."""
        rest = heard[heard.index(first) + 1 :]
        last = next(i for i, h in enumerate(rest) if not h.startswith("by "))
        numbers = [[float(n) for n in re.findall(r"-?[\d.]+", h)] for h in rest[:last]]
        return sum(n[0] for n in numbers), sum(n[1] for n in numbers), numbers and numbers[-1][2:], rest[last]

    x, y, _, end = gesture("swipe 3")
    assert x > 50 and abs(y) < 5 and end == "end", heard
    x, y, (scale, _), end = gesture("pinch 2")
    assert abs(x) < 20 and scale > 2 and end == "end", heard
    assert gesture("hold 4")[3] == "end", heard
    print("ok    swiping, pinching and holding on a touchpad", flush=True)
    m.root("pkill -f bw-test-gestures")
    typed("fingers", "typing in the terminal after that")

    m.key("ctrl", "alt", "f3")
    until(lambda: active() == "tty3" and not m.shows_desktop(small, "console"), "Ctrl+Alt+F3 shows a console")
    until(lambda: not pointer(m), "without the desktop's pointer")
    m.key("ctrl", "alt", "f7")
    until(lambda: active() == "tty7" and m.shows_desktop(small), "Ctrl+Alt+F7 shows the desktop again")
    typed("two", "typing after that")

    # EVIOCGLED: the lights of all keyboards. Caps Lock is the second.
    code = ("import fcntl, glob; print(any(fcntl.ioctl(open(e, 'rb'), 0x80084519, bytes(8))[0] & 2 "
            "for e in glob.glob('/dev/input/event*')))")
    light = lambda: m.root(f'python3 -c "{code}"').strip()
    assert light() == "False", "Caps Lock's light is on"
    m.key("caps_lock")
    until(lambda: light() == "True", "Caps Lock turns its light on")
    m.key("caps_lock")
    until(lambda: light() == "False", "and off again")

    # With the real PAM, and me as the password.
    m.key("meta_l", "l")
    until(lambda: not m.shows_desktop(small), "Super+L locks the screen")
    time.sleep(1 if KVM else 4)
    m.picture("locked")
    m.type("not\n")
    time.sleep(5 if KVM else 20)
    assert not m.shows_desktop(small, "wrong"), "a wrong password unlocked it"
    m.type("me\n")
    until(lambda: m.shows_desktop(small), "only the right password unlocks it")
    typed("unlocked", "typing after that")

    old = number()
    m.root("pkill -9 -x bw-screen")
    until(lambda: number() not in ("", old) and m.shows_desktop(small), "bw-screen starts again after a crash")
    time.sleep(1)
    typed("three", "typing after that")

    until(lambda: pointer(m), "it shows the pointer again")

    old = number()
    cable = "/sys/class/drm/card*-Virtual-1/status"
    plug = lambda how: m.root(f"echo {how} | tee {cable}; udevadm trigger -c change /sys/class/drm/card?; sleep 1")
    plug("off")
    typed("four", "typing without a monitor")
    plug("detect")
    until(lambda: m.shows_desktop(small), "the monitor is back")

    viewer = m.resize(*large)
    until(lambda: m.shows_desktop(large, "large"), "the monitor has another size")
    typed("five", "typing after that")
    assert number() == old, "bw-screen didn't survive that"

    second = (800, 600)
    other = m.resize(*second, "vnc-2")
    # The same wallpaper, which isn't one color, but no panel.
    until(lambda: (p := m.picture("second", 1))[0] == second and p[1](9, 9) != p[1](-9, -9), "a second monitor")
    assert m.shows_desktop(large) and not m.shows_desktop(second, monitor=1)
    typed("six", "typing after that")
    # They are next to each other, with their middles at the same height.
    m.move(-3000, -3000)
    until(lambda: pointer(m) == (-7, -2), "the pointer is on the first one")
    m.move(3000, -3000)
    until(lambda: (p := pointer(m)) and p[0] > 700, "and on the second one, to the right of it")
    m.key("meta_l")
    time.sleep(2)
    m.type("settings")
    time.sleep(2)
    m.key("ret")
    until(lambda: m.root("pgrep -x bw-settings"), "Settings opens")
    time.sleep(3 if KVM else 9)
    m.picture("settings")
    m.picture("settings-second", 1)
    # Past the button to close, the menu, the search and two pages: Display. Then past six more pages: the second
    # tile, and the arrow to the left.
    for name in *["tab"] * 6, "spc", *["tab"] * 8, "spc", "tab", "spc":
        m.key(name)
        time.sleep(0.5)
    saved = lambda: m.root("cat /home/me/.config/blackwind/monitors.yaml")
    until(lambda: re.search('Virtual-2.*\n.*Virtual-1', saved()), "Settings puts it to the left")
    # The keyboard is on its tile now. The other tile, three arrows, and the switch
    # that makes it the main one.
    for name in "tab", "tab", "tab", "tab", "tab", "spc":
        m.key(name)
        time.sleep(0.5)
    until(lambda: m.shows_desktop(second, "main-second", 1), "it is the main one, with the panel")
    until(lambda: m.picture("main-first")[0] == large and not m.shows_desktop(large), "which isn't on the other any more")
    until(lambda: number() == old, "bw-screen is still the same")
    m.key("meta_l", "q")
    until(lambda: not m.root("pgrep -x bw-settings"), "Settings closes")
    cable = "/sys/class/drm/card*-Virtual-2/status"
    m.root(f"echo off | tee {cable}; udevadm trigger -c change /sys/class/drm/card?; sleep 1")
    until(lambda: m.shows_desktop(large), "without the second one the panel is on the first again")
    typed("seven", "typing after that")
    viewer.close()
    other.close()

    # The top left corner, where no window is. The point is a little inside.
    m.move(-3000, -3000)
    until(lambda: pointer(m) == (-7, -2), "the graphics card moves the pointer")
    # Other files, like from the installer, while a window is open.
    m.root("cd /opt/blackwind/bin && for f in *; do cp -p $f $f.new && mv $f.new $f; done")
    session, terminal = m.root("pgrep -x systemb"), m.root("pgrep -x foot")
    m.click("right")
    time.sleep(2)
    m.key("up")
    m.key("up")
    m.key("ret")
    log = "/home/me/.local/state/blackwind/session.log"
    until(lambda: m.root(f"grep -c 'systemb: the update is over' {log}") == "1", "BlackWind restarts")
    until(lambda: m.root("ls -l /proc/$(pgrep -x bw-compositor)/exe").endswith("/bw-compositor"), "with the new files")
    until(lambda: m.shows_desktop(large, "updated"), "the desktop is still there")
    until(lambda: number() not in ("", old), "with a new bw-screen")
    assert (m.root("pgrep -x systemb"), m.root("pgrep -x foot")) == (session, terminal), "something else ended"
    until(lambda: pointer(m) == (-7, -2), "the pointer is where it was")
    typed("eight", "and the terminal")

    m.click("right")
    time.sleep(2)
    m.key("up")
    m.key("ret")
    time.sleep(2)
    m.picture("menu")
    # A window is open, so it asks.
    m.key("down")
    m.key("ret")
    until(lambda: not m.root("pgrep bw-") and m.root("pgrep -x agreety"), "logging out by mouse, to the greeter")

    # Sleep comes last: the emulated graphics card doesn't work after that. So this
    # looks at what the compositor says.
    time.sleep(2)
    m.type("me\n")
    time.sleep(2)
    m.type("me\n")
    until(lambda: m.root("pgrep -x bw-lock"), "logging in again")
    time.sleep(5 if KVM else 20)
    locks = lambda: m.root("grep -c 'compositor: locked' /home/me/.local/state/blackwind/session.log")
    assert locks() == "0", "it is locked already"
    # The kernel's rehearsal goes all the way and wakes up after 5 seconds. Nothing else
    # would wake this machine.
    slept = m.root("echo core > /sys/power/pm_test && echo mem > /sys/power/state && dmesg | grep 'PM: suspend' | tail -n 1")
    assert "exit" in slept, slept
    until(lambda: locks() == "1", "it is locked after the computer slept")
    unlocks = lambda: m.root("grep -c 'compositor: unlocked' /home/me/.local/state/blackwind/session.log")
    time.sleep(3)  # for the lock's window, which gets the keys
    m.type("not\nme\n")
    until(lambda: unlocks() == "1", "the password unlocks it")


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(line_buffering=True)
    PICTURES.mkdir(parents=True, exist_ok=True)
    if not KVM:
        print("no access to /dev/kvm, so this takes a while")
    with tempfile.TemporaryDirectory(prefix="blackwind-vm-") as folder:
        m = Machine(Path(folder))
        try:
            test(m)
        except BaseException:
            m.picture("failed")
            log = m.root("tail -n 20 /home/me/.local/state/blackwind/session.log") if m.said or KVM else ""
            print(log, f"pictures: {PICTURES}", sep="\n")
            raise
        finally:
            m.process.kill()
            m.process.wait()


main()
