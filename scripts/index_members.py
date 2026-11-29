"""Regenerate crates/gm-api/src/index_members/*.txt: each exchange's main index members
as Yahoo symbols, from Wikipedia's public API (standard library only).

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


def after(prefix, suffix, pad=0):
    def f(cell):
        m = re.search(rf"{prefix}:?\s*([0-9A-Z]+)", cell)
        return m and m.group(1).zfill(pad) + suffix
    return f


def cn(cell):
    m = re.search(r"(SSE|SZSE):\s*(\d{6})", cell)
    return m and m.group(2) + (".SS" if m.group(1) == "SSE" else ".SZ")


def as_is(cell):
    return cell if re.fullmatch(r"[0-9A-Z.\-]+\.[A-Z]{1,3}", cell) else None


def uk(cell):
    return re.fullmatch(r"[A-Z0-9.]+", cell) and cell.rstrip(".").replace(".", "-") + ".L"


def us(cell):
    return re.fullmatch(r"[A-Z.]+", cell) and cell.replace(".", "-")


def jp(cell):
    return re.fullmatch(r"\d{3}[0-9A-Z]", cell) and cell + ".T"


market("sg", "Singapore: Straits Times Index (STI)",
       [("en", "Straits_Times_Index", "Stock symbol", "Stock symbol", "Company", after("SGX", ".SI"))])
market("hk", "Hong Kong: Hang Seng Index",
       [("en", "Hang_Seng_Index", "Ticker", "Ticker", "Name", after("SEHK", ".HK", 4))])
market("cn", "China: CSI 300 (Shanghai and Shenzhen)",
       [("en", "CSI_300_Index", "Ticker", "Ticker", "Company", cn)])
market("jp", "Japan: Nikkei 225",
       [("ja", "日経平均株価", "証券コード", "証券コード", "銘柄", jp)])
market("de", "Germany: DAX 40",
       [("en", "DAX", "Ticker", "Ticker", "Company", as_is)])
market("eu", "Europe: Euro Stoxx 50 and CAC 40",
       [("en", "EURO_STOXX_50", "Ticker", "Ticker", "Name", as_is),
        ("en", "CAC_40", "Ticker", "Ticker", "Company", as_is)])
market("uk", "UK: FTSE 100",
       [("en", "FTSE_100_Index", "Ticker", "Ticker", "Company", uk)])
market("us", "US: S&P 500 (NYSE and NASDAQ)",
       [("en", "List_of_S&P_500_companies", "Symbol", "Symbol", "Security", us)])
