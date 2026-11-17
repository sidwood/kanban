#!/usr/bin/env python3
"""Fail when a comment names a tracker or requirement id.

The areas scanned are the Rust crates, the Tauri shell, the scripts,
the justfile, and the CI workflows. A commit message is judged by the
commit-msg hook; this judge covers the tree the commit would add.
Leading, trailing, and block comments are all judged, with string
literals masked so an id a program prints or parses is not read as a
citation. Product-data identifiers — a ticket key a test creates, a
story id a fixture carries, a stored value a migration splits — are
enumerated in scripts/tracker_citation_allowlist, each with its reason.
"""
import re
import sys
from pathlib import Path

# A full identifier carries its family prefix; a bare one is a ticket
# or criterion row cited alone, as a parenthesised "(T38)" or "(AC3)".
# The lookbehind keeps rendered keys and full ids out of the bare net.
FULL_ID = re.compile(
    r'kan-[tsp][0-9]+(?:-us[0-9]+|-ac[0-9]+)?'
    r'|kan_[tsp][0-9]+(?:_(?:us|ac)[0-9]+)?'
    r'|dr-[a-z]+-[0-9]+', re.I
)
BARE_ID = re.compile(r'(?<![\w-])(?:t[0-9]+|ac[0-9]+)\b', re.I)

HASH_COMMENT = {'.sh', '.py', '.yml', '.yaml', '.toml', '.workflow'}
SLASH_COMMENT = {'.rs', '.mjs', '.js', '.ts'}
DASH_COMMENT = {'.sql'}
BLOCK_COMMENT = SLASH_COMMENT | DASH_COMMENT

# One mask per language family, matching the literals a line can hold.
# Masking replaces each literal with blanks so a marker or an id inside
# quotes never looks like a comment. Rust keeps its single-quoted arm
# to one character so a lifetime apostrophe swallows nothing.
RUST_STRINGS = re.compile(
    r'r#*"(?:[^"]|"(?!#*"))*"#*|"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\.)\''
)
SCRIPT_STRINGS = re.compile(
    r'"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\.)*\'|`(?:[^`\\]|\\.)*`'
)
SQL_STRINGS = re.compile(r"'(?:[^']|'')*'|\"(?:[^\"\\]|\\.)*\"")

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


def string_mask(suffix: str) -> re.Pattern[str] | None:
    if suffix == '.rs':
        return RUST_STRINGS
    if suffix in SLASH_COMMENT:
        return SCRIPT_STRINGS
    if suffix in DASH_COMMENT:
        return SQL_STRINGS
    if suffix in HASH_COMMENT:
        return SCRIPT_STRINGS
    return None


def comment_segments(
    line: str, marker: str, in_block: bool, mask: re.Pattern[str] | None
) -> tuple[list[str], bool]:
    """Split one line into its comment text, honouring block state.

    String literals are masked first, so a marker or an opener inside
    quotes is ignored. A line comment runs to the end of the line; a
    block comment runs to its closer, on this line or a later one.
    """
    visible = line if mask is None else mask.sub(
        lambda match: ' ' * len(match.group(0)), line
    )
    segments: list[str] = []
    index = 0
    while index < len(visible):
        if in_block:
            closer = visible.find('*/', index)
            if closer == -1:
                segments.append(visible[index:])
                return segments, True
            segments.append(visible[index:closer])
            index = closer + 2
            in_block = False
            continue
        opener = visible.find('/*', index) if marker != '#' else -1
        inline = visible.find(marker, index)
        if inline != -1 and (opener == -1 or inline <= opener):
            segments.append(visible[inline + len(marker):])
            return segments, in_block
        if opener != -1:
            in_block = True
            index = opener + 2
            continue
        return segments, in_block
    return segments, in_block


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


def identifiers(segment: str) -> list[str]:
    """Return the ids a comment segment cites, most specific first.

    A bare match inside a full one is the same citation, so it is
    dropped rather than reported twice.
    """
    full = [(match.start(), match.end(), match.group(0))
            for match in FULL_ID.finditer(segment)]
    found = list(full)
    for match in BARE_ID.finditer(segment):
        inside = any(start <= match.start() and match.end() <= end
                     for start, end, _ in full)
        if not inside:
            found.append((match.start(), match.end(), match.group(0)))
    return [text for _, _, text in sorted(found)]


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
        mask = string_mask(path.suffix)
        in_block = False
        text = path.read_text(errors='replace')
        for number, line in enumerate(text.splitlines(), 1):
            segments, in_block = comment_segments(
                line, marker, in_block, mask
            )
            for segment in segments:
                for identifier in identifiers(segment):
                    if allowed(relative, identifier, allowlist):
                        continue
                    findings.append(
                        f'{relative}:{number}: {identifier} names a '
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
