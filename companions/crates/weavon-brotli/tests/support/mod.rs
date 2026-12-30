pub fn mixed() -> Vec<u8> {
    let mut bytes = Vec::new();
    for n in 0..16 {
        bytes.extend_from_slice(format!(
            "{n} 0 obj\n<< /Type /Page /Contents {} 0 R >>\nstream\nBT /F1 12 Tf ({n} and the world) Tj ET\nendstream\nendobj\n",
            n + 1
        ).as_bytes());
        bytes.extend_from_slice(
            "English 日本語 中文 한국어 العربية ∑ ∫ \\frac{π}{2} 水\n".as_bytes(),
        );
        bytes.extend_from_slice(
            b"https://www.example.com/ The information system, compression and data.\n",
        );
        bytes.extend(0..=n);
    }
    bytes
}

pub fn noise(n: usize) -> Vec<u8> {
    let mut state = 0x1bad_f00du32;
    (0..n)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

pub fn pages(count: usize) -> Vec<u8> {
    let mut data = Vec::new();
    for i in 0..count {
        data.extend_from_slice(format!(
            "q {} 0 0 {} {} {} cm /Image{} Do Q\nBT /F1 10 Tf {} {} Td (Chapter {} page {} of {}) Tj ET\n",
            i%19, i%41, i%630, i%875, i%23, i%53, i%761, i/400, i, count,
        ).as_bytes());
    }
    data
}

pub fn repeated() -> Vec<u8> {
    b"ABCD ABCD ABCD ABCD\n".repeat(64_000)
}

pub const CHAIN: &[u8] = b"BT /F0 12 Tf (nested filters) Tj ET\n";
