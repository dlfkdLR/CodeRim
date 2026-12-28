"""Generate WidgetKit's compile-time AppEnum from the shared provider catalog."""

import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2]
CATALOG = ROOT / "rust/crates/contracts/resources/providers.json"
ALIASES = {"ollama-local": "ollamaLocal", "opencode-zen": "openCodeZen", "gemini-cli": "geminiCLI"}


def app_enum(target: Path) -> Path:
    providers = json.loads(CATALOG.read_text())
    cases = []
    labels = []
    seen = set()
    for item in providers:
        key = item["id"]
        symbol = ALIASES.get(key, key)
        if not re.fullmatch(r"[A-Za-z][A-Za-z0-9]*", symbol) or symbol in seen:
            raise ValueError(f"Invalid or duplicate Swift provider symbol {symbol}")
        seen.add(symbol)
        cases.append(f'    case {symbol} = "{key}"')
        name = json.dumps(item["name"], ensure_ascii=False)
        labels.append(f"        .{symbol}: {name},")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("\n".join([
        "// Generated from the shared Rust provider catalog.",
        "import AppIntents",
        "",
        "enum CompanionProviderID: String, CaseIterable, AppEnum {",
        *cases, "",
        '    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Provider"',
        "    static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [",
        *labels,
        "    ]",
        "}", "",
    ]))
    return target


if __name__ == "__main__":
    import sys
    app_enum(Path(sys.argv[1]))
