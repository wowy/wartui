//! MediaTek's WMT, the vendor protocol that switches a controller's Bluetooth function on and off,
//! as bytes. `adapter.rs` sends and reads them.
//!
//! A WMT command is an HCI command, [`OPCODE`], sent as any other. Its answer comes on a vendor
//! control-in that the host polls, not on the event endpoint, as btmtk reads it. Each answer is a
//! vendor event, `e4 LEN 02 OP DLEN_LO DLEN_HI FLAG …`. One read can hold two, and an answer can
//! belong to an earlier command, so a read is walked event by event and matched on `OP`.

/// The opcode every WMT command is sent under.
pub const OPCODE: u16 = 0xfc6f;

/// `FUNC_CTRL`, the operation that switches the Bluetooth function.
pub const OP_FUNC_CTRL: u8 = 0x06;

/// The vendor event that carries a WMT answer.
const EVENT_WMT: u8 = 0xe4;

/// `FUNC_CTRL` as a whole HCI command packet, switching the Bluetooth function `on` or off.
#[must_use]
pub fn func_ctrl(on: bool) -> [u8; 9] {
    let [low, high] = OPCODE.to_le_bytes();
    // The direction, the operation, the length that follows it, the flag and the state asked for.
    [low, high, 6, 0x01, OP_FUNC_CTRL, 0x02, 0x00, 0x00, u8::from(on)]
}

/// The controller refused a WMT command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the controller refused WMT operation {op:#04x} with flag {flag:#04x}")]
pub struct Refused {
    /// The operation.
    pub op: u8,
    /// The answer's flag, anything but 0.
    pub flag: u8,
}

/// The answer to `op` in `read`, one control-in's bytes, or `None` when it holds none.
#[must_use]
pub fn answer_to(op: u8, mut read: &[u8]) -> Option<Result<(), Refused>> {
    while let &[code, len, ref rest @ ..] = read {
        let (data, next) = rest.split_at_checked(usize::from(len))?;
        if let (EVENT_WMT, &[_, answered, _, _, flag, ..]) = (code, data)
            && answered == op
        {
            return Some(if flag == 0 { Ok(()) } else { Err(Refused { op, flag }) });
        }
        read = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the Pager's controller answers to `FUNC_CTRL`, on and off alike.
    const DONE: [u8; 7] = [0xe4, 0x05, 0x02, 0x06, 0x01, 0x00, 0x00];
    /// An answer to another operation, the patch query.
    const PATCH: [u8; 7] = [0xe4, 0x05, 0x02, 0x01, 0x01, 0x00, 0x02];

    #[test]
    fn wmt_func_ctrl_matches_captured_bytes_when_on_or_off() {
        assert_eq!(func_ctrl(true), [0x6f, 0xfc, 0x06, 0x01, 0x06, 0x02, 0x00, 0x00, 0x01]);
        assert_eq!(func_ctrl(false), [0x6f, 0xfc, 0x06, 0x01, 0x06, 0x02, 0x00, 0x00, 0x00]);
    }

    #[test]
    fn wmt_answer_succeeds_when_flag_is_zero() {
        assert_eq!(answer_to(OP_FUNC_CTRL, &DONE), Some(Ok(())));
    }

    #[test]
    fn wmt_answer_is_found_when_second_in_one_read() {
        assert_eq!(answer_to(OP_FUNC_CTRL, &[PATCH, DONE].concat()), Some(Ok(())));
    }

    #[test]
    fn wmt_answer_is_skipped_when_op_differs() {
        assert_eq!(answer_to(OP_FUNC_CTRL, &PATCH), None);
        // The same bytes under another event code are not an answer.
        let mut other = DONE;
        other[0] = 0xff;
        assert_eq!(answer_to(OP_FUNC_CTRL, &other), None);
    }

    #[test]
    fn wmt_answer_is_refusal_when_flag_is_set() {
        let mut refused = DONE;
        refused[6] = 0x01;
        assert_eq!(
            answer_to(OP_FUNC_CTRL, &refused),
            Some(Err(Refused { op: OP_FUNC_CTRL, flag: 0x01 }))
        );
    }

    #[test]
    fn wmt_answer_is_none_when_read_is_empty_or_cut_short() {
        for len in 0..DONE.len() {
            assert_eq!(answer_to(OP_FUNC_CTRL, &DONE[..len]), None, "{len}");
        }
    }
}
