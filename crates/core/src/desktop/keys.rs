//! X keysyms for keys, as VNC sends them, and the scancodes RDP sends for them.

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

/// The character `keysym` types, if it types one.
pub(super) fn character(keysym: u32) -> Option<char> {
    match keysym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(keysym),
        0x0100_0000.. => char::from_u32(keysym - 0x0100_0000).filter(|c| !c.is_control()),
        _ => None,
    }
}

/// The PC/AT scancode (set 1, `0xe0` high byte for extended keys) for `keysym`: keys that
/// type nothing, plus letters, digits and space on the US layout, which shortcuts need as
/// keys rather than characters.
pub(super) fn scancode(keysym: u32) -> Option<u16> {
    const LETTERS: &[u8; 26] = &[
        0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
    ];
    let code = match keysym {
        0xff0d => 0x1c,
        0xff09 => 0x0f,
        0xff08 => 0x0e,
        0xff1b => 0x01,
        0xffff => 0xe053,
        0xff63 => 0xe052,
        0xff50 => 0xe047,
        0xff57 => 0xe04f,
        0xff55 => 0xe049,
        0xff56 => 0xe051,
        0xff51 => 0xe04b,
        0xff52 => 0xe048,
        0xff53 => 0xe04d,
        0xff54 => 0xe050,
        0xffe1 => 0x2a,
        0xffe3 => 0x1d,
        0xffe9 => 0x38,
        0xffeb => 0xe05b,
        0xffbe..=0xffc7 => 0x3b + (keysym - 0xffbe) as u16,
        0xffc8 => 0x57,
        0xffc9 => 0x58,
        0x20 => 0x39,
        0x30 => 0x0b,
        0x31..=0x39 => 0x02 + (keysym - 0x31) as u16,
        0x41..=0x5a => LETTERS[(keysym - 0x41) as usize].into(),
        0x61..=0x7a => LETTERS[(keysym - 0x61) as usize].into(),
        _ => return None,
    };
    Some(code)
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

    #[test]
    fn scancodes_for_rdp() {
        assert_eq!(scancode(0xff0d), Some(0x1c));
        assert_eq!(scancode(0xff51), Some(0xe04b));
        assert_eq!(scancode(0xffbe), Some(0x3b));
        assert_eq!(scancode(0xffc7), Some(0x44));
        assert_eq!(scancode(0xffc9), Some(0x58));
        assert_eq!(scancode(u32::from('a')), Some(0x1e));
        assert_eq!(scancode(u32::from('Z')), Some(0x2c));
        assert_eq!(scancode(u32::from('0')), Some(0x0b));
        assert_eq!(scancode(u32::from('9')), Some(0x0a));
        assert_eq!(scancode(u32::from('!')), None);
        assert_eq!(scancode(0xffca), None);
    }

    #[test]
    fn characters_for_rdp() {
        assert_eq!(character(u32::from('a')), Some('a'));
        assert_eq!(character(0xe9), Some('é'));
        assert_eq!(character(0x0100_20ac), Some('€'));
        assert_eq!(character(0xff0d), None);
        assert_eq!(character(0x7f), None);
    }
}
