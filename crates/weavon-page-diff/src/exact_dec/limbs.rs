use super::*;
pub(super) fn trim_limbs(limbs: &mut Vec<u32>) {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
}

pub(super) fn normalize_limbs(limbs: &mut Vec<u32>, scale: &mut i64) {
    trim_limbs(limbs);
    if limbs.is_empty() {
        *scale = 0;
        return;
    }
    while limbs.first() == Some(&0) {
        limbs.remove(0);
        *scale += 9;
    }
    while limbs[0].is_multiple_of(10) {
        div_small_in_place(limbs, 10);
        *scale += 1;
        trim_limbs(limbs);
    }
}

pub(super) fn div_small_in_place(limbs: &mut [u32], divisor: u64) {
    let mut rem = 0u64;
    for limb in limbs.iter_mut().rev() {
        let cur = rem * BASE + u64::from(*limb);
        *limb = (cur / divisor) as u32;
        rem = cur % divisor;
    }
}

pub(super) fn div_limbs_by_u64(limbs: &[u32], divisor: u64) -> (Vec<u32>, u64) {
    let mut out = vec![0u32; limbs.len()];
    let mut rem = 0u64;
    for i in (0..limbs.len()).rev() {
        let cur = rem * BASE + u64::from(limbs[i]);
        out[i] = (cur / divisor) as u32;
        rem = cur % divisor;
    }
    trim_limbs(&mut out);
    (out, rem)
}

pub(super) fn div_pow10_with_rem_flag(limbs: &[u32], k: u32) -> (Vec<u32>, bool) {
    let drop_limbs = (k / 9) as usize;
    let rem_pow = k % 9;
    if drop_limbs >= limbs.len() {
        return (Vec::new(), !limbs.is_empty());
    }
    let mut has_rem = limbs[..drop_limbs].iter().any(|&v| v != 0);
    let mut shifted = limbs[drop_limbs..].to_vec();
    if rem_pow > 0 {
        let factor = 10u64.pow(rem_pow);
        let (q, r) = div_limbs_by_u64(&shifted, factor);
        if r != 0 {
            has_rem = true;
        }
        shifted = q;
    }
    trim_limbs(&mut shifted);
    (shifted, has_rem)
}

pub(super) fn limbs_to_u64(limbs: &[u32]) -> Option<u64> {
    let mut acc = 0u64;
    for &limb in limbs.iter().rev() {
        acc = acc.checked_mul(BASE)?.checked_add(u64::from(limb))?;
    }
    Some(acc)
}

pub(super) fn shift_pow10(limbs: &[u32], pow: u32) -> Vec<u32> {
    if limbs.is_empty() || pow == 0 {
        return limbs.to_vec();
    }
    let whole_limbs = (pow / 9) as usize;
    let rem_pow = pow % 9;
    let factor = 10u64.pow(rem_pow);
    let mut out = Vec::with_capacity(whole_limbs + limbs.len() + 1);
    out.resize(whole_limbs, 0);
    let mut carry = 0u64;
    for &limb in limbs {
        let cur = u64::from(limb) * factor + carry;
        out.push((cur % BASE) as u32);
        carry = cur / BASE;
    }
    if carry > 0 {
        out.push(carry as u32);
    }
    trim_limbs(&mut out);
    out
}

pub(super) fn cmp_limbs(a: &[u32], b: &[u32]) -> Ordering {
    match a.len().cmp(&b.len()) {
        Ordering::Equal => {
            for (&x, &y) in a.iter().rev().zip(b.iter().rev()) {
                match x.cmp(&y) {
                    Ordering::Equal => {}
                    ord => return ord,
                }
            }
            Ordering::Equal
        }
        ord => ord,
    }
}

pub(super) fn add_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    let max_len = a.len().max(b.len());
    let mut out = Vec::with_capacity(max_len + 1);
    let mut carry = 0u64;
    for i in 0..max_len {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        let sum = u64::from(av) + u64::from(bv) + carry;
        out.push((sum % BASE) as u32);
        carry = sum / BASE;
    }
    if carry > 0 {
        out.push(carry as u32);
    }
    out
}

pub(super) fn sub_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for (i, &a_limb) in a.iter().enumerate() {
        let av = i64::from(a_limb);
        let bv = i64::from(b.get(i).copied().unwrap_or(0));
        let mut diff = av - bv - borrow;
        if diff < 0 {
            diff += BASE as i64;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out.push(diff as u32);
    }
    trim_limbs(&mut out);
    out
}
