pub(crate) const P: usize = 65535;

pub struct Tables {
    pub log: [u32; P + 1],
    pub exp: [u16; 4 * P + 1],
}

pub fn tables() -> &'static Tables {
    static T: Tables = {
        let mut log = [2 * P as u32; P + 1];
        let mut exp = [0; 4 * P + 1];
        let mut x = 1u16;
        let mut i = 0;
        while i < P {
            log[x as usize] = i as u32;
            exp[i] = x;
            exp[i + P] = x;
            i += 1;
            x = (x << 1) ^ ((x >> 15).wrapping_neg() & 0x100b);
        }
        Tables { log, exp }
    };
    &T
}
impl Tables {
    #[inline(always)]
    pub fn prod(&self, x: u16, y: u16) -> u16 {
        self.exp[(self.log[x as usize] + self.log[y as usize]) as usize]
    }
    pub fn inv(&self, x: u16) -> u16 {
        assert_ne!(x, 0);
        self.exp[P - self.log[x as usize] as usize]
    }
}
