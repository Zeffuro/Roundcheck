use roundcheck::strive::{attack, skills};

pub(super) fn matching(
    flags: u32,
    contact: bool,
    read: impl Fn(usize) -> Option<u32>,
) -> Option<u32> {
    let want = flags & (attack::FLEX | if contact { attack::CHAIN } else { 0 });
    if want == 0 {
        return Some(0);
    }
    let n = read(skills::TABLE + skills::COUNT)? as usize;
    if !(1..=skills::CAPACITY).contains(&n) {
        return None;
    }
    let mut matched = 0;
    for i in 0..n {
        let active = read(skills::TABLE + i * skills::STRIDE + skills::ACTIVE)?;
        if active & skills::CHAIN != 0 {
            matched |= attack::CHAIN;
        }
        if active & skills::FLEX != 0 {
            matched |= attack::FLEX;
        }
        if matched & want == want {
            break;
        }
    }
    Some(matched & want)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contact_and_skill_gates_are_independent() {
        let read = |addr| match addr - skills::TABLE {
            skills::COUNT => Some(2),
            skills::ACTIVE => Some(1),
            n if n == skills::ACTIVE + skills::STRIDE => Some(16),
            _ => None,
        };
        assert_eq!(matching(5, false, |_| panic!()), Some(0));
        assert_eq!(matching(5, true, read), Some(1));
        assert_eq!(matching(7, false, read), Some(2));
        assert_eq!(matching(7, true, read), Some(3));
        assert_eq!(matching(5, true, |_| Some(2)), Some(0));
        assert_eq!(matching(7, true, |_| Some(181)), None);
        assert_eq!(matching(7, true, |_| None), None);
    }
}
