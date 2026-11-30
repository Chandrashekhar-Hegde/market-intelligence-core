use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::context::clamp;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CarStats {
    pub n: usize,
    pub mean_abnormal_return: Option<f64>,
    pub std: Option<f64>,
    pub hit_rate: Option<f64>,
    pub t_stat: Option<f64>,
}

pub fn forward_return(
    closes: &BTreeMap<NaiveDate, f64>,
    event_date: NaiveDate,
    window: usize,
) -> Option<f64> {
    let dates = closes.keys().copied().collect::<Vec<_>>();
    let i = dates.iter().position(|date| *date == event_date)?;
    let j = i + window;
    if j >= dates.len() {
        return None;
    }
    let base = closes.get(&dates[i])?;
    let fwd = closes.get(&dates[j])?;
    if *base == 0.0 {
        return None;
    }
    Some(fwd / base - 1.0)
}

pub fn abnormal_return(
    stock_closes: &BTreeMap<NaiveDate, f64>,
    index_closes: &BTreeMap<NaiveDate, f64>,
    event_date: NaiveDate,
    window: usize,
) -> Option<f64> {
    let stock = forward_return(stock_closes, event_date, window)?;
    // A missing index return is no answer, never a 0 (which would call the whole move
    // abnormal). For a proper study use `market_model_car`.
    let index = forward_return(index_closes, event_date, window)?;
    Some(stock - index)
}
/// The market model's estimation window, in trading days relative to the event (day 0):
/// [−250, −30], so the event's own run-up doesn't contaminate α and β (MacKinlay 1997).
pub const ESTIMATION: (i64, i64) = (-250, -30);
/// Event windows: the announcement days, the following week, the following month.
pub const WINDOWS: [(i64, i64); 3] = [(-1, 1), (0, 5), (0, 20)];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketModel {
    pub alpha: f64,
    pub beta: f64,
    pub alpha_se: f64,
    pub beta_se: f64,
    /// Residual variance, rss / (n − 2).
    pub sigma2: f64,
    pub n: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventCar {
    pub from: i64,
    pub to: i64,
    /// Cumulative abnormal return over the window: Σ (r − α − β·r_m).
    pub car: f64,
    /// Its standard error, with the estimation error of α and β included:
    /// Var = 1'σ²(I + X*(X'X)⁻¹X*')1 (MacKinlay 1997, eq. 24).
    pub se: f64,
    pub t: f64,
    /// Two-sided, normal.
    pub p: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventError {
    /// The estimation or event window runs off the start or end of the data.
    OutOfRange,
    /// The market's return is missing on a day the study needs; never treated as 0.
    MissingMarket(usize),
    /// The estimation regression is singular (the market didn't move).
    Singular,
}

/// The market model fitted on the estimation window before `event` (an index into the aligned
/// daily returns), and the CAR of each window with its t-statistic.
pub fn market_model_car(
    stock: &[f64],
    market: &[f64],
    event: usize,
    windows: &[(i64, i64)],
) -> Result<(MarketModel, Vec<EventCar>), EventError> {
    use statrs::distribution::{ContinuousCDF, Normal};
    let at = |k: i64| -> Result<usize, EventError> {
        let i = event as i64 + k;
        if i < 0 || i as usize >= stock.len().min(market.len()) {
            return Err(EventError::OutOfRange);
        }
        Ok(i as usize)
    };
    let (lo, hi) = (at(ESTIMATION.0)?, at(ESTIMATION.1)?);
    let checked = |i: usize| -> Result<f64, EventError> {
        let m = market[i];
        if m.is_finite() {
            Ok(m)
        } else {
            Err(EventError::MissingMarket(i))
        }
    };
    let mut rows = Vec::with_capacity(hi - lo + 1);
    for i in lo..=hi {
        rows.push(vec![1.0, checked(i)?]);
    }
    let fit = crate::analysis::numeric::ols(&rows, &stock[lo..=hi]).ok_or(EventError::Singular)?;
    let n = rows.len();
    let sigma2 = fit.residuals.iter().map(|e| e * e).sum::<f64>() / (n - 2) as f64;
    // (X'X)⁻¹ for [1, r_m]: closed form for a 2×2.
    let (sx, sxx) = rows
        .iter()
        .fold((0.0, 0.0), |(a, b), r| (a + r[1], b + r[1] * r[1]));
    let det = n as f64 * sxx - sx * sx;
    if det.abs() < 1e-18 {
        return Err(EventError::Singular);
    }
    let inv = [[sxx / det, -sx / det], [-sx / det, n as f64 / det]];
    let model = MarketModel {
        alpha: fit.coef[0],
        beta: fit.coef[1],
        alpha_se: fit.se[0],
        beta_se: fit.se[1],
        sigma2,
        n,
    };
    let normal = Normal::standard();
    let mut cars = Vec::new();
    for &(from, to) in windows {
        let (a, b) = (at(from)?, at(to)?);
        let mut car = 0.0;
        // 1'X* = (L, Σ r_m) over the window; Var = σ²(L + (1'X*)(X'X)⁻¹(X*'1)).
        let (mut l, mut sm) = (0.0, 0.0);
        for (i, r) in stock.iter().enumerate().take(b + 1).skip(a) {
            let m = checked(i)?;
            car += r - model.alpha - model.beta * m;
            l += 1.0;
            sm += m;
        }
        let quad = l * l * inv[0][0] + 2.0 * l * sm * inv[0][1] + sm * sm * inv[1][1];
        let se = (sigma2 * (l + quad)).sqrt();
        let t = car / se;
        cars.push(EventCar {
            from,
            to,
            car,
            se,
            t,
            p: 2.0 * normal.sf(t.abs()),
        });
    }
    Ok((model, cars))
}

/// Across events: the mean CAR and its t-statistic from the spread of CARs (Student t with
/// N − 1 degrees of freedom; MacKinlay 1997's cross-sectional test). None under two events.
pub fn cross_section(cars: &[f64]) -> Option<(f64, f64, f64)> {
    use statrs::distribution::{ContinuousCDF, StudentsT};
    let n = cars.len();
    if n < 2 {
        return None;
    }
    let mean = cars.iter().sum::<f64>() / n as f64;
    let sd = (cars.iter().map(|c| (c - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt();
    let t = mean / (sd / (n as f64).sqrt());
    let p = 2.0 * StudentsT::new(0.0, 1.0, (n - 1) as f64).ok()?.sf(t.abs());
    Some((mean, t, p))
}

pub fn cumulative_abnormal_return(samples: &[f64]) -> f64 {
    samples.iter().sum()
}

pub fn aggregate_car(samples: &[f64]) -> CarStats {
    if samples.is_empty() {
        return CarStats {
            n: 0,
            mean_abnormal_return: None,
            std: None,
            hit_rate: None,
            t_stat: None,
        };
    }

    let n = samples.len();
    let mean = samples.iter().sum::<f64>() / n as f64;
    let hit_rate = samples.iter().filter(|sample| **sample > 0.0).count() as f64 / n as f64;
    if n < 2 {
        return CarStats {
            n,
            mean_abnormal_return: Some(mean),
            std: None,
            hit_rate: Some(hit_rate),
            t_stat: None,
        };
    }

    let std = {
        let sum_sq = samples
            .iter()
            .map(|sample| (sample - mean).powi(2))
            .sum::<f64>();
        (sum_sq / (n as f64 - 1.0)).sqrt()
    };
    let se = std / (n as f64).sqrt();
    let t_stat = if se > 0.0 { Some(mean / se) } else { None };

    CarStats {
        n,
        mean_abnormal_return: Some(mean),
        std: Some(std),
        hit_rate: Some(hit_rate),
        t_stat,
    }
}

pub fn calibrated_weight(mean_abnormal_return: f64, n: usize, t_stat: Option<f64>) -> (f64, f64) {
    let weight = clamp(mean_abnormal_return * 10.0, -1.0, 1.0);
    let Some(t_stat) = t_stat else {
        return (weight, 0.0);
    };
    let significance = (t_stat.abs() / 3.0).min(1.0);
    let sample_factor = (n as f64 / 20.0).min(1.0);
    (weight, significance * sample_factor)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn aggregates_car_samples() {
        let stats = aggregate_car(&[0.02, 0.04, -0.01]);
        assert_eq!(stats.n, 3);
        assert_eq!(stats.hit_rate, Some(2.0 / 3.0));
    }

    #[test]
    fn computes_cumulative_abnormal_return() {
        let car = cumulative_abnormal_return(&[0.02, -0.01, 0.03]);
        assert!((car - 0.04).abs() < 1e-12);
    }

    #[test]
    fn computes_forward_return() {
        let closes = [
            (NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(), 100.0),
            (NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(), 110.0),
            (NaiveDate::from_ymd_opt(2026, 1, 3).unwrap(), 121.0),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>();

        let result = forward_return(&closes, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(), 2);
        assert!((result.unwrap() - 0.21).abs() < 1e-12);
    }
}
