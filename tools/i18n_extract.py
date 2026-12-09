# 从源码里提取 t!("...") 的中文原文，维护 locale 里的译文表。
# 用法：python tools/i18n_extract.py           把所有原文补进 locale/{en,ja,ko}.json（已有的译文保留，新条目先填中文）
#       python tools/i18n_extract.py --check   只检查三种语言的键和源码是否一一对应
#       python tools/i18n_extract.py --dump    另外把原文列表写到 tools/i18n-keys.json，交给翻译用
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src"
LOCALE = ROOT / "locale"

# t!("...")，允许宏名前面带路径（harness::t!）。只取第一个字符串字面量。
CALL = re.compile(r'\bt!\(\s*("(?:[^"\\]|\\.)*")')


def decode(literal: str) -> str:
    """按 Rust 字符串字面量的规则还原内容。"""
    out = []
    i = 1
    end = len(literal) - 1
    while i < end:
        c = literal[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        i += 1
        n = literal[i]
        if n == "n":
            out.append("\n")
        elif n == "r":
            out.append("\r")
        elif n == "t":
            out.append("\t")
        elif n == "0":
            out.append("\0")
        elif n in "\\\"'":
            out.append(n)
        elif n == "x":
            out.append(chr(int(literal[i + 1 : i + 3], 16)))
            i += 2
        elif n == "u":
            close = literal.index("}", i)
            out.append(chr(int(literal[i + 2 : close].replace("_", ""), 16)))
            i = close
        else:
            out.append(n)
        i += 1
    return "".join(out)


def extract(text: str):
    seen = set()
    for match in CALL.finditer(text):
        seen.add(decode(match.group(1)))
    return seen


def main() -> int:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    found = {}
    for path in sorted(SRC.rglob("*.rs")):
        for key in extract(path.read_text(encoding="utf-8")):
            found.setdefault(key, []).append(path.relative_to(ROOT).as_posix())
    keys = sorted(found)

    if "--check" in sys.argv:
        bad = 0
        for lang in ("en", "ja", "ko"):
            table = json.loads((LOCALE / f"{lang}.json").read_text(encoding="utf-8"))
            have = set(table)
            missing = [k for k in keys if k not in have]
            extra = [k for k in have if k not in found]
            empty = [k for k in have if not table[k]]
            if missing or extra or empty:
                bad += 1
                print(f"{lang}: 缺 {len(missing)} 条，多 {len(extra)} 条，空 {len(empty)} 条", file=sys.stderr)
                for k in missing[:10]:
                    print(f"  缺: {k!r}", file=sys.stderr)
                for k in extra[:10]:
                    print(f"  多: {k!r}", file=sys.stderr)
        print(f"源码里共 {len(keys)} 条原文。")
        return 1 if bad else 0

    for lang in ("en", "ja", "ko"):
        path = LOCALE / f"{lang}.json"
        table = json.loads(path.read_text(encoding="utf-8"))
        out = {key: table.get(key) or key for key in keys}
        path.write_text(json.dumps(out, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    if "--dump" in sys.argv:
        (Path(__file__).parent / "i18n-keys.json").write_text(
            json.dumps(keys, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        print("键列表已写入 tools/i18n-keys.json")
    print(f"共 {len(keys)} 条原文，已写入 locale/{{en,ja,ko}}.json（缺的暂填中文）。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
