"""Each rule being ported, as a function from plain JSON arguments to a plain JSON answer.

SoulSync must be importable: run with PYTHONPATH set to a checkout of the
commit in README.md.
"""

from datetime import datetime
from types import SimpleNamespace

from core import edition_grouping
from core.discovery import listening_recommendations as recommend
from core.imports import lossless_check, quality_replace
from core.library2 import upgrade_attempts
from core.matching import audio_verification as verify
from core.metadata import canonical_version, discography, discography_gapfill, release_type
from core.quality import model as quality


def _aq(d):
    return quality.AudioQuality(**d)


def _targets(ds):
    return [quality.QualityTarget.from_dict(d) for d in ds]


def _with_quality(ds):
    return [SimpleNamespace(audio_quality=_aq(d), index=i) for i, d in enumerate(ds)]


def _now(text):
    return datetime.fromisoformat(text) if text else None


def _pick(file_tracks, candidates, **options):
    best, score = canonical_version.pick_canonical_release(file_tracks, candidates, **options)
    index = None if best is None else next(i for i, c in enumerate(candidates) if c is best)
    return {"index": index, "score": score}


def _same_objects(function):
    """Answer with positions in the input list instead of repeating the releases."""
    def run(releases, **options):
        kept = function(releases, **options)
        return [next(i for i, r in enumerate(releases) if r is k) for k in kept]
    return run


def _is_upgrade(existing, incoming, targets):
    """SoulSync measures two files here. The measurements are given instead."""
    probes = {"existing": existing and _aq(existing), "incoming": incoming and _aq(incoming)}
    original = quality_replace.probe_audio_quality
    quality_replace.probe_audio_quality = probes.get
    try:
        return quality_replace.is_profile_upgrade("existing", "incoming", {"ranked_targets": targets})
    finally:
        quality_replace.probe_audio_quality = original


def _evaluate(**kwargs):
    outcome = verify.evaluate(**kwargs)
    return {**vars(outcome), "decision": outcome.decision.value}


# name: (file the answers go in, adapter)
ADAPTERS = {
    "normalize_title": ("discography", discography_gapfill.normalize_title),
    "same_release": ("discography", discography_gapfill.same_release),
    "gap_fill_buckets": ("discography", discography_gapfill.gap_fill_buckets),
    "collapse_variants": ("discography", discography._dedup_variant_releases),
    "sort_releases": ("discography", discography._sort_discography_releases),
    "map_release_group_type": ("discography", release_type.map_release_group_type),
    "release_type_from_shape": ("discography", release_type.release_type_from_shape),
    "itunes_release_type": ("discography", release_type.itunes_release_type),
    "score_release_detail": ("editions", canonical_version.score_release_detail),
    "pick_canonical_release": ("editions", _pick),
    "edition_group_key": ("editions", edition_grouping.edition_group_key),
    "drop_clean_twins": ("editions", _same_objects(edition_grouping.drop_clean_twins)),
    "reduce_edition_group": ("editions", _same_objects(edition_grouping.reduce_edition_group)),
    "tier_score": ("quality", lambda aq: _aq(aq).tier_score()),
    "rank_candidate": (
        "quality", lambda aq, targets: list(quality.rank_candidate(_aq(aq), _targets(targets)))),
    "filter_and_rank": (
        "quality", lambda candidates, targets, fallback_enabled=True: [
            c.index for c in quality.filter_and_rank(
                _with_quality(candidates), _targets(targets), fallback_enabled=fallback_enabled)]),
    "is_upgrade": ("quality", _is_upgrade),
    "judge_slices": ("quality", lossless_check.judge_slices),
    "wait_days": ("retry", upgrade_attempts.wait_days),
    "is_due": ("retry", lambda raw, file_id, retry_days, now: upgrade_attempts.is_due(
        raw, file_id, retry_days=retry_days, now=_now(now))),
    "next_stamp": ("retry", lambda raw, file_id, now: upgrade_attempts.next_stamp(raw, file_id, _now(now))),
    "verify_normalize": ("verify", verify.normalize),
    "verify_similarity": ("verify", verify.similarity),
    "evaluate": ("verify", _evaluate),
    "similarity_from_rank": ("recommend", recommend.similarity_from_rank),
    "weight_seeds": ("recommend", recommend.build_recency_weighted_seeds),
    "rank_artists": ("recommend", lambda **kw: [vars(r) for r in recommend.rank_recommended_artists(**kw)]),
}
