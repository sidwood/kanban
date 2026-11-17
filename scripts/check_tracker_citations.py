#!/usr/bin/env python3
"""Fail when a comment line names a tracker or requirement id.

The areas scanned are the Rust crates, the Tauri shell, the scripts,
the justfile, and the CI workflows. A commit message is judged by the
commit-msg hook; this judge covers the tree the commit would add.
Product-data identifiers — a ticket key a test creates, a story id a
fixture carries, a stored value a migration splits — are enumerated in
scripts/tracker_citation_allowlist, each with its reason.
"""
import re
import sys
from pathlib import Path

ID = re.compile(
    r'kan-[tsp][0-9]+(?:-us[0-9]+|-ac[0-9]+)?|dr-[a-z]+-[0-9]+', re.I
)

HASH_COMMENT = {'.sh', '.py', '.yml', '.yaml', '.toml', '.workflow'}
SLASH_COMMENT = {'.rs', '.mjs', '.js', '.ts'}
DASH_COMMENT = {'.sql'}

AREAS = ('crates', 'apps/desktop/src-tauri', 'scripts', '.github')
SKIP_DIRS = {'node_modules', 'temp', 'target', 'dist', '__pycache__'}
ALLOWLIST_NAME = 'tracker_citation_allowlist'


def comment_marker(suffix: str, name: str) -> str | None:
    if name == 'justfile' or suffix in HASH_COMMENT:
        return '#'
    if suffix in SLASH_COMMENT:
        return '//'
    if suffix in DASH_COMMENT:
        return '--'
    return None


def allowed(path: Path, text: str, allowlist: dict[str, set[str]]) -> bool:
    entries = allowlist.get(path.as_posix(), ())
    return any(entry.fullmatch(text) for entry in entries)


def load_allowlist(path: Path) -> dict[str, set[re.Pattern[str]]]:
    entries: dict[str, set[re.Pattern[str]]] = {}
    for number, raw in enumerate(path.read_text().splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith('#'):
            continue
        parts = line.split('::')
        if len(parts) != 3 or not all(part.strip() for part in parts):
            raise SystemExit(
                f'{path}:{number}: an entry is <path>::<id>::<reason>'
            )
        target, identifier, _reason = (part.strip() for part in parts)
        pattern = re.compile(re.escape(identifier), re.I)
        entries.setdefault(target, set()).add(pattern)
    return entries


def scan(root: Path, allowlist_path: Path) -> list[str]:
    allowlist = load_allowlist(allowlist_path)
    findings: list[str] = []
    files: list[Path] = []
    for area in AREAS:
        base = root / area
        if not base.exists():
            continue
        if base.is_file():
            files.append(base)
            continue
        for path in base.rglob('*'):
            if not path.is_file():
                continue
            if SKIP_DIRS.intersection(path.parts):
                continue
            files.append(path)
    justfile = root / 'justfile'
    if justfile.is_file():
        files.append(justfile)

    for path in sorted(files):
        relative = path.relative_to(root)
        marker = comment_marker(path.suffix, path.name)
        if marker is None:
            continue
        if relative.as_posix() == f'scripts/{ALLOWLIST_NAME}':
            continue
        text = path.read_text(errors='replace')
        for number, line in enumerate(text.splitlines(), 1):
            stripped = line.lstrip()
            if not stripped.startswith(marker):
                continue
            for match in ID.finditer(line):
                if allowed(relative, match.group(0), allowlist):
                    continue
                findings.append(
                    f'{relative}:{number}: {match.group(0)} names a '
                    'tracker or requirement id in a comment'
                )
    return findings


def main() -> None:
    script_dir = Path(__file__).resolve().parent
    allowlist_path = script_dir / ALLOWLIST_NAME
    if len(sys.argv) > 2:
        raise SystemExit(f'usage: {sys.argv[0]} [tree-root]')
    root = Path(sys.argv[1]).resolve() if len(sys.argv) == 2 else (
        script_dir.parent
    )
    findings = scan(root, allowlist_path)
    for finding in findings:
        print(f'citations: {finding}')
    if findings:
        print(
            'citations: describe the behaviour in its own words, or add '
            'the product-data case to scripts/tracker_citation_allowlist',
            file=sys.stderr,
        )
        raise SystemExit(1)
    print('citations: no tracker or requirement id in any comment')


if __name__ == '__main__':
    main()
