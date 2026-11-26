//! The input-source list in a capabilities string, as `getMonitorInputs`
//! reads it (`ddcci.cc:1551`).

/// The codes between `60(` and the next `)`, split on spaces and read as
/// hex. `None` when there is no list or it is empty.
///
/// The search is for the text `60(` anywhere, so a code such as `E60(`
/// would match too; this keeps the C++ behaviour.
pub fn input_codes(capabilities: &str) -> Option<Vec<u32>> {
    let start = capabilities.find("60(")?;
    let end = start + capabilities[start..].find(')')?;
    let codes: Vec<u32> = capabilities[start + 3..end]
        .split(' ')
        .filter(|c| !c.is_empty())
        .map(read_hex)
        .collect();
    (!codes.is_empty()).then_some(codes)
}

/// `std::stringstream >> std::hex`: leading whitespace, an optional sign
/// and "0x", then as many hex digits as there are. No digits gives 0, and a
/// value too large gives the maximum, as the stream does.
fn read_hex(text: &str) -> u32 {
    let t = text.trim_start();
    let (negative, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits_from = |s: &str| {
        s.chars()
            .take_while(char::is_ascii_hexdigit)
            .collect::<String>()
    };
    let mut digits = digits_from(t);
    if let Some(rest) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        let after = digits_from(rest);
        if !after.is_empty() {
            digits = after;
        }
    }
    if digits.is_empty() {
        return 0;
    }
    match u32::from_str_radix(&digits, 16) {
        Ok(v) if negative => v.wrapping_neg(),
        Ok(v) => v,
        Err(_) => u32::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_input_list() {
        let caps = "(prot(monitor)type(LCD)vcp(02 04 10 12 14(05 08 0B) 60(0F 11 12) 62 D6(01 04))mccs_ver(2.1))";
        assert_eq!(input_codes(caps), Some(vec![0x0F, 0x11, 0x12]));
        assert_eq!(input_codes("vcp(60( ))"), None);
        assert_eq!(input_codes("vcp(10 12)"), None);
        assert_eq!(input_codes("vcp(60(0F 1z zz"), None);
        assert_eq!(input_codes("vcp(60(0F 1z zz)"), Some(vec![0x0F, 0x1, 0]));
    }
}
