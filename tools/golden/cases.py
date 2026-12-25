"""Made-up inputs for each rule, on top of the ones captured from SoulSync's tests."""

import random

BASES = [
    "Nevermind", "In Utero", "Geogaddi", "Greatest Hits", "The Essential Collection", "1999",
    "Best of Friends", "Ágætis byrjun", "Группа крови", "残酷な天使のテーゼ", "Motörhead", "Deluxe",
    "What's the Story", "What s the Story", "Straße", "STRASSE", "Clean Bandit", "Explicit Content", "II",
]
ENDINGS = [
    "", "", "", " (Deluxe Edition)", " [Remastered]", " (2011 Remaster)", " - Remastered 2011", " (Live)",
    " (Expanded)", " (Clean)", " [Explicit]", " (30th Anniversary Super Deluxe Edition)", " - Single",
    " EP", " (Bonus Track Version)", " (Special Edition) [Clean Version]", " (Redux)", " - Explicit",
    " (Remixes)", " (Édition Deluxe)", " (デラックス・エディション)", "!", "  ",
]
DATES = [None, "", "1991", "1991-09-24", "1992-01-01", "1993", "2011-09-27", "2021", "0000", "abcd"]
COUNTS = [None, 0, 1, 2, 3, 4, 5, 6, 8, 12, 13, 33, 40, 70, 75]
RATES = [None, 44100, 48000, 88200, 96000, 192000]
FORMATS = ["flac", "FLAC", "mp3", "aac", "ogg", "opus", "wav", "alac", "wma", "unknown"]
DEFAULT_TARGETS = [
    *({"label": f"FLAC 24-bit/{r}", "format": "flac", "bit_depth": 24, "min_sample_rate": r}
      for r in (192000, 96000, 48000, 44100)),
    {"label": "FLAC 16-bit", "format": "flac", "bit_depth": 16},
    *({"label": f"MP3 {b}", "format": "mp3", "min_bitrate": b} for b in (320, 256, 192)),
]
TARGET_LISTS = [
    DEFAULT_TARGETS, DEFAULT_TARGETS, DEFAULT_TARGETS[5:], DEFAULT_TARGETS[4:5], [],
    [{"format": "flac", "bit_depth": 24, "min_sample_rate": 44100, "max_sample_rate": 48000}, {"format": "aac"}],
]


def _release(rng, bases=BASES):
    release = {
        "name": rng.choice(bases) + rng.choice(ENDINGS),
        "release_date": rng.choice(DATES),
        "album_type": rng.choice(["album", "album", "ep", "single", "compilation"]),
        "total_tracks": rng.choice(COUNTS),
        "id": str(rng.randrange(10**6)),
    }
    if rng.random() < 0.5:
        release["explicit"] = rng.choice([True, False, None])
    if rng.random() < 0.1:
        release["title"] = release.pop("name")
    return release


def _buckets(rng, bases):
    return {b: [_release(rng, bases) for _ in range(rng.randint(0, 5))] for b in ("albums", "eps", "singles")}


def _tracks(rng, count):
    return [{"title": f"{rng.choice(BASES)} {i}", "duration_ms": rng.randint(90_000, 420_000)} for i in range(count)]


def _worn(rng, tracks):
    """Tracks as they might look on disk: some missing, some slightly off."""
    out = []
    for track in tracks:
        if rng.random() < 0.15:
            continue
        track = dict(track)
        track["duration_ms"] += rng.choice([0, 0, 900, -2999, 3000, 3001, 8000])
        if rng.random() < 0.3:
            track["title"] += rng.choice([" (feat. X)", " [Live]", " remix", "x"])
        if rng.random() < 0.1:
            track["duration_ms"] = None
        if rng.random() < 0.1:
            track["title"] = ""
        out.append(track)
    return out


def _audio(rng):
    fmt = rng.choice(FORMATS[:5] if rng.random() < 0.7 else FORMATS)
    return {
        "format": fmt,
        "bitrate": rng.choice([None, 0, 128, 192, 255, 256, 320, 900, 1411, 1450, 2534, 2900, 4608]),
        "sample_rate": rng.choice(RATES), "bit_depth": rng.choice([None, 16, 24, 32]),
    }


def _measured(rng):
    return {"format": rng.choice(["flac", "mp3", "aac"]), "bitrate": rng.choice([192, 256, 320, 1000]),
            "sample_rate": rng.choice(RATES[1:]), "bit_depth": rng.choice([16, 24])}


def _names(rng, count):
    pool = ["Björk", "Sia", "AC/DC", "Tyler, The Creator", "澤野弘之", "Кино", "Air", "Moby", "Nina", "ABBA", "Queen"]
    return rng.sample(pool, count)


def _evaluate_case(rng):
    songs = ["Halo", "Halo (Live)", "Halo - Instrumental", "Long Live", "千本桜", "Senbonzakura", "Halo (Remix)",
             "Halo - Remastered 2011", "Song 2", "[untitled]", "Hello"]
    artists = ["Beyoncé", "Beyonce", "BEYONCÉ feat. Jay-Z", "Taylor Swift", "澤野弘之", "Hiroyuki Sawano", "", "Blur"]
    recordings = []
    for _ in range(rng.randint(0, 3)):
        recording = {"title": rng.choice(songs), "artist": rng.choice(artists), "score": rng.choice([0.8, 0.95, 0.99])}
        if rng.random() < 0.4:
            recording["duration"] = rng.choice([90, 200, 203, 420])
        if rng.random() < 0.2:
            recording["alias_titles"] = [rng.choice(songs)]
        recordings.append(recording)
    case = {"expected_title": rng.choice(songs), "expected_artist": rng.choice(artists), "recordings": recordings,
            "fingerprint_score": rng.choice([0.8, 0.9, 0.99])}
    if rng.random() < 0.3:
        case["aliases_provider"] = ["Hiroyuki Sawano", "澤野弘之"]
    if rng.random() < 0.5:
        case["file_duration_s"] = rng.choice([90.0, 201.0, 420.0])
    if rng.random() < 0.3:
        case["expected_duration_s"] = 200.0
    return case


def generated():
    """Yield (rule name, arguments)."""
    rng = random.Random(20261225)
    titles = [b + e for b in BASES for e in ENDINGS]
    for title in dict.fromkeys(titles):
        yield "normalize_title", {"title": title}
        yield "edition_group_key", {"album_name": title}
        yield "itunes_release_type", {"collection_name": title}
        yield "verify_normalize", {"text": title}
    for _ in range(300):
        few = rng.sample(BASES, 3)
        yield "same_release", {"a": _release(rng, few[:1]), "b": _release(rng, few[:1])}
        yield "collapse_variants", {"releases": [_release(rng, few) for _ in range(rng.randint(0, 8))]}
        group = [_release(rng, few[:1]) for _ in range(rng.randint(0, 6))]
        yield "drop_clean_twins", {"releases": group}
        yield "reduce_edition_group", {
            "releases": group, "preference": rng.choice(["one_complete", "one_complete", "one_standard", "all"]),
            "prefer_explicit": rng.random() < 0.8}
    for _ in range(120):
        few = rng.sample(BASES, 2)
        yield "gap_fill_buckets", {
            "base": _buckets(rng, few), "others": {"itunes": _buckets(rng, few), "musicbrainz": _buckets(rng, few)},
            "source_order": ["itunes", "musicbrainz"]}
        yield "sort_releases", {"releases": [_release(rng) for _ in range(6)]}
    for kind in (None, "", "Album", "EP", "single", "Other", "Broadcast", "compilation", " ep ", "weird"):
        for second in (None, [], ["Compilation"], ["Live"], ["Live", "compilation"]):
            yield "map_release_group_type", {"primary_type": kind, "secondary_types": second}
    for count in (None, 0, 1, 3, 4, 6, 7, "5", "x"):
        for total in (None, 0, 600_000, 1_799_999, 1_800_000):
            yield "release_type_from_shape", {"track_count": count, "total_ms": total}
    for _ in range(250):
        real = _tracks(rng, rng.randint(1, 14))
        files = _worn(rng, real)
        longer = real + _tracks(rng, rng.randint(1, 12))
        yield "score_release_detail", {"file_tracks": files, "release_tracks": real}
        yield "pick_canonical_release", {
            "file_tracks": files, "candidates": rng.sample([{"tracks": t} for t in (real, longer, _tracks(rng, 9), [])], 4)}
    for _ in range(400):
        yield "tier_score", {"aq": _audio(rng)}
        yield "rank_candidate", {"aq": _audio(rng), "targets": rng.choice(TARGET_LISTS)}
        measure = _measured if rng.random() < 0.7 else _audio
        yield "is_upgrade", {
            "existing": measure(rng), "incoming": measure(rng) if rng.random() < 0.95 else None,
            "targets": rng.choice(TARGET_LISTS)}
    for _ in range(150):
        yield "filter_and_rank", {
            "candidates": [_audio(rng) for _ in range(rng.randint(0, 8))], "targets": rng.choice(TARGET_LISTS),
            "fallback_enabled": rng.random() < 0.7}
    levels = [None, -40.0, -71.9, -72.0, -72.1, -84.9, -85.0, -95.0, -104.0, -110.0]
    for _ in range(300):
        slices = [[rng.choice(levels[:5]), rng.choice([None, *levels[5:]])] for _ in range(rng.randint(0, 3))]
        yield "judge_slices", {"levels": slices}
    for count in (-1, 0, 1, 2, 3, 4, 5, 9, 60):
        for days in (0.5, 7, 30):
            yield "wait_days", {"count": count, "retry_days": days}
    now = "2026-12-25T12:00:00+00:00"
    stamps = [None, "", "not json", "[]", '{"at": "bad"}']
    for when in ("2026-12-25 11:59:59", "2026-12-18 12:00:00", "2026-12-18 12:00:01", "2026-09-01T00:00:00"):
        stamps += [f'{{"at": "{when}", "count": {c}, "file": {f}}}' for c in (0, 1, 2, 5) for f in ("null", 7, '"7"')]
    for stamp in stamps:
        for file_id in (None, 7, 8):
            yield "is_due", {"raw": stamp, "file_id": file_id, "retry_days": 7, "now": now}
            yield "next_stamp", {"raw": stamp, "file_id": file_id, "now": now}
    for _ in range(500):
        yield "evaluate", _evaluate_case(rng)
        yield "verify_similarity", {"a": rng.choice(titles), "b": rng.choice(titles)}
    for rank in (None, "x", -1, 0, 1, 2, 5, 9, 10, 11):
        yield "similarity_from_rank", {"rank": rank}
    for _ in range(150):
        seeds = _names(rng, rng.randint(0, 5))
        similar = {s.lower(): [{"name": n, "score": round(rng.random(), 3)} for n in _names(rng, 5)] for s in seeds}
        yield "rank_artists", {
            "seeds": [{"name": s, "weight": rng.choice([1, 5, 37.5, 100])} for s in seeds],
            "similars_by_seed": similar, "owned_artist_names": _names(rng, 2), "limit": rng.choice([3, 30])}
        yield "weight_seeds", {
            "top_artists": [{"name": s, "play_count": rng.randint(1, 4000)} for s in seeds],
            "recent_play_counts": {n: rng.randint(0, 90) for n in _names(rng, 3)},
            "recency_factor": rng.choice([0, 1.5])}
