//! Preserve the Node bulk insert conversion into forecast INTEGER epoch seconds.

/// Bind the value PostgreSQL stores for Sequelize's fractional numeric literal.
pub(super) fn sequelize_integer_seconds(value: f64) -> Option<i32> {
    // PostgreSQL converts a decimal numeric literal to integer using half-away rounding
    let rounded = value.round();
    (rounded.is_finite() && rounded >= i32::MIN as f64 && rounded <= i32::MAX as f64)
        .then_some(rounded as i32)
}

#[cfg(test)]
mod tests {
    use super::sequelize_integer_seconds;

    /// Match the owning Sequelize models and the PostgreSQL integer range after rounding.
    #[test]
    fn rounds_both_signs_without_wrapping() {
        assert_eq!(
            sequelize_integer_seconds(1_800_000_100.4),
            Some(1_800_000_100)
        );
        assert_eq!(
            sequelize_integer_seconds(1_800_000_100.5),
            Some(1_800_000_101)
        );
        assert_eq!(sequelize_integer_seconds(-100.5), Some(-101));
        assert_eq!(
            sequelize_integer_seconds(i32::MAX as f64 + 0.4),
            Some(i32::MAX)
        );
        assert_eq!(sequelize_integer_seconds(i32::MAX as f64 + 0.5), None);
        assert_eq!(sequelize_integer_seconds(i32::MIN as f64 - 0.5), None);
        assert_eq!(sequelize_integer_seconds(f64::NAN), None);
    }
}
