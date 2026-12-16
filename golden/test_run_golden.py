import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
RUNNER = HERE / "run_golden.py"
SAMPLE = HERE / "tests" / "sample_emit.cpp"


def make_oracle(root):
    root.mkdir()
    git = ["git", "-C", str(root), "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"]
    subprocess.run(git + ["init", "-q"], check=True)
    subprocess.run(git + ["commit", "-q", "--allow-empty", "-m", "oracle"], check=True)
    return subprocess.run(git + ["rev-parse", "HEAD"], check=True, capture_output=True, text=True).stdout.strip()[:8]


class RunGoldenTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.sha = make_oracle(self.tmp / "oracle")
        self.emitters = self.tmp / "emitters"
        self.emitters.mkdir()
        self.out = self.tmp / "out"
        self.scratch = self.tmp / "scratch"

    def run_golden(self, *extra, with_paths=True):
        cmd = [sys.executable, "-I", str(RUNNER), "--emitters-dir", str(self.emitters)]
        if with_paths:
            cmd += ["--oracle-root", str(self.tmp / "oracle"), "--scratch-dir", str(self.scratch),
                    "--out-dir", str(self.out)]
        return subprocess.run(cmd + list(extra), capture_output=True, text=True)

    def add_emitter(self, rule):
        shutil.copy(SAMPLE, self.emitters / f"{rule}_emit.cpp")

    def expected_tsv(self):
        return (f"# oracle {self.sha} synthetic/sample_logic.h\n"
                "id\tname\tvalue\n1\talpha\t100\n2\tbeta\t-5\n3\tgamma\t9223372036854775807\n")

    def test_emit_rule(self):
        self.add_emitter("sample")
        res = self.run_golden("sample")
        self.assertEqual(res.returncode, 0, res.stderr)
        data = (self.out / "sample.tsv").read_bytes()
        self.assertEqual(data.decode(), self.expected_tsv())
        self.assertNotIn(b"\r", data)
        self.assertTrue((self.scratch / "bin" / "sample_emit").is_file())

    def test_check_passes_then_detects_drift_and_missing(self):
        self.add_emitter("sample")
        self.assertEqual(self.run_golden("sample").returncode, 0)
        res = self.run_golden("--check", "sample")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn("ok sample", res.stdout)

        tsv = self.out / "sample.tsv"
        tsv.write_bytes(tsv.read_bytes().replace(b"alpha", b"alphb"))
        res = self.run_golden("--check", "sample")
        self.assertEqual(res.returncode, 1)
        self.assertIn("DRIFT sample", res.stderr)
        self.assertIn("-1\talphb\t100", res.stderr)
        self.assertIn("+1\talpha\t100", res.stderr)

        tsv.unlink()
        res = self.run_golden("--check", "sample")
        self.assertEqual(res.returncode, 1)
        self.assertIn("missing", res.stderr)

    def test_missing_compiler(self):
        self.add_emitter("sample")
        res = self.run_golden("--cxx", "/nonexistent/g++", "sample")
        self.assertEqual(res.returncode, 2)
        self.assertIn("compiler not found", res.stderr)
        self.assertFalse(self.out.exists())

    def test_compile_failure(self):
        (self.emitters / "broken_emit.cpp").write_text("int main() { return nope; }\n")
        res = self.run_golden("broken")
        self.assertEqual(res.returncode, 2)
        self.assertIn("compile failed for broken", res.stderr)

    def test_all_discovers_sorted_emitters(self):
        for rule in ("zeta", "alpha", "mid"):
            self.add_emitter(rule)
        (self.emitters / "not_an_emitter.cpp").write_text("int main() {}\n")
        res = self.run_golden("--all")
        self.assertEqual(res.returncode, 0, res.stderr)
        order = [line.split()[1] for line in res.stdout.splitlines()]
        self.assertEqual(order, ["alpha", "mid", "zeta"])
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), ["alpha.tsv", "mid.tsv", "zeta.tsv"])
        self.assertEqual(self.run_golden("--all", "--check").returncode, 0)

    def test_missing_required_paths(self):
        res = self.run_golden("sample", with_paths=False)
        self.assertEqual(res.returncode, 2)
        self.assertIn("--oracle-root", res.stderr)

    def test_invalid_rule_name(self):
        res = self.run_golden("../escape")
        self.assertEqual(res.returncode, 2)
        self.assertIn("invalid rule name", res.stderr)


if __name__ == "__main__":
    unittest.main()
