// Enhanced input validation utilities

use crate::error::{NozyError, NozyResult};

/// Strip line breaks and other whitespace from pasted unified addresses.
pub fn normalize_unified_address(address: &str) -> String {
    address.chars().filter(|c| !c.is_whitespace()).collect()
}

/// ZIP 316 revision 0 (`u1`) and revision 2 (`zu1`, and transparent-including `tu1`).
pub fn is_mainnet_unified_prefix(address: &str) -> bool {
    let address = address.trim();
    address.starts_with("u1") || address.starts_with("zu1") || address.starts_with("tu1")
}

/// Testnet and regtest unified prefixes, revision 0 and revision 2.
pub fn is_testnet_unified_prefix(address: &str) -> bool {
    let address = address.trim();
    address.starts_with("utest1")
        || address.starts_with("zutest1")
        || address.starts_with("tutest1")
        || address.starts_with("uregtest1")
        || address.starts_with("zuregtest1")
        || address.starts_with("turegtest1")
}

/// ZIP 316 revision 0 and revision 2 unified address prefixes.
pub fn is_unified_address_prefix(address: &str) -> bool {
    is_mainnet_unified_prefix(address) || is_testnet_unified_prefix(address)
}

pub fn unified_prefix_matches_network(address: &str, testnet: bool) -> bool {
    if testnet {
        is_testnet_unified_prefix(address)
    } else {
        is_mainnet_unified_prefix(address)
    }
}

pub fn validate_zcash_address(address: &str) -> NozyResult<()> {
    let address = normalize_unified_address(address);
    if address.is_empty() {
        return Err(NozyError::InvalidInput(
            "Address cannot be empty".to_string(),
        ));
    }

    if address.starts_with("zs1")
        || address.starts_with("ztestsapling")
        || address.starts_with("zregtestsapling")
    {
        return Err(NozyError::InvalidInput(
            "Sapling addresses cannot receive. NU8 makes Sapling withdrawal-only. Use a unified address (zu / zutest, or an existing u1 / utest1) with an Orchard receiver."
                .to_string(),
        ));
    }

    if !is_unified_address_prefix(&address) {
        return Err(NozyError::InvalidInput(
            "Address must be a unified address (zu / zutest, or an existing u1 / utest1)"
                .to_string(),
        ));
    }

    // Unified addresses (`u1…` / `utest1…`) vary in length; 140 was too small for many real UAs.
    // See Zcash unified address encoding (ZIP 316); keep a generous upper bound.
    const UA_MIN_LEN: usize = 78;
    const UA_MAX_LEN: usize = 256;
    if address.len() < UA_MIN_LEN || address.len() > UA_MAX_LEN {
        return Err(NozyError::InvalidInput(format!(
            "Invalid address length: {} (expected {}-{} characters for a unified address)",
            address.len(),
            UA_MIN_LEN,
            UA_MAX_LEN
        )));
    }

    if !address.chars().all(|c| c.is_alphanumeric() || c == '1') {
        return Err(NozyError::InvalidInput(
            "Address contains invalid characters".to_string(),
        ));
    }

    Ok(())
}

pub fn validate_amount(amount: f64, min: f64, max: f64, unit: &str) -> NozyResult<()> {
    if amount <= 0.0 {
        return Err(NozyError::InvalidInput(
            "Amount must be greater than zero".to_string(),
        ));
    }

    if amount < min {
        return Err(NozyError::InvalidInput(format!(
            "Amount too small: minimum is {} {}",
            min, unit
        )));
    }

    if amount > max {
        return Err(NozyError::InvalidInput(format!(
            "Amount too large: maximum is {} {}",
            max, unit
        )));
    }

    let decimal_places = (amount.fract() * 1e8) as u64;
    if decimal_places > 0 && (amount.fract() * 1e8 - decimal_places as f64).abs() > 1e-6 {
        return Err(NozyError::InvalidInput(
            "Amount has too many decimal places (maximum 8)".to_string(),
        ));
    }

    Ok(())
}

/// Convert ZEC (`f64`) to zatoshis only when the value is an exact 8-decimal amount (F-12).
pub fn zec_to_zatoshis_exact(amount: f64) -> NozyResult<u64> {
    validate_amount(amount, f64::MIN_POSITIVE, 21_000_000.0, "ZEC")?;
    if !amount.is_finite() {
        return Err(NozyError::InvalidInput(
            "Amount must be a finite number".to_string(),
        ));
    }
    let scaled = amount * 100_000_000.0;
    if !scaled.is_finite() {
        return Err(NozyError::InvalidInput(
            "Amount is too large to convert to zatoshis".to_string(),
        ));
    }
    let rounded = scaled.round();
    if (scaled - rounded).abs() > 1e-6 {
        return Err(NozyError::InvalidInput(
            "Amount is not an exact number of zatoshis (maximum 8 decimal places)".to_string(),
        ));
    }
    if rounded <= 0.0 || rounded > 21_000_000.0 * 100_000_000.0 {
        return Err(NozyError::InvalidInput(
            "Amount out of range after zatoshis conversion".to_string(),
        ));
    }
    Ok(rounded as u64)
}

/// Prefer explicit zatoshis when present; otherwise require an exact ZEC `f64` conversion (F-12).
pub fn resolve_send_amount_zatoshis(
    amount_zatoshis: Option<u64>,
    amount_zec: Option<f64>,
) -> NozyResult<u64> {
    if let Some(zat) = amount_zatoshis {
        if zat == 0 {
            return Err(NozyError::InvalidInput(
                "amount_zatoshis must be greater than zero".to_string(),
            ));
        }
        if zat > 21_000_000u64.saturating_mul(100_000_000) {
            return Err(NozyError::InvalidInput(
                "amount_zatoshis exceeds maximum supply".to_string(),
            ));
        }
        return Ok(zat);
    }
    let Some(zec) = amount_zec else {
        return Err(NozyError::InvalidInput(
            "Send amount required (amount_zatoshis or amount)".to_string(),
        ));
    };
    zec_to_zatoshis_exact(zec)
}

pub fn validate_memo(memo: &str) -> NozyResult<()> {
    let memo_bytes = memo.as_bytes();
    if memo_bytes.len() > 512 {
        return Err(NozyError::InvalidInput(format!(
            "Memo too long: {} bytes (maximum 512)",
            memo_bytes.len()
        )));
    }

    Ok(())
}

pub fn sanitize_input(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_long_unified_addresses_from_nozy() {
        // Regression: api-server used to cap u1 at 100 chars; Nozy-generated UAs can be ~106+.
        let addr = "u13nkpl0xejf50y2l2nwq44jeg6u28ayey0k80htxspz6vqfa4zru4v45ez7n3qz9c3e6h29m89w4ket6wlmpgpq4ra4f7gd42uyp7c94e";
        assert_eq!(addr.len(), 106);
        validate_zcash_address(addr).expect("106-char Nozy UA should validate");
    }

    #[test]
    fn accepts_testnet_unified_addresses_from_nozy() {
        let addr = "utest1dt8gy9uhr638jrpjzlacn3m7jengue30p3g849xwu7kj29yvrkfeyczq694qsyjh2f9tzs2krccjq0mtpzelgkr2p8735teapcy88mrx";
        validate_zcash_address(addr).expect("real testnet UA should validate");
    }

    #[test]
    fn normalizes_multiline_unified_addresses() {
        use zcash_address::unified::Encoding;
        let joined = "utest1455x45ffymw8x0zqsnjfrp63h09vfw8ps5vmuecey5shrnfn7egy9fwrgypexkef9d52njhw3y0tnegjtz2xs2xpyj5dsnvuduzjrg2y";
        let multiline = "utest1455x45ffymw8x0zqsnjfrp63h09vfw8\nps5vmuecey5shrnfn7egy9fwrgypexkef9d52\nnjhw3y0tnegjtz2xs2xpyj5dsnvuduzjrg2y";
        assert_eq!(normalize_unified_address(multiline), joined);
        validate_zcash_address(multiline)
            .expect("multiline UA should validate after normalization");
        zcash_address::unified::Address::decode(&normalize_unified_address(multiline))
            .expect("multiline UA should decode after normalization");
    }

    #[test]
    fn zec_to_zatoshis_exact_accepts_clean_decimals() {
        assert_eq!(zec_to_zatoshis_exact(1.0).unwrap(), 100_000_000);
        assert_eq!(zec_to_zatoshis_exact(0.00000001).unwrap(), 1);
        assert_eq!(zec_to_zatoshis_exact(0.1).unwrap(), 10_000_000);
    }

    #[test]
    fn resolve_send_amount_prefers_zatoshis() {
        assert_eq!(
            resolve_send_amount_zatoshis(Some(42), Some(1.0)).unwrap(),
            42
        );
    }

    #[test]
    fn accepts_revision2_unified_prefixes() {
        let zu = format!("zu1{}", "q".repeat(80));
        validate_zcash_address(&zu).expect("zu");
        let zutest = format!("zutest1{}", "q".repeat(80));
        validate_zcash_address(&zutest).expect("zutest");
    }

    #[test]
    fn refuses_sapling_recipients() {
        for address in ["zs1abc", "ztestsaplingabc", "zregtestsaplingabc"] {
            let err = validate_zcash_address(address).unwrap_err().to_string();
            assert!(
                err.to_lowercase().contains("withdrawal-only"),
                "{address}: {err}"
            );
        }
    }

    #[test]
    fn zec_to_zatoshis_rejects_non_finite() {
        assert!(zec_to_zatoshis_exact(f64::NAN).is_err());
        assert!(zec_to_zatoshis_exact(f64::INFINITY).is_err());
    }
}
