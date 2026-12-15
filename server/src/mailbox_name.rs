// IMAP4rev1 mailbox names use modified UTF-7 until UTF8=ACCEPT is negotiated.
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};

pub fn encode(name: &str) -> String {
    let mut result = String::new();
    let mut buf = Vec::new();
    let flush = |buf: &mut Vec<u8>, result: &mut String| {
        if !buf.is_empty() {
            result.push('&');
            result.push_str(&STANDARD_NO_PAD.encode(&*buf).replace('/', ","));
            result.push('-');
            buf.clear();
        }
    };
    for ch in name.encode_utf16() {
        if (32..=126).contains(&ch) {
            flush(&mut buf, &mut result);
            result.push(ch as u8 as char);
            if ch == 38 {
                result.push('-')
            }
        } else {
            buf.extend(ch.to_be_bytes());
        }
    }
    flush(&mut buf, &mut result);
    result
}

pub fn decode(mut name: &str) -> Option<String> {
    let mut result = String::new();
    while let Some((prefix, rest)) = name.split_once('&') {
        result.push_str(prefix);
        let (shift, tail) = rest.split_once('-')?;
        if shift.is_empty() {
            result.push('&')
        } else {
            let data = STANDARD_NO_PAD.decode(shift.replace(',', "/")).ok()?;
            if data.len() % 2 != 0 {
                return None;
            }
            let units = data
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>();
            result.push_str(&String::from_utf16(&units).ok()?);
        }
        name = tail;
    }
    result.push_str(name);
    Some(result)
}
#[test]
fn names() {
    assert_eq!(encode("台北/日本語"), "&U,BTFw-/&ZeVnLIqe-");
    for name in ["Receipts & Bills", "📫/日本語", "INBOX", "Zoë"] {
        assert_eq!(decode(&encode(name)).as_deref(), Some(name));
    }
}
