//! Bean carousel order (spec "Bean carousel" and "Behaviour rules").
//!
//! Left to right: newly added bags that were never pulled (the newest is
//! next to the centre), then the centre (phone pick, else last pulled), then
//! the pulled history (most recent first). Swiping right moves left.

use crate::ui::{BeanCard, CarouselPos};

/// Seconds since the Unix epoch.
pub type Unix = i64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bean {
    /// Backend record id.
    pub id: String,
    pub name: String,
    /// Origin line, e.g. "Kenya, washed".
    pub origin: String,
    pub target_g: u16,
    /// When the bag was added (for "newest first").
    pub added_at: Unix,
    /// Last shot pulled with this bean.
    pub last_pulled_at: Option<Unix>,
    /// That shot's time (tenths of a second): the done screen compares the
    /// next shot of this bag with it.
    pub last_shot_ds: Option<u32>,
}

/// What the phone picked, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhonePick {
    pub bean_id: String,
    pub at: Unix,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carousel {
    pub beans: Vec<Bean>,
    /// Index of the centre card.
    pub anchor: usize,
    /// Whether the centre card is the phone's pick.
    pub anchor_from_phone: bool,
}

impl Carousel {
    /// Build the order. Returns `None` without beans.
    pub fn build(beans: &[Bean], pick: Option<&PhonePick>) -> Option<Carousel> {
        if beans.is_empty() {
            return None;
        }
        let last_pulled = beans.iter().filter(|b| b.last_pulled_at.is_some()).max_by_key(|b| (b.last_pulled_at, b.id.clone()));
        let last_pull_at = last_pulled.and_then(|b| b.last_pulled_at);
        // The phone's pick wins unless a shot was pulled after it.
        let phone = pick
            .filter(|p| last_pull_at.is_none_or(|t| p.at > t))
            .and_then(|p| beans.iter().find(|b| b.id == p.bean_id));
        let centre = match (phone, last_pulled) {
            (Some(b), _) => b,
            (None, Some(b)) => b,
            // Nothing pulled, no pick: the newest bag.
            (None, None) => beans.iter().max_by_key(|b| (b.added_at, b.id.clone()))?,
        };

        let mut new: Vec<&Bean> = beans.iter().filter(|b| b.last_pulled_at.is_none() && b.id != centre.id).collect();
        new.sort_by(|a, b| (a.added_at, &a.id).cmp(&(b.added_at, &b.id))); // oldest first: newest ends next to the centre
        let mut history: Vec<&Bean> = beans.iter().filter(|b| b.last_pulled_at.is_some() && b.id != centre.id).collect();
        history.sort_by(|a, b| (b.last_pulled_at, &b.id).cmp(&(a.last_pulled_at, &a.id)));

        let anchor = new.len();
        let order: Vec<Bean> = new.into_iter().chain([centre]).chain(history).cloned().collect();
        Some(Carousel { beans: order, anchor, anchor_from_phone: phone.is_some() })
    }

    pub fn len(&self) -> usize {
        self.beans.len()
    }

    pub fn is_empty(&self) -> bool {
        self.beans.is_empty()
    }

    pub fn index_of(&self, bean_id: &str) -> Option<usize> {
        self.beans.iter().position(|b| b.id == bean_id)
    }

    pub fn pos(&self, index: usize) -> CarouselPos {
        let clamp = |v: usize| v.min(u8::MAX as usize) as u8;
        CarouselPos { index: clamp(index), count: clamp(self.beans.len()), anchor: clamp(self.anchor) }
    }

    /// The card for `index`. `today` is the local day number (days since the
    /// epoch in local time), used for "PULLED YESTERDAY"; `None` while the
    /// wall clock is unknown (the tag then just says "PULLED").
    pub fn card(&self, index: usize, today: Option<i64>, tz_offset_s: i64) -> BeanCard {
        let b = &self.beans[index];
        let tag = if index == self.anchor && self.anchor_from_phone {
            "FROM YOUR PHONE".to_owned()
        } else {
            match b.last_pulled_at {
                None => "NEW BAG".to_owned(),
                Some(t) => match today {
                    Some(d) => pulled_tag(d - local_day(t, tz_offset_s)),
                    None => "PULLED".to_owned(),
                },
            }
        };
        BeanCard { tag, name: b.name.clone(), origin: b.origin.clone(), target_g: b.target_g, bag: None }
    }
}

/// Local day number of a Unix time.
pub fn local_day(t: Unix, tz_offset_s: i64) -> i64 {
    (t + tz_offset_s).div_euclid(86_400)
}

fn pulled_tag(days_ago: i64) -> String {
    match days_ago {
        i64::MIN..=0 => "PULLED TODAY".to_owned(),
        1 => "PULLED YESTERDAY".to_owned(),
        n => format!("PULLED {n} DAYS AGO"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Unix = 86_400;
    const NOW: Unix = 20_000 * DAY + 9 * 3600; // day 20000, 09:00 UTC

    fn bean(id: &str, added_days_ago: i64, pulled_days_ago: Option<i64>) -> Bean {
        Bean {
            id: id.into(),
            name: id.to_uppercase(),
            origin: "Somewhere".into(),
            target_g: 36,
            added_at: NOW - added_days_ago * DAY,
            last_pulled_at: pulled_days_ago.map(|d| NOW - d * DAY),
            last_shot_ds: None,
        }
    }

    fn ids(c: &Carousel) -> Vec<&str> {
        c.beans.iter().map(|b| b.id.as_str()).collect()
    }

    /// The prototype's list: two new bags, phone pick in the centre, history.
    fn prototype() -> Vec<Bean> {
        vec![
            bean("kigeyo", 30, Some(3)),
            bean("gatomboya", 20, Some(5)),
            bean("hartume", 1, None),      // newest new bag
            bean("santa", 25, Some(1)),
            bean("paraiso", 2, None),      // older new bag
        ]
    }

    #[test]
    fn prototype_order() {
        let pick = PhonePick { bean_id: "gatomboya".into(), at: NOW - 3600 };
        let c = Carousel::build(&prototype(), Some(&pick)).unwrap();
        assert_eq!(ids(&c), ["paraiso", "hartume", "gatomboya", "santa", "kigeyo"]);
        assert_eq!(c.anchor, 2);
        let today = Some(local_day(NOW, 0));
        assert_eq!(c.card(2, today, 0).tag, "FROM YOUR PHONE");
        assert_eq!(c.card(1, today, 0).tag, "NEW BAG");
        assert_eq!(c.card(3, today, 0).tag, "PULLED YESTERDAY");
        assert_eq!(c.card(4, today, 0).tag, "PULLED 3 DAYS AGO");
        assert_eq!(c.pos(3), CarouselPos { index: 3, count: 5, anchor: 2 });
    }

    #[test]
    fn last_pulled_is_the_centre_without_a_pick() {
        let c = Carousel::build(&prototype(), None).unwrap();
        assert_eq!(ids(&c), ["paraiso", "hartume", "santa", "kigeyo", "gatomboya"]);
        assert!(!c.anchor_from_phone);
        assert_eq!(c.card(c.anchor, Some(local_day(NOW, 0)), 0).tag, "PULLED YESTERDAY");
    }

    #[test]
    fn pulled_bean_becomes_default_unless_phone_picked_later() {
        let mut beans = prototype();
        let pick = PhonePick { bean_id: "gatomboya".into(), at: NOW - 3600 };
        // A shot with Kigeyo after the pick: Kigeyo is the new default.
        beans[0].last_pulled_at = Some(NOW);
        let c = Carousel::build(&beans, Some(&pick)).unwrap();
        assert_eq!(c.beans[c.anchor].id, "kigeyo");
        assert!(!c.anchor_from_phone);
        // The phone picks again afterwards: the pick wins.
        let pick = PhonePick { bean_id: "hartume".into(), at: NOW + 60 };
        let c = Carousel::build(&beans, Some(&pick)).unwrap();
        assert_eq!(c.beans[c.anchor].id, "hartume");
        assert!(c.anchor_from_phone);
        assert_eq!(ids(&c), ["paraiso", "hartume", "kigeyo", "santa", "gatomboya"]);
    }

    #[test]
    fn nothing_pulled_yet_centres_the_newest_bag() {
        let beans = vec![bean("a", 5, None), bean("b", 1, None), bean("c", 3, None)];
        let c = Carousel::build(&beans, None).unwrap();
        assert_eq!(ids(&c), ["a", "c", "b"]);
        assert_eq!(c.anchor, 2);
    }

    #[test]
    fn pick_of_an_unknown_bean_is_ignored() {
        let pick = PhonePick { bean_id: "gone".into(), at: NOW };
        let c = Carousel::build(&prototype(), Some(&pick)).unwrap();
        assert_eq!(c.beans[c.anchor].id, "santa");
    }

    #[test]
    fn unknown_date_says_pulled() {
        let c = Carousel::build(&prototype(), None).unwrap();
        assert_eq!(c.card(c.anchor, None, 0).tag, "PULLED");
    }

    #[test]
    fn empty_list() {
        assert_eq!(Carousel::build(&[], None), None);
    }

    #[test]
    fn days_follow_the_local_time_zone() {
        // Pulled at 23:30 local the day before, viewed at 00:30 local: yesterday.
        let tz = 2 * 3600;
        let pulled = 20_000 * DAY + 21 * 3600 + 1800; // 23:30 local on day 20000
        let now = pulled + 3600;
        let b = vec![Bean { last_pulled_at: Some(pulled), ..bean("x", 9, None) }];
        let c = Carousel::build(&b, None).unwrap();
        assert_eq!(c.card(0, Some(local_day(now, tz)), tz).tag, "PULLED YESTERDAY");
    }
}
