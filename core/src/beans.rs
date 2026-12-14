//! Bean carousel order (spec "Bean carousel" and "Behaviour rules"), the
//! same as the Pull app's (`WebBean.carousel`).
//!
//! One fixed order that runs outward from the middle, where new bags meet
//! opened bags, so swiping away from the middle in either direction always
//! reaches bags that are ready later:
//!
//! - Left of the middle: new bags (never pulled). The readiest is next to
//!   the middle, later ones further left, bags without a roast date or rest
//!   window at the far left.
//! - Right of the middle: opened bags (pulled before), the same way round:
//!   readiest next to the middle, undated at the far right.
//!
//! "Readier" is fewer days to ready: `rest_days[0] - (today - roast day)`,
//! negative once the window has opened. Ties, nearer the middle first: older
//! roast date (none last), older `added_at`, name (case-insensitive), id.
//! Without the wall clock no bag has a ready day, so only the ties order.
//!
//! The centre card is not taken out of its group; it is only the starting
//! index: the phone's pick (unless a shot was pulled after it), else the bag
//! pulled last, else the readiest new bag (right at the middle), else 0.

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
    /// When the bag was added (a tie-break in the carousel order).
    pub added_at: Unix,
    /// Last shot pulled with this bean.
    pub last_pulled_at: Option<Unix>,
    /// That shot's time (tenths of a second): the done screen compares the
    /// next shot of this bag with it.
    pub last_shot_ds: Option<u32>,
    /// Roast date, "YYYY-MM-DD".
    pub roast_date: Option<String>,
    /// Rest window in days after roasting, [from, to]; the server has already
    /// moved it on by the bag's freezer days.
    pub rest_days: Option<[i64; 2]>,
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
    /// Build the order. `today` is the local day number (`local_day`),
    /// `None` while the wall clock is unknown. Returns `None` without beans.
    pub fn build(beans: &[Bean], pick: Option<&PhonePick>, today: Option<i64>) -> Option<Carousel> {
        if beans.is_empty() {
            return None;
        }
        let key = |b: &Bean| {
            let roast = b.roast_date.as_deref().and_then(civil_day);
            let ready = match (today, roast, b.rest_days) {
                (Some(t), Some(r), Some([from, _])) => Some(from - (t - r)),
                _ => None,
            };
            // `None` sorts last: (true, _) after (false, _).
            ((ready.is_none(), ready), (roast.is_none(), roast), b.added_at, b.name.to_lowercase(), b.id.clone())
        };
        let mut new: Vec<&Bean> = beans.iter().filter(|b| b.last_pulled_at.is_none()).collect();
        let mut opened: Vec<&Bean> = beans.iter().filter(|b| b.last_pulled_at.is_some()).collect();
        new.sort_by_cached_key(|b| key(b));
        opened.sort_by_cached_key(|b| key(b));
        let readiest_new = new.len().checked_sub(1);
        let order: Vec<Bean> = new.into_iter().rev().chain(opened).cloned().collect();

        let last_pulled = order.iter().filter(|b| b.last_pulled_at.is_some()).max_by_key(|b| (b.last_pulled_at, b.id.clone()));
        let last_pull_at = last_pulled.and_then(|b| b.last_pulled_at);
        // The phone's pick wins unless a shot was pulled after it.
        let index_of = |id: &str| order.iter().position(|b| b.id == id);
        let phone = pick.filter(|p| last_pull_at.is_none_or(|t| p.at > t)).and_then(|p| index_of(&p.bean_id));
        let anchor = phone.or_else(|| last_pulled.and_then(|b| index_of(&b.id))).or(readiest_new).unwrap_or(0);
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
            "PICKED".to_owned()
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

/// Day number (days since 1970-01-01) of a "YYYY-MM-DD" date; `None` if it
/// does not parse.
pub fn civil_day(date: &str) -> Option<i64> {
    let mut it = date.trim().splitn(3, '-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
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
    const TODAY: i64 = 20_000;
    const NOW: Unix = TODAY * DAY + 9 * 3600; // day 20000, 09:00 UTC

    fn bean(id: &str, added_days_ago: i64, pulled_days_ago: Option<i64>) -> Bean {
        Bean {
            id: id.into(),
            name: id.to_uppercase(),
            origin: "Somewhere".into(),
            target_g: 36,
            added_at: NOW - added_days_ago * DAY,
            last_pulled_at: pulled_days_ago.map(|d| NOW - d * DAY),
            last_shot_ds: None,
            roast_date: None,
            rest_days: None,
        }
    }

    /// "YYYY-MM-DD" of a day number.
    fn date(day: i64) -> String {
        // Inverse of civil_day (Hinnant's civil_from_days).
        let z = day + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}-{m:02}-{d:02}")
    }

    /// A bag whose window opens in `ready_in` days (negative: opened that
    /// long ago), roasted `roasted_days_ago`.
    fn dated(mut b: Bean, roasted_days_ago: i64, ready_in: i64) -> Bean {
        b.roast_date = Some(date(TODAY - roasted_days_ago));
        b.rest_days = Some([roasted_days_ago + ready_in, roasted_days_ago + ready_in + 14]);
        b
    }

    fn ids(c: &Carousel) -> Vec<&str> {
        c.beans.iter().map(|b| b.id.as_str()).collect()
    }

    #[test]
    fn civil_days() {
        assert_eq!(civil_day("1970-01-01"), Some(0));
        assert_eq!(civil_day("2024-03-01"), Some(19_783));
        assert_eq!(civil_day("2026-12-14"), Some(20_801));
        assert_eq!(civil_day(&date(TODAY)), Some(TODAY));
        assert_eq!(civil_day("2026-13-01"), None);
        assert_eq!(civil_day("soon"), None);
    }

    /// New bags left of the middle, opened ones right, the readiest of each
    /// next to the middle and undated bags at the ends.
    fn mixed() -> Vec<Bean> {
        vec![
            dated(bean("in-window", 12, None), 12, -2),
            dated(bean("ready-in-3", 4, None), 4, 3),
            dated(bean("ready-in-5", 2, None), 2, 5),
            dated(bean("ready-in-19", 1, None), 1, 19),
            // Added at unix 10 and 30: the older one nearer the middle.
            Bean { added_at: 10, ..bean("undated-10", 0, None) },
            Bean { added_at: 30, ..bean("undated-30", 0, None) },
            dated(bean("opened-long-ready", 40, Some(0)), 40, -30),
            dated(bean("opened-recent", 15, Some(2)), 15, -1),
            bean("opened-undated", 50, Some(5)),
        ]
    }

    const MIXED_ORDER: [&str; 9] = [
        "undated-30",
        "undated-10",
        "ready-in-19",
        "ready-in-5",
        "ready-in-3",
        "in-window",
        "opened-long-ready",
        "opened-recent",
        "opened-undated",
    ];

    #[test]
    fn ready_order_runs_outward_from_the_middle() {
        let c = Carousel::build(&mixed(), None, Some(TODAY)).unwrap();
        assert_eq!(ids(&c), MIXED_ORDER);
        assert_eq!(c.beans[c.anchor].id, "opened-long-ready"); // pulled last
        assert!(!c.anchor_from_phone);
        assert_eq!(c.pos(2), CarouselPos { index: 2, count: 9, anchor: 6 });

        // Nothing pulled yet: the readiest new bag, at the middle.
        let mut beans = mixed();
        beans.retain(|b| b.last_pulled_at.is_none());
        let c = Carousel::build(&beans, None, Some(TODAY)).unwrap();
        assert_eq!(ids(&c), MIXED_ORDER[..6]);
        assert_eq!(c.beans[c.anchor].id, "in-window");
        assert_eq!(c.anchor, 5);
    }

    #[test]
    fn the_pick_is_only_the_starting_index() {
        let pick = PhonePick { bean_id: "ready-in-19".into(), at: NOW + 60 };
        let c = Carousel::build(&mixed(), Some(&pick), Some(TODAY)).unwrap();
        assert_eq!(ids(&c), MIXED_ORDER);
        assert_eq!(c.anchor, 2);
        assert!(c.anchor_from_phone);
        assert_eq!(c.card(2, Some(TODAY), 0).tag, "PICKED");
        assert_eq!(c.card(5, Some(TODAY), 0).tag, "NEW BAG");
        assert_eq!(c.card(7, Some(TODAY), 0).tag, "PULLED 2 DAYS AGO");
    }

    #[test]
    fn pulled_bean_becomes_default_unless_phone_picked_later() {
        let mut beans = mixed();
        // A pick an hour ago, then a shot with opened-recent now.
        let pick = PhonePick { bean_id: "ready-in-5".into(), at: NOW - 3600 };
        beans[7].last_pulled_at = Some(NOW);
        let c = Carousel::build(&beans, Some(&pick), Some(TODAY)).unwrap();
        assert_eq!(c.beans[c.anchor].id, "opened-recent");
        assert!(!c.anchor_from_phone);
        // The phone picks again afterwards: the pick wins.
        let pick = PhonePick { bean_id: "ready-in-5".into(), at: NOW + 60 };
        let c = Carousel::build(&beans, Some(&pick), Some(TODAY)).unwrap();
        assert_eq!(c.beans[c.anchor].id, "ready-in-5");
        assert!(c.anchor_from_phone);
    }

    #[test]
    fn ties_order_by_roast_then_added_then_name() {
        // Same ready day: the older roast nearer the middle.
        let beans = vec![dated(bean("young", 1, None), 5, 2), dated(bean("old", 1, None), 9, 2)];
        assert_eq!(ids(&Carousel::build(&beans, None, Some(TODAY)).unwrap()), ["young", "old"]);
        // Undated: older added_at nearer the middle, then the name.
        let beans = vec![bean("b", 3, Some(1)), bean("a", 3, Some(2)), bean("c", 7, Some(3))];
        assert_eq!(ids(&Carousel::build(&beans, None, Some(TODAY)).unwrap()), ["c", "a", "b"]);
    }

    #[test]
    fn unknown_clock_orders_by_the_ties_only() {
        let c = Carousel::build(&mixed(), None, None).unwrap();
        // Roast date older first (undated last), nearer the middle.
        assert_eq!(
            ids(&c),
            [
                "undated-30",
                "undated-10",
                "ready-in-19",
                "ready-in-5",
                "ready-in-3",
                "in-window",
                "opened-long-ready",
                "opened-recent",
                "opened-undated"
            ]
        );
        assert_eq!(c.card(c.anchor, None, 0).tag, "PULLED");
    }

    #[test]
    fn nothing_pulled_and_no_dates_centres_the_oldest_new_bag() {
        let beans = vec![bean("a", 5, None), bean("b", 1, None), bean("c", 3, None)];
        let c = Carousel::build(&beans, None, Some(TODAY)).unwrap();
        assert_eq!(ids(&c), ["b", "c", "a"]);
        assert_eq!(c.anchor, 2);
    }

    #[test]
    fn only_opened_bags_without_a_pull_time_fall_back_to_the_first() {
        let c = Carousel::build(&[bean("x", 1, Some(1))], None, Some(TODAY)).unwrap();
        assert_eq!(c.anchor, 0);
    }

    #[test]
    fn pick_of_an_unknown_bean_is_ignored() {
        let pick = PhonePick { bean_id: "gone".into(), at: NOW + 60 };
        let c = Carousel::build(&mixed(), Some(&pick), Some(TODAY)).unwrap();
        assert_eq!(c.beans[c.anchor].id, "opened-long-ready");
    }

    #[test]
    fn empty_list() {
        assert_eq!(Carousel::build(&[], None, Some(TODAY)), None);
    }

    #[test]
    fn days_follow_the_local_time_zone() {
        // Pulled at 23:30 local the day before, viewed at 00:30 local: yesterday.
        let tz = 2 * 3600;
        let pulled = 20_000 * DAY + 21 * 3600 + 1800; // 23:30 local on day 20000
        let now = pulled + 3600;
        let b = vec![Bean { last_pulled_at: Some(pulled), ..bean("x", 9, None) }];
        let c = Carousel::build(&b, None, Some(local_day(now, tz))).unwrap();
        assert_eq!(c.card(0, Some(local_day(now, tz)), tz).tag, "PULLED YESTERDAY");
    }
}
