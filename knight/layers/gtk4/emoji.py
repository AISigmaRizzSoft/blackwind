#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""Write the list of emoji for GtkEmojiChooser, from what Unicode calls them."""
import unicodedata as u

GROUPS = [
    ("Smileys & People", "1f600-1f644 1f910-1f917 1f920-1f92f 1f970-1f97a 1f9d0 1fae0-1fae9 1f479-1f480 1f493-1f49f "
     "1f4a2-1f4ab 1f4af 1f442-1f487 1f645-1f64f 1f90c-1f91f 1f930-1f939 1f9b0-1f9df 1fac0-1fac6 1faf0-1faf8 1f385 "
     "1f57a 1f595-1f596 270a-270b"),
    ("Animals & Nature", "1f330-1f343 1f400-1f43f 1f980-1f9ae 1fab0-1fabf 1face-1facf 1f490 1fadf"),
    ("Food & Drink", "1f32d-1f32f 1f344-1f37f 1f950-1f96f 1f9c0-1f9cb 1fad0-1fade 1f382 2615"),
    ("Travel & Places", "1f680-1f6fc 1f3e0-1f3f0 1f5fb-1f5ff 1f300-1f320 1f550-1f567 231a-231b 23f0 23f3 26f2-26fd "
     "2b50 26c4 26c5 26a1 1f488 1f492"),
    ("Activities", "1f380-1f3df 1f3f8-1f3fa 1f93a-1f94f 1f52e 1f9e7-1f9e9 1f9f8 26bd-26be 26f3 2728 1fa70-1fa7f"),
    ("Objects", "1f451-1f463 1f484 1f489-1f4fc 1f507-1f53d 1f5a4 1f97b-1f97f 1f9e0-1f9ff 1fa80-1faaf 1f56f-1f570 1f3fb"),
    ("Symbols", "2300-2bff 1f004 1f0cf 1f18e-1f19a 1f201-1f251 1f500-1f55f 1f7e0-1f7f0"),
]
FLAGS = """AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY
BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET EU FI FJ FK FM FO FR
GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE
KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV
MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC
SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM UN US UY
UZ VA VC VE VG VI VN VU WF WS XK YE YT ZA ZM ZW"""

print("/* SPDX-License-Identifier: LGPL-2.1-or-later */")
print("typedef struct { const char *text, *name; int group; } KgEmoji;")
print("const char *const kg_emoji_groups[] = {" + ", ".join(f'"{g}"' for g, _ in GROUPS) + ', "Flags", 0};')
print("const KgEmoji kg_emoji[] = {")
seen = set()
for i, (_, ranges) in enumerate(GROUPS):
    for r in ranges.split():
        first, _, last = r.partition("-")
        for c in range(int(first, 16), int(last or first, 16) + 1):
            # The wide ones are pictures without asking for it; tones of skin only change others.
            if c in seen or u.east_asian_width(chr(c)) != "W" or not u.name(chr(c), "") or 0x1F3FB <= c <= 0x1F3FF:
                continue
            if c in (0x2329, 0x232A):
                continue
            seen.add(c)
            print(f'    {{"{chr(c)}", "{u.name(chr(c)).lower()}", {i}}},')
for f in FLAGS.split():
    print(f'    {{"{"".join(chr(0x1F1E6 + ord(c) - 65) for c in f)}", "flag {f.lower()}", {len(GROUPS)}}},')
print("    {0, 0, 0}};")
