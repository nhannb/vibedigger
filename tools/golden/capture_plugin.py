"""pytest plugin: save the arguments SoulSync's own tests pass to the ported rules.

Only arguments are saved. record.py computes the answers afterwards, so a test
that patches SoulSync cannot leave a wrong answer behind.
"""

import dataclasses
import functools
import importlib
import inspect
import json
import os
from datetime import datetime

LIMIT = 400  # different calls kept for each rule, in each test process

TARGETS = {
    "normalize_title": ("core.metadata.discography_gapfill", "normalize_title"),
    "same_release": ("core.metadata.discography_gapfill", "same_release"),
    "gap_fill_buckets": ("core.metadata.discography_gapfill", "gap_fill_buckets"),
    "collapse_variants": ("core.metadata.discography", "_dedup_variant_releases"),
    "sort_releases": ("core.metadata.discography", "_sort_discography_releases"),
    "map_release_group_type": ("core.metadata.release_type", "map_release_group_type"),
    "release_type_from_shape": ("core.metadata.release_type", "release_type_from_shape"),
    "itunes_release_type": ("core.metadata.release_type", "itunes_release_type"),
    "pick_canonical_release": ("core.metadata.canonical_version", "pick_canonical_release"),
    "edition_group_key": ("core.edition_grouping", "edition_group_key"),
    "drop_clean_twins": ("core.edition_grouping", "drop_clean_twins"),
    "reduce_edition_group": ("core.edition_grouping", "reduce_edition_group"),
    "rank_candidate": ("core.quality.model", "rank_candidate"),
    "judge_slices": ("core.imports.lossless_check", "judge_slices"),
    "verify_normalize": ("core.matching.audio_verification", "normalize"),
    "verify_similarity": ("core.matching.audio_verification", "similarity"),
    "evaluate": ("core.matching.audio_verification", "evaluate"),
    "weight_seeds": ("core.discovery.listening_recommendations", "build_recency_weighted_seeds"),
    "rank_artists": ("core.discovery.listening_recommendations", "rank_recommended_artists"),
}
_seen = {name: set() for name in TARGETS}


def _plain(value):
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return dataclasses.asdict(value)
    if isinstance(value, (set, frozenset)):
        return sorted(value)
    if isinstance(value, datetime):
        return value.isoformat()
    raise TypeError(type(value).__name__)


def _save(name, signature, args, kwargs):
    if len(_seen[name]) >= LIMIT:
        return
    try:
        given = dict(signature.bind(*args, **kwargs).arguments)
        if callable(given.get("aliases_provider")):
            given["aliases_provider"] = list(given["aliases_provider"]() or [])
        _seen[name].add(json.dumps(given, default=_plain, ensure_ascii=False, sort_keys=True))
    except Exception:  # an argument that is not plain data: not a case we can replay
        return


def _wrap(name, original):
    signature = inspect.signature(original)

    @functools.wraps(original)
    def wrapper(*args, **kwargs):
        _save(name, signature, args, kwargs)
        return original(*args, **kwargs)

    return wrapper


for _name, (_module, _attribute) in TARGETS.items():
    _loaded = importlib.import_module(_module)
    setattr(_loaded, _attribute, _wrap(_name, getattr(_loaded, _attribute)))


def pytest_sessionfinish(session):
    path = f"{os.environ['CAPTURE_OUT']}.{os.getpid()}"
    with open(path, "w", encoding="utf-8") as out:
        for name, cases in _seen.items():
            for case in sorted(cases):
                out.write(json.dumps({"fn": name, "in": json.loads(case)}, ensure_ascii=False) + "\n")
