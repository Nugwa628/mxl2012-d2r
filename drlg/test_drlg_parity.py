import contextlib
import copy
import io
import json
import os
import re
import stat
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import drlg_parity  # noqa: E402

BAD = re.compile("m" + "xl|/ho" + "me/|/d2" + "work", re.I)


def room(x, preset=1, ds1="data/global/tiles/a.ds1", variant=0, flags=0):
    return {"x": x, "y": 0, "w": 8, "h": 8, "flags": flags, "preset_def": preset, "ds1": ds1, "variant": variant}


def line(level=2, seed=1, diff=0, **over):
    obj = {"level": level, "seed": seed, "diff": diff, "status": "ok", "rect": [0, 0, 80, 80], "drlg_type": 3,
           "rooms": [room(0), room(8, None, None, None, 0x10)], "warps": [{"x": 5, "y": 5, "dest": 3}, {"x": 1, "y": 2, "dest": -1}],
           "collision_fnv1a64": "0123456789abcdef", "x_walkable": 10}
    obj.update(over)
    return obj


def dump(*objs):
    return "".join(json.dumps(o, separators=(",", ":")) + "\n" for o in objs)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def path(self, name, text=None):
        p = os.path.join(self.tmp.name, name)
        if text is not None:
            with open(p, "w", encoding="utf-8") as fh:
                fh.write(text)
        return p

    def offline(self, server, engine, *extra):
        argv = ["--server-jsonl", self.path("s.jsonl", server), "--engine-jsonl", self.path("e.jsonl", engine), *extra]
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = drlg_parity.main(argv)
        return rc, out.getvalue(), err.getvalue()


class OfflineDiff(Base):
    def test_equal_ignores_x_keys(self):
        e = line(x_walkable=99, x_generator="other")
        e["rooms"][0]["x_extra"] = 1
        self.assertEqual(self.offline(dump(line()), dump(e))[0], 0)

    def test_reordered_rooms_and_warps_equal(self):
        e = line()
        e["rooms"].reverse()
        e["warps"].reverse()
        self.assertEqual(self.offline(dump(line()), dump(e))[0], 0)

    def assert_mismatch(self, **over):
        rc, out, _ = self.offline(dump(line()), dump(line(**over)))
        self.assertEqual(rc, 1, out)
        return out

    def test_rect(self):
        self.assert_mismatch(rect=[0, 0, 80, 81])

    def test_drlg_type(self):
        self.assert_mismatch(drlg_type=1)

    def test_collision(self):
        self.assert_mismatch(collision_fnv1a64="ffffffffffffffff")

    def test_warps(self):
        self.assert_mismatch(warps=[{"x": 5, "y": 5, "dest": 4}, {"x": 1, "y": 2, "dest": -1}])

    def test_room_fields(self):
        for key, val in (("preset_def", 7), ("ds1", "data/global/tiles/b.ds1"), ("variant", 2), ("flags", 9), ("w", 9)):
            e = line()
            e["rooms"][0][key] = val
            self.assertEqual(self.offline(dump(line()), dump(e))[0], 1, key)

    def test_room_counts_split(self):
        s, e = line(), line()
        e["rooms"][0]["preset_def"] = 7
        self.assertEqual(drlg_parity.diff_rooms(s["rooms"], e["rooms"]), (0, 1))
        e = line()
        e["rooms"][0]["x"] = 4
        self.assertEqual(drlg_parity.diff_rooms(s["rooms"], e["rooms"]), (2, 0))

    def test_duplicate_rooms_are_multiset(self):
        s, e = line(), line()
        s["rooms"].append(copy.deepcopy(s["rooms"][0]))
        self.assertEqual(self.offline(dump(s), dump(e))[0], 1)

    def test_skipped_both(self):
        s = {"level": 1, "seed": 1, "diff": 0, "status": "skipped", "error": "town"}
        self.assertEqual(self.offline(dump(s), dump(dict(s, x_a=1)))[0], 0)

    def test_skipped_vs_ok_is_mismatch(self):
        s = {"level": 2, "seed": 1, "diff": 0, "status": "skipped"}
        self.assertEqual(self.offline(dump(s), dump(line()))[0], 1)

    def test_error_sides(self):
        err = {"level": 2, "seed": 1, "diff": 0, "status": "error", "error": "boom"}
        self.assertEqual(self.offline(dump(err), dump(line()))[0], 1)
        self.assertEqual(self.offline(dump(line()), dump(err))[0], 1)
        self.assertEqual(self.offline(dump(err), dump(err))[0], 1)

    def test_missing_key(self):
        self.assertEqual(self.offline(dump(line(), line(seed=2)), dump(line()))[0], 1)
        self.assertEqual(self.offline(dump(line()), dump(line(), line(diff=1)))[0], 1)

    def test_bad_input_is_usage_error(self):
        self.assertEqual(self.offline("not json\n", dump(line()))[0], 2)
        self.assertEqual(self.offline(dump(line(), line()), dump(line()))[0], 2)
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(drlg_parity.main(["--server-jsonl", self.path("nope"), "--engine-jsonl", self.path("nope2")]), 2)
            with self.assertRaises(SystemExit) as cm:
                drlg_parity.main(["--server-bin", "x"])
            self.assertEqual(cm.exception.code, 2)

    def test_report_tsv(self):
        meta = self.path("levels.tsv", "level\tname\tact\tdrlg_type\tnew_ds1\tremade\tflat\n2\tWild\t1\t3\t0\t1\t0\n")
        out_tsv = self.path("out.tsv")
        rc, out, _ = self.offline(dump(line(), line(seed=2)), dump(line(), line(seed=2, rect=[1, 1, 1, 1])),
                                  "--levels-tsv", meta, "--out-tsv", out_tsv)
        self.assertEqual(rc, 1)
        with open(out_tsv, encoding="utf-8") as fh:
            rows = [r.rstrip("\n").split("\t") for r in fh]
        rec = dict(zip(rows[0], rows[1]))
        self.assertEqual((rec["name"], rec["remade"], rec["total"], rec["ok"], rec["mismatch"], rec["rect_diff"]),
                         ("Wild", "1", "2", "1", "1", "1"))
        self.assertIn("seed=2", rec["first_mismatch"])
        self.assertIn("level 2", out)


class LiveMode(Base):
    def stub(self, name, text):
        p = self.path(name, "#!" + sys.executable + "\nimport sys\n" + text)
        os.chmod(p, os.stat(p).st_mode | stat.S_IXUSR)
        return p

    def test_live_runs_and_saves(self):
        body = ("a = sys.argv[1:]\nassert a[a.index('--seeds') + 1] == '1..2' and a[a.index('--diff') + 1] == '0..2'\n"
                "assert a[a.index('--mods-dir') + 1] == 'MODS'\nsys.stdout.write(%r)\n")
        lines = dump(line(seed=1), line(seed=2))
        srv = self.stub("srv", body % lines)
        eng = self.stub("eng", body % lines.replace("x_walkable", "x_other"))
        save_s, save_e = self.path("s.out"), self.path("e.out")
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = drlg_parity.main(["--server-bin", srv, "--engine-bin", eng, "--seeds", "1..2", "--mods-dir", "MODS",
                                   "--save-server-jsonl", save_s, "--save-engine-jsonl", save_e])
        self.assertEqual(rc, 0, err.getvalue())
        with open(save_s, encoding="utf-8") as fh:
            self.assertEqual(fh.read(), lines)
        self.assertTrue(os.path.exists(save_e))

    def test_default_seeds_skip_the_zero_seed(self):
        self.assertEqual(drlg_parity.build_parser().get_default("seeds"), "1..64")
        body = "a = sys.argv[1:]\nassert a[a.index('--seeds') + 1] == '1..64'\nsys.stdout.write(%r)\n"
        srv = self.stub("srv", body % dump(line(seed=1)))
        eng = self.stub("eng", body % dump(line(seed=1)))
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(drlg_parity.main(["--server-bin", srv, "--engine-bin", eng]), 0)

    def test_live_mismatch_and_failing_binary(self):
        srv = self.stub("srv", "sys.stdout.write(%r)\n" % dump(line()))
        eng = self.stub("eng", "sys.stdout.write(%r)\n" % dump(line(rect=[9, 9, 9, 9])))
        bad = self.stub("bad", "sys.stderr.write('nope')\nsys.exit(3)\n")
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(drlg_parity.main(["--server-bin", srv, "--engine-bin", eng]), 1)
            self.assertEqual(drlg_parity.main(["--server-bin", srv, "--engine-bin", bad]), 2)
            self.assertEqual(drlg_parity.main(["--server-bin", srv, "--engine-bin", self.path("missing")]), 2)


class Manifest(unittest.TestCase):
    def test_levels_tsv_integrity(self):
        with open(os.path.join(HERE, "levels.tsv"), encoding="utf-8") as fh:
            rows = [r.rstrip("\n").split("\t") for r in fh]
        self.assertEqual(rows[0], ["level", "name", "act", "drlg_type", "new_ds1", "remade", "flat"])
        self.assertEqual(len(rows) - 1, 138)
        ids = []
        for r in rows[1:]:
            self.assertEqual(len(r), 7, r)
            ids.append(int(r[0]))
            self.assertIn(r[2], "12345")
            self.assertIn(r[3], ("0", "1", "2", "3"))
            self.assertTrue(all(v in ("0", "1") for v in r[4:]), r)
            if r[6] == "1":
                self.assertEqual(r[3], "2")
        self.assertEqual(ids, list(range(138)))

    def test_no_hygiene_violations(self):
        for name in ("levels.tsv", "drlg_parity.py", "test_drlg_parity.py"):
            with open(os.path.join(HERE, name), encoding="utf-8") as fh:
                for n, text in enumerate(fh, 1):
                    self.assertIsNone(BAD.search(text), f"{name}:{n}")


if __name__ == "__main__":
    unittest.main()
