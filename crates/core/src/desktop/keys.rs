//! X keysyms for keys, as VNC sends them.

/// The keysym for a key named like gpui names them (`enter`, `f5`, `a`), or for the character
/// it types (`key_char`, which carries Shift: `A`, `!`). `None` for keys X has no name for.
pub fn keysym(key: &str, key_char: Option<&str>) -> Option<u32> {
    let named = match key {
        "enter" => 0xff0d,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "escape" => 0xff1b,
        "delete" => 0xffff,
        "insert" => 0xff63,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "space" => 0x20,
        "shift" => 0xffe1,
        "control" => 0xffe3,
        "alt" => 0xffe9,
        "platform" => 0xffeb,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&n)
    {
        return Some(0xffbe + n - 1);
    }
    let one = |s: &str| {
        let mut chars = s.chars();
        chars.next().filter(|_| chars.next().is_none())
    };
    let c = key_char.and_then(one).or_else(|| one(key))?;
    let code = u32::from(c);
    Some(if code < 0x100 {
        code
    } else {
        0x0100_0000 + code
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_characters() {
        assert_eq!(keysym("enter", None), Some(0xff0d));
        assert_eq!(keysym("f1", None), Some(0xffbe));
        assert_eq!(keysym("f12", None), Some(0xffc9));
        assert_eq!(keysym("a", Some("a")), Some(0x61));
        assert_eq!(keysym("a", Some("A")), Some(0x41));
        // Control+C types nothing, the key still counts.
        assert_eq!(keysym("c", None), Some(0x63));
        assert_eq!(keysym("1", Some("!")), Some(0x21));
        assert_eq!(keysym("e", Some("é")), Some(0xe9));
        assert_eq!(keysym("e", Some("€")), Some(0x0100_20ac));
        assert_eq!(keysym("fn", None), None);
        assert_eq!(keysym("f99", None), None);
    }
}
