"""Inputs for the text similarity recording: at least 5,000 pairs in many scripts."""

import random

TITLES = [
    "Halo", "Wish You Were Here", "Smells Like Teen Spirit", "Dani California", "Californication",
    "Under the Bridge", "Around the World", "Post-Remix", "(I Can't Get No) Satisfaction",
    "Song 2", "99 Luftballons", "1979", "...Baby One More Time", "What's Up?", "HUMBLE.",
    "Geogaddi (Deluxe Edition)", "Geogaddi", "Close to the Edge", "OK Computer OKNOTOK 1997 2017",
    "Für Elise", "Déjà Vu", "Señorita", "Ágætis byrjun", "Hoppípolla", "Où va le monde",
    "Versión 1988", "En Directo", "Ça plane pour moi", "Małomiasteczkowy", "Žluté lázně",
    "Straße ohne Ende", "STRASSE OHNE ENDE", "Ænima", "Motörhead", "Blue Öyster Cult",
    "Nơi này có anh", "Chạy ngay đi", "Em của ngày hôm qua", "Diễm xưa", "Hạ trắng",
    "İstanbul Hatırası", "Işığım", "Şımarık", "Οδός Ονείρων", "Ο Γιώργος είναι πονηρός",
    "Группа крови", "Звезда по имени Солнце", "Я свободен", "Їхали козаки", "Ой у лузі червона калина",
    "残酷な天使のテーゼ", "千本桜", "前前前世", "夜に駆ける", "うっせぇわ", "アイドル", "ルージュの伝言",
    "ｱｲﾄﾞﾙ", "ガラスの十代", "ガラスの十代", "月亮代表我的心", "青花瓷", "海阔天空", "海闊天空",
    "강남스타일", "봄날", "사랑을 했다", "תל אביב", "أنت عمري", "تملي معاك", "तुम ही हो", "ลาวดวงเดือน",
    "Café del Mar", "Cafe\u0301 del Mar", "\ufb01re", "Ⅳ", "½ Full", "🎵 Music 🎶", "👩‍🎤", "𝕬𝖒𝖊𝖗𝖎𝖈𝖆",
    "a", "", " ", "aa", "ab", "ba", "\t tab", "new\nline", "A" * 40,
]
EXTRAS = [
    " (Live)", " - Remastered 2011", " (feat. Someone)", " [Explicit]", " - Single", " EP",
    " (Deluxe Edition)", " ～Acoustic～", " －Instrumental", " Pt. 2", " II", "!", " (リミックス)", " (Живой)",
]


def _mutate(rng, text, alphabet):
    chars = list(text)
    for _ in range(rng.randint(1, 1 + len(chars) // 6)):
        move = rng.randrange(5)
        at = rng.randrange(len(chars) + 1)
        if move == 0:
            chars.insert(at, rng.choice(alphabet))
        elif move == 1 and chars:
            del chars[min(at, len(chars) - 1)]
        elif move == 2 and chars:
            chars[min(at, len(chars) - 1)] = rng.choice(alphabet)
        elif move == 3 and len(chars) > 1:
            i = min(at, len(chars) - 2)
            chars[i], chars[i + 1] = chars[i + 1], chars[i]
        else:
            chars = chars[at:] + chars[:at]
    return "".join(chars)


def _long(rng, length, alphabet):
    """Weighted characters, so some pass the "popular" limit and some do not."""
    weights = [1 / (i + 1) ** rng.choice((0.0, 0.7, 1.5)) for i in range(len(alphabet))]
    return "".join(rng.choices(alphabet, weights, k=length))


def similarity_pairs():
    rng = random.Random(20261225)
    everything = sorted({c for t in TITLES for c in t})
    alphabets = ["ab", "abc ", "the quick brown fox", "あいうえお漢字 ", "абвгд е", everything]
    pairs = []
    for title in TITLES:
        pairs.append((title, title))
        for extra in EXTRAS:
            pairs.append((title, title + extra))
            pairs.append(((title + extra).lower(), title.upper()))
        for _ in range(12):
            pairs.append((title, _mutate(rng, title, everything)))
    for _ in range(1400):
        pairs.append((rng.choice(TITLES), rng.choice(TITLES)))
    for _ in range(1200):
        alphabet = rng.choice(alphabets)
        pairs.append(tuple("".join(rng.choices(alphabet, k=rng.randint(0, 24))) for _ in range(2)))
    # Python ignores characters that fill over 1% of a second text of 200 or
    # more characters. 199, 200 and 201 sit on each side of that switch.
    for length in (198, 199, 200, 201, 250, 299, 300, 301, 450):
        for _ in range(28):
            alphabet = rng.choice(alphabets[2:])
            left = _long(rng, length, alphabet)
            right = _mutate(rng, left, everything) if rng.random() < 0.6 else _long(rng, length, alphabet)
            pairs.append((left, right))
            pairs.append((left[: rng.randint(1, 80)], right))
            pairs.append((right, left[: rng.randint(1, 80)]))
    # Every character rare enough to stay useful in a long text.
    for _ in range(20):
        wide = [chr(c) for c in rng.sample(range(0x4E00, 0x9FA0), 260)]
        left = "".join(wide)
        rng.shuffle(wide)
        pairs.append((left, left[100:] + "".join(wide[:100])))
    return list(dict.fromkeys(pairs))
