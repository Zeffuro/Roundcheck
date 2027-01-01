//! Layout of the supported Steam executable. Recheck all groups together.
pub const STEAM_BUILD: u32 = 27491703;
pub const SHA256: &str = "de928943dc551433b0ea457f9110622447592b5a9bdb9cf62a4cebe968917136";

pub mod replay;

pub mod scene {
    pub const INSTANCE: usize = 0x188;
    pub const MODE: usize = 0x2f0;
    pub const REPLAY: u8 = 0x17;
    pub const STATE: usize = 0x130;
    pub const BATTLE_FLAG: usize = 0xf24;
    pub const CONTROLLER: usize = 0xc70;
    pub const ENGINE: usize = 0xc38;
    pub const ROUNDS: usize = 0xc50;
}

pub mod stream {
    pub const HEADS: usize = 0xd5438;
    pub const STRIDE: usize = 0x28;
    pub const CLOCK: usize = 0x10;
    pub const STATUS: usize = 0x20;
}

pub mod battle {
    pub const SEAT: usize = 0x198;
    pub const ENTITY: usize = 8;
    pub const INPUT: usize = 0x386a;
    pub const INPUT_STRIDE: usize = 3 * 0x7e;
    pub const TENSION: usize = 0x60;
    pub const BURST: usize = 0x14c8;
    pub const FRAME: usize = 0x3e84;
    pub const ROUND: usize = 0x118;
}

pub const TIMING_COLUMNS: &str = concat!(
    ",p1_action_time,p1_hitstop,p1_enable_flags,p1_blockstun,p1_hitstun",
    ",p2_action_time,p2_hitstop,p2_enable_flags,p2_blockstun,p2_hitstun",
);

pub const CANCEL_COLUMNS: &str =
    ",p1_attack_flags,p1_contact,p2_attack_flags,p2_contact,p1_routes,p2_routes";

pub mod enable {
    pub const WALK: u32 = 0x4;
    pub const DASH: u32 = 0x8;
    pub const BACK_WALK: u32 = 0x20;
    pub const BACK_DASH: u32 = 0x40;
    pub const JUMP: u32 = 0x100;
    pub const AIR_JUMP: u32 = 0x400;
    pub const AIR_DASH: u32 = 0x800;
    pub const SPECIAL: u32 = 0x2000;
    pub const GUARD: u32 = 0x1_0000;
    pub const AIR_BACK_DASH: u32 = 0x4_0000;
    pub const ROMAN_CANCEL: u32 = 0x80_0000;
    pub const BURST: u32 = 0x8000_0000;
}

pub mod attack {
    pub const CHAIN: u32 = 1;
    pub const FLEX: u32 = 2;
    pub const SPECIAL: u32 = 4;
    pub const JUMP: u32 = 8;
    pub const DASH: u32 = 0x40;
    pub const OVERDRIVE: u32 = 0x200;
    pub const AIR_DASH: u32 = 0x1000;
    pub const AIR_BACK_DASH: u32 = 0x2000;
}

pub mod skills {
    pub const TABLE: usize = 0x109a0;
    pub const COUNT: usize = 0x1abdc;
    pub const CAPACITY: usize = 180;
    pub const STRIDE: usize = 0x230;
    pub const ACTIVE: usize = 0x1cc;
    pub const CHAIN: u32 = 1;
    pub const FLEX: u32 = 0x10;
}

pub mod player {
    pub const ATTACK_FLAGS: usize = 0x637c;
    pub const CONTACT_FLAGS: usize = 0x3a0;
    pub const CONTACT: u32 = 0x20;
    pub const NORMAL_ATTACK: u32 = 0x1000;
    pub const ACTION_TIME: usize = 0x1cc;
    pub const HITSTOP: usize = 0x288;
    pub const ENABLE_FLAGS: usize = 0x6370;
    pub const BLOCKSTUN: usize = 0x6390;
    pub const HITSTUN: usize = 0x9b58;
    pub const POSITION: usize = 0x3ac;
    pub const ACTION: usize = 0xc55c;
    pub const SCRIPT: usize = 0x1340;
    pub const HP: usize = 0x12a4;
}

pub mod direct {
    pub const ALLOC: usize = 0x116ac60;
    pub const SETUP: usize = 0xbcefe0;
    pub const CPU: usize = 0x1117dc0;
    pub const CTOR: usize = 0xb4f040;
    pub const SUBMIT: usize = 0x1117a00;
    pub const COMMON: usize = 0x5022308;
    pub const LOAD_BUFFER: usize = 0x502b500;
    pub const EMPTY_CHARACTER: i32 = 0x27;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_is_consistent_with_save_and_input_formats() {
        assert_eq!(SHA256.len(), 64);
        assert!(SHA256.bytes().all(|v| v.is_ascii_hexdigit()));
        assert_eq!(stream::HEADS, crate::replay::REPLAY_SIZE + 12);
        const {
            assert!(stream::CLOCK + 4 <= stream::STATUS);
            assert!(stream::STATUS + 4 <= stream::STRIDE);
        }
        assert_eq!(direct::COMMON % 8, 0);
        assert_eq!(direct::LOAD_BUFFER % 8, 0);
    }
}
