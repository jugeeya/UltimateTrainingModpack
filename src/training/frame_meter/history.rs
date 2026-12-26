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
    counts: [[u32; 2]; WIDTH],
    idle: usize,
    len: usize,
}

impl History {
    const HOLD: usize = 10;
    pub const EMPTY: Self = Self {
        frames: [[State::Empty; 2]; WIDTH],
        counts: [[0; 2]; WIDTH],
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
            self.counts.rotate_left(1);
        } else {
            self.len += 1;
        }
        let index = self.len - 1;
        for row in 0..2 {
            let previous = if index > 0 && self.frames[index - 1][row] == pair[row] {
                self.counts[index - 1][row]
            } else {
                0
            };
            self.counts[index][row] = previous.saturating_add(1);
        }
        self.frames[index] = pair;
    }

    pub fn digits(&self) -> [[Option<u8>; 2]; WIDTH] {
        let mut digits = [[None; 2]; WIDTH];
        for row in 0..2 {
            for end in 0..self.len {
                let state = self.frames[end][row];
                if state == State::Empty
                    || (end + 1 < self.len && self.frames[end + 1][row] == state)
                    || self.counts[end][row] < 4
                {
                    continue;
                }
                let mut count = self.counts[end][row];
                let mut cell = end;
                loop {
                    digits[cell][row] = Some((count % 10) as u8);
                    count /= 10;
                    if count == 0 || cell == 0 || self.frames[cell - 1][row] != state {
                        break;
                    }
                    cell -= 1;
                }
            }
        }
        digits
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

    #[test]
    fn labels_only_runs_of_four_or_more_and_moves_with_the_run_end() {
        let mut h = History::EMPTY;
        for _ in 0..3 {
            h.push([Stopped, Busy]);
        }
        assert_eq!(h.digits()[2][0], None);
        h.push([Stopped, Busy]);
        assert_eq!(h.digits()[3][0], Some(4));
        h.push([Active, Busy]);
        assert_eq!(h.digits()[3][0], Some(4));
        assert_eq!(h.digits()[4][1], Some(5));
        assert_eq!(h.digits()[3][1], None);
    }

    #[test]
    fn labels_eight_and_thirty_two_on_independent_rows() {
        let mut h = History::EMPTY;
        for _ in 0..8 {
            h.push([Busy, Hitstun]);
        }
        for _ in 8..32 {
            h.push([Ready, Hitstun]);
        }
        let digits = h.digits();
        assert_eq!(digits[7][0], Some(8));
        assert_eq!(digits[30][1], Some(3));
        assert_eq!(digits[31][1], Some(2));
        assert_eq!(digits[29][1], None);
    }

    #[test]
    fn keeps_full_run_length_after_scrolling_and_clears_old_digit() {
        let mut h = History::EMPTY;
        for _ in 0..75 {
            h.push([Busy, Ready]);
        }
        assert_eq!(h.digits()[58][0], Some(7));
        assert_eq!(h.digits()[59][0], Some(5));
        h.push([Busy, Ready]);
        assert_eq!(h.digits()[58][0], Some(7));
        assert_eq!(h.digits()[59][0], Some(6));
        h.push([Active, Hitstun]);
        assert_eq!(h.digits()[57][0], Some(7));
        assert_eq!(h.digits()[58][0], Some(6));
        assert_eq!(h.digits()[59][0], None);
    }

    #[test]
    fn labels_three_digits_across_the_hundred_frame_boundary() {
        let mut h = History::EMPTY;
        for _ in 0..99 {
            h.push([Hitstun, Ready]);
        }
        assert_eq!(h.digits()[58][0], Some(9));
        assert_eq!(h.digits()[59][0], Some(9));

        h.push([Hitstun, Ready]);
        assert_eq!(h.digits()[57][0], Some(1));
        assert_eq!(h.digits()[58][0], Some(0));
        assert_eq!(h.digits()[59][0], Some(0));

        for _ in 100..123 {
            h.push([Hitstun, Ready]);
        }
        assert_eq!(h.digits()[57][0], Some(1));
        assert_eq!(h.digits()[58][0], Some(2));
        assert_eq!(h.digits()[59][0], Some(3));
        h.push([Active, Ready]);
        assert_eq!(h.digits()[56][0], Some(1));
        assert_eq!(h.digits()[57][0], Some(2));
        assert_eq!(h.digits()[58][0], Some(3));
        assert_eq!(h.digits()[59][0], None);
    }
}
