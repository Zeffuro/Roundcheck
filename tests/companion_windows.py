"""Exercise the release DLL and CLI together using generated simulation steps."""
import ctypes as c
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

BUILD = Path(__file__).resolve().parents[1] / "target/release"
EXE = BUILD / "companion.exe"
DLL = c.CDLL(str(BUILD / "roundcheck.dll"))
U = c.c_uint32


class Job(c.Structure):
    _fields_ = [("slot", U), ("speed", U), ("sha256", c.c_char * 65)]


class Seat(c.Structure):
    _fields_ = [
        ("rec", U), ("hp", U), ("face", c.c_int32), ("x", c.c_int32),
        ("y", c.c_int32), ("tension", c.c_int32), ("burst", c.c_int32),
        ("risc", c.c_int32), ("act", c.c_char * 192),
    ]


class Frame(c.Structure):
    _fields_ = [
        ("qpc", c.c_uint64), ("hz", c.c_uint64), ("round", U), ("number", U),
        ("a", Seat), ("b", Seat),
    ]


DLL.rc_poll.argtypes = [c.c_char_p, c.POINTER(Job)]
DLL.rc_frame.argtypes = [c.POINTER(Frame)]
DLL.rc_finish.argtypes = [U, U, U]
DLL.rc_abort.argtypes = []


class Companion(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.saves = self.root / "saves"
        self.saves.mkdir()
        self.out = self.root / "results"
        self.paths = ["--saves", self.saves, "--out", self.out]
        self.slot(0).write_bytes(b"fixture")
        (self.saves / "REPLAY.sav").write_bytes(b"skip")

    def slot(self, number):
        return self.saves / f"REP{number:03d}.sav"

    def run_cli(self, command, *args, ok=True):
        result = subprocess.run([EXE, command, *self.paths, *args], text=True,
                                capture_output=True, timeout=10)
        self.assertEqual(result.returncode == 0, ok, result.stderr)
        return result.stdout + result.stderr

    def start(self, *args):
        process = subprocess.Popen([EXE, "run", *self.paths, "--timeout", "6", *args],
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        def stop():
            if process.poll() is None:
                process.kill()
            process.communicate()
            DLL.rc_abort()
        self.addCleanup(stop)
        return process

    def result(self, process, ok=True):
        out, err = process.communicate(timeout=10)
        self.assertEqual(process.returncode == 0, ok, err + out)
        return out + err

    def claim(self, speed):
        job = Job()
        until = time.monotonic() + 5
        while time.monotonic() < until:
            if self.out.exists() and DLL.rc_poll(str(self.out).encode(), c.byref(job)) == 1:
                self.assertEqual(job.speed, speed)
                digest = hashlib.sha256(self.slot(job.slot).read_bytes()).hexdigest()
                self.assertEqual(job.sha256.decode(), digest)
                return job
            time.sleep(.01)
        self.fail("No request claimed")

    def replay(self, speed, rows=100, changed=False, gap=False, win=True, rotate=False):
        job = self.claim(speed)
        if rotate:
            self.slot(1 - job.slot).write_bytes(b"replacement")
        a = Seat(33, 420, 1, -45, 50, 0, 0, -4, b"Stand")
        b = Seat(0, 420, 0, 45, 50, 1, 5, 0, b"Idle")
        for i in range(rows):
            if changed and i == 2:
                a.rec = 42
            if win and i == rows - 1:
                b.hp = 0
                a.act = b"CmnActMatchWin"
            f = Frame(1 + i * (8 // speed), 480, 1 + (i >= rows // 2),
                      i + int(gap and i == 2), a, b)
            result = DLL.rc_frame(c.byref(f))
            if gap and i == 2:
                self.assertLess(result, 0)
                self.assertEqual(DLL.rc_abort(), 0)
                return
            self.assertEqual(result, 0)
        self.assertEqual(DLL.rc_finish(job.slot, speed, rows), 0)

    def queue(self):
        return json.loads((self.out / "queue.json").read_text())["slots"]

    def test_play_refuses_unknown_binaries_and_missing_slot(self):
        theater = self.root / "Game tools"
        theater.mkdir()
        (theater / "GGSTheater.exe").write_bytes(b"fixture")
        flags = ["--theater", theater]
        self.assertIn("slot was not found", self.run_cli("play", *flags, "--slot", "44", ok=False))
        self.assertIn("official GGSTheater", self.run_cli("play", *flags, ok=False))
        self.assertIn("Invalid --window", self.run_cli("play", *flags, "--window", "secondary", ok=False))
        self.assertEqual(self.queue()[0]["status"], "pending")
        self.assertFalse((theater / "work").exists())

    def test_manual_selection_still_checks_the_slot_and_excludes_legacy(self):
        conflict = self.run_cli("play", "--manual", "--theater", self.root, ok=False)
        self.assertIn("only with stock Strive", conflict)
        stale = self.run_cli("play", "--manual", "--slot", "0", "--sha256", "0" * 64, ok=False)
        self.assertIn("changed on disk", stale)

    def test_native_play_preflight_never_launches_changed_or_incomplete_slots(self):
        self.run_cli("plan")
        original = (self.out / "queue.json").read_bytes()
        self.slot(1).write_bytes(b"")
        args = ["--slot", "0", "--sha256"]
        self.assertIn("changed on disk", self.run_cli("play", *args, "0" * 64, ok=False))
        one_side = bytearray(16 + 0xd542c)
        one_side[:4] = b"REPL"
        start = 16 + 0x252c
        one_side[start:start + 4] = bytes([5, 0, 9, 0])
        self.slot(0).write_bytes(one_side)
        digest = hashlib.sha256(one_side).hexdigest()
        self.assertIn("Both seats", self.run_cli("play", *args, digest, ok=False))
        self.assertEqual((self.out / "queue.json").read_bytes(), original)
        self.assertFalse((self.out / "observations").exists())

    def test_recording_options_fail_before_launch(self):
        cases = [
            (["--record", "--fast"], "normal speed"),
            (["--direct", "--manual"], "offline window"),
            (["--direct", "--window", "secondary"], "offline window"),
            (["--record", "--theater", self.root], "native playback"),
            (["--mask-hud"], "with --record"),
            (["--quality", "high"], "with --record"),
            (["--record", "--quality", "invalid"], "compact, high or max"),
            (["--game-audio"], "with --record"),
            (["--overlay", "inputs"], "with --record"),
            (["--encoder", "h264"], "with --record"),
            (["--record", "--overlay", "other"], "inputs, stats or both"),
            (["--record", "--encoder", "other"], "Unknown encoder"),
            (["--height", "720"], "require --record"),
            (["--record", "--height", "500"], "Use height"),
            (["--record", "--fps", "120"], "Use height"),
        ]
        for args, reason in cases:
            with self.subTest(args=args):
                result = self.run_cli("play", *args, ok=False)
                self.assertIn(reason, result)
                self.assertNotIn("Connecting to Strive", result)

    def test_roundtrip_resume_and_damage(self):
        self.assertEqual([c.sizeof(t) for t in (Job, Seat, Frame)], [76, 224, 472])
        process = self.start("--limit", "1")
        self.replay(1, rows=10800)
        self.result(process)
        self.assertEqual(len(self.queue()), 1)
        self.assertEqual(self.queue()[0]["status"], "captured")
        self.assertIn("No pending", self.run_cli("run"))
        folder = self.out / "captures" / self.queue()[0]["sha256"]
        self.assertEqual(json.loads((folder / "receipt.json").read_text())["rows"], 10800)
        self.assertFalse(list(self.out.glob("*.csv")))
        csv = folder / "inputs_match.csv"
        self.out = self.root / "manual"
        self.paths[-1] = self.out
        self.run_cli("ingest", "--slot", "0", "--csv", csv)
        self.assertEqual(self.queue()[0]["status"], "captured")
        self.paths[-1] = folder.parents[1]
        csv.write_bytes(csv.read_bytes().replace(b"Stand", b"Crash", 1))
        self.assertIn("Invalid cached", self.run_cli("plan", ok=False))

    def test_bad_calibration_or_lost_frame_reverts_to_normal(self):
        for changed in [True, False]:
            self.out = self.root / f"test-{changed}"
            self.paths[-1] = self.out
            self.slot(2).write_bytes(b"second")
            process = self.start("--speed", "4")
            self.replay(1)
            self.replay(4, changed=changed)
            if not changed:
                self.replay(4, gap=True)
            self.replay(1)
            log = self.result(process)
            self.assertIn("Calibration failed" if changed else "Retrying", log)
            self.assertEqual([s["status"] for s in self.queue()], ["captured"] * 2)

    def test_wrong_game_and_partial_end(self):
        process = self.start()
        self.replay(1, win=False)
        self.assertIn("win marker", self.result(process, ok=False))
        self.assertEqual(self.queue()[0]["status"], "pending")
        process = self.start()
        self.claim(1)
        self.slot(0).write_bytes(b"rotated")
        self.assertEqual(DLL.rc_abort(), 0)
        self.assertIn("changed", self.result(process, ok=False))
        self.assertFalse((self.out / "captures").exists())

    def test_auto_calibration_preserves_reference_and_selects_fastest_match(self):
        self.slot(1).write_bytes(b"second")
        process = self.start("--speed", "auto")
        for rate in (1, 2, 4, 8, 4):
            self.replay(rate, changed=rate == 8)
        self.assertIn("Selected 4x", self.result(process))
        report = json.loads((self.out / "calibration.json").read_text())
        self.assertEqual(report["selected"], 4)
        self.assertEqual(len(report["trials"]), 4)
        paths = [self.out / "captures" / row["sha256"] for row in self.queue()]
        self.assertEqual([json.loads((p / "receipt.json").read_text())["requestedSpeed"]
                          for p in paths], [1, 4])
        subprocess.run([EXE, "verify", "--csv", paths[0] / "inputs_match.csv",
                        "--against", paths[1] / "inputs_match.csv"], check=True,
                       capture_output=True, timeout=5)

    def test_rotated_duplicate_does_not_inherit_results(self):
        self.slot(1).write_bytes(self.slot(0).read_bytes())
        process = self.start()
        self.replay(1, rotate=True)
        self.assertIn("changed", self.result(process, ok=False))
        self.assertEqual([s["status"] for s in self.queue()], ["pending"] * 2)

    def test_account_selection_and_output_boundaries(self):
        for account in ["111", "222"]:
            folder = self.saves / account
            folder.mkdir()
            (folder / "REP000.sav").write_bytes(b"sample")
        self.assertIn("Multiple replay", self.run_cli("plan", ok=False))
        self.paths[1] = self.saves / "111"
        self.paths[-1] = self.paths[1] / "results"
        self.assertIn("outside SaveGames", self.run_cli("plan", ok=False))
        self.assertFalse(self.paths[-1].exists())
        self.paths[-1] = self.out
        self.run_cli("plan")
        self.assertNotIn(str(self.saves), (self.out / "queue.json").read_text())

    def test_abandoned_and_concurrent_jobs(self):
        process = self.start()
        self.claim(1)
        self.assertIn("Another companion", self.run_cli("plan", ok=False))
        player = Seat(33, 420, 1, -45, 50, 0, 0, -4, b"Stand")
        f = Frame(1, 60, 1, 0, player, player)
        self.assertEqual(DLL.rc_frame(c.byref(f)), 0)
        process.kill()
        process.wait()
        for i in range(1, 61):
            f.qpc, f.number = i + 1, i
            if DLL.rc_frame(c.byref(f)) < 0:
                break
        else:
            self.fail("Writer kept accepting frames without a companion")
        self.assertEqual(DLL.rc_abort(), 0)
        self.run_cli("plan")
        self.assertLess(DLL.rc_poll(str(self.out).encode(), c.byref(Job())), 0)
        self.assertIn("No offline", self.run_cli("run", "--timeout", "1", ok=False))
        self.assertEqual(self.queue()[0]["status"], "pending")


if __name__ == "__main__":
    unittest.main()
