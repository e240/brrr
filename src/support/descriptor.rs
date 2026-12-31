//! Read-only decoding of local line-encoded descriptors. Format reference:
//! https://github.com/dethrace-labs/dethrace/blob/main/tools/decode_datatxt.py
//! No game resource data is included.
const KEY: [u8;16] = [0x6c,0x1b,0x99,0x5f,0xb9,0xcd,0x5f,0x13,0xcb,0x04,0x20,0x0e,0x5e,0x1c,0xa1,0x0e];
const COMMENT: [u8;16] = [0x67,0xa8,0xd6,0x26,0xb6,0xdd,0x45,0x1b,0x32,0x7e,0x22,0x13,0x15,0xc2,0x94,0x37];
const DEMO: [u8;16] = [0x58,0x50,0x3a,0x76,0xcb,0xb6,0x85,0x65,0x15,0xcd,0x5b,0x07,0xb1,0x68,0xde,0x3a];

fn decode(bytes: &[u8], mode: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for row in bytes.split(|&b| b == b'\n') {
        let row = row.strip_suffix(b"\r").unwrap_or(row);
        if let Some(line) = row.strip_prefix(b"@") {
            let mut decoded = Vec::with_capacity(line.len());
            let mut key = if mode == 0 { &DEMO } else { &KEY };
            let mut offset = line.len() % 16;
            let tab = if mode == 2 { 0x80 } else { 0x9f };
            for &byte in line {
                if mode != 0 && decoded.ends_with(b"//") { key = &COMMENT; }
                let mut x = (if byte == b'\t' { tab } else { byte }).wrapping_sub(0x20);
                if mode == 2 {
                    if x & 0x80 == 0 { x ^= key[offset] & 0x7f; }
                } else { x = (x ^ key[offset]) & 0x7f; }
                x = x.wrapping_add(0x20);
                decoded.push(if x == tab { b'\t' } else { x });
                offset = (offset + 7) % 16;
            }
            out.extend(decoded);
        } else { out.extend_from_slice(row); }
        out.push(b'\n');
    }
    out
}

pub fn candidates(bytes: &[u8]) -> Vec<Vec<u8>> {
    if bytes.split(|&b| b == b'\n').any(|line| line.starts_with(b"@")) {
        vec![decode(bytes,2),decode(bytes,1),decode(bytes,0)]
    } else { vec![bytes.to_vec()] }
}

pub fn car_text(bytes: &[u8]) -> Option<String> {
    candidates(bytes).into_iter().map(|b| String::from_utf8_lossy(&b).into_owned())
        .find(|s| s.lines().any(|l| l.split("//").next().unwrap_or("").trim() == "START OF DRIVABLE STUFF"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_plain_text() {
        assert_eq!(candidates(b"test\r\n")[0],b"test\r\n");
    }
    #[test]
    fn decodes_known_synthetic_line() {
        assert_eq!(decode(&[64,120,86,50,153,112,143,41,67,107,33,112,98,152,124,34,91], 2), b"TEST.PIX // note\n");
    }
}
