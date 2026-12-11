#!/usr/bin/env python3
"""
Translate missing Stardew Valley i18n keys with an OpenAI-compatible LLM.

Strategy (in order):
  1. Prefer an existing community translation from Nexus — search the web for
     "<mod name> chinese translation nexusmods", verify with the Nexus API, and
     install it as an overlay. This covers the popular mods at much higher
     quality than machine translation.
  2. For mods with no existing translation, run this script.

For one mod folder in the Concierge instance:
  1. read default.json (source) and zh.json (current, may be absent)
  2. select keys whose zh value is missing or byte-identical to the English
  3. translate them in parallel batches, validating every placeholder survived
  4. write the merged zh.json into a flat overlay archive
  5. print the overlay path + the manifest block to install it with

Requires the LLM key at /home/deck/.config/concierge/llm-api-key (see
admin/scripts/write-llm-api-key.sh).

Usage:
  python3 translate-mod.py "<mod folder name>" [max keys]

Examples:
  python3 translate-mod.py "[CP] Soft Farmer"
  python3 translate-mod.py "Stardropium" 50
"""
import json, os, re, shutil, sys, time, urllib.request, hashlib, zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

API_BASE = os.environ.get("LLM_BASE_URL", "https://discovery-api.intern-ai.org.cn/v1")
MODEL = os.environ.get("LLM_MODEL", "Sage-S2.1-Flash")
KEYFILE = Path("/home/deck/.config/concierge/llm-api-key")
INSTANCE = Path("/home/deck/concierge-test/stardew-full-instance/Mods")
STAGING = Path("/home/deck/concierge-test/full-archives")
BATCH = 20
WORKERS = 6
KEY = KEYFILE.read_text().strip()

SYSTEM = (
    "You are a professional localiser for the game Stardew Valley (星露谷物语). "
    "Translate the given English strings into natural, concise Simplified Chinese "
    "suitable for in-game UI and dialogue. "
    "ABSOLUTE RULES: "
    "(1) Copy every placeholder token EXACTLY as written, never translate or "
    "reorder them: {{anything}}, %s, %adj%, %noun%, %place%, %name%, "
    "%firstname%, %lastname%, %gender%, $h, $s, $u, $l, $a, $q, $r, $y, $c, "
    "^, #$b#, $e, $k, $d. "
    "(2) Keep the meaning and tone; prefer short game-style phrasing. "
    "(3) If a string is only a placeholder or a proper noun with no translatable "
    "content, return it unchanged. "
    "(4) Output strict JSON: an object mapping each input key to its translation. "
    "No markdown, no commentary."
)

PLACEHOLDER_RE = re.compile(
    r"\{\{[^}]+\}"
    r"|\$[hsulaqrycedb]\b"
    r"|\^"
    r"|#\$b#"
    r"|%s|%adj%|%noun%|%place%|%name%|%firstname%|%lastname%|%gender%"
)

def placeholders(s):
    out = {}
    for m in PLACEHOLDER_RE.findall(s or ""):
        out[m] = out.get(m, 0) + 1
    if "#$b#" in (s or ""):
        out["#$b#"] = (s or "").count("#$b#")
        out.pop("$b", None)
    return out

def placeholders_ok(src, dst):
    return placeholders(src) == placeholders(dst)

def _strip_comments(s):
    """Remove // and /* */ comments while respecting string literals."""
    out, i, n = [], 0, len(s)
    in_str = False
    while i < n:
        c = s[i]
        if in_str:
            out.append(c)
            if c == "\\" and i + 1 < n:
                out.append(s[i+1]); i += 2; continue
            if c == '"': in_str = False
            i += 1; continue
        if c == '"':
            in_str = True; out.append(c); i += 1; continue
        if c == "/" and i + 1 < n and s[i+1] == "/":
            while i < n and s[i] != "\n": i += 1
            continue
        if c == "/" and i + 1 < n and s[i+1] == "*":
            i += 2
            while i + 1 < n and not (s[i] == "*" and s[i+1] == "/"): i += 1
            i += 2; continue
        out.append(c); i += 1
    return "".join(out)

def load_json_lenient(path):
    """default.json in the wild often ships a BOM, CRLF, // comments and
    trailing commas — none of which strict json.loads accepts."""
    raw = path.read_text(encoding="utf-8-sig")
    raw = _strip_comments(raw)
    raw = re.sub(r",\s*([}\]])", r"\1", raw)
    return json.loads(raw)

def translate_batch(pairs, retries=2):
    body = json.dumps({
        "model": MODEL,
        "messages": [
            {"role": "system", "content": SYSTEM},
            {"role": "user", "content": "Translate these. Return JSON object "
             "mapping each key to its Chinese translation:\n" +
             json.dumps({k: en for k, en in pairs}, ensure_ascii=False, indent=1)},
        ],
        "temperature": 0.2,
        "chat_template_kwargs": {"enable_thinking": False},   # reasoning burns tokens on trivial text
    }).encode()
    req = urllib.request.Request(
        f"{API_BASE}/chat/completions", data=body,
        headers={"Authorization": f"Bearer {KEY}", "Content-Type": "application/json"})
    for attempt in range(retries + 1):
        try:
            with urllib.request.urlopen(req, timeout=180) as r:
                d = json.load(r)
            raw = d["choices"][0]["message"]["content"].strip()
            raw = re.sub(r"^```(json)?|```$", "", raw, flags=re.M).strip()
            out = json.loads(raw)
            if not isinstance(out, dict):
                raise ValueError("not an object")
            good = {}
            for k, en in pairs:
                zh = out.get(k)
                if not isinstance(zh, str) or not zh.strip():
                    continue
                if not placeholders_ok(en, zh):
                    print(f"    ! placeholder drift on {k}", file=sys.stderr)
                    continue
                good[k] = zh
            return good, None
        except Exception as e:
            if attempt >= retries:
                return {}, f"{type(e).__name__}: {e}"
            time.sleep(2 * (attempt + 1))
    return {}, "unreachable"

def main():
    folder = sys.argv[1]
    limit = int(sys.argv[2]) if len(sys.argv) > 2 else 999999
    i18n = INSTANCE / folder / "i18n"
    default = load_json_lenient(i18n / "default.json")
    zh_path = i18n / "zh.json"
    current = load_json_lenient(zh_path) if zh_path.exists() else {}

    # resume: a previous overlay for this mod is the starting point, so a
    # re-run only translates what is still missing
    slug = re.sub(r"[^A-Za-z0-9._-]+", "_", folder).strip("_")
    prev_zip = STAGING / f"MT_{slug}.zip"
    if prev_zip.exists():
        with zipfile.ZipFile(prev_zip) as z:
            merged = json.loads(z.read(z.namelist()[0]).decode("utf-8"))
        print(f"  resuming from previous overlay ({len(merged)} keys)")
    else:
        merged = dict(current)

    todo = []
    for k, en in default.items():
        if not isinstance(en, str) or not en.strip():
            continue
        cur = merged.get(k)
        if cur is None or (isinstance(cur, str) and cur.strip() == en.strip()):
            todo.append((k, en))
    todo = todo[:limit]
    print(f"{folder}: {len(default)} keys, {len(todo)} to translate")
    if not todo:
        print("nothing to do")

    done, failures = 0, []
    batches = [todo[i:i+BATCH] for i in range(0, len(todo), BATCH)]
    with ThreadPoolExecutor(max_workers=WORKERS) as ex:
        for idx, batch, good, err in ex.map(
                lambda i: (i, batches[i], *translate_batch(batches[i])),
                range(len(batches))):
            if err:
                print(f"  batch {idx}: {err}", file=sys.stderr)
                failures.extend(k for k, _ in batch)
                continue
            merged.update(good)
            done += len(good)
            failures.extend(k for k, _ in batch if k not in good)
            print(f"  batch {idx}: +{len(good)} ({done}/{len(todo)})", flush=True)

    # stubborn keys, one at a time — a single string rarely breaks the model's
    # JSON the way a 20-string batch can
    rec = dict(todo)
    retry = [k for k in failures if k in rec]
    if retry:
        print(f"  retrying {len(retry)} individually…")
        for k in retry:
            good, _ = translate_batch([(k, rec[k])], retries=1)
            if good:
                merged.update(good); done += 1
        failures = [k for k in failures if k in merged and merged[k] == rec.get(k)]

    print(f"translated {done}, failed {len(failures)}")
    if failures:
        print("  failed keys (sample):", failures[:5])

    out_zip = STAGING / f"MT_{slug}.zip"
    with zipfile.ZipFile(out_zip, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("zh.json", json.dumps(merged, ensure_ascii=False, indent=2))
    md5 = hashlib.md5(out_zip.read_bytes()).hexdigest()
    print(f"\nOVERLAY: {out_zip}\nMD5: {md5}")
    print(f'[[mod]]\nname = "{folder} zh MT"\nversion = "mt"\n'
          f'url = "file://{out_zip}"\nmd5 = "{md5}"\n'
          f'prefix = "{folder}/i18n/"\nenabled = true')

if __name__ == "__main__":
    main()
