//! Is the difference between two numbers more than chance? One rule for every table of the export.
//!
//! The difference is held against its standard error. The tables have dozens of rows, so a bare "worse"
//! at one standard error would come up several times out of nothing: between 1.3 and 2 errors the
//! verdict only leans, and from 2 on it is plain.

/// Fewer observations than this: the value is shown, but without a verdict.
pub const ENOUGH: usize = 8;

const LEAN: f64 = 1.3;
const CLEAR: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Too few observations on either side.
    Few,
    /// The difference is too small to matter.
    Same,
    Chance,
    /// true = for the better.
    Lean(bool),
    Clear(bool),
}

impl Verdict {
    /// The player against somebody else.
    pub fn against(self) -> &'static str {
        match self {
            Verdict::Few => "мало данных",
            Verdict::Same => "на уровне",
            Verdict::Chance => "может быть случайностью",
            Verdict::Lean(true) => "скорее лучше",
            Verdict::Lean(false) => "скорее хуже",
            Verdict::Clear(true) => "лучше",
            Verdict::Clear(false) => "хуже",
        }
    }
    /// The player against himself earlier.
    pub fn change(self) -> &'static str {
        match self {
            Verdict::Few => "мало данных",
            Verdict::Same => "без изменений",
            Verdict::Chance => "может быть случайностью",
            Verdict::Lean(true) => "скорее стало лучше",
            Verdict::Lean(false) => "скорее стало хуже",
            Verdict::Clear(true) => "стало лучше",
            Verdict::Clear(false) => "стало хуже",
        }
    }
}

/// `gain` is the difference turned so that plus is good, `small` the difference not worth talking about.
pub fn judge(gain: f64, small: f64, error: f64) -> Verdict {
    if gain == 0.0 || gain.abs() < small {
        Verdict::Same
    } else if gain.abs() < LEAN * error {
        Verdict::Chance
    } else if gain.abs() < CLEAR * error {
        Verdict::Lean(gain > 0.0)
    } else {
        Verdict::Clear(gain > 0.0)
    }
}

/// A difference below a tenth of the base does not matter, and below 3 points for shares.
pub fn small(base: f64, share: bool) -> f64 {
    (base.abs() * 0.1).max(if share { 3.0 } else { 0.0 })
}

/// Two shares as (cases, out of), compared in percentage points.
pub fn shares(me: (f64, f64), base: (f64, f64), high_is_good: bool) -> Verdict {
    if me.1 < ENOUGH as f64 || base.1 < ENOUGH as f64 {
        return Verdict::Few;
    }
    let (a, b) = (me.0 / me.1, base.0 / base.1);
    // the error as if both came from one common share: that is what "nothing behind it" means
    let common = ((me.0 + base.0) / (me.1 + base.1)).clamp(0.0, 1.0);
    let error = (common * (1.0 - common) * (1.0 / me.1 + 1.0 / base.1)).sqrt();
    let gain = if high_is_good { a - b } else { b - a };
    judge(gain * 100.0, small(b * 100.0, true), error * 100.0)
}

/// Standard error of a median: half the span between the order statistics one error away from the middle.
pub fn median_error(v: &[f32]) -> f64 {
    if v.len() < 2 {
        return f64::INFINITY;
    }
    let mut w = v.to_vec();
    w.sort_by(f32::total_cmp);
    let (mid, step) = ((w.len() - 1) as f64 / 2.0, (w.len() as f64).sqrt() / 2.0);
    let at = |x: f64| w[x.clamp(0.0, (w.len() - 1) as f64) as usize] as f64;
    (at((mid + step).ceil()) - at((mid - step).floor())) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_gap_is_noise_on_few_cases_and_a_habit_on_many() {
        assert_eq!(shares((12.0, 20.0), (5000.0, 10000.0), true), Verdict::Chance);
        assert_eq!(shares((65.0, 100.0), (5000.0, 10000.0), true), Verdict::Clear(true));
        assert_eq!(shares((42.0, 72.0), (5000.0, 10000.0), true), Verdict::Lean(true));
        assert_eq!(shares((65.0, 100.0), (5000.0, 10000.0), false), Verdict::Clear(false));
        assert_eq!(shares((51.0, 100.0), (5000.0, 10000.0), true), Verdict::Same);
        assert_eq!(shares((3.0, 4.0), (5000.0, 10000.0), true), Verdict::Few);
        assert_eq!(shares((3.0, 40.0), (1.0, 2.0), true), Verdict::Few);
    }

    #[test]
    fn a_small_base_is_as_shaky_as_a_small_sample() {
        assert_eq!(shares((60.0, 100.0), (5.0, 10.0), true), Verdict::Chance);
    }

    #[test]
    fn median_error_shrinks_with_data() {
        let spread = |n: usize| (0..n).map(|i| (i * 37 % n) as f32 * 100.0 / n as f32).collect::<Vec<_>>();
        let (few, many) = (median_error(&spread(9)), median_error(&spread(900)));
        assert!(few > 10.0 && many < 3.0, "{few} {many}");
        assert_eq!(median_error(&[5.0; 20]), 0.0);
        assert!(median_error(&[1.0]).is_infinite());
    }
}
