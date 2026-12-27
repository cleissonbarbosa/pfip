use rust_decimal::Decimal;

use crate::{canonical_decimal, round_output_2};

/// Decimal MB (1,000,000 bytes), retaining precision for files under 0.01 MB.
pub fn megabytes(bytes: u64) -> String {
    let mb = Decimal::from_i128_with_scale(i128::from(bytes), 6);
    canonical_decimal(if bytes < 10_000 {
        mb
    } else {
        round_output_2(mb)
    })
}

#[cfg(test)]
mod tests {
    use super::megabytes;

    #[test]
    fn decimal_megabytes_preserve_small_files() {
        assert_eq!(megabytes(0), "0");
        assert_eq!(megabytes(4096), "0.004096");
        assert_eq!(megabytes(1_000_000), "1");
        assert_eq!(megabytes(12_349_000), "12.35");
    }
}
