use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WheelPhase {
    None,
    MayBegin,
    Began,
    Changed,
    Stationary,
    Ended,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageWheel {
    pub x: f64,
    pub y: f64,
    pub dx: f64,
    pub dy: f64,
    pub precise: bool,
    pub phase: WheelPhase,
    pub momentum: WheelPhase,
    pub time: f64,
}

impl PageWheel {
    pub fn is_valid(&self) -> bool {
        [self.x, self.y, self.dx, self.dy]
            .into_iter()
            .all(|value| value.is_finite() && value.abs() <= 100_000.0)
            && self.x >= 0.0
            && self.y >= 0.0
            && self.time.is_finite()
            && self.time >= 0.0
    }
}
