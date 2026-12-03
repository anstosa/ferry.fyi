//! Scheduler metadata shared by dependency-free job definitions.

/// Preserve each current job's declared timezone instead of normalizing cadences.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeZone {
    AmericaLosAngeles,
    ServerLocal,
}

/// Represent one daily wall-clock registration without a scheduler package.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DailyCadence {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub time_zone: TimeZone,
}

/// Represent an hourly wall-clock registration without a scheduler package.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HourlyCadence {
    pub minute: u8,
    pub second: u8,
    pub time_zone: TimeZone,
}
