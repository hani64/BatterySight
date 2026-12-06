from __future__ import annotations

import ast
import io
import re
import sys
import tokenize
from pathlib import Path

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
    cleaned = re.sub(r"`([^`]*)`", r"\1", title)
    cleaned = re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", cleaned)
    cleaned = cleaned.strip().lower()
    cleaned = re.sub(r"[^\w\s-]", "", cleaned)
    cleaned = re.sub(r"\s", "-", cleaned)
    return cleaned


def parse_link_destination(raw: str) -> str:
    text = raw.strip()
    if not text:
        return ""
    if text.startswith("<"):
        end = text.find(">")
        if end != -1:
            return text[1:end].strip()
    return text.split(None, 1)[0]


def find_closing_backticks(line: str, start: int, ticks: int) -> int:
    i = start
    n = len(line)
    while i < n:
        if line[i] == "`":
            run = 1
            while i + run < n and line[i + run] == "`":
                run += 1
            if run == ticks:
                return i
            i += run
            continue
        i += 1
    return -1


def extract_inline_links(line: str) -> list[str]:
    out: list[str] = []
    i = 0
    n = len(line)
    while i < n:
        if line[i] == "`":
            ticks = 1
            while i + ticks < n and line[i + ticks] == "`":
                ticks += 1
            close = find_closing_backticks(line, i + ticks, ticks)
            if close == -1:
                i += ticks
                continue
            i = close + ticks
            continue
        if line[i] == "\\":
            i += 2
            continue
        if line[i] == "]":
            if i + 1 < n and line[i + 1] == "(":
                j = i + 2
                depth = 1
                while j < n and depth > 0:
                    if line[j] == "\\":
                        j += 2
                        continue
                    if line[j] == "(":
                        depth += 1
                    elif line[j] == ")":
                        depth -= 1
                        if depth == 0:
                            break
                    j += 1
                if depth == 0:
                    out.append(line[i + 2 : j])
                    i = j + 1
                    continue
        i += 1
    return out


def markdown_anchors(text: str) -> set[str]:
    anchors: set[str] = set()
    counts: dict[str, int] = {}
    for _, raw_line in strip_code_blocks(text):
        m = re.match(r"^ {0,3}#{1,6}[ \t]+(.+?)\s*$", raw_line)
        if m:
            base = heading_slug(m.group(1))
            count = counts.get(base, 0)
            counts[base] = count + 1
            anchors.add(base if count == 0 else f"{base}-{count}")
    return anchors


def leading_columns(line: str) -> tuple[int, int]:
    cols = 0
    idx = 0
    for ch in line:
        if ch == " ":
            cols += 1
            idx += 1
        elif ch == "\t":
            cols += 4 - (cols % 4)
            idx += 1
        else:
            break
    return cols, idx


def strip_code_blocks(text: str) -> list[tuple[int, str]]:
    out: list[tuple[int, str]] = []
    fence_char: str | None = None
    fence_len = 0
    fence_base = 0
    in_indented = False
    indented_col = 4
    can_start_indented = True
    in_paragraph = False
    pending_empty = False
    list_cols: list[int] = []
    open_re = re.compile(r"^(`{3,}|~{3,})")
    heading_re = re.compile(r"^#{1,6}(?:[ \t]|$)")
    setext_re = re.compile(r"^(?:=+|-+)[ \t]*$")
    thematic_re = re.compile(r"^(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$")
    list_re = re.compile(r"^(?:([-+*])|(\d{1,9})([.)]))(?:[ \t]+|$)")

    def opens_fence(col: int, base: int, s: str) -> re.Match[str] | None:
        if col - base > 3:
            return None
        m = open_re.match(s)
        if m and (m.group(1)[0] == "~" or "`" not in s[m.end() :]):
            return m
        return None

    for idx, line in enumerate(text.splitlines(), 1):
        indent, pos = leading_columns(line)
        rest = line[pos:]
        if fence_char is not None:
            if rest and indent < fence_base:
                fence_char = None
                fence_len = 0
                can_start_indented = True
                in_paragraph = False
            else:
                if indent <= fence_base + 3:
                    trimmed = rest.rstrip(" \t")
                    if len(trimmed) >= fence_len and set(trimmed) == {fence_char}:
                        fence_char = None
                        fence_len = 0
                        can_start_indented = True
                        in_paragraph = False
                continue
        if not rest:
            if pending_empty and list_cols:
                list_cols.pop()
            pending_empty = False
            can_start_indented = True
            in_paragraph = False
            continue
        pending_empty = False
        if in_indented:
            if indent >= indented_col:
                continue
            in_indented = False
        if in_paragraph and list_cols and indent < list_cols[-1]:
            outer_base = 0
            for c in list_cols:
                if indent < c:
                    break
                outer_base = c
            starts_block = indent - outer_base <= 3 and (
                opens_fence(indent, outer_base, rest) is not None
                or bool(heading_re.match(rest))
                or bool(thematic_re.match(rest))
                or bool(list_re.match(rest))
                or rest.startswith(">")
            )
            if not starts_block:
                out.append((idx, line))
                can_start_indented = False
                continue
        popped_any = False
        while list_cols and indent < list_cols[-1]:
            list_cols.pop()
            popped_any = True
        base_col = list_cols[-1] if list_cols else 0
        if can_start_indented and indent - base_col >= 4:
            in_indented = True
            indented_col = base_col + 4
            in_paragraph = False
            continue
        m = opens_fence(indent, base_col, rest)
        if m is not None:
            marker = m.group(1)
            fence_char = marker[0]
            fence_len = len(marker)
            fence_base = base_col
            can_start_indented = False
            in_paragraph = False
            continue
        if in_paragraph and not popped_any and indent - base_col <= 3 and setext_re.match(rest):
            out.append((idx, line))
            can_start_indented = True
            in_paragraph = False
            continue
        out.append((idx, line))
        cur_col = indent
        cur_rest = rest
        matched_list = False
        interrupting = in_paragraph and not popped_any
        while cur_col - base_col <= 3:
            if thematic_re.match(cur_rest):
                break
            lm = list_re.match(cur_rest)
            if not lm:
                break
            marker_text = lm.group(0).rstrip(" \t")
            ws_text = lm.group(0)[len(marker_text) :]
            is_empty = not ws_text or lm.end() == len(cur_rest)
            digits = lm.group(2)
            if interrupting:
                if is_empty:
                    break
                if digits is not None and int(digits) != 1:
                    break
            matched_list = True
            interrupting = False
            after_marker = cur_col + len(marker_text)
            if is_empty:
                content_col = after_marker + 1
                list_cols.append(content_col)
                base_col = content_col
                pending_empty = True
                cur_rest = ""
                break
            ws_col = after_marker
            for ch in ws_text:
                if ch == " ":
                    ws_col += 1
                else:
                    ws_col += 4 - (ws_col % 4)
            ws_width = ws_col - after_marker
            if ws_width >= 5:
                content_col = after_marker + 1
                list_cols.append(content_col)
                base_col = content_col
                out.pop()
                in_indented = True
                indented_col = content_col + 4
                cur_rest = ""
                break
            content_col = ws_col
            list_cols.append(content_col)
            base_col = content_col
            cur_col = content_col
            cur_rest = cur_rest[lm.end() :]
        if matched_list and not in_indented and cur_rest:
            m = opens_fence(cur_col, base_col, cur_rest)
            if m is not None:
                marker = m.group(1)
                out.pop()
                fence_char = marker[0]
                fence_len = len(marker)
                fence_base = base_col
                can_start_indented = False
                in_paragraph = False
                continue
        if in_indented:
            can_start_indented = False
            in_paragraph = False
        elif matched_list and not cur_rest:
            can_start_indented = True
            in_paragraph = False
        else:
            block_boundary = cur_col - base_col <= 3 and bool(
                heading_re.match(cur_rest) or thematic_re.match(cur_rest)
            )
            can_start_indented = block_boundary
            in_paragraph = not block_boundary
    return out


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
    anchor_cache = {
        p.resolve(): markdown_anchors(p.read_text(encoding="utf-8"))
        for p in all_md
    }

    root_resolved = ROOT.resolve()
    ref_def_re = re.compile(r"^ {0,3}\[(?!\^)[^\]]+\]:\s*(.+?)\s*$")

    docs_index = docs_dir / "README.md"
    indexed_targets: set[Path] = set()

    def check_target(md_path: Path, rel: str, lineno: int, raw_target: str) -> None:
        target = parse_link_destination(raw_target)
        if not target or re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target):
            return
        if target.startswith("#"):
            anchor = target[1:]
            if anchor not in anchor_cache[md_path.resolve()]:
                errors.append(f"{rel}:{lineno}: broken anchor #{anchor}")
            return
        if "#" in target:
            file_part, anchor = target.split("#", 1)
        else:
            file_part, anchor = target, None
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
        if md_path.resolve() == docs_index.resolve():
            indexed_targets.add(resolved)
        if anchor is not None and resolved.suffix.lower() == ".md":
            anchors = anchor_cache.setdefault(
                resolved, markdown_anchors(resolved.read_text(encoding="utf-8"))
            )
            if anchor not in anchors:
                errors.append(f"{rel}:{lineno}: broken anchor {target}")

    for md_path in all_md:
        rel = md_path.relative_to(ROOT).as_posix()
        text = md_path.read_text(encoding="utf-8")
        for lineno, line in strip_code_blocks(text):
            ref_match = ref_def_re.match(line)
            if ref_match:
                check_target(md_path, rel, lineno, ref_match.group(1))
                continue
            for raw_target in extract_inline_links(line):
                check_target(md_path, rel, lineno, raw_target)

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
