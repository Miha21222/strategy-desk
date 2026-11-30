"""Write a synthetic, owner-SHAPED vault for the release smoke of the vault template.

    python rust/packaging/smoke/make-owner-vault.py <out_dir> [--scrub-hit]

build-installer.ps1 -Template owner reads the owner's real vault; CI has none and
must never have one. This vault has every file the template step requires, all
invented, and every branch of that step to exercise: a .ps1 without a BOM and
with Cyrillic (gets one), a .ps1 that has one, BOM + CRLF journal files (headers
only), all exact-text rewrites, AGENTS.md section 2 with the line that is cut,
local imports between the tools, a local module that is not shipped and not
imported, a note that is not copied, a folder that looks like a note.

--scrub-hit plants one forbidden word, so the scrub must refuse the vault.

owner-template.sha256 next to this file is what the Node original
(scripts/stage-vault.mjs, git show v0.2.3:scripts/stage-vault.mjs) staged from
this vault, template.json excepted (it carries the build time): the CI smoke
checks Windows PowerShell 5.1's output against it byte for byte. Regenerate the
list only with the Node original. Stdlib only; bytes are spelled out on purpose.
"""
import os
import sys


def main() -> int:
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        print(__doc__)
        return 2
    vault = args[0]
    scrub_hit = "--scrub-hit" in sys.argv[1:]

    def w(rel, data, bom=False, crlf=False):
        p = os.path.join(vault, *rel.split("/"))
        os.makedirs(os.path.dirname(p), exist_ok=True)
        if isinstance(data, str):
            if crlf:
                data = data.replace("\n", "\r\n")
            data = data.encode("utf-8")
            if bom:
                data = b"\xef\xbb\xbf" + data
        with open(p, "wb") as f:
            f.write(data)

    w(".claude/skills/macro-review/SKILL.md", "# macro-review\n\nОбзор окна → стрелка.\n")
    for f in ["SKILL.md", "LICENSE", "ru.md", "glossary.md"]:
        w(".claude/skills/humanizer/" + f, f"# {f}\nТекст «humanizer» — один.\n")
    w("20 - Правила IB.md", "# Правила\n\nВ журнале сделок Notion и в индикаторе IB Setups этот чек-лист разложен на галочки.\n")
    w("22 - Шкала.md", "# Шкала\n", bom=True)
    w("23 - Strategy Desk.md", "# Desk\r\nстрока\r\n")
    w("21 - other.md", "not copied\n")
    os.makedirs(os.path.join(vault, "22 - folder"), exist_ok=True)

    t = "indices-kb/tools/"
    w(t + "common.py", '"""Helpers (checkout of Miha21222/tradingview-mcp)."""\nimport json\nimport os.path\n')
    w(t + "macro_review.py", "from common import x\nimport scale, regime\n    from levels import y\nfrom . import z\n")
    for f in ["calendar_check.py", "regime.py", "scale.py", "levels.py", "structure.py", "bias.py",
              "macro_shots.py", "tv_plan_shots.py"]:
        w(t + f, f"# {f}\nimport common\n")
    w(t + "plan_build.py", "# see (SKILL.md ib-es, section «План в Notion»)\nimport bias\n")
    w(t + "macro_review.ps1", '# Окно «Макро-обзор»\n$Host.UI.RawUI.WindowTitle = "Макро"\n')
    w(t + "macro_schedule.ps1", "# уже с BOM\n", bom=True)
    w(t + "README.md", "# tools\n\n→ агент смотрит PNG → Notion. Скилл `.claude/skills/ib-plan/SKILL.md`.\n\n"
                       "См. разделы «План в Notion» и «Терминология».\n")
    w(t + "journal.py", "# a local module that is NOT imported by the shipped tools\n")
    w(t + "chart.png", b"\x89PNG not copied")

    c = "indices-kb/config/"
    for f in ["scale.json", "rules.json", "day_rules.json", "earnings.json"]:
        w(c + f, '{"a": "б"}\n')
    # The real settings.json is never copied (the template writes neutral values).
    w(c + "settings.json", '{"prop": {"account": 123456, "name": "Kompotus"}}\n')
    w("indices-kb/journal/lessons.md",
      "# Уроки\nвторая строка заголовка\n\nПояснение: что это за файл,\nи как его читать.  \n\n"
      "## 2026-10-01\nличный урок\n", bom=True, crlf=True)
    w("indices-kb/journal/ideas.md", "# Идеи\n\nОдин абзац без конца")
    w("AGENTS.md", "# AGENTS\n\n## 1. Что\nx\n\n## 2. Язык и стиль\n\nПиши просто.\n"
                   "Таблица конфликтов: см. хайв\n- одна мысль на фразу\n\n## 3. Окружение\ny\n", crlf=True)

    if scrub_hit:
        # Copied verbatim into the template, so the scrub sees it.
        w(".claude/skills/humanizer/ru.md", "# ru.md\nсм. notion.so/личная-страница\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
