from __future__ import annotations

import ast
import io
import re
import sys
import tokenize
import urllib.parse
from pathlib import Path

try:
    from markdown_it import MarkdownIt
    from markdown_it.token import Token
except ImportError as exc:
    raise SystemExit(
        "markdown-it-py is required; install with: "
        "pip install --require-hashes --only-binary=:all: --no-deps "
        "-r .github/scripts/requirements.txt"
    ) from exc

ROOT = Path(__file__).resolve().parents[2]


def find_rust_comments(text: str) -> list[tuple[int, str]]:
    i = 0
    n = len(text)
    line = 1
    hits: list[tuple[int, str]] = []
    while i < n:
        ch = text[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch in ("r", "b", "c"):
            prev_ident = i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_")
            if not prev_ident:
                m = None
                if ch == "r":
                    m = re.match(r'r(#*)"', text[i:])
                elif i + 1 < n and text[i + 1] == "r":
                    m = re.match(r'[bc]r(#*)"', text[i:])
                elif i + 1 < n and text[i + 1] == '"':
                    m = re.match(r'[bc]"', text[i:])
                if m:
                    if "r" in m.group(0):
                        end_delim = '"' + m.group(1)
                        start_i = i + len(m.group(0))
                        end_idx = text.find(end_delim, start_i)
                        if end_idx == -1:
                            break
                        line += text[i : end_idx + len(end_delim)].count("\n")
                        i = end_idx + len(end_delim)
                        continue
                    i += len(m.group(0))
                    while i < n:
                        if text[i] == "\\":
                            if i + 1 < n and text[i + 1] == "\n":
                                line += 1
                            i += 2
                            continue
                        if text[i] == "\n":
                            line += 1
                        if text[i] == '"':
                            i += 1
                            break
                        i += 1
                    continue
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    if i + 1 < n and text[i + 1] == "\n":
                        line += 1
                    i += 2
                    continue
                if text[i] == "\n":
                    line += 1
                if text[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if ch == "'":
            if i + 1 < n and text[i + 1] == "\\":
                j = i + 2
                while j < n and text[j] != "'" and text[j] != "\n":
                    j += 1
                if j < n and text[j] == "'":
                    i = j + 1
                    continue
            elif i + 2 < n and text[i + 2] == "'" and text[i + 1] != "\n":
                i += 3
                continue
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            hits.append((line, "Rust line/doc comment"))
            end = text.find("\n", i)
            if end == -1:
                break
            i = end
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            hits.append((line, "Rust block comment"))
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text[i] == "\n":
                    line += 1
                    i += 1
                elif text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        if ch == "#":
            m_doc = re.match(r"#!?\s*\[\s*doc\s*=", text[i:])
            if m_doc:
                hits.append((line, "Rust #[doc = ...] attribute"))
                i += len(m_doc.group(0))
                continue
        i += 1
    return hits


def find_toml_comments(text: str) -> list[tuple[int, str]]:
    i = 0
    n = len(text)
    line = 1
    hits: list[tuple[int, str]] = []
    while i < n:
        ch = text[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if text.startswith('"""', i):
            i += 3
            while i < n:
                if text[i] == "\\":
                    if i + 1 < n and text[i + 1] == "\n":
                        line += 1
                    i += 2
                    continue
                if text.startswith('"""', i):
                    i += 3
                    break
                if text[i] == "\n":
                    line += 1
                i += 1
            continue
        if text.startswith("'''", i):
            end = text.find("'''", i + 3)
            if end == -1:
                break
            line += text[i : end + 3].count("\n")
            i = end + 3
            continue
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                if text[i] == "\n":
                    line += 1
                    i += 1
                    break
                i += 1
            continue
        if ch == "'":
            i += 1
            while i < n:
                if text[i] == "'":
                    i += 1
                    break
                if text[i] == "\n":
                    line += 1
                    i += 1
                    break
                i += 1
            continue
        if ch == "#":
            hits.append((line, "TOML comment"))
            end = text.find("\n", i)
            if end == -1:
                break
            i = end
            continue
        i += 1
    return hits


def find_python_comments(text: str) -> list[tuple[int, str]]:
    hits: list[tuple[int, str]] = []
    for tok in tokenize.generate_tokens(io.StringIO(text).readline):
        if tok.type == tokenize.COMMENT:
            hits.append((tok.start[0], "Python comment"))
    tree = ast.parse(text)
    for node in ast.walk(tree):
        if isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            if (
                node.body
                and isinstance(node.body[0], ast.Expr)
                and isinstance(node.body[0].value, ast.Constant)
                and isinstance(node.body[0].value.value, str)
            ):
                hits.append((node.body[0].lineno, "Python docstring"))
    return sorted(hits)


def find_rc_comments(text: str) -> list[tuple[int, str]]:
    return find_rust_comments(text)


def heading_slug(title: str) -> str:
    cleaned = title.strip().lower()
    cleaned = re.sub(r"[^\w\s-]", "", cleaned)
    cleaned = re.sub(r"\s", "-", cleaned)
    return cleaned


def strip_footnote_refs(state: object) -> None:
    env = getattr(state, "env", None)
    if not isinstance(env, dict):
        return
    refs = env.get("references")
    if isinstance(refs, dict):
        for key in [k for k in refs if k.startswith("^")]:
            del refs[key]


def make_markdown_parser() -> MarkdownIt:
    md = MarkdownIt("commonmark")
    md.core.ruler.before("inline", "strip_footnote_refs", strip_footnote_refs)
    return md


def inline_plain_text(tokens: list[Token]) -> str:
    parts: list[str] = []
    for tok in tokens:
        if tok.type in ("text", "code_inline"):
            parts.append(tok.content)
        elif tok.type in ("softbreak", "hardbreak"):
            parts.append(" ")
        elif tok.children:
            parts.append(inline_plain_text(tok.children))
    return "".join(parts)


def collect_inline_targets(tokens: list[Token], lineno: int) -> list[tuple[int, str, bool]]:
    out: list[tuple[int, str, bool]] = []
    for tok in tokens:
        if tok.type == "link_open":
            href = tok.attrGet("href")
            if isinstance(href, str):
                out.append((lineno, href, True))
        elif tok.type == "image":
            src = tok.attrGet("src")
            if isinstance(src, str):
                out.append((lineno, src, False))
        if tok.children:
            out.extend(collect_inline_targets(tok.children, lineno))
    return out


def parse_markdown(
    md: MarkdownIt, text: str
) -> tuple[set[str], list[tuple[int, str, bool]]]:
    env: dict[str, object] = {}
    tokens = md.parse(text, env)
    anchors: set[str] = set()
    counts: dict[str, int] = {}
    targets: list[tuple[int, str, bool]] = []
    for i, tok in enumerate(tokens):
        if tok.type == "heading_open" and i + 1 < len(tokens):
            nxt = tokens[i + 1]
            if nxt.type == "inline":
                title = (
                    inline_plain_text(nxt.children)
                    if nxt.children
                    else nxt.content
                )
                base = heading_slug(title)
                count = counts.get(base, 0)
                counts[base] = count + 1
                anchors.add(base if count == 0 else f"{base}-{count}")
        elif tok.type == "inline" and tok.children:
            lineno = (tok.map[0] + 1) if tok.map else 1
            targets.extend(collect_inline_targets(tok.children, lineno))
    refs = env.get("references")
    if isinstance(refs, dict):
        for ref in refs.values():
            if not isinstance(ref, dict):
                continue
            href = ref.get("href")
            ref_map = ref.get("map")
            lineno = (
                ref_map[0] + 1
                if isinstance(ref_map, list) and ref_map
                else 1
            )
            if isinstance(href, str):
                targets.append((lineno, href, False))
    return anchors, targets


def main() -> int:
    errors: list[str] = []

    rs_files = sorted(
        p for p in (ROOT / "crates").rglob("*.rs") if "target" not in p.parts
    )
    for path in rs_files:
        rel = path.relative_to(ROOT).as_posix()
        text = path.read_text(encoding="utf-8")
        for line, kind in find_rust_comments(text):
            errors.append(f"{rel}:{line}: {kind} not allowed; document in docs/ instead")

    for path in sorted((ROOT / "crates/core/catalog").glob("*.toml")):
        rel = path.relative_to(ROOT).as_posix()
        text = path.read_text(encoding="utf-8")
        for line, kind in find_toml_comments(text):
            errors.append(f"{rel}:{line}: {kind} not allowed; document in docs/catalog.md instead")

    rc_path = ROOT / "crates/app/batterysight.rc"
    if rc_path.exists():
        for line, kind in find_rc_comments(rc_path.read_text(encoding="utf-8")):
            errors.append(f"crates/app/batterysight.rc:{line}: {kind} not allowed; document in docs/tools.md instead")

    py_files = sorted(
        list((ROOT / "assets").rglob("*.py"))
        + list((ROOT / ".github/scripts").glob("*.py"))
    )
    for path in py_files:
        rel = path.relative_to(ROOT).as_posix()
        text = path.read_text(encoding="utf-8")
        for line, kind in find_python_comments(text):
            errors.append(f"{rel}:{line}: {kind} not allowed; document in docs/tools.md instead")

    docs_dir = ROOT / "docs"
    doc_files = sorted(docs_dir.rglob("*.md"))
    if not doc_files:
        errors.append("docs/: missing centralized documentation")
        for err in errors:
            print(err, file=sys.stderr)
        return 1

    root_md = [
        ROOT / name
        for name in ("README.md", "AGENTS.md", "CONTRIBUTING.md", "SECURITY.md")
        if (ROOT / name).exists()
    ]
    all_md = root_md + doc_files
    md = make_markdown_parser()
    parsed_md = {
        p.resolve(): parse_markdown(md, p.read_text(encoding="utf-8"))
        for p in all_md
    }
    anchor_cache = {path: anchors for path, (anchors, _) in parsed_md.items()}

    root_resolved = ROOT.resolve()
    docs_index = docs_dir / "README.md"
    indexed_targets: set[Path] = set()

    def check_target(
        md_path: Path,
        rel: str,
        lineno: int,
        raw_target: str,
        count_for_index: bool,
    ) -> None:
        target = raw_target.strip()
        if (
            not target
            or target.startswith("//")
            or re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target)
        ):
            return
        if target.startswith("#"):
            anchor = urllib.parse.unquote(target[1:])
            if anchor not in anchor_cache[md_path.resolve()]:
                errors.append(f"{rel}:{lineno}: broken anchor #{anchor}")
            return
        if "#" in target:
            file_part, anchor = target.split("#", 1)
            anchor = urllib.parse.unquote(anchor)
        else:
            file_part, anchor = target, None
        file_part = urllib.parse.unquote(file_part)
        if file_part.startswith("/"):
            resolved = (root_resolved / file_part.lstrip("/")).resolve()
        else:
            resolved = (md_path.parent / file_part).resolve()
        if resolved != root_resolved and root_resolved not in resolved.parents:
            errors.append(f"{rel}:{lineno}: link target escapes repository root: {target}")
            return
        if not resolved.exists():
            errors.append(f"{rel}:{lineno}: broken link {target}")
            return
        if count_for_index and md_path.resolve() == docs_index.resolve():
            indexed_targets.add(resolved)
        if anchor is not None and resolved.suffix.lower() == ".md":
            anchors = anchor_cache.setdefault(
                resolved,
                parse_markdown(md, resolved.read_text(encoding="utf-8"))[0],
            )
            if anchor not in anchors:
                errors.append(f"{rel}:{lineno}: broken anchor {target}")

    for md_path in all_md:
        rel = md_path.relative_to(ROOT).as_posix()
        _, targets = parsed_md[md_path.resolve()]
        for lineno, raw_target, count_for_index in targets:
            check_target(md_path, rel, lineno, raw_target, count_for_index)

    if not docs_index.exists():
        errors.append("docs/README.md: missing documentation index")
    else:
        for doc_file in doc_files:
            if doc_file == docs_index:
                continue
            rel_from_docs = doc_file.relative_to(docs_dir).as_posix()
            if doc_file.resolve() not in indexed_targets:
                errors.append(f"docs/README.md: missing link to {rel_from_docs}")

    combined_docs = "\n".join(p.read_text(encoding="utf-8") for p in doc_files)
    for path in rs_files:
        rel = path.relative_to(ROOT).as_posix()
        if rel not in combined_docs:
            errors.append(f"docs/: unindexed Rust file {rel}")

    safety_doc = docs_dir / "safety.md"
    if not safety_doc.exists():
        errors.append("docs/safety.md: missing unsafe safety invariants document")
    else:
        safety_text = safety_doc.read_text(encoding="utf-8")
        unsafe_re = re.compile(r"\bunsafe\b")
        for path in rs_files:
            rel = path.relative_to(ROOT).as_posix()
            text = path.read_text(encoding="utf-8")
            if unsafe_re.search(text) and rel not in safety_text:
                errors.append(f"docs/safety.md: missing safety entry for {rel}")

    if errors:
        for err in errors:
            print(err, file=sys.stderr)
        return 1
    print(
        f"Docs policy OK: {len(rs_files)} Rust files, "
        f"{len(list((ROOT / 'crates/core/catalog').glob('*.toml')))} catalog files, "
        f"{len(doc_files)} docs checked."
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
