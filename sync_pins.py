"""Stage standalone manifests against checked-out sibling commits. Publish dependencies first.

After syncing proto pins, commit the engine changes and rerun for the new engine
revision. Exclude sibling .cargo/config.toml patches and refresh standalone locks
in the release checkout. This command never commits or pushes.
"""
import argparse
from pathlib import Path
import re
import subprocess
import tomllib

HOSTS = {
    "forgejo": "https://git.wyrd.games/WyrdGames",
    "github": "https://github.com/Nugwa628",
}
SOURCES = (*HOSTS.values(), "https://github.com/5andr0")
CONSUMERS = ("d2-server", "d2r-engine", "d2r-client")
ROOT = Path(__file__).resolve().parents[1]


def git(repo, *args):
    return subprocess.check_output(["git", *args], cwd=repo, text=True).strip()


def dependencies(table):
    for key, value in table.items():
        if not isinstance(value, dict):
            continue
        if key in ("dependencies", "dev-dependencies", "build-dependencies"):
            yield from (spec for spec in value.values() if isinstance(spec, dict))
        elif key == "target":
            for target in value.values():
                yield from dependencies(target)
        elif key == "workspace":
            yield from dependencies(value)


def rewrite(text, pins, remote):
    expected = tomllib.loads(text)
    changes = {}
    for spec in dependencies(expected):
        url = spec.get("git", "")
        source, _, name = url.removesuffix(".git").rpartition("/")
        if source not in SOURCES or name not in pins:
            continue
        if not isinstance(spec.get("rev"), str):
            raise ValueError(f"missing revision for {url}")
        spec.update(git=f"{HOSTS[remote]}/{name}.git", rev=pins[name])
        changes[url] = spec

    def replace(match):
        line = match[0]
        spec = next(iter(tomllib.loads(line).values()))
        target = changes.get(spec.get("git"))
        if not target:
            return line
        for field in ("git", "rev"):
            line = re.sub(rf"""(\b{field}\s*=\s*["'])[^"']+(["'])""",
                          lambda m: m[1] + target[field] + m[2], line, count=1)
        return line

    lines = text.splitlines(keepends=True)
    active = False
    for index, line in enumerate(lines):
        if line.lstrip().startswith("["):
            active = bool(re.search(r"(?:\[|\.)(?:dev-|build-)?dependencies\]", line))
        elif active:
            lines[index] = re.sub(r"^[ \t]*[\w-]+\s*=\s*\{[^\n]*\bgit\s*=[^\n]*", replace, line)
    result = "".join(lines)
    if tomllib.loads(result) != expected:
        raise ValueError("unsupported dependency formatting or unintended TOML edit")
    return result


def sync(root, remote, apply):
    pins = {name: git(root / name, "rev-parse", "--verify", "HEAD^{commit}")
            for name in ("d2-proto", "d2r-engine")}
    edits = {}
    for name in CONSUMERS:
        repo = root / name
        for relative in git(repo, "ls-files", "-z", "--", "Cargo.toml", "*/Cargo.toml").split("\0"):
            if not relative:
                continue
            path = repo / relative
            old = path.read_bytes().decode()
            new = rewrite(old, pins, remote)
            if old != new:
                edits[path] = new
    for path, text in edits.items():
        print(path.relative_to(root))
        if apply:
            path.write_bytes(text.encode())
    return int(bool(edits) and not apply)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--apply", action="store_true")
    parser.add_argument("--remote", choices=HOSTS, default="forgejo")
    args = parser.parse_args()
    raise SystemExit(sync(ROOT, args.remote, args.apply))
