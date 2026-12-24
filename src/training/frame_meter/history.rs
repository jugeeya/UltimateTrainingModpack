pub const WIDTH: usize = 60;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Empty,
    Ready,
    Busy,
    Active,
    Hitstun,
    Shieldstun,
    Stopped,
}

#[derive(Clone, Copy)]
pub struct History {
    pub frames: [[State; 2]; WIDTH],
    idle: usize,
    len: usize,
}

impl History {
    const HOLD: usize = 10;
    pub const EMPTY: Self = Self {
        frames: [[State::Empty; 2]; WIDTH],
        idle: Self::HOLD,
        len: 0,
    };

    pub fn push(&mut self, pair: [State; 2]) {
        if pair == [State::Ready; 2] {
            if self.idle == Self::HOLD {
                return;
            }
            self.idle += 1;
        } else {
            if self.idle == Self::HOLD {
                *self = Self::EMPTY;
            }
            self.idle = 0;
        }
        if self.len == WIDTH {
            self.frames.rotate_left(1);
        } else {
            self.len += 1;
        }
        self.frames[self.len - 1] = pair;
    }
}

#[cfg(test)]
mod tests {
    use super::{History, State::*, WIDTH};

    #[test]
    fn holds_until_either_fighter_starts_again() {
        let mut h = History::EMPTY;
        h.push([Ready; 2]);
        assert_eq!(h.frames, History::EMPTY.frames);
        h.push([Active, Shieldstun]);
        for _ in 0..100 {
            h.push([Ready; 2]);
        }
        assert_eq!(h.frames[0], [Active, Shieldstun]);
        h.push([Ready, Busy]);
        assert_eq!(h.frames[1], [Empty; 2]);
        assert_eq!(h.frames[0], [Ready, Busy]);
    }

    #[test]
    fn fills_from_left_before_scrolling() {
        let mut h = History::EMPTY;
        h.push([Busy, Ready]);
        h.push([Active, Shieldstun]);
        assert_eq!(h.frames[0], [Busy, Ready]);
        assert_eq!(h.frames[1], [Active, Shieldstun]);
        assert_eq!(h.frames[2..], [[Empty; 2]; WIDTH - 2]);
    }

    #[test]
    fn keeps_rows_aligned_across_wrap_and_short_gaps() {
        let mut h = History::EMPTY;
        h.push([Stopped; 2]);
        h.push([Active, Hitstun]);
        h.push([Ready; 2]);
        for _ in 2..WIDTH {
            h.push([Busy, Ready]);
        }
        assert_eq!(h.frames[0], [Active, Hitstun]);
        assert_eq!(h.frames[1], [Ready; 2]);
        assert_eq!(h.frames[WIDTH - 1], [Busy, Ready]);
    }
}
