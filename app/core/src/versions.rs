//! Telling which version of a drawing a picture is. The search services can find the post of another version
//! (the same drawing with a hand added, or another text) and even call it exact, so the picture is compared with
//! the preview of every version e621 links to the post found.

/// A version at most this far from the picture (see `pictures::distance`) can be the picture itself.
const SAME_PICTURE: f64 = 3.0;
/// The next version must be at least this much farther for the nearest to be surely the picture.
const CLEAR_GAP: f64 = 2.0;

/// What comparing the picture with the versions of its drawing tells.
#[derive(Debug, PartialEq)]
pub enum Pick {
    /// The post found is the version like the picture, or there was nothing to compare.
    Keep,
    /// Another version is clearly the picture: this post.
    Other(String),
    /// No version is clearly the picture: you tell which it is.
    Unsure,
}

/// The version of the drawing the picture is, from `apart`: (post, distance from the picture) of each version whose
/// preview could be compared. `found` is the post the search found.
pub fn pick(found: &str, apart: &[(String, f64)]) -> Pick {
    if apart.len() < 2 {
        return Pick::Keep;
    }
    let mut sorted: Vec<&(String, f64)> = apart.iter().collect();
    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (nearest, distance) = sorted[0];
    let next = sorted[1].1;
    if *distance > SAME_PICTURE || next - distance < CLEAR_GAP {
        Pick::Unsure
    } else if nearest == found {
        Pick::Keep
    } else {
        Pick::Other(nearest.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(pairs: &[(&str, f64)]) -> Vec<(String, f64)> {
        pairs.iter().map(|(post, distance)| ((*post).to_owned(), *distance)).collect()
    }

    #[test]
    fn the_nearest_version_wins_when_it_is_clearly_nearer() {
        // measured on e621 #2047888 (a hand on her head) and #2047887 (none), searched with the picture with the hand
        assert_eq!(pick("2047887", &apart(&[("2047888", 0.9), ("2047887", 4.33)])), Pick::Other("2047888".into()));
        assert_eq!(pick("2047887", &apart(&[("2047888", 4.39), ("2047887", 0.92)])), Pick::Keep);
        assert_eq!(pick("2", &apart(&[("1", 38.6), ("2", 1.3), ("3", 33.8)])), Pick::Keep);
    }

    #[test]
    fn versions_too_alike_or_all_far_from_the_picture_are_for_you_to_tell() {
        assert_eq!(pick("1", &apart(&[("1", 1.0), ("2", 1.5)])), Pick::Unsure);
        assert_eq!(pick("1", &apart(&[("1", 6.0), ("2", 12.0)])), Pick::Unsure);
    }

    #[test]
    fn nothing_to_compare_keeps_the_post_found() {
        assert_eq!(pick("1", &[]), Pick::Keep);
        assert_eq!(pick("1", &apart(&[("1", 1.0)])), Pick::Keep);
    }
}
