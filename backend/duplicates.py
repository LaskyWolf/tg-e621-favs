"""Telling the cards whose picture an older message already holds: the same Telegram file, or the same look."""
from pictures import SAME_LOOK, plain


def found_posts(row):
    """The posts a card found, as (site, post)."""
    return frozenset((found.get("site") or "e621", found["post"])
                     for found in row.get("matches", ()) if found.get("post"))


def other_versions(row, other):
    """Whether two cards found posts on the same site and none in common, so their pictures, however alike,
    are not the same: two pages of a set, or a version with another face."""
    mine, theirs = found_posts(row), found_posts(other)
    return bool({site for site, _ in mine} & {site for site, _ in theirs}) and not mine & theirs


def quarters(bits):
    """(which quarter, its 16 bits) of a look as a number. Two looks at most SAME_LOOK (under 4) points apart
    share at least one quarter, so only looks sharing one are compared."""
    return [(quarter, bits >> 16 * quarter & 0xFFFF) for quarter in range(4)]


class DuplicateLinks:
    """The part of Live that links each card to the oldest earlier message with the same picture.
    Needs `rows` (message → row) and `seq` from Live."""

    def forget_duplicates(self):
        self.by_file = {}  # Telegram file number → the messages holding it
        self.by_quarter = {}  # quarters() of a look → (message, look as a number) for the looks that have them
        # message → (file, looks, posts) as last linked, so a row put again for a choice costs nothing
        self.linked = {}
        self.originals = {}  # message → (not the same file, the message it copies), the smaller the better
        self.copied_by = {}  # message → the later messages it is the original of
        self.different = set()  # frozenset of two look-alike messages you checked are other pictures
        self.called_same = {}  # message → the look-alikes you checked are the same picture, both ways

    def link_duplicates(self, row):
        """Notes in the row the oldest earlier message with the same picture, preferring the same file to a
        look-alike, and links again the later ones with the same picture. A message's file and look don't
        change, but a check can find other posts, and two look-alikes with other posts are other pictures."""
        message = row["message"]
        known = (row.get("file"), tuple(row.get("looks", ())), found_posts(row))
        if self.linked.get(message) != known:
            self.linked[message] = known
            self.index(message, row)
            alike = self.alike(row)
            self.set_original(message, alike)
            # The later look-alikes, and the copies of this message from before it found other posts.
            self.relink(sorted({other for other in alike if other > message} | self.copied_by.get(message, set())))
        self.show_original(row)

    def index(self, message, row):
        if row.get("file"):
            self.by_file.setdefault(row["file"], set()).add(message)
        for look in row.get("looks", ()):
            if not plain(look):
                bits = int(look, 16)
                for key in quarters(bits):
                    self.by_quarter.setdefault(key, set()).add((message, bits))

    def relink(self, messages):
        """Finds the original of each of these later messages again, and shows the ones that changed."""
        for other in messages:
            if later := self.rows.get(other):
                before = self.originals.get(other)
                self.set_original(other, self.alike(later))
                if self.originals.get(other) != before:
                    self.show_original(later)
                    self.seq += 1
                    later["seq"] = self.seq

    def set_original(self, message, alike):
        if before := self.originals.get(message):
            self.copied_by.get(before[1], set()).discard(message)
        earlier = [(not same, other) for other, same in alike.items() if other < message]
        self.originals[message] = original = min(earlier) if earlier else None
        if original:
            self.copied_by.setdefault(original[1], set()).add(message)

    def set_different(self, message, other):
        """Two look-alikes you compared are other pictures: neither is linked to the other again."""
        self.different.add(frozenset((message, other)))
        self.relink(sorted({message, other}))

    def set_same(self, message, other):
        """Two look-alikes you compared are the same picture: the later one goes with the older card."""
        self.called_same.setdefault(message, set()).add(other)
        self.called_same.setdefault(other, set()).add(message)
        self.relink(sorted({message, other}))

    def show_original(self, row):
        if original := self.originals.get(row["message"]):
            row["duplicate"] = {"of": original[1], "same": not original[0]}
            older = self.rows.get(original[1], {})
            if original[1] in self.called_same.get(row["message"], ()) and older.get("file") != row.get("file"):
                row["duplicate"]["checked"] = True  # the same because you said so, not by its file
        else:
            row.pop("duplicate", None)

    def alike(self, row):
        """The other messages with the same picture → True for the same Telegram file, False for one that
        only looks the same (it can also be a version of it, with other colors for example). A look-alike
        whose card found other posts on the same site is another picture, such as the next page of a set, and
        so is one you compared and called different. One you called the same counts as the same file."""
        found = dict.fromkeys(self.by_file.get(row.get("file"), ()), True)
        found.update(dict.fromkeys(self.called_same.get(row["message"], ()), True))
        for look in row.get("looks", ()):
            if plain(look):
                continue
            for other in self.near(int(look, 16)):
                if (other not in found and frozenset((row["message"], other)) not in self.different
                        and not other_versions(row, self.rows.get(other, {}))):
                    found[other] = False
        found.pop(row["message"], None)
        return found

    def near(self, bits):
        """The messages with a look at most SAME_LOOK points from this one."""
        for key in quarters(bits):
            for other, theirs in self.by_quarter.get(key, ()):
                if (bits ^ theirs).bit_count() <= SAME_LOOK:
                    yield other
