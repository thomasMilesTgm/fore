//! What one robot knows of a neighbor's clock from ping and pong, and the age of a message.
//!
//! Each robot's clock counts nanoseconds from its own arbitrary start, so two clocks can differ by
//! any amount in either direction. Nothing here reads a clock: every time is an argument.

/// The most the times two robots' clocks count over one interval can differ, in parts per million
/// of either.
pub const MAX_DRIFT_PPM: u64 = 200;

/// Bounds are summed in femtoseconds, where the drift over a whole nanosecond is a whole number.
const FS_PER_NS: u64 = 1_000_000;

const NS_PER_SECOND: f64 = 1e9;

/// The four times of one ping and its pong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exchange {
    /// On this robot's clock, from its own record of the ping: never from the pong alone.
    pub ping_sent_ns: u64,
    /// On the neighbor's clock.
    pub ping_received_ns: u64,
    /// On the neighbor's clock.
    pub pong_sent_ns: u64,
    /// On this robot's clock.
    pub pong_received_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClockError {
    #[error("the pong left before its ping arrived, or was held longer than the round trip took")]
    TimesRunBackwards,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AgeError {
    #[error("no ping to this neighbor has been answered: its cone is unbounded")]
    NoExchange,
    #[error(
        "the state is stamped ahead of the clock estimate, which is now discarded: \
         the neighbor's cone is unbounded"
    )]
    StampedAhead,
}

/// What one robot knows of a neighbor's clock. The default knows nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClockEstimate {
    /// The exchange that bounds the neighbor's clock most tightly from now on.
    kept: Option<Sample>,
    latest_delay_ns: Option<u64>,
    latest_exchange: Option<Exchange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    ping_sent_ns: u64,
    /// What the neighbor's clock read when the ping arrived, less `ping_sent_ns`.
    lead_ns: i128,
}

impl Sample {
    /// The most the neighbor's clock can be ahead of this robot's when this robot's reads
    /// `local_ns`.
    fn max_lead_fs(&self, local_ns: u64) -> i128 {
        self.lead_ns * i128::from(FS_PER_NS)
            + i128::from(MAX_DRIFT_PPM) * i128::from(local_ns.abs_diff(self.ping_sent_ns))
    }
}

impl ClockEstimate {
    /// Takes in one answered ping. On an error the estimate is unchanged.
    pub fn record(&mut self, exchange: Exchange) -> Result<(), ClockError> {
        let Exchange {
            ping_sent_ns,
            ping_received_ns,
            pong_sent_ns,
            pong_received_ns,
        } = exchange;
        let delay_ns = pong_received_ns
            .checked_sub(ping_sent_ns)
            .zip(pong_sent_ns.checked_sub(ping_received_ns))
            .and_then(|(round_trip, held)| round_trip.checked_sub(held))
            .ok_or(ClockError::TimesRunBackwards)?;
        let new = Sample {
            ping_sent_ns,
            lead_ns: i128::from(ping_received_ns) - i128::from(ping_sent_ns),
        };
        // The least the neighbor's clock can be ahead when this robot's reads `pong_received_ns`.
        let min_lead_fs =
            (i128::from(pong_sent_ns) - i128::from(pong_received_ns)) * i128::from(FS_PER_NS);
        let old_is_tighter = self.kept.is_some_and(|old| {
            // Both bounds grow at the same rate once both pings have left, so the order there
            // holds from then on.
            let both_sent_ns = old.ping_sent_ns.max(ping_sent_ns);
            old.max_lead_fs(pong_received_ns) >= min_lead_fs
                && old.max_lead_fs(both_sent_ns) < new.max_lead_fs(both_sent_ns)
        });
        if !old_is_tighter {
            self.kept = Some(new);
        }
        self.latest_delay_ns = Some(delay_ns);
        self.latest_exchange = Some(exchange);
        Ok(())
    }

    pub fn diagnostics(&self) -> (Option<Exchange>, Option<i128>) {
        (self.latest_exchange, self.kept.map(|sample| sample.lead_ns))
    }

    /// The time the most recently recorded ping and its pong spent on the network together. For
    /// display: [`ClockEstimate::age_ns`] does not use it.
    pub fn latest_delay_ns(&self) -> Option<u64> {
        self.latest_delay_ns
    }

    /// An upper bound on the age, at `now_local_ns` on this robot's clock, of a message the
    /// neighbor stamped `sent_ns` on its own.
    ///
    /// On [`AgeError::StampedAhead`] the estimate forgets its exchange.
    pub fn age_ns(&mut self, now_local_ns: u64, sent_ns: u64) -> Result<u64, AgeError> {
        let sample = self.kept.ok_or(AgeError::NoExchange)?;
        let since_sent_fs = (i128::from(now_local_ns) - i128::from(sent_ns))
            * i128::from(FS_PER_NS)
            + sample.max_lead_fs(now_local_ns);
        let Ok(since_sent_fs) = u128::try_from(since_sent_fs) else {
            self.kept = None;
            return Err(AgeError::StampedAhead);
        };
        // A message sent before the ping is further from it in time than `now_local_ns` is, by at
        // most its own age. Dividing by one less the drift allows for the drift over that age.
        let age_ns = since_sent_fs.div_ceil(u128::from(FS_PER_NS - MAX_DRIFT_PPM));
        Ok(u64::try_from(age_ns).unwrap_or(u64::MAX))
    }
}

/// `age_ns` in seconds, rounded up to the next `f32`.
pub fn seconds_up(age_ns: u64) -> f32 {
    let nearest = (age_ns as f64 / NS_PER_SECOND) as f32;
    // An `f32` times `NS_PER_SECOND` is exact as an `f64`, and so is its whole part as a `u128`.
    if (f64::from(nearest) * NS_PER_SECOND) as u128 >= u128::from(age_ns) {
        nearest
    } else {
        nearest.next_up()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A neighbor whose clock is `ahead_ns` ahead when this robot's reads `at_local_ns`, and gains
    /// `fast_ppm` on it.
    struct Neighbor {
        ahead_ns: i128,
        at_local_ns: u64,
        fast_ppm: i128,
    }

    impl Neighbor {
        const fn steady(ahead_ns: i128) -> Self {
            Self {
                ahead_ns,
                at_local_ns: 0,
                fast_ppm: 0,
            }
        }

        fn reads(&self, local_ns: u64) -> u64 {
            let since_ns = i128::from(local_ns) - i128::from(self.at_local_ns);
            let gained_ns = since_ns * self.fast_ppm / i128::from(FS_PER_NS);
            u64::try_from(i128::from(local_ns) + self.ahead_ns + gained_ns)
                .expect("the test's times fit a clock")
        }
    }

    /// An exchange whose ping leaves at `ping_sent_ns`, takes `out_ns` to arrive, is held for
    /// `held_ns` and takes `back_ns` to return.
    fn exchange(
        neighbor: &Neighbor,
        ping_sent_ns: u64,
        out_ns: u64,
        held_ns: u64,
        back_ns: u64,
    ) -> Exchange {
        Exchange {
            ping_sent_ns,
            ping_received_ns: neighbor.reads(ping_sent_ns + out_ns),
            pong_sent_ns: neighbor.reads(ping_sent_ns + out_ns + held_ns),
            pong_received_ns: ping_sent_ns + out_ns + held_ns + back_ns,
        }
    }

    fn estimate(exchanges: impl IntoIterator<Item = Exchange>) -> ClockEstimate {
        let mut estimate = ClockEstimate::default();
        exchanges
            .into_iter()
            .try_for_each(|exchange| estimate.record(exchange))
            .expect("the test's exchanges run forwards");
        estimate
    }

    #[test]
    fn fresh_ping_replaces_a_delayed_first_ping() {
        let mut clock = ClockEstimate::default();
        clock
            .record(Exchange {
                ping_sent_ns: 0,
                ping_received_ns: 100,
                pong_sent_ns: 100,
                pong_received_ns: 200,
            })
            .expect("ordered exchange");
        assert_eq!(clock.diagnostics().1, Some(100));
        assert_eq!(clock.age_ns(200, 200), Ok(101));
        let fresh = Exchange {
            ping_sent_ns: 1_000,
            ping_received_ns: 1_000,
            pong_sent_ns: 1_000,
            pong_received_ns: 1_000,
        };
        clock.record(fresh).expect("fresh exchange");
        assert_eq!(clock.diagnostics(), (Some(fresh), Some(0)));
        assert_eq!(clock.age_ns(1_000, 1_000), Ok(0));
    }

    #[test]
    fn nothing_is_known_before_the_first_exchange() {
        let mut estimate = ClockEstimate::default();
        assert_eq!(estimate.latest_delay_ns(), None);
        assert_eq!(estimate.age_ns(1_000, 500), Err(AgeError::NoExchange));
    }

    #[test]
    fn latest_delay_is_the_round_trip_less_the_time_held_of_the_last_exchange() {
        let neighbor = Neighbor::steady(5_000_000);
        let estimate = estimate([
            exchange(&neighbor, 1_000, 10, 0, 10),
            exchange(&neighbor, 2_000, 300, 100, 200),
        ]);
        assert_eq!(estimate.latest_delay_ns(), Some(500));
    }

    #[test]
    fn age_is_over_the_true_age_by_the_time_the_ping_took() {
        const TRUE_AGE_NS: u64 = 400;
        let neighbor = Neighbor::steady(5_000_000);
        for (out_ns, back_ns, expected_ns) in [(0, 500, 401), (250, 250, 651), (500, 0, 901)] {
            let mut estimate = estimate([exchange(&neighbor, 1_000, out_ns, 100, back_ns)]);
            assert_eq!(
                estimate.age_ns(3_000, neighbor.reads(3_000 - TRUE_AGE_NS)),
                Ok(expected_ns),
                "{out_ns} out, {back_ns} back"
            );
        }
    }

    #[test]
    fn age_is_rounded_up_to_a_whole_nanosecond() {
        const NOW_NS: u64 = 1_000_000;
        let mut estimate = estimate([exchange(&Neighbor::steady(0), NOW_NS, 0, 0, 0)]);
        assert_eq!(estimate.age_ns(NOW_NS, NOW_NS - 999_800), Ok(1_000_000));
        assert_eq!(estimate.age_ns(NOW_NS, NOW_NS - 999_801), Ok(1_000_002));
    }

    #[test]
    fn age_covers_a_neighbor_drifting_either_way_since_the_exchange() {
        const TRUE_AGE_NS: u64 = 1_000_000;
        const EXCHANGE_NS: u64 = 1_000_000_000;
        const EIGHT_SECONDS_NS: u64 = 8_000_000_000;
        const HOUR_NS: u64 = 3_600_000_000_000;
        const FAST_PPM: i128 = 200;
        const SLOW_PPM: i128 = -200;
        for (fast_ppm, since_exchange_ns, over_ns) in [
            (FAST_PPM, 0, 401),
            (FAST_PPM, EIGHT_SECONDS_NS, 401),
            (FAST_PPM, HOUR_NS, 401),
            (SLOW_PPM, 0, 0),
            (SLOW_PPM, EIGHT_SECONDS_NS, 3_200_641),
            (SLOW_PPM, HOUR_NS, 1_440_288_058),
        ] {
            let neighbor = Neighbor {
                ahead_ns: 5_000_000_000,
                at_local_ns: EXCHANGE_NS,
                fast_ppm,
            };
            let mut estimate = estimate([exchange(&neighbor, EXCHANGE_NS, 0, 0, 0)]);
            let now_ns = EXCHANGE_NS + since_exchange_ns;
            assert_eq!(
                estimate.age_ns(now_ns, neighbor.reads(now_ns - TRUE_AGE_NS)),
                Ok(TRUE_AGE_NS + over_ns),
                "{fast_ppm} ppm fast, {since_exchange_ns} ns after the exchange"
            );
        }
    }

    #[test]
    fn age_of_a_state_sent_long_before_the_exchange_covers_the_drift_since_it_was_sent() {
        const TRUE_AGE_NS: u64 = 1_000_000_000;
        const NOW_NS: u64 = 5_000_000_000;
        let neighbor = Neighbor {
            ahead_ns: 5_000_000_000,
            at_local_ns: NOW_NS,
            fast_ppm: -200,
        };
        let mut estimate = estimate([exchange(&neighbor, NOW_NS, 0, 0, 0)]);
        assert_eq!(
            estimate.age_ns(NOW_NS, neighbor.reads(NOW_NS - TRUE_AGE_NS)),
            Ok(TRUE_AGE_NS)
        );
    }

    #[test]
    fn age_bounds_a_state_from_a_fast_neighbor_eight_seconds_after_the_exchange() {
        const TRUE_AGE_NS: u64 = 1_000_000;
        const NOW_NS: u64 = 9_000_000_000;
        const STAMPED_NS: u64 = 13_999_799_900;
        let neighbor = Neighbor {
            ahead_ns: 5_000_000_000,
            at_local_ns: 1_000_000_000,
            fast_ppm: 100,
        };
        assert_eq!(neighbor.reads(NOW_NS - TRUE_AGE_NS), STAMPED_NS);
        let mut estimate = estimate([exchange(&neighbor, 1_000_000_000, 0, 0, 0)]);
        assert_eq!(estimate.age_ns(NOW_NS, STAMPED_NS), Ok(1_800_461));
    }

    #[test]
    fn exchange_with_the_smallest_lead_is_kept_whatever_its_delay_and_the_order() {
        let neighbor = Neighbor::steady(7_000);
        let smallest_lead = exchange(&neighbor, 1_000, 50, 0, 500);
        let smallest_delay = exchange(&neighbor, 2_000, 200, 0, 0);
        for exchanges in [
            [smallest_lead, smallest_delay],
            [smallest_delay, smallest_lead],
        ] {
            let mut estimate = estimate(exchanges);
            assert_eq!(estimate.age_ns(10_000, neighbor.reads(9_000)), Ok(1_053));
        }
    }

    #[test]
    fn older_exchange_is_replaced_once_drift_outgrows_its_smaller_lead() {
        const OLD_NS: u64 = 10_000_000;
        const TRUE_AGE_NS: u64 = 999_700;
        let neighbor = Neighbor::steady(7_000);
        // The new exchange's lead is 100 larger. The old one's drift reaches 100 after 500 000.
        for (later_ns, expected_ns) in [(400_000, 999_980), (1_000_000, 1_000_000)] {
            let now_ns = OLD_NS + later_ns;
            let mut estimate = estimate([
                exchange(&neighbor, OLD_NS, 0, 0, 0),
                exchange(&neighbor, now_ns, 100, 0, 0),
            ]);
            assert_eq!(
                estimate.age_ns(now_ns, neighbor.reads(now_ns - TRUE_AGE_NS)),
                Ok(expected_ns),
                "{later_ns} later"
            );
        }
    }

    #[test]
    fn exchange_a_newer_one_disproves_is_dropped() {
        let neighbor = Neighbor::steady(5_000_000);
        let mut estimate = estimate([
            exchange(&Neighbor::steady(7_000), 1_000, 0, 0, 0),
            exchange(&neighbor, 2_000, 300, 100, 200),
        ]);
        assert_eq!(estimate.age_ns(3_000, neighbor.reads(2_500)), Ok(801));
    }

    #[test]
    fn state_stamped_ahead_of_the_estimate_is_an_error_and_discards_the_exchange() {
        const EXCHANGE_NS: u64 = 1_000;
        let mut estimate = estimate([exchange(&Neighbor::steady(0), EXCHANGE_NS, 0, 0, 0)]);
        assert_eq!(estimate.age_ns(EXCHANGE_NS, EXCHANGE_NS), Ok(0));
        assert_eq!(
            estimate.age_ns(EXCHANGE_NS, EXCHANGE_NS + 1),
            Err(AgeError::StampedAhead)
        );
        assert_eq!(
            estimate.age_ns(EXCHANGE_NS, EXCHANGE_NS),
            Err(AgeError::NoExchange)
        );
    }

    #[test]
    fn neighbor_clock_far_ahead_or_far_behind_does_not_overflow() {
        const NEARLY_ALL: u64 = u64::MAX - 10_000;
        let ahead = Neighbor::steady(i128::from(NEARLY_ALL));
        let mut estimate_ahead = estimate([exchange(&ahead, 1_000, 300, 100, 200)]);
        assert_eq!(estimate_ahead.age_ns(2_000, ahead.reads(1_550)), Ok(751));

        let behind = Neighbor::steady(-i128::from(NEARLY_ALL));
        let mut estimate_behind = estimate([exchange(&behind, NEARLY_ALL, 300, 100, 200)]);
        assert_eq!(
            estimate_behind.age_ns(NEARLY_ALL + 1_000, behind.reads(NEARLY_ALL + 550)),
            Ok(751)
        );
    }

    #[test]
    fn age_too_large_for_the_clock_is_the_largest_there_is() {
        let mut estimate = estimate([Exchange {
            ping_sent_ns: 0,
            ping_received_ns: u64::MAX,
            pong_sent_ns: u64::MAX,
            pong_received_ns: 0,
        }]);
        assert_eq!(estimate.age_ns(u64::MAX, 0), Ok(u64::MAX));
    }

    #[test]
    fn exchanges_no_network_could_produce_are_refused() {
        let good = exchange(&Neighbor::steady(5_000), 1_000, 300, 100, 200);
        let recorded = estimate([good]);
        for impossible in [
            Exchange {
                pong_received_ns: good.ping_sent_ns - 1,
                ..good
            },
            Exchange {
                pong_sent_ns: good.ping_received_ns - 1,
                ..good
            },
            Exchange {
                pong_sent_ns: good.ping_received_ns + 601,
                ..good
            },
        ] {
            let mut estimate = recorded.clone();
            assert_eq!(
                estimate.record(impossible),
                Err(ClockError::TimesRunBackwards),
                "{impossible:?}"
            );
            assert_eq!(estimate, recorded, "{impossible:?}");
        }
    }

    #[test]
    fn seconds_are_never_below_the_nanoseconds() {
        for (age_ns, seconds) in [
            (0, 0.),
            (1_000_000_000, 1.),
            (1_000_000_001, 1.000_000_1),
            (16_777_217_000_000_000, 16_777_218.),
            (u64::MAX, 18_446_745_600.),
        ] {
            assert_eq!(seconds_up(age_ns), seconds, "{age_ns} ns");
        }
    }
}
