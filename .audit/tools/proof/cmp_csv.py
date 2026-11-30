"""python -I cmp_csv.py A.csv B.csv [LABEL]: per column, how many rows differ and by how much at most (text columns: count)."""
import sys, csv
a = list(csv.reader(open(sys.argv[1])))
b = list(csv.reader(open(sys.argv[2])))
label = sys.argv[3] if len(sys.argv) > 3 else ""
h, n = a[0], min(len(a), len(b))
num, text, rows = {}, {}, set()
for r in range(1, n):
    for i, c in enumerate(h):
        if i < len(a[r]) and i < len(b[r]) and a[r][i] != b[r][i]:
            rows.add(r)
            try:
                num[c] = max(num.get(c, 0.0), abs(float(a[r][i]) - float(b[r][i])))
            except ValueError:
                text[c] = text.get(c, 0) + 1
shown = {k: round(v, 5) for k, v in num.items()}
print(f"{label} rows {len(a)}/{len(b)}, differing rows {len(rows)}" + (f" (rows {min(rows)}..{max(rows)})" if rows else "") + f"; numbers {shown}; text columns {text}")
