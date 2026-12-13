"""The rules that turn a message's matches into its outcome, and that decide what is favorited without asking."""

# Page runs favorite a match without asking when it is a near-copy (or a direct link) of a post that
# people like: on e621 a score of at least AUTO_MIN_SCORE, on Fur Affinity favorites from at least
# AUTO_FA_MIN_RATIO of its views. Below AUTO_FA_MIN_VIEWS views the ratio says too little, so it waits for you.
AUTO_MIN_MATCH = 0.85
AUTO_MIN_SCORE = 50
AUTO_MIN_LIKES = 10  # likes a Bluesky post needs before it is liked without asking
AUTO_FA_MIN_RATIO = 0.02
AUTO_FA_MIN_VIEWS = 100
# Videos and GIFs are searched by one frame, which can match another video that starts or looks the same.
MOVING = ("video", "gif")
AUTO_RULE_LIMITS = {"match": (0.5, 1.0), "score": (0, 100000), "fa_ratio": (0.0, 1.0), "fa_views": (0, 10000000)}


def auto_rule():
    return {"match": AUTO_MIN_MATCH, "score": AUTO_MIN_SCORE, "fa_ratio": AUTO_FA_MIN_RATIO, "fa_views": AUTO_FA_MIN_VIEWS}


def set_auto_rule(rule):
    """Replaces the automatic-favorite thresholds with `rule` (the keys of auto_rule()). Raises ValueError, naming
    the value, when one is missing or out of range; nothing changes then. Read the thresholds as outcomes.NAME,
    not imported by name, so a new rule reaches every reader."""
    if not isinstance(rule, dict):
        raise ValueError("The automatic rule must be a set of values.")
    for key, (low, high) in AUTO_RULE_LIMITS.items():
        value = rule.get(key)
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not low <= value <= high:
            raise ValueError(f"{key} must be a number from {low} to {high}.")
    global AUTO_MIN_MATCH, AUTO_MIN_SCORE, AUTO_FA_MIN_RATIO, AUTO_FA_MIN_VIEWS
    AUTO_MIN_MATCH, AUTO_MIN_SCORE = float(rule["match"]), int(rule["score"])
    AUTO_FA_MIN_RATIO, AUTO_FA_MIN_VIEWS = float(rule["fa_ratio"]), int(rule["fa_views"])


def auto_match(found, source=None):
    """Whether a match is close enough to favorite without asking; how well liked its post is is checked after.

    Only the similarity counts, so Fluffle matches between AUTO_MIN_MATCH and MIN_FLUFFLE_SCORE qualify too.
    A video or GIF (`source`) waits for you unless its message links the post: one frame can't tell two videos apart.
    """
    if found["via"] == "link":
        return True
    if source in MOVING:
        return False
    return found["score"] >= AUTO_MIN_MATCH * (100 if found["via"] == "saucenao" else 1)


def sure(found, source=None):
    """Whether a match is surely the message's picture: a link to the post, or a trusted match of a picture. A
    probable match, or one found by a video's single frame, may be another picture."""
    return found["via"] == "link" or (found["trusted"] and source not in MOVING)


def check_already(found, source=None):
    """A match not sure() to be your picture doesn't count as saved because its post is already in your favorites:
    it waits for you with "in_favorites", so its message isn't deleted before you look."""
    if found["state"] == "already" and not found.get("mine") and not sure(found, source):
        found["state"], found["in_favorites"] = "would_favorite", True


def unconfirmed(found):
    """Whether a match is in your favorites without counting as your picture: the program wouldn't have favorited it
    by itself (it is below the automatic rule's similarity), and you haven't said it is your picture ("mine"). It may
    be another version of the picture, so its message stays in Telegram and its card waits in To review for your yes."""
    return found["state"] in ("favorited", "already") and not found.get("mine") and not auto_match(found)


def mark_wrong(found, wrong):
    """Flags a match as not your picture ("wrong"), or as your picture ("mine")."""
    found.pop("wrong", None)
    found.pop("mine", None)
    found["wrong" if wrong else "mine"] = True


def fa_liked(views, favorites):
    return views >= AUTO_FA_MIN_VIEWS and favorites >= AUTO_FA_MIN_RATIO * views


def decided_again(state):
    """The state of another match of a post already decided: one favorited the first time is already there."""
    return "already" if state in ("favorited", "already") else state


def settle_missed(row):
    """Cards checked before Telegram's picture of a link stopped counting as missing: when it was the only
    picture searched and the card has a match, nothing is missing. It is the linked post, or the picture
    of a tweet X didn't give."""
    if row.get("missed") and row.get("matches") and row.get("images") == [f"/thumb/{row['message']}"]:
        row["missed"] = 0


def done_with(matches, missed, skips=True):
    """Whether every picture of a message is in your favorites (or skipped, when `skips`), so its Telegram copy is
    no longer needed. A match you said isn't your picture never is: your picture isn't in your favorites then. Nor
    is one unconfirmed() alone: you haven't said yet that it is your picture."""
    finished = ("favorited", "already", "skipped") if skips else ("favorited", "already")
    if any(found.get("wrong") for found in matches):
        return False
    return not missed and any(found["state"] in finished and not unconfirmed(found) for found in matches) and all(
        found["state"] in (*finished, "gone")
        or (found["state"] == "would_favorite" and not waits(found, matches))
        for found in matches)


def in_e621_favorites(matches):
    return any(not found.get("site") and saved(found) for found in matches)


def saved(found):
    """Whether a match puts your picture in your favorites: it is there, and it is your picture as far as is known."""
    return found.get("state") in ("favorited", "already") and not found.get("wrong") and not unconfirmed(found)


def waits(found, matches):
    """Whether a match needs a choice. A Fur Affinity copy doesn't once the picture is in your e621 favorites, and
    a match you said isn't your picture never does."""
    return found["state"] == "would_favorite" and not found.get("wrong") and not (found.get("site") == "furaffinity"
                                                       and in_e621_favorites(matches))


def outcome_of(matches, tweets=()):
    """The row's outcome: its most important match state, or "twitter" when only X or Bluesky has the image. A match
    you said isn't your picture doesn't count, so a card with only such matches has none. An unconfirmed() one waits
    for your yes, unless another match already saved the picture."""
    asking = not any(saved(found) for found in matches)
    states = {"would_favorite" if asking and unconfirmed(found) else found["state"] for found in matches
              if not found.get("wrong") and (found["state"] != "would_favorite" or waits(found, matches))}
    for state in ("favorited", "would_favorite", "already", "skipped", "undone"):
        if state in states:
            return state
    return "twitter" if tweets else "no_match"
