# 使い方：python data\カタカナ英語を作る.py
# JMdict（JMdict_e.gz、EDRDG、CC BY-SA 4.0）から、カタカナ語 → 英語の綴り の表を作る（カタカナ英語.json）。
# 綴りの出どころは2つ：
#   原語：lsource（言語が英語、または言語の指定なし＝英語）に綴りが書いてあるもの。いちばん確か
#   意味：原語の無い語で、最初の意味（gloss）が英字だけの短い語で、カタカナの音と子音の並びが大きく外れないもの（確かさは低い）
# 和製英語（lsource の ls_wasei="y"）は、原語の綴りがあっても印を付ける（英語としては通じない）
import gzip, json, os, re
import xml.etree.ElementTree as ET
B = os.path.dirname(os.path.abspath(__file__))  # JMdict_e.gz（https://www.edrdg.org/jmdict/j_jmdict.html）をこのフォルダーに置く
KATA = re.compile(r"^[ァ-ヶー・]+$")
XL = "{http://www.w3.org/XML/1998/namespace}lang"

# カタカナ → 子音の並び（音の大づかみ）。英語の綴りの子音と比べて、まるで別の語を落とす
ROW = {"カキクケコ": "k", "ガギグゲゴ": "g", "サシスセソ": "s", "ザジズゼゾ": "z", "タチツテト": "t", "ダヂヅデド": "d",
       "ナニヌネノ": "n", "ハヒフヘホ": "h", "バビブベボ": "b", "パピプペポ": "p", "マミムメモ": "m", "ヤユヨ": "y",
       "ラリルレロ": "r", "ワヲ": "w", "ヴ": "v", "ン": "n"}
K2C = {c: v for k, v in ROW.items() for c in k}
def kata_skel(s):
    # ン の後ろが p・b・m なら m（コンピューター＝computer）
    return re.sub(r"n(?=[pbm])", "m", "".join(K2C.get(c, "") for c in s))
def eng_skels(s):
    # 英語の綴り → 子音の並びを何通りか作る（語の終わりの r を残す・落とす、ce/ci を s・ge/gi を j と読む・読まない）
    s = re.sub(r"[^a-z]", "", s.lower())
    outs = set()
    for soft in (False, True):
        x = s
        if soft: x = re.sub(r"c(?=[eiy])", "s", x); x = re.sub(r"g(?=[ei])", "j", x)
        x = x.replace("ph", "f").replace("ck", "k").replace("qu", "kw").replace("th", "s").replace("sh", "s").replace("ch", "t")
        x = x.replace("c", "k").replace("x", "ks").replace("l", "r").replace("f", "h").replace("v", "b").replace("j", "z").replace("q", "k")
        x = re.sub(r"[aeiouwy]", "", x)
        outs.add(x); outs.add(re.sub(r"r$", "", x))   # 語の終わりの r はカタカナでは長音になることが多い（computer＝コンピューター）
    return outs
def match(a, b):
    # 子音の並びの長い方の6割以上が、短い方と頭から順に合う
    if not a or not b: return False
    i = j = hit = 0
    while i < len(a) and j < len(b):
        if a[i] == b[j]: hit += 1; i += 1; j += 1
        elif len(a) - i > len(b) - j: i += 1
        else: j += 1
    return hit >= 0.6 * max(len(a), len(b))
def close(k, e):
    a = kata_skel(k).replace("y", "").replace("w", "").replace("v", "b")  # （前は同じ字の重なりを1つにする置き替えがあったが、\1 が化けて何もしていなかった。表はその形で作った）
    return any(match(a, b) for b in eng_skels(e))

table = {}
n_src = n_gloss = n_wasei = 0
with gzip.open(os.path.join(B, "JMdict_e.gz")) as f:
    for ev, el in ET.iterparse(f, events=("end",)):
        if el.tag != "entry": continue
        if el.find("k_ele") is None:
            rebs = [r.text for r in el.findall("r_ele/reb") if r.text and KATA.match(r.text)]
            if rebs:
                found = []
                for s in el.findall("sense"):
                    for ls in s.findall("lsource"):
                        if ls.get(XL, "eng") == "eng" and ls.text and re.match(r"^[A-Za-z][A-Za-z .'\-]*$", ls.text):
                            found.append((ls.text.strip(), "原語", ls.get("ls_wasei") == "y"))
                if not found:
                    # 意味を前から順に見て、音の合う最初のものを取る（キャンペーンは1つ目が promotion、2つ目が campaign）
                    for g in el.findall("sense/gloss"):
                        if not g.text: continue
                        t = re.sub(r"\s*\(.*?\)\s*", " ", g.text).strip()
                        if re.match(r"^[A-Za-z][A-Za-z .'\-]{0,30}$", t) and len(t.split()) <= 3 and close(rebs[0].replace("・", ""), t):
                            found.append((t, "意味", False)); break
                for k in rebs:
                    key = k.replace("・", "")
                    for eng, how, wasei in found:
                        lst = table.setdefault(key, [])
                        if not any(x["英語"] == eng for x in lst):
                            lst.append({"英語": eng, "出どころ": how, "和製": wasei})
                            n_src += how == "原語"; n_gloss += how == "意味"; n_wasei += wasei
        el.clear()
print("カタカナ語", len(table), "原語から", n_src, "意味から", n_gloss, "うち和製英語", n_wasei)
json.dump(table, open(os.path.join(B, "カタカナ英語.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=0)
for k in ["コンソール", "アニマルトレーナー", "リアス", "パソコン", "ナイター", "アイフォーン", "コンピューター", "ドライブ"]:
    print(k, table.get(k))
