import os
import sys

def strip_rust_comments(src: str) -> str:
    out = []
    i = 0
    n = len(src)
    while i < n:
        ch = src[i]

        # Raw strings: r"...", r#"..."#, br"...", br#"..."#
        is_raw = False
        prefix_len = 0
        if ch == 'r' and i + 1 < n and src[i + 1] in ('"', '#'):
            prev = src[i - 1] if i > 0 else ''
            if not (prev.isalnum() or prev == '_'):
                is_raw = True
                prefix_len = 1
        elif ch == 'b' and i + 2 < n and src[i + 1] == 'r' and src[i + 2] in ('"', '#'):
            prev = src[i - 1] if i > 0 else ''
            if not (prev.isalnum() or prev == '_'):
                is_raw = True
                prefix_len = 2

        if is_raw:
            j = i + prefix_len
            hashes = 0
            while j < n and src[j] == '#':
                hashes += 1
                j += 1
            if j < n and src[j] == '"':
                out.append(src[i:j + 1])
                j += 1
                end_seq = '"' + ('#' * hashes)
                end_idx = src.find(end_seq, j)
                if end_idx == -1:
                    out.append(src[j:])
                    return ''.join(out)
                out.append(src[j:end_idx + len(end_seq)])
                i = end_idx + len(end_seq)
                continue

        # Normal string literals: "..."
        if ch == '"':
            out.append(ch)
            i += 1
            while i < n:
                c = src[i]
                out.append(c)
                if c == '\\' and i + 1 < n:
                    i += 1
                    out.append(src[i])
                elif c == '"':
                    i += 1
                    break
                i += 1
            continue

        # Char literals: 'a', '\n', '\'', '\x7f', '\u{1234}' (distinguish from lifetimes 'a)
        if ch == "'":
            if i + 2 < n and src[i + 1] == '\\':
                # Escaped char literal
                j = i + 2
                while j < n and src[j] != "'":
                    j += 1
                if j < n:
                    out.append(src[i:j + 1])
                    i = j + 1
                    continue
            elif i + 2 < n and src[i + 2] == "'" and src[i + 1] != '\n':
                out.append(src[i:i + 3])
                i += 3
                continue
            out.append(ch)
            i += 1
            continue

        # Line comment: // ... (includes /// and //!)
        if ch == '/' and i + 1 < n and src[i + 1] == '/':
            i += 2
            while i < n and src[i] != '\n':
                i += 1
            continue

        # Block comment: /* ... */ (supports Rust nesting)
        if ch == '/' and i + 1 < n and src[i + 1] == '*':
            depth = 1
            i += 2
            while i < n and depth > 0:
                if src[i] == '/' and i + 1 < n and src[i + 1] == '*':
                    depth += 1
                    i += 2
                elif src[i] == '*' and i + 1 < n and src[i + 1] == '/':
                    depth -= 1
                    i += 2
                else:
                    if src[i] == '\n':
                        out.append('\n')
                    i += 1
            continue

        out.append(ch)
        i += 1

    # Clean trailing spaces and collapse 3+ consecutive blank lines
    raw = ''.join(out)
    lines = [line.rstrip() for line in raw.splitlines()]
    cleaned = []
    blank_run = 0
    for line in lines:
        if line == '':
            blank_run += 1
            if blank_run <= 1 and len(cleaned) > 0:
                cleaned.append('')
        else:
            blank_run = 0
            cleaned.append(line)
    while cleaned and cleaned[-1] == '':
        cleaned.pop()
    return '\n'.join(cleaned) + '\n'


def main():
    root = sys.argv[1]
    changed = 0
    total = 0
    for dirpath, _, filenames in os.walk(root):
        for fn in filenames:
            if not fn.endswith('.rs'):
                continue
            path = os.path.join(dirpath, fn)
            total += 1
            with open(path, 'r', encoding='utf-8') as f:
                orig = f.read()
            stripped = strip_rust_comments(orig)
            if stripped != orig:
                with open(path, 'w', encoding='utf-8', newline='\n') as f:
                    f.write(stripped)
                changed += 1
    print(f"STRIPPED_RS_COMMENTS: {changed}/{total} files updated")

if __name__ == '__main__':
    main()
