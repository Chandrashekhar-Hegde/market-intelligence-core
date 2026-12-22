"""Regenerate crates/gm-api/src/index_members/us.txt: the S&P 500's members as Yahoo symbols,
from Wikipedia's public API (standard library only). The other exchanges' boards were removed in
0.39 (docs/plans/phase-0.37.md section 6).

    python3 -I scripts/index_members.py

Index membership changes a few times a year; rerun and commit the diff.
"""
import datetime, json, re, time, urllib.parse, urllib.request
from html.parser import HTMLParser
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/gm-api/src/index_members"
UA = "market-intelligence-core index-member refresh (non-commercial research)"


class Tables(HTMLParser):
    """Every table as rows of cell texts (footnote markers dropped)."""

    def __init__(self):
        super().__init__()
        self.tables, self.stack, self.cell, self.skip = [], [], None, 0

    def handle_starttag(self, tag, attrs):
        if tag == "table":
            self.stack.append([])
        elif tag == "tr" and self.stack:
            self.stack[-1].append([])
        elif tag in ("td", "th") and self.stack and self.stack[-1]:
            self.cell = []
        elif tag in ("sup", "style"):
            self.skip += 1

    def handle_endtag(self, tag):
        if tag == "table" and self.stack:
            self.tables.append(self.stack.pop())
        elif tag in ("td", "th") and self.cell is not None and self.stack and self.stack[-1]:
            self.stack[-1][-1].append(re.sub(r"\s+", " ", "".join(self.cell)).strip())
            self.cell = None
        elif tag in ("sup", "style"):
            self.skip = max(0, self.skip - 1)

    def handle_data(self, data):
        if self.cell is not None and not self.skip:
            self.cell.append(data)


def page(lang, title):
    url = f"https://{lang}.wikipedia.org/w/api.php?" + urllib.parse.urlencode(
        {"action": "parse", "page": title, "prop": "text", "format": "json", "formatversion": 2}
    )
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": UA})) as r:
        html = json.load(r)["parse"]["text"]
    time.sleep(1)
    p = Tables()
    p.feed(html)
    return f"https://{lang}.wikipedia.org/wiki/{urllib.parse.quote(title)}", p.tables


def rows(tables, first_header, col_symbol, col_name):
    """Rows of every table whose header row has `first_header`, as (symbol cell, name cell)."""
    out = []
    for t in tables:
        if t and first_header in t[0]:
            hs = t[0]
            for r in t[1:]:
                if len(r) == len(hs):
                    out.append((r[hs.index(col_symbol)], r[hs.index(col_name)]))
    return out


def market(code, title_note, sources):
    """`sources` is a list of (lang, page, header, symbol col, name col, to_yahoo)."""
    seen, lines, urls = set(), [], []
    for lang, title, header, sym_col, name_col, to_yahoo in sources:
        url, tables = page(lang, title)
        urls.append(url)
        for s, n in rows(tables, header, sym_col, name_col):
            y = to_yahoo(s)
            if y and y not in seen:
                seen.add(y)
                lines.append(f"{y}\t{n}")
    head = [
        f"# {title_note}",
        f"# Source: {', '.join(urls)} (retrieved {datetime.date.today()})",
        "# Yahoo symbol <TAB> name. Regenerate with scripts/index_members.py.",
    ]
    (OUT / f"{code}.txt").write_text("\n".join(head + sorted(lines)) + "\n")
    print(code, len(lines))


def us(cell):
    return re.fullmatch(r"[A-Z.]+", cell) and cell.replace(".", "-")


market("us", "US: S&P 500 (NYSE and NASDAQ)",
       [("en", "List_of_S&P_500_companies", "Symbol", "Symbol", "Security", us)])
