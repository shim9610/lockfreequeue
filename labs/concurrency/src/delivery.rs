//! Payload encoding and exact delivery accounting, kept out of timed benchmarks.
pub const COUNTER_BITS: u32 = 60;
pub const COUNTER_MASK: u64 = (1 << COUNTER_BITS) - 1;

pub fn encode(producer: usize, counter: u64) -> u64 {
    assert!(producer < 16 && counter <= COUNTER_MASK);
    ((producer as u64) << COUNTER_BITS) | counter
}

pub fn decode(value: u64) -> (usize, u64) {
    ((value >> COUNTER_BITS) as usize, value & COUNTER_MASK)
}

#[derive(Debug, Default)]
pub struct Counts {
    pub received: usize,
    pub unique: usize,
    pub duplicates: usize,
    pub missing: usize,
}

pub struct Tracker {
    seen: Vec<Vec<bool>>,
    counts: Vec<Counts>,
    pub invalid: usize,
}

impl Tracker {
    pub fn new(producers: usize, target: usize) -> Self {
        assert!((1..=16).contains(&producers));
        assert!((target as u64) <= COUNTER_MASK);
        Self {
            seen: vec![vec![false; target]; producers],
            counts: (0..producers)
                .map(|_| Counts {
                    missing: target,
                    ..Counts::default()
                })
                .collect(),
            invalid: 0,
        }
    }

    pub fn record(&mut self, value: u64) {
        let (producer, counter) = decode(value);
        let Some(bits) = self.seen.get_mut(producer) else {
            self.invalid += 1;
            return;
        };
        // Validate before converting to usize, including on 32-bit hosts.
        if counter >= bits.len() as u64 {
            self.invalid += 1;
            return;
        }
        let counts = &mut self.counts[producer];
        counts.received += 1;
        if std::mem::replace(&mut bits[counter as usize], true) {
            counts.duplicates += 1;
        } else {
            counts.unique += 1;
            counts.missing -= 1;
        }
    }

    pub fn counts(&self) -> &[Counts] {
        &self.counts
    }

    pub fn is_complete(&self) -> bool {
        self.invalid == 0
            && self
                .counts
                .iter()
                .all(|c| c.missing == 0 && c.duplicates == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_uses_four_id_bits_and_sixty_counter_bits() {
        assert_eq!(decode(encode(15, COUNTER_MASK)), (15, COUNTER_MASK));
        assert_eq!(decode(encode(0, 0)), (0, 0));
    }

    #[test]
    fn duplicate_does_not_hide_a_missing_value() {
        let mut tracker = Tracker::new(2, 2);
        for value in [encode(0, 0), encode(0, 0), encode(1, 0), encode(1, 1)] {
            tracker.record(value);
        }
        assert!(!tracker.is_complete());
        assert_eq!(tracker.counts()[0].received, 2);
        assert_eq!(tracker.counts()[0].missing, 1);
        assert_eq!(tracker.counts()[0].duplicates, 1);
        assert_eq!(tracker.counts()[1].missing, 0);
        tracker.record(encode(2, 0));
        tracker.record(encode(0, 2));
        assert_eq!(tracker.invalid, 2);
    }
}
