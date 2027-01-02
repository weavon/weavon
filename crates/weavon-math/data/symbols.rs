//! Symbol data from the oracle results in `tests/oracle.tsv`.

use crate::class::Class::{self, *};

type Span = (u16, u16);

/// Rows of the symbol table. A row without an inline text has its MathML text.
macro_rules! symbols {
    ($(($name:tt, $class:path, $mathml:tt $(, $inline:tt)?);)*) => {
        [$(($name, $class, $mathml, symbols!(@inline $mathml $($inline)?))),*]
    };
    (@inline $mathml:tt) => { $mathml };
    (@inline $mathml:tt $inline:tt) => { $inline };
}

/// Tuples of two or three values.
macro_rules! rows {
    ($($first:tt $second:tt),*) => { [$(($first, $second)),*] };
    ($($first:tt $second:tt $third:tt),*) => { [$(($first, $second, $third)),*] };
}

const fn character(code: u32) -> char {
    let Some(c) = char::from_u32(code) else {
        unreachable!()
    };
    c
}

/// The pairs of runs of consecutive characters: the first plain character, the
/// first styled character, and the number of pairs.
const fn variant_chars<const N: usize>(runs: &[(u32, u32, u32)]) -> [(char, char); N] {
    let mut pairs = [('\0', '\0'); N];
    let (mut run, mut at, mut i) = (0, 0, 0);
    while i < N {
        let (plain, styled, count) = runs[run];
        pairs[i] = (character(plain + at), character(styled + at));
        i += 1;
        at += 1;
        if at == count {
            run += 1;
            at = 0;
        }
    }
    assert!(run == runs.len());
    pairs
}

/// The characters of runs with one class: the first character, the class, and
/// the number of characters.
const fn char_classes<const N: usize>(runs: &[(u32, Class, u32)]) -> [(char, Class); N] {
    let mut chars = [('\0', Ord); N];
    let (mut run, mut at, mut i) = (0, 0, 0);
    while i < N {
        let (first, class, count) = runs[run];
        chars[i] = (character(first + at), class);
        i += 1;
        at += 1;
        if at == count {
            run += 1;
            at = 0;
        }
    }
    assert!(run == runs.len());
    chars
}

/// The text of the packed symbol tables.
pub(crate) const SYMBOL_TEXT: &str = concat!(
    "leftrightsquigarrowLongleftrightarrowblacktrianglerightlongleftrightarrowblacktriangledo",
    "wnblacktriangleleftleftrightharpoonsrightleftharpoonssans-serif-italictwoheadrightarrowc",
    "irclearrowrightdownharpoonrightntrianglerighteqrightharpoondownrightrightarrowstwoheadle",
    "ftarrowvartrianglerightbigtriangledowncirclearrowleftcurvearrowrightdownharpoonleftlefth",
    "arpoondownleftrightarrowsnLeftrightarrowntrianglelefteqrightleftarrowsrightthreetimestex",
    "tasciicircumvartriangleleftLongrightarrowcurvearrowleftdashrightarrowdoublebarwedgedownd",
    "ownarrowshookrightarrowleftleftarrowsleftthreetimeslongrightarrowlooparrowrightrightarro",
    "wtailrightharpoonupsphericalangletextasciitildeupharpoonrightLongleftarrowbigtriangleupd",
    "ashleftarrowdivideontimesdouble-struckfallingdotseqhookleftarrowleftarrowtailleftharpoon",
    "uplongleftarrowlooparrowleftmeasuredanglesmallsetminustextbackslashupharpoonleftblackloz",
    "engebold-frakturmathsterlingrisingdotsequpvarepsilonvarsubsetneqRrightarrowUpdownarrowba",
    "ckepsilonblacksquarebold-italicbold-scriptcircledcirccircleddashcurlyeqpreccurlyeqsuccdi",
    "amondsuiteqslantlessnRightarrownrightarrowprecnapproxrestrictionsucccurlyeqsuccnapproxup",
    "downarrowLleftarrowcircledastcomplementcurlywedgeeqslantgtrgtreqqlesslessapproxlesseqqgt",
    "rlmoustachelongmapstonLeftarrownleftarrowprecapproxrmoustachesmallfrownsmallsmilesqsubse",
    "teqsqsupseteqsubsetneqqsuccapproxsupsetneqqupuparrowsupvarThetaupvarkappaupvarsigmaupvar",
    "thetavarUpsilonvarnothingDownarrowbackprimebacksimeqbigotimescenterdotcheckmarkgtrapprox",
    "gtreqlessheartsuitimpliedbylesseqgtrllbracketmonospacengeqslantnleqslantnparallelnsubset",
    "eqnsupseteqpitchforkrrbracketspadesuitsubseteqqsupseteqqthereforetrianglequpDigammaupEps",
    "ilonupOmicronupUpsilonupdigammaupepsilonupomicronupupsilonupvarbetavarLambdavarproptoCol",
    "oneqqapproxeqbigoplusbigsqcupbiguplusbigwedgeboxminusboxtimescircledRclubsuitcoloneqqcur",
    "lyveedoteqdotemptyseteqqcolongnapproxintercalllcornerlnapproxlrcornermedspacemultimappre",
    "cneqqprecnsimsuccneqqsuccnsimulcornerupLambdauplambdaupvarphiupvarrhourcornervarDeltavar",
    "GammavarOmegavarSigmaDiamondUparrowbecausebetweenbigcircbigodotbigstarboxplusddaggerdotp",
    "luseqcolongreatergtrlessimageofimpliesleadstolessdotlessgtrlesssimmaltesenaturalnearrown",
    "existsnpreceqnsucceqnwarrowpartialprecsimsearrowsuccsimswarrowupAlphaupDeltaupGammaupKap",
    "paupOmegaupSigmaupThetaupalphaupdeltaupgammaupkappaupomegaupsigmaupthetaupvarpiBumpeqSub",
    "setSupsetVvdasharccosarcsinarctanbigcapbigcupbigveebowtieboxdotbulletbumpeqcirceqcoprodd",
    "alethforallgtrdotgtrsimhslashiddotsiiiintlBracelbracelfloorlgroupliminflimsuplparenltime",
    "smodelsnVDashnVdashnvDashnvdashoiiintominusorigofoslashpoundsrBraceranglerbracerfloorrgr",
    "ouprparenrtimesupBetaupIotaupZetaupbetaupiotaupzetavarPhivarPsiveebar\u{2194}\u{FE0E}",
    "\u{21A9}\u{FE0E}Doteqalephamalgasympcdotpcdotsdashvdotsbdotscdotsmdotsoeqsimequivgimelgn",
    "eqqgnsimimathinftyjmathlVertlceilldotslneqqlnsimlvertnablancongnlessnotinnotnioiintrVert",
    "rceilrvertsharpsqcapunlhdunrhdupChiupEtaupPhiupPsiupRhoupTauupchiupetaupphiuppsiuprhoupt",
    "auvarPivarXi\u{2190}\u{338}\u{2192}\u{338}\u{21D2}\u{338}\u{21D4}\u{338}\u{223C}\u{338}",
    "\u{224D}\u{338}\u{2260}\u{338}\u{226A}\u{338}\u{22A2}\u{338}\u{22A8}\u{338}\u{22F0}",
    "\u{338}\u{27C2}\u{338}BbbkFinvGameJoinbethcoshcotheurofintflatgeqqgetshbarlandleqqlnotng",
    "trnmidointperpsinhtanhupMuupNuupPiupXiupmuupnuuppiupxi\u{1D55C}\u{1D6E4}\u{1D6E5}",
    "\u{1D6E9}\u{1D6EC}\u{1D6EF}\u{1D6F1}\u{1D6F4}\u{1D6F6}\u{1D6F7}\u{1D6F9}\u{1D6FA}",
    "\u{1D70D}\u{1D718}\u{1D71A}BoxCapCupLshRshargbotcscdegdetdimellexpgcdggghomiffkerloglorm",
    "axmhonegsecsumtopyen\u{2016}\u{2020}\u{2021}\u{2022}\u{2026}\u{2032}\u{2033}\u{2034}",
    "\u{2035}\u{2057}\u{205F}\u{20AC}\u{210F}\u{2111}\u{2113}\u{2118}\u{211C}\u{2127}\u{2132}",
    "\u{2135}\u{2136}\u{2137}\u{2138}\u{2141}\u{2191}\u{2193}\u{2195}\u{2196}\u{2197}\u{2198}",
    "\u{2199}\u{219A}\u{219B}\u{219E}\u{21A0}\u{21A2}\u{21A3}\u{21A6}\u{21AA}\u{21AB}\u{21AC}",
    "\u{21AD}\u{21AE}\u{21B0}\u{21B1}\u{21B6}\u{21B7}\u{21BA}\u{21BB}\u{21BC}\u{21BD}\u{21BE}",
    "\u{21BF}\u{21C0}\u{21C1}\u{21C2}\u{21C3}\u{21C4}\u{21C6}\u{21C7}\u{21C8}\u{21C9}\u{21CA}",
    "\u{21CB}\u{21CC}\u{21CD}\u{21CE}\u{21CF}\u{21D0}\u{21D1}\u{21D3}\u{21D5}\u{21DA}\u{21DB}",
    "\u{21DD}\u{21E0}\u{21E2}\u{2200}\u{2201}\u{2202}\u{2203}\u{2204}\u{2205}\u{2207}\u{2208}",
    "\u{2209}\u{220B}\u{220C}\u{220F}\u{2210}\u{2211}\u{2213}\u{2214}\u{2216}\u{2218}\u{221D}",
    "\u{221E}\u{2220}\u{2221}\u{2222}\u{2223}\u{2224}\u{2225}\u{2226}\u{2227}\u{2228}\u{2229}",
    "\u{222A}\u{222B}\u{222C}\u{222D}\u{222E}\u{222F}\u{2230}\u{2234}\u{2235}\u{223D}\u{2240}",
    "\u{2241}\u{2242}\u{2243}\u{2244}\u{2245}\u{2246}\u{2247}\u{2248}\u{2249}\u{224A}\u{224E}",
    "\u{224F}\u{2250}\u{2251}\u{2252}\u{2253}\u{2254}\u{2255}\u{2256}\u{2257}\u{225C}\u{2261}",
    "\u{2262}\u{2264}\u{2265}\u{2266}\u{2267}\u{2268}\u{2269}\u{226B}\u{226C}\u{226E}\u{226F}",
    "\u{2270}\u{2271}\u{2272}\u{2273}\u{2276}\u{2277}\u{227A}\u{227B}\u{227C}\u{227D}\u{227E}",
    "\u{227F}\u{2280}\u{2281}\u{2282}\u{2283}\u{2284}\u{2285}\u{2286}\u{2287}\u{2288}\u{2289}",
    "\u{228A}\u{228B}\u{228E}\u{228F}\u{2290}\u{2291}\u{2292}\u{2293}\u{2294}\u{2295}\u{2296}",
    "\u{2297}\u{2298}\u{2299}\u{229A}\u{229B}\u{229D}\u{229E}\u{229F}\u{22A0}\u{22A1}\u{22A3}",
    "\u{22A4}\u{22A5}\u{22A9}\u{22AA}\u{22AC}\u{22AD}\u{22AE}\u{22AF}\u{22B2}\u{22B3}\u{22B4}",
    "\u{22B5}\u{22B6}\u{22B7}\u{22B8}\u{22BA}\u{22BB}\u{22C0}\u{22C1}\u{22C2}\u{22C3}\u{22C4}",
    "\u{22C5}\u{22C6}\u{22C7}\u{22C8}\u{22C9}\u{22CA}\u{22CB}\u{22CC}\u{22CD}\u{22CE}\u{22CF}",
    "\u{22D0}\u{22D1}\u{22D2}\u{22D3}\u{22D4}\u{22D6}\u{22D7}\u{22D8}\u{22D9}\u{22DA}\u{22DB}",
    "\u{22DE}\u{22DF}\u{22E0}\u{22E1}\u{22E2}\u{22E6}\u{22E7}\u{22E8}\u{22E9}\u{22EA}\u{22EB}",
    "\u{22EC}\u{22ED}\u{22EE}\u{22EF}\u{22F1}\u{2300}\u{2305}\u{2306}\u{2308}\u{2309}\u{230A}",
    "\u{230B}\u{231C}\u{231D}\u{231E}\u{231F}\u{2322}\u{2323}\u{23B0}\u{23B1}\u{25A1}\u{25AB}",
    "\u{25B3}\u{25B4}\u{25B5}\u{25B8}\u{25BD}\u{25BE}\u{25BF}\u{25C2}\u{25C7}\u{25CA}\u{25CB}",
    "\u{25FC}\u{2605}\u{2660}\u{2661}\u{2662}\u{2663}\u{266D}\u{266E}\u{266F}\u{2713}\u{2720}",
    "\u{27E6}\u{27E7}\u{27E8}\u{27E9}\u{27EA}\u{27EB}\u{27EE}\u{27EF}\u{27F8}\u{27F9}\u{2933}",
    "\u{2983}\u{2984}\u{2A00}\u{2A01}\u{2A02}\u{2A04}\u{2A06}\u{2A0C}\u{2A0F}\u{2A74}\u{2A85}",
    "\u{2A86}\u{2A87}\u{2A88}\u{2A89}\u{2A8A}\u{2A8B}\u{2A8C}\u{2A95}\u{2A96}\u{2AB5}\u{2AB6}",
    "\u{2AB7}\u{2AB8}\u{2AB9}\u{2ABA}\u{2AC5}\u{2AC6}\u{2ACB}\u{2ACC}\u{2B1D}\u{2B27}AAAEImOE",
    "PrReaaae\u{A2}\u{A3}\u{A5}\u{AC}\u{AE}\u{B1}\u{B7}\u{C5}\u{C6}\u{D7}\u{D8}\u{DF}\u{E5}",
    "\u{E6}\u{F0}\u{F7}\u{F8}\u{131}\u{152}\u{153}\u{237}\u{391}\u{392}\u{393}\u{394}\u{395}",
    "\u{396}\u{397}\u{398}\u{399}\u{39A}\u{39B}\u{39C}\u{39D}\u{39E}\u{39F}\u{3A0}\u{3A1}",
    "\u{3A3}\u{3A4}\u{3A5}\u{3A6}\u{3A7}\u{3A8}\u{3A9}\u{3B1}\u{3B2}\u{3B3}\u{3B4}\u{3B5}",
    "\u{3B6}\u{3B7}\u{3B8}\u{3B9}\u{3BA}\u{3BB}\u{3BC}\u{3BD}\u{3BE}\u{3BF}\u{3C0}\u{3C1}",
    "\u{3C2}\u{3C3}\u{3C4}\u{3C5}\u{3C6}\u{3C7}\u{3C8}\u{3C9}\u{3D0}\u{3D1}\u{3D2}\u{3D5}",
    "\u{3D6}\u{3DC}\u{3DD}\u{3F0}\u{3F1}\u{3F4}\u{3F5}\u{3F6}()*:<=>[\\]^_{|}~",
    "bold-sans-serifsans-serif-bold-italic",
);

/// The rows of the symbol table, with spans of `SYMBOL_TEXT`.
pub(crate) static SYMBOLS: [(Span, Class, Span, Span); 596] = symbols![
    ((4313, 4315), Class::Text, (4343, 4345)); ((4315, 4317), Class::Text, (4345, 4347));
    ((2264, 2269), Class::IdentUpright, (4371, 4373)); ((3041, 3045), Class::Ident, (3161, 3165));
    ((2657, 2661), Class::IdentUpright, (4373, 4375)); ((3221, 3224), Class::Op, (4112, 4115));
    ((2367, 2373), Class::Rel, (3686, 3689)); ((3224, 3227), Class::Bin, (3992, 3995));
    ((2913, 2916), Class::IdentUpright, (4413, 4415)); ((1757, 1764), Class::Rel, (4244, 4247));
    ((1757, 1765), Class::Rel, (4244, 4247)); ((3227, 3230), Class::Bin, (3995, 3998));
    ((2016, 2021), Class::IdentUpright, (4377, 4379)); ((2045, 2052), Class::Op, (4142, 4145));
    ((2721, 2726), Class::Rel, (3695, 3698)); ((1433, 1442), Class::Rel, (3512, 3515));
    ((1669, 1676), Class::IdentUpright, (4379, 4381));
    ((2918, 2921), Class::IdentUpright, (4383, 4385)); ((3045, 3049), Class::Ord, (3356, 3359));
    ((3049, 3053), Class::Ord, (3371, 3374)); ((2024, 2029), Class::IdentUpright, (4375, 4377));
    ((4317, 4319), Class::Ord, (3341, 3344)); ((2663, 2667), Class::IdentUpright, (4387, 4389));
    ((3053, 3057), Class::Rel, (3962, 3965)); ((2285, 2290), Class::IdentUpright, (4389, 4391));
    ((1742, 1748), Class::IdentUpright, (4391, 4393)); ((1254, 1263), Class::Rel, (3506, 3509));
    ((378, 392), Class::Rel, (2996, 2999)); ((1153, 1163), Class::Rel, (3518, 3521));
    ((677, 690), Class::Rel, (3506, 3509)); ((19, 37), Class::Rel, (2996, 2999));
    ((467, 481), Class::Rel, (2991, 2994)); ((3230, 3233), Class::Rel, (3431, 3434));
    ((3131, 3133), Class::IdentUpright, (4393, 4395));
    ((3135, 3137), Class::IdentUpright, (4395, 4397)); ((1678, 1679), Class::Text, (4349, 4351));
    ((4319, 4321), Class::Text, (4365, 4367)); ((2032, 2037), Class::IdentUpright, (4417, 4419));
    ((1678, 1685), Class::IdentUpright, (4399, 4401));
    ((2694, 2697), Class::IdentUpright, (4411, 4413));
    ((2974, 2976), Class::IdentUpright, (4401, 4403)); ((4321, 4323), Class::Func, (4321, 4323));
    ((2700, 2703), Class::IdentUpright, (4415, 4417)); ((4323, 4325), Class::Ord, (3350, 3353));
    ((2933, 2936), Class::IdentUpright, (4403, 4405)); ((1077, 1087), Class::Rel, (2991, 2994));
    ((944, 955), Class::Rel, (3521, 3524)); ((3233, 3236), Class::Rel, (3434, 3437));
    ((2040, 2045), Class::IdentUpright, (4405, 4407)); ((2373, 2379), Class::Rel, (3986, 3989));
    ((2379, 2385), Class::Rel, (3989, 3992)); ((2938, 2941), Class::IdentUpright, (4407, 4409));
    ((1378, 1383), Class::IdentUpright, (4385, 4387)); ((2052, 2059), Class::Rel, (3509, 3512));
    ((955, 966), Class::Rel, (3515, 3518)); ((1416, 1423), Class::IdentUpright, (4409, 4411));
    ((2566, 2571), Class::Rel, (3893, 3896)); ((2817, 2821), Class::Close, (3302, 3305));
    ((2385, 2391), Class::Rel, (3896, 3899)); ((2979, 2981), Class::IdentUpright, (4397, 4399));
    ((2669, 2673), Class::IdentUpright, (4381, 4383)); ((4325, 4327), Class::Text, (4353, 4355));
    ((4327, 4329), Class::Text, (4355, 4357)); ((2726, 2731), Class::Ident, (3359, 3362));
    ((2313, 2318), Class::Ident, (4419, 4421)); ((2731, 2736), Class::Bin, (3569, 3572));
    ((45, 50), Class::Ord, (3593, 3596)); ((1103, 1109), Class::Rel, (3677, 3680));
    ((1765, 1773), Class::Rel, (3683, 3686)); ((2391, 2397), Class::Func, (2391, 2397));
    ((2397, 2403), Class::Func, (2397, 2403)); ((2403, 2409), Class::Func, (2403, 2409));
    ((3236, 3239), Class::Func, (3236, 3239)); ((1170, 1173), Class::Bin, (4495, 4496));
    ((2736, 2741), Class::Rel, (3006, 3009)); ((966, 977), Class::Ord, (4491, 4493));
    ((1442, 1451), Class::Ord, (3326, 3329)); ((1451, 1458), Class::Rel, (3650, 3653));
    ((1451, 1460), Class::Rel, (3977, 3980)); ((850, 859), Class::Bin, (4501, 4502));
    ((515, 523), Class::Bin, (4070, 4073)); ((2059, 2066), Class::Ord, (3647, 3650));
    ((1735, 1739), Class::Ident, (4421, 4423)); ((3057, 3061), Class::Ident, (3362, 3365));
    ((2066, 2073), Class::Rel, (3746, 3749)); ((2409, 2415), Class::Op, (3944, 3947));
    ((2073, 2080), Class::Bin, (4148, 4151)); ((2415, 2421), Class::Op, (3947, 3950));
    ((2080, 2087), Class::Op, (4223, 4226)); ((1773, 1781), Class::Op, (4226, 4229));
    ((1460, 1469), Class::Op, (4229, 4232)); ((1781, 1789), Class::Op, (4235, 4238));
    ((2087, 2094), Class::Ord, (4154, 4157)); ((287, 302), Class::Bin, (4130, 4133));
    ((690, 703), Class::Bin, (4118, 4121)); ((1789, 1797), Class::Op, (4232, 4235));
    ((2421, 2427), Class::Op, (3941, 3944)); ((1797, 1805), Class::Op, (3938, 3941));
    ((872, 884), Class::Ord, (4310, 4313)); ((977, 988), Class::Ord, (4151, 4154));
    ((37, 50), Class::Bin, (4121, 4124)); ((73, 90), Class::Bin, (4133, 4136));
    ((90, 107), Class::Bin, (4139, 4142)); ((37, 55), Class::Bin, (4127, 4130));
    ((3239, 3242), Class::Ord, (3890, 3893)); ((2427, 2433), Class::Rel, (3962, 3965));
    ((2433, 2439), Class::Bin, (3881, 3884)); ((1805, 1813), Class::Bin, (3875, 3878));
    ((2094, 2101), Class::Bin, (3872, 3875)); ((1813, 1821), Class::Bin, (3878, 3881));
    ((2439, 2445), Class::Bin, (3311, 3314)); ((2445, 2451), Class::Rel, (3689, 3692));
    ((1276, 1279), Class::Bin, (3620, 3623)); ((2741, 2745), Class::Bin, (3953, 3956));
    ((2741, 2746), Class::Bin, (4341, 4343)); ((2746, 2751), Class::Ord, (4061, 4064));
    ((1469, 1473), Class::Ord, (4329, 4331)); ((1469, 1478), Class::Ord, (4307, 4310));
    ((1478, 1487), Class::Ord, (4178, 4181)); ((2943, 2946), Class::Ident, (4463, 4465));
    ((175, 179), Class::Bin, (3584, 3587)); ((2451, 2457), Class::Rel, (3713, 3716));
    ((302, 317), Class::Ord, (3443, 3446)); ((175, 191), Class::Ord, (3446, 3449));
    ((1821, 1829), Class::Ord, (4337, 4339)); ((1163, 1173), Class::Bin, (3866, 3869));
    ((1010, 1021), Class::Bin, (3863, 3866)); ((1021, 1032), Class::Bin, (3869, 3872));
    ((1829, 1837), Class::Ord, (4166, 4169)); ((1837, 1842), Class::Punct, (4496, 4497));
    ((1837, 1844), Class::Rel, (3704, 3707)); ((1837, 1845), Class::Rel, (3704, 3707));
    ((1173, 1183), Class::Ord, (3536, 3539)); ((2852, 2856), Class::Rel, (3668, 3671));
    ((2457, 2463), Class::Op, (3569, 3572)); ((2394, 2397), Class::Func, (2394, 2397));
    ((3061, 3065), Class::Func, (3061, 3065)); ((3065, 3068), Class::Func, (3065, 3068));
    ((3065, 3069), Class::Func, (3065, 3069)); ((3242, 3245), Class::Func, (3242, 3245));
    ((1786, 1789), Class::Bin, (3623, 3626)); ((1032, 1043), Class::Rel, (4019, 4022));
    ((1043, 1054), Class::Rel, (4022, 4025)); ((1845, 1853), Class::Bin, (3980, 3983));
    ((1183, 1193), Class::Bin, (3983, 3986)); ((481, 495), Class::Rel, (3437, 3440));
    ((317, 332), Class::Rel, (3440, 3443)); ((2102, 2105), Class::Bin, (3305, 3308));
    ((2102, 2108), Class::Bin, (3305, 3308)); ((2463, 2469), Class::Ident, (3368, 3371));
    ((703, 716), Class::Ord, (3527, 3530)); ((495, 509), Class::Ord, (3530, 3533));
    ((2751, 2756), Class::Rel, (3884, 3887)); ((2101, 2105), Class::Bin, (3308, 3311));
    ((2101, 2108), Class::Bin, (3308, 3311)); ((2494, 2499), Class::Rel, (4064, 4067));
    ((3245, 3248), Class::Func, (3245, 3248)); ((2320, 2325), Class::Ident, (4425, 4427));
    ((3248, 3251), Class::Func, (3248, 3251)); ((1054, 1061), Class::Op, (3950, 3953));
    ((1054, 1065), Class::Ord, (4163, 4166)); ((1696, 1703), Class::Ident, (4481, 4483));
    ((3251, 3254), Class::Func, (3251, 3254)); ((716, 719), Class::Bin, (4359, 4361));
    ((716, 729), Class::Bin, (3959, 3962)); ((1853, 1858), Class::Rel, (3692, 3695));
    ((1853, 1861), Class::Rel, (3695, 3698)); ((2108, 2115), Class::Bin, (3578, 3581));
    ((749, 753), Class::Ord, (3314, 3317)); ((2756, 2761), Class::Ord, (4061, 4064));
    ((2761, 2766), Class::Ord, (3314, 3317)); ((2495, 2500), Class::Ord, (4061, 4064));
    ((2766, 2771), Class::Ord, (4061, 4064)); ((2771, 2776), Class::Ord, (3314, 3317));
    ((509, 523), Class::Bin, (4073, 4076)); ((527, 536), Class::Rel, (3377, 3380));
    ((523, 537), Class::Rel, (3488, 3491)); ((332, 347), Class::Rel, (3470, 3473));
    ((191, 207), Class::Rel, (3467, 3470)); ((3254, 3257), Class::Ident, (3344, 3347));
    ((1861, 1869), Class::Ord, (3548, 3551)); ((925, 932), Class::Ident, (4489, 4491));
    ((2449, 2455), Class::Rel, (3710, 3713)); ((2115, 2122), Class::Rel, (3707, 3710));
    ((1869, 1877), Class::Rel, (3707, 3710)); ((2776, 2781), Class::Rel, (3659, 3662));
    ((1193, 1203), Class::Rel, (4274, 4277)); ((1065, 1076), Class::Rel, (4271, 4274));
    ((2781, 2786), Class::Rel, (3719, 3722)); ((1380, 1383), Class::Ident, (4431, 4433));
    ((2466, 2469), Class::Ident, (4357, 4359)); ((3069, 3073), Class::Ord, (3335, 3338));
    ((2200, 2206), Class::Op, (3542, 3545)); ((3257, 3260), Class::Func, (3257, 3260));
    ((742, 755), Class::Rel, (3698, 3701)); ((3073, 3077), Class::Op, (4241, 4244));
    ((3077, 3081), Class::Ord, (4169, 4172)); ((2469, 2475), Class::Op, (3533, 3536));
    ((1298, 1303), Class::Rel, (4100, 4103)); ((1662, 1667), Class::Ident, (4423, 4425));
    ((3260, 3263), Class::Func, (3260, 3263)); ((521, 523), Class::Rel, (3728, 3731));
    ((1551, 1554), Class::Rel, (3728, 3731)); ((3081, 3085), Class::Rel, (3734, 3737));
    ((1551, 1559), Class::Rel, (3728, 3731)); ((3085, 3089), Class::Rel, (2981, 2984));
    ((2104, 2106), Class::Rel, (3743, 3746)); ((3263, 3266), Class::Rel, (4010, 4013));
    ((2786, 2791), Class::Ident, (3365, 3368)); ((1877, 1885), Class::Rel, (4262, 4265));
    ((2791, 2795), Class::Rel, (4256, 4259)); ((2791, 2796), Class::Rel, (3740, 3743));
    ((2796, 2801), Class::Rel, (4037, 4040)); ((2122, 2129), Class::Rel, (4499, 4500));
    ((289, 291), Class::Rel, (4499, 4500)); ((1487, 1496), Class::Rel, (4250, 4253));
    ((2475, 2481), Class::Rel, (4004, 4007)); ((1496, 1505), Class::Rel, (4016, 4019));
    ((1203, 1213), Class::Rel, (4268, 4271)); ((2129, 2136), Class::Rel, (3770, 3773));
    ((2481, 2487), Class::Rel, (3764, 3767)); ((3089, 3093), Class::Ord, (3338, 3341));
    ((1505, 1514), Class::Ord, (4160, 4163)); ((3266, 3269), Class::Func, (3266, 3269));
    ((755, 768), Class::Rel, (2715, 2718), (2715, 2721)); ((537, 551), Class::Rel, (3416, 3419));
    ((2487, 2493), Class::Ident, (3338, 3341)); ((2493, 2499), Class::Rel, (3031, 3034));
    ((3269, 3272), Class::Rel, (2996, 2999)); ((2499, 2505), Class::Op, (4238, 4241));
    ((2500, 2505), Class::Op, (3632, 3635)); ((2501, 2505), Class::Op, (3629, 3632));
    ((2136, 2143), Class::Rel, (3926, 3929)); ((2801, 2806), Class::Ident, (4363, 4365));
    ((1514, 1523), Class::Rel, (4208, 4211)); ((2143, 2150), Class::Rel, (4211, 4214));
    ((746, 748), Class::Rel, (3554, 3557)); ((2532, 2535), Class::Func, (2532, 2535));
    ((2806, 2811), Class::Ord, (3590, 3593)); ((1885, 1888), Class::Op, (3626, 3629));
    ((1885, 1893), Class::Bin, (3932, 3935)); ((2681, 2685), Class::Ident, (4435, 4437));
    ((2811, 2816), Class::Ident, (4369, 4371)); ((1388, 1393), Class::Ident, (4437, 4439));
    ((3272, 3275), Class::Func, (3272, 3275)); ((2505, 2511), Class::Open, (4217, 4220));
    ((2816, 2821), Class::Open, (3302, 3305)); ((1983, 1989), Class::Ident, (4439, 4441));
    ((3093, 3097), Class::Bin, (3614, 3617)); ((643, 647), Class::Open, (4196, 4199));
    ((643, 649), Class::Open, (4190, 4193)); ((2511, 2517), Class::Open, (4505, 4506));
    ((1533, 1539), Class::Open, (4500, 4501)); ((2821, 2826), Class::Open, (4076, 4079));
    ((2826, 2831), Class::Ord, (3314, 3317)); ((0, 2), Class::Rel, (3725, 3728));
    ((2150, 2157), Class::Rel, (4214, 4217)); ((262, 271), Class::Rel, (2981, 2984));
    ((768, 781), Class::Rel, (3407, 3410)); ((347, 362), Class::Rel, (3452, 3455));
    ((781, 794), Class::Rel, (3449, 3452)); ((551, 565), Class::Rel, (3479, 3482));
    ((23, 37), Class::Rel, (2709, 2712), (2709, 2715)); ((362, 377), Class::Rel, (3476, 3479));
    ((107, 124), Class::Rel, (3491, 3494)); ((0, 19), Class::Rel, (3425, 3428));
    ((565, 579), Class::Bin, (3971, 3974)); ((1560, 1563), Class::Rel, (3725, 3728));
    ((3097, 3101), Class::Rel, (3731, 3734)); ((1560, 1568), Class::Rel, (3725, 3728));
    ((1072, 1076), Class::Rel, (4497, 4498)); ((1213, 1223), Class::Rel, (4247, 4250));
    ((2157, 2164), Class::Rel, (4001, 4004)); ((1523, 1532), Class::Rel, (4013, 4016));
    ((1223, 1233), Class::Rel, (4265, 4268)); ((2164, 2171), Class::Rel, (3767, 3770));
    ((2171, 2178), Class::Rel, (3761, 3764)); ((2517, 2523), Class::Open, (4082, 4085));
    ((2474, 2476), Class::Func, (2474, 2476)); ((2523, 2529), Class::Open, (4202, 4205));
    ((2903, 2906), Class::Bin, (3911, 3914)); ((2529, 2532), Class::Func, (2529, 2532));
    ((2529, 2535), Class::Func, (2529, 2535)); ((2535, 2541), Class::Func, (2535, 2541));
    ((744, 746), Class::Rel, (3016, 3019)); ((1532, 1541), Class::Open, (4184, 4187));
    ((1893, 1901), Class::Open, (4094, 4097)); ((1892, 1895), Class::Rel, (4007, 4010));
    ((1233, 1243), Class::Ord, (4106, 4109)); ((1576, 1578), Class::Func, (1576, 1578));
    ((1901, 1909), Class::Rel, (4259, 4262)); ((2831, 2835), Class::Rel, (4253, 4256));
    ((2831, 2836), Class::Rel, (3737, 3740)); ((3101, 3105), Class::Ord, (4335, 4337));
    ((2836, 2841), Class::Rel, (4034, 4037)); ((3275, 3278), Class::Func, (3275, 3278));
    ((794, 807), Class::Rel, (2981, 2984)); ((55, 73), Class::Rel, (2709, 2712), (2709, 2715));
    ((1243, 1253), Class::Rel, (3413, 3416)); ((579, 593), Class::Rel, (2986, 2989));
    ((807, 820), Class::Rel, (3419, 3422)); ((593, 607), Class::Rel, (3422, 3425));
    ((3278, 3281), Class::Bin, (3617, 3620)); ((877, 884), Class::Op, (4145, 4148));
    ((2541, 2547), Class::Open, (4493, 4494)); ((1909, 1917), Class::Close, (4097, 4100));
    ((1927, 1929), Class::Rel, (4497, 4498)); ((2547, 2553), Class::Bin, (3965, 3968));
    ((2841, 2846), Class::Open, (4506, 4507)); ((2178, 2185), Class::Ord, (4181, 4184));
    ((1247, 1253), Class::Rel, (3413, 3416)); ((896, 908), Class::Ord, (4331, 4333));
    ((3281, 3284), Class::Func, (3281, 3284)); ((820, 833), Class::Ord, (3596, 3599));
    ((1917, 1925), Class::Ord, (3332, 3335)); ((3284, 3287), Class::Ord, (3353, 3356));
    ((3110, 3113), Class::Bin, (3602, 3605)); ((841, 844), Class::Func, (841, 844));
    ((2553, 2559), Class::Rel, (3026, 3029)); ((1175, 1177), Class::Bin, (3575, 3578));
    ((1925, 1927), Class::Ident, (4441, 4443)); ((1925, 1933), Class::Rel, (3929, 3932));
    ((1253, 1263), Class::Rel, (3497, 3500)); ((377, 392), Class::Rel, (3500, 3503));
    ((1076, 1087), Class::Rel, (3503, 3506)); ((2559, 2565), Class::Rel, (3908, 3911));
    ((2565, 2571), Class::Rel, (3905, 3908)); ((2846, 2851), Class::Ord, (3551, 3554));
    ((2185, 2192), Class::Ord, (4172, 4175)); ((2851, 2856), Class::Rel, (3674, 3677));
    ((941, 943), Class::Rel, (3011, 3014)); ((2192, 2199), Class::Rel, (3386, 3389));
    ((3287, 3290), Class::Op, (4335, 4337)); ((941, 944), Class::Rel, (3011, 3014));
    ((2199, 2206), Class::Ord, (3545, 3548)); ((1550, 1554), Class::Rel, (3758, 3761));
    ((1550, 1559), Class::Rel, (3758, 3761)); ((3105, 3109), Class::Rel, (3752, 3755));
    ((2869, 2871), Class::Rel, (3560, 3563)); ((1263, 1273), Class::Rel, (3395, 3398));
    ((361, 376), Class::Rel, (3428, 3431)); ((1559, 1563), Class::Rel, (3755, 3758));
    ((1559, 1568), Class::Rel, (3755, 3758)); ((2856, 2861), Class::Rel, (3749, 3752));
    ((3109, 3113), Class::Rel, (3605, 3608)); ((2861, 2866), Class::Rel, (3557, 3560));
    ((2866, 2871), Class::Rel, (3563, 3566)); ((1568, 1577), Class::Rel, (3611, 3614));
    ((2206, 2211), Class::Rel, (3791, 3794)); ((2206, 2213), Class::Rel, (4025, 4028));
    ((1087, 1098), Class::Rel, (3398, 3401)); ((1945, 1949), Class::Rel, (3656, 3659));
    ((1577, 1586), Class::Rel, (3815, 3818)); ((1119, 1124), Class::Rel, (3794, 3797));
    ((2213, 2220), Class::Rel, (4028, 4031)); ((1586, 1595), Class::Rel, (3818, 3821));
    ((392, 405), Class::Rel, (4046, 4049)); ((392, 407), Class::Rel, (4052, 4055));
    ((207, 221), Class::Rel, (4049, 4052)); ((207, 223), Class::Rel, (4055, 4058));
    ((632, 634), Class::Ident, (4443, 4445)); ((2571, 2577), Class::Rel, (3902, 3905));
    ((2577, 2583), Class::Rel, (3899, 3902)); ((2220, 2227), Class::Rel, (3383, 3386));
    ((17, 18), Class::Text, (4361, 4363)); ((2083, 2087), Class::Bin, (3860, 3863));
    ((2775, 2777), Class::Text, (4367, 4369)); ((2583, 2589), Class::Op, (3641, 3644));
    ((2871, 2876), Class::Op, (3638, 3641)); ((3113, 3117), Class::Op, (3635, 3638));
    ((2341, 2346), Class::Ident, (4467, 4469)); ((1714, 1721), Class::Ident, (4447, 4449));
    ((2589, 2595), Class::Bin, (3851, 3854)); ((1776, 1781), Class::Bin, (3848, 3851));
    ((2595, 2601), Class::Rel, (3923, 3926)); ((2601, 2607), Class::Bin, (3857, 3860));
    ((1463, 1469), Class::Bin, (3854, 3857)); ((1300, 1304), Class::Rel, (3560, 3563));
    ((1569, 1577), Class::Rel, (3608, 3611)); ((2227, 2234), Class::Ord, (3539, 3542));
    ((3117, 3121), Class::Rel, (3036, 3039)); ((1994, 1997), Class::Ident, (4475, 4477));
    ((1595, 1597), Class::Ident, (4449, 4451)); ((1595, 1604), Class::Rel, (3998, 4001));
    ((3146, 3148), Class::Bin, (4339, 4341)); ((2607, 2613), Class::Ord, (4331, 4333));
    ((1039, 1043), Class::Rel, (3773, 3776)); ((1273, 1283), Class::Rel, (4283, 4286));
    ((1039, 1050), Class::Rel, (3779, 3782)); ((2207, 2213), Class::Rel, (3779, 3782));
    ((1098, 1109), Class::Rel, (4289, 4292)); ((1933, 1941), Class::Rel, (4277, 4280));
    ((1941, 1949), Class::Rel, (4040, 4043)); ((2234, 2241), Class::Rel, (3785, 3788));
    ((1446, 1451), Class::Ord, (3317, 3320)); ((2459, 2463), Class::Op, (3566, 3569));
    ((1751, 1757), Class::Rel, (3587, 3590)); ((926, 929), Class::Ident, (4465, 4467));
    ((2613, 2619), Class::Close, (4220, 4223)); ((2876, 2881), Class::Close, (3302, 3305));
    ((2619, 2623), Class::Close, (4199, 4202)); ((2619, 2625), Class::Close, (4193, 4196));
    ((2625, 2631), Class::Close, (4507, 4508)); ((1605, 1611), Class::Close, (4502, 4503));
    ((2881, 2886), Class::Close, (4079, 4082)); ((1109, 1120), Class::Rel, (3455, 3458));
    ((2631, 2637), Class::Close, (4085, 4088)); ((2637, 2643), Class::Close, (4205, 4208));
    ((2908, 2911), Class::Bin, (3914, 3917)); ((2002, 2005), Class::Ident, (4451, 4453));
    ((27, 37), Class::Rel, (2986, 2989)); ((607, 621), Class::Rel, (3410, 3413));
    ((223, 239), Class::Rel, (3464, 3467)); ((621, 635), Class::Rel, (3461, 3464));
    ((407, 422), Class::Rel, (3473, 3476)); ((124, 141), Class::Rel, (3494, 3497));
    ((239, 255), Class::Rel, (3485, 3488)); ((4, 19), Class::Rel, (3524, 3527));
    ((422, 437), Class::Bin, (3974, 3977)); ((908, 920), Class::Rel, (3701, 3704));
    ((1283, 1293), Class::Ord, (4109, 4112)); ((2643, 2649), Class::Close, (4494, 4495));
    ((1604, 1613), Class::Close, (4187, 4190)); ((2649, 2655), Class::Bin, (3968, 3971));
    ((2886, 2891), Class::Close, (4506, 4507)); ((2241, 2248), Class::Rel, (3389, 3392));
    ((3290, 3293), Class::Func, (3290, 3293)); ((838, 846), Class::Bin, (3581, 3584));
    ((2891, 2896), Class::Ord, (4175, 4178)); ((1398, 1403), Class::Ident, (4455, 4457));
    ((1455, 1458), Class::Rel, (3001, 3004)); ((1455, 1460), Class::Rel, (3662, 3665));
    ((910, 913), Class::Func, (910, 913)); ((3121, 3125), Class::Func, (3121, 3125));
    ((1293, 1303), Class::Rel, (4100, 4103)); ((833, 846), Class::Bin, (3581, 3584));
    ((1303, 1313), Class::Rel, (4103, 4106)); ((1308, 1313), Class::Rel, (4103, 4106));
    ((1613, 1622), Class::Ord, (4157, 4160)); ((635, 649), Class::Ord, (3599, 3602));
    ((2896, 2901), Class::Bin, (3842, 3845)); ((1784, 1789), Class::Bin, (3845, 3848));
    ((1313, 1321), Class::Rel, (3830, 3833)); ((1313, 1323), Class::Rel, (3836, 3839));
    ((1323, 1331), Class::Rel, (3833, 3836)); ((1323, 1333), Class::Rel, (3839, 3842));
    ((982, 988), Class::Ord, (4115, 4118)); ((140, 142), Class::Text, (4351, 4353));
    ((2090, 2094), Class::Bin, (3956, 3959)); ((935, 941), Class::Rel, (3797, 3800));
    ((1315, 1323), Class::Rel, (3809, 3812)); ((1622, 1631), Class::Rel, (4295, 4298));
    ((935, 944), Class::Rel, (3821, 3824)); ((1333, 1343), Class::Rel, (4301, 4304));
    ((1050, 1054), Class::Rel, (3776, 3779)); ((1343, 1353), Class::Rel, (4286, 4289));
    ((1120, 1131), Class::Rel, (3782, 3785)); ((2214, 2220), Class::Rel, (3782, 3785));
    ((1131, 1142), Class::Rel, (4292, 4295)); ((1949, 1957), Class::Rel, (4280, 4283));
    ((1957, 1965), Class::Rel, (4043, 4046)); ((2248, 2255), Class::Rel, (3788, 3791));
    ((3293, 3296), Class::Op, (3572, 3575)); ((1325, 1328), Class::Func, (1325, 1328));
    ((1325, 1331), Class::Rel, (3800, 3803)); ((1325, 1333), Class::Rel, (3812, 3815));
    ((1631, 1640), Class::Rel, (4298, 4301)); ((1353, 1362), Class::Rel, (3824, 3827));
    ((1353, 1363), Class::Rel, (4304, 4307)); ((2255, 2262), Class::Rel, (3392, 3395));
    ((2406, 2409), Class::Func, (2406, 2409)); ((3125, 3129), Class::Func, (3125, 3129));
    ((1381, 1384), Class::Ident, (4457, 4459)); ((437, 452), Class::Text, (4503, 4504));
    ((649, 663), Class::Text, (4508, 4509)); ((846, 859), Class::Text, (4501, 4502));
    ((1640, 1649), Class::Punct, (3644, 3647)); ((1408, 1413), Class::Ident, (4433, 4435));
    ((432, 437), Class::Bin, (4347, 4349)); ((1251, 1253), Class::Rel, (2986, 2989));
    ((3296, 3299), Class::Ord, (3887, 3890)); ((42, 50), Class::Ord, (4118, 4121));
    ((78, 90), Class::Bin, (4136, 4139)); ((95, 107), Class::Bin, (3911, 3914));
    ((393, 407), Class::Rel, (3917, 3920)); ((1649, 1658), Class::Rel, (3716, 3719));
    ((42, 55), Class::Bin, (3914, 3917)); ((208, 223), Class::Rel, (3920, 3923));
    ((255, 271), Class::Rel, (3401, 3404)); ((158, 175), Class::Rel, (3404, 3407));
    ((1965, 1973), Class::Open, (4088, 4091)); ((2901, 2906), Class::Bin, (3917, 3920));
    ((2906, 2911), Class::Bin, (3920, 3923)); ((2262, 2269), Class::IdentUpright, (4371, 4373));
    ((2655, 2661), Class::IdentUpright, (4373, 4375));
    ((2911, 2916), Class::IdentUpright, (4413, 4415));
    ((2269, 2276), Class::IdentUpright, (4377, 4379)); ((1658, 1667), Class::Ident, (4479, 4481));
    ((1667, 1676), Class::IdentUpright, (4379, 4381));
    ((2916, 2921), Class::IdentUpright, (4383, 4385));
    ((2276, 2283), Class::IdentUpright, (4375, 4377));
    ((2661, 2667), Class::IdentUpright, (4387, 4389));
    ((2283, 2290), Class::IdentUpright, (4389, 4391));
    ((1973, 1981), Class::IdentUpright, (4391, 4393));
    ((3129, 3133), Class::IdentUpright, (4393, 4395));
    ((3133, 3137), Class::IdentUpright, (4395, 4397));
    ((2290, 2297), Class::IdentUpright, (4417, 4419));
    ((1676, 1685), Class::IdentUpright, (4399, 4401));
    ((2921, 2926), Class::IdentUpright, (4411, 4413));
    ((3137, 3141), Class::IdentUpright, (4401, 4403));
    ((2926, 2931), Class::IdentUpright, (4415, 4417));
    ((2931, 2936), Class::IdentUpright, (4403, 4405));
    ((2297, 2304), Class::IdentUpright, (4405, 4407));
    ((2936, 2941), Class::IdentUpright, (4407, 4409));
    ((2304, 2311), Class::IdentUpright, (4385, 4387)); ((1685, 1694), Class::Ident, (4473, 4475));
    ((3141, 3145), Class::IdentUpright, (4397, 4399));
    ((2667, 2673), Class::IdentUpright, (4381, 4383)); ((2311, 2318), Class::Ident, (4419, 4421));
    ((1365, 1372), Class::Rel, (3374, 3377)); ((2673, 2679), Class::Ident, (4421, 4423));
    ((2941, 2946), Class::Ident, (4463, 4465)); ((2318, 2325), Class::Ident, (4425, 4427));
    ((1694, 1703), Class::Ident, (4481, 4483)); ((1142, 1153), Class::Rel, (3380, 3383));
    ((1703, 1712), Class::Ident, (4427, 4429)); ((2946, 2951), Class::Ident, (4431, 4433));
    ((2325, 2332), Class::Ident, (4423, 4425)); ((859, 872), Class::Rel, (3458, 3461));
    ((663, 677), Class::Rel, (3455, 3458)); ((2679, 2685), Class::Ident, (4435, 4437));
    ((2332, 2339), Class::Ident, (4437, 4439)); ((1981, 1989), Class::Ident, (4439, 4441));
    ((1792, 1797), Class::Bin, (3827, 3830)); ((3145, 3149), Class::Ident, (4441, 4443));
    ((3149, 3153), Class::Ident, (4443, 4445)); ((2339, 2346), Class::Ident, (4467, 4469));
    ((1712, 1721), Class::Ident, (4447, 4449)); ((2951, 2956), Class::Ident, (4475, 4477));
    ((3153, 3157), Class::Ident, (4449, 4451)); ((2956, 2961), Class::Ident, (4465, 4467));
    ((2961, 2966), Class::Ident, (4451, 4453)); ((2346, 2353), Class::Ident, (4455, 4457));
    ((1723, 1730), Class::Ident, (4459, 4461)); ((2966, 2971), Class::Ident, (4457, 4459));
    ((2353, 2360), Class::Ident, (4433, 4435)); ((1363, 1373), Class::Rel, (3482, 3485));
    ((1721, 1730), Class::Ident, (4459, 4461)); ((1373, 1383), Class::Ident, (4487, 4489));
    ((1730, 1739), Class::Ident, (4469, 4471)); ((920, 932), Class::Ident, (4489, 4491));
    ((1383, 1393), Class::Ident, (4483, 4485)); ((1989, 1997), Class::Ident, (4461, 4463));
    ((2360, 2367), Class::Ident, (4477, 4479)); ((1997, 2005), Class::Ident, (4485, 4487));
    ((1393, 1403), Class::Ident, (4453, 4455)); ((1403, 1413), Class::Ident, (4471, 4473));
    ((3157, 3161), Class::Ident, (4445, 4447)); ((2685, 2691), Class::Ident, (4429, 4431));
    ((2005, 2013), Class::Close, (4091, 4094)); ((2572, 2577), Class::Rel, (3026, 3029));
    ((2013, 2021), Class::Ident, (3169, 3173)); ((2021, 2029), Class::Ident, (3165, 3169));
    ((1739, 1748), Class::Ident, (3177, 3181)); ((2029, 2037), Class::Ident, (3205, 3209));
    ((2691, 2697), Class::Ident, (3197, 3201)); ((2971, 2976), Class::Ident, (3185, 3189));
    ((2697, 2703), Class::Ident, (3201, 3205)); ((2037, 2045), Class::Ident, (3189, 3193));
    ((1375, 1383), Class::Ident, (3173, 3177)); ((1413, 1423), Class::Ident, (3193, 3197));
    ((2976, 2981), Class::Ident, (3181, 3185)); ((922, 932), Class::Ident, (4427, 4429));
    ((1385, 1393), Class::Ident, (3213, 3217)); ((1423, 1433), Class::Ord, (3548, 3551));
    ((1991, 1997), Class::Ident, (4461, 4463)); ((2362, 2367), Class::Ident, (4477, 4479));
    ((1748, 1757), Class::Rel, (3587, 3590)); ((1999, 2005), Class::Ident, (3217, 3221));
    ((1395, 1403), Class::Ident, (3209, 3213)); ((932, 944), Class::Rel, (3821, 3824));
    ((1405, 1413), Class::Ident, (4471, 4473)); ((271, 282), Class::Bin, (4124, 4127));
    ((452, 467), Class::Rel, (3911, 3914)); ((271, 287), Class::Rel, (3914, 3917));
    ((2386, 2391), Class::Rel, (3021, 3024)); ((2755, 2760), Class::Ord, (4058, 4061));
    ((1850, 1853), Class::Bin, (3617, 3620)); ((2703, 2709), Class::Bin, (3935, 3938));
    ((2842, 2846), Class::Close, (4506, 4507)); ((518, 523), Class::Bin, (3614, 3617));
    ((1097, 1099), Class::Ord, (3347, 3350)); ((185, 187), Class::Ord, (3653, 3656));
    ((1884, 1886), Class::Ident, (4445, 4447)); ((3299, 3302), Class::Ord, (4333, 4335));
    ((2687, 2691), Class::Ident, (4429, 4431));
];

/// The flat `(plain, styled)` pairs of all `mathvariant` alphabets.
pub(crate) static VARIANT_CHARS: [(char, char); 1017] = variant_chars(&rows! {
    0x30 0x1d7ce 10, 0x41 0x1d400 26, 0x61 0x1d41a 26, 0x391 0x1d6a8 17, 0x3a3 0x1d6ba 7,
    0x3b1 0x1d6c2 25, 0x3d1 0x1d6dd 1, 0x3d5 0x1d6df 1, 0x3d6 0x1d6e1 1, 0x3dc 0x1d7ca 2,
    0x3f0 0x1d6de 1, 0x3f1 0x1d6e0 1, 0x3f4 0x1d6b9 1, 0x3f5 0x1d6dc 1, 0x2202 0x1d6db 1,
    0x2207 0x1d6c1 1, 0x41 0x1d56c 26, 0x61 0x1d586 26, 0x41 0x1d468 26, 0x61 0x1d482 26,
    0x391 0x1d71c 17, 0x3a3 0x1d72e 7, 0x3b1 0x1d736 17, 0x3c3 0x1d748 7, 0x3d1 0x1d751 1,
    0x3d5 0x1d753 1, 0x3d6 0x1d755 1, 0x3f5 0x1d750 1, 0x2202 0x1d74f 1, 0x2207 0x1d735 1,
    0x30 0x1d7ec 10, 0x41 0x1d5d4 26, 0x61 0x1d5ee 26, 0x391 0x1d756 17, 0x3a3 0x1d768 7,
    0x3b1 0x1d770 25, 0x3d1 0x1d78b 1, 0x3d5 0x1d78d 1, 0x3d6 0x1d78f 1, 0x3f0 0x1d78c 1,
    0x3f1 0x1d78e 1, 0x3f4 0x1d767 1, 0x3f5 0x1d78a 1, 0x2202 0x1d789 1, 0x2207 0x1d76f 1,
    0x41 0x1d4d0 26, 0x61 0x1d4ea 26, 0x30 0x1d7d8 10, 0x41 0x1d538 2, 0x43 0x2102 1,
    0x44 0x1d53b 4, 0x48 0x210d 1, 0x49 0x1d540 5, 0x4e 0x2115 1, 0x4f 0x1d546 1, 0x50 0x2119 2,
    0x52 0x211d 1, 0x53 0x1d54a 7, 0x5a 0x2124 1, 0x61 0x1d552 26, 0x393 0x213e 1, 0x3a0 0x213f 1,
    0x3b3 0x213d 1, 0x3c0 0x213c 1, 0x2211 0x2140 1, 0x41 0x1d504 2, 0x43 0x212d 1, 0x44 0x1d507 4,
    0x48 0x210c 1, 0x49 0x2111 1, 0x4a 0x1d50d 8, 0x52 0x211c 1, 0x53 0x1d516 7, 0x5a 0x2128 1,
    0x61 0x1d51e 26, 0x41 0x1d434 26, 0x61 0x1d44e 7, 0x68 0x210e 1, 0x69 0x1d456 18,
    0x131 0x1d6a4 1, 0x237 0x1d6a5 1, 0x391 0x1d6e2 17, 0x3a3 0x1d6f4 7, 0x3b1 0x1d6fc 17,
    0x3c3 0x1d70e 7, 0x3d1 0x1d717 1, 0x3d5 0x1d719 1, 0x3d6 0x1d71b 1, 0x3f5 0x1d716 1,
    0x2202 0x1d715 1, 0x2207 0x1d6fb 1, 0x30 0x1d7f6 10, 0x41 0x1d670 26, 0x61 0x1d68a 26,
    0x30 0x1d7e2 10, 0x41 0x1d5a0 26, 0x61 0x1d5ba 26, 0x41 0x1d63c 26, 0x61 0x1d656 26,
    0x391 0x1d790 17, 0x3a3 0x1d7a2 7, 0x3b1 0x1d7aa 25, 0x3d1 0x1d7c5 1, 0x3d5 0x1d7c7 1,
    0x3d6 0x1d7c9 1, 0x3f0 0x1d7c6 1, 0x3f1 0x1d7c8 1, 0x3f4 0x1d7a1 1, 0x3f5 0x1d7c4 1,
    0x2202 0x1d7c3 1, 0x2207 0x1d7a9 1, 0x41 0x1d608 26, 0x61 0x1d622 26, 0x41 0x1d49c 1,
    0x42 0x212c 1, 0x43 0x1d49e 2, 0x45 0x2130 2, 0x47 0x1d4a2 1, 0x48 0x210b 1, 0x49 0x2110 1,
    0x4a 0x1d4a5 2, 0x4c 0x2112 1, 0x4d 0x2133 1, 0x4e 0x1d4a9 4, 0x52 0x211b 1, 0x53 0x1d4ae 8,
    0x61 0x1d4b6 4, 0x65 0x212f 1, 0x66 0x1d4bb 1, 0x67 0x210a 1, 0x68 0x1d4bd 7, 0x6f 0x2134 1,
    0x70 0x1d4c5 11
});

/// Each `mathvariant` name (span of `SYMBOL_TEXT`) and its slice of `VARIANT_CHARS`,
/// sorted by variant name.
pub(crate) static VARIANTS: [(Span, Span); 13] = rows! {
    (884, 888) (0, 122), (884, 896) (122, 174), (988, 999) (174, 280), (4509, 4524) (280, 400),
    (999, 1010) (400, 452), (729, 742) (452, 519), (889, 896) (519, 571), (152, 158) (571, 679),
    (1541, 1550) (679, 741), (141, 151) (741, 803), (4524, 4546) (803, 913), (141, 158) (913, 965),
    (1004, 1010) (965, 1017)
};

/// The class of each non-ASCII character that the oracle results hold as
/// `a C b`, sorted by the character.
pub(crate) static CHARS: [(char, Class); 1122] = char_classes(&rows! {
    0xa2 Ord 2, 0xa5 Ord 1, 0xac Ord 1, 0xae Ord 1, 0xb1 Bin 1, 0xb7 Bin 1, 0xc5 Ident 2,
    0xd7 Bin 1, 0xd8 Ident 1, 0xdf Ident 1, 0xe5 Ident 2, 0xf0 Ident 1, 0xf7 Bin 1, 0xf8 Ident 1,
    0x131 Ident 1, 0x152 Ident 2, 0x237 Ident 1, 0x300 Op 11, 0x30c Op 1, 0x310 Op 3, 0x315 Op 1,
    0x31a Op 1, 0x323 Op 1, 0x32c Op 8, 0x338 Op 1, 0x33a Op 1, 0x33f Op 1, 0x346 Op 1,
    0x391 IdentUpright 17, 0x3a3 IdentUpright 7, 0x3b1 Ident 25, 0x3d0 Ident 3, 0x3d5 Ident 2,
    0x3dc Ident 2, 0x3f0 Ident 2, 0x3f4 Ident 2, 0x3f6 Ord 1, 0x2016 Op 1, 0x201c Punct 2,
    0x2020 Bin 3, 0x2026 Ord 1, 0x2032 Ord 1, 0x2035 Ord 1, 0x2040 Bin 1, 0x2044 Bin 1,
    0x204e Bin 1, 0x2050 Rel 1, 0x2061 Op 1, 0x207d Open 1, 0x207e Close 1, 0x208d Open 1,
    0x208e Close 1, 0x20ac Ord 1, 0x20d0 Op 5, 0x20d6 Op 10, 0x20e1 Op 1, 0x20e4 Op 13,
    0x210f Ident 1, 0x2111 Ident 1, 0x2113 Ident 1, 0x2118 Op 1, 0x211c Ident 1, 0x2127 Ord 1,
    0x2129 Op 1, 0x2132 Ident 1, 0x2135 Ident 4, 0x2140 Op 1, 0x2141 Ord 1, 0x214b Bin 1,
    0x2190 Rel 24, 0x21a9 Rel 11, 0x21b6 Rel 2, 0x21ba Ord 2, 0x21bc Rel 34, 0x21e0 Ord 1,
    0x21e2 Ord 1, 0x21e4 Rel 2, 0x21f4 Rel 12, 0x2200 Op 1, 0x2201 Ord 2, 0x2203 Op 1, 0x2204 Ord 2,
    0x2207 Ord 1, 0x2208 Rel 6, 0x220f Op 3, 0x2212 Bin 8, 0x221a Op 3, 0x221d Rel 1, 0x221e Ord 1,
    0x2220 Ord 3, 0x2223 Rel 4, 0x2227 Bin 4, 0x222b Op 9, 0x2234 Ord 2, 0x2236 Rel 2, 0x2238 Bin 1,
    0x2239 Rel 5, 0x223e Bin 1, 0x2240 Bin 1, 0x2241 Rel 75, 0x228c Bin 3, 0x228f Rel 4,
    0x2293 Bin 15, 0x22a2 Rel 2, 0x22a4 Ord 2, 0x22a6 Rel 19, 0x22ba Bin 4, 0x22c0 Op 4,
    0x22c4 Bin 4, 0x22c8 Rel 1, 0x22c9 Bin 4, 0x22cd Rel 1, 0x22ce Bin 2, 0x22d0 Rel 2,
    0x22d2 Bin 2, 0x22d4 Rel 27, 0x22ef Ord 1, 0x22f0 Rel 16, 0x2300 Ord 1, 0x2305 Bin 2,
    0x2308 Open 1, 0x2309 Close 1, 0x230a Open 1, 0x230b Close 1, 0x231c Open 1, 0x231d Close 1,
    0x231e Open 1, 0x231f Close 1, 0x2322 Rel 2, 0x2329 Open 1, 0x232a Close 1, 0x233d Bin 1,
    0x233f Rel 1, 0x23b0 Ord 2, 0x23b4 Op 2, 0x23dc Op 4, 0x25a1 Ord 1, 0x25ab Ord 1, 0x25b3 Bin 7,
    0x25bd Bin 7, 0x25c7 Ord 1, 0x25ca Ord 1, 0x25cb Bin 1, 0x25eb Bin 1, 0x25fc Ord 1,
    0x2605 Ord 1, 0x2660 Ord 4, 0x266d Ord 3, 0x2713 Ord 1, 0x2720 Ord 1, 0x2772 Open 1,
    0x2773 Close 1, 0x27c2 Rel 1, 0x27c5 Open 1, 0x27c6 Close 1, 0x27c7 Bin 1, 0x27c8 Rel 2,
    0x27cc Open 1, 0x27d1 Bin 1, 0x27d2 Rel 3, 0x27d5 Op 5, 0x27da Rel 6, 0x27e0 Bin 6,
    0x27e6 Open 1, 0x27e7 Close 1, 0x27e8 Open 1, 0x27e9 Close 1, 0x27ea Open 1, 0x27eb Close 1,
    0x27ec Open 1, 0x27ed Close 1, 0x27ee Open 1, 0x27ef Close 1, 0x27f0 Rel 16, 0x2900 Rel 43,
    0x2933 Rel 1, 0x2936 Rel 74, 0x2980 Op 1, 0x2982 Bin 1, 0x2983 Open 1, 0x2984 Close 1,
    0x2985 Open 1, 0x2986 Close 1, 0x2987 Open 1, 0x2988 Close 1, 0x2989 Open 1, 0x298a Close 1,
    0x298b Open 1, 0x298c Close 1, 0x298d Open 1, 0x298e Close 1, 0x298f Open 1, 0x2990 Close 1,
    0x2991 Open 1, 0x2992 Close 1, 0x2993 Open 1, 0x2994 Close 1, 0x2995 Open 1, 0x2996 Close 1,
    0x2997 Open 1, 0x2998 Close 1, 0x29b5 Bin 5, 0x29c0 Bin 2, 0x29c4 Bin 5, 0x29cd Bin 1,
    0x29ce Rel 8, 0x29d6 Bin 2, 0x29d8 Open 1, 0x29d9 Close 1, 0x29da Open 1, 0x29db Close 1,
    0x29df Rel 1, 0x29e1 Rel 1, 0x29e2 Bin 1, 0x29e3 Rel 4, 0x29eb Bin 1, 0x29f4 Rel 1,
    0x29f5 Bin 3, 0x29f8 Op 2, 0x29fa Bin 2, 0x29fc Open 1, 0x29fd Close 1, 0x29fe Bin 2,
    0x2a00 Op 10, 0x2a0b Op 23, 0x2a22 Bin 55, 0x2a59 Rel 1, 0x2a5a Bin 12, 0x2a66 Rel 11,
    0x2a71 Bin 2, 0x2a73 Rel 110, 0x2ae2 Rel 15, 0x2af2 Rel 2, 0x2af4 Bin 3, 0x2af7 Rel 4,
    0x2afb Bin 1, 0x2afc Op 1, 0x2afd Bin 2, 0x2aff Op 1, 0x2b1d Ord 1, 0x2b27 Ord 1, 0x2b30 Rel 29,
    0x3008 Open 1, 0x3009 Close 1, 0x3014 Open 1, 0x3015 Close 1, 0x3018 Open 1, 0x3019 Close 1,
    0x301a Open 1, 0x301b Close 1, 0xfe00 Op 1, 0x1d55c Ident 1, 0x1d6e4 Ident 2, 0x1d6e9 Ident 1,
    0x1d6ec Ident 1, 0x1d6ef Ident 1, 0x1d6f1 Ident 1, 0x1d6f4 Ident 1, 0x1d6f6 Ident 2,
    0x1d6f9 Ident 2, 0x1d70d Ident 1, 0x1d718 Ident 1, 0x1d71a Ident 1
});

/// The symbol that `\not` makes from a symbol, sorted by the first text.
pub(crate) static NEGATIONS: [(Span, Span); 33] = rows! {
    (4497, 4498) (3749, 3752), (4498, 4499) (3011, 3014), (4499, 4500) (3752, 3755),
    (2981, 2984) (2981, 2986), (2986, 2989) (2986, 2991), (2991, 2994) (2991, 2996),
    (2996, 2999) (2996, 3001), (3554, 3557) (3557, 3560), (3560, 3563) (3563, 3566),
    (3608, 3611) (3611, 3614), (3001, 3004) (3001, 3006), (3662, 3665) (3665, 3668),
    (3668, 3671) (3671, 3674), (3677, 3680) (3680, 3683), (3006, 3009) (3006, 3011),
    (3011, 3014) (3011, 3016), (3719, 3722) (3722, 3725), (3725, 3728) (3755, 3758),
    (3728, 3731) (3758, 3761), (3016, 3019) (3016, 3021), (3773, 3776) (3791, 3794),
    (3776, 3779) (3794, 3797), (3779, 3782) (4025, 4028), (3782, 3785) (4028, 4031),
    (3797, 3800) (3803, 3806), (3800, 3803) (3806, 3809), (3809, 3812) (3815, 3818),
    (3812, 3815) (3818, 3821), (3836, 3839) (4031, 4034), (3021, 3024) (3021, 3026),
    (3026, 3029) (3026, 3031), (3031, 3034) (3031, 3036), (3036, 3039) (3036, 3041)
};

/// The symbols that are an accent above or below a base (the result of
/// `\\sum_{\\X}` in display math), sorted.
pub(crate) static ACCENT_SYMBOLS: [Span; 47] = rows! {
    4504 4505, 3320 3323, 3323 3326, 3326 3329, 3329 3332, 2981 2984, 2986 2989, 2709 2712,
    3395 3398, 3398 3401, 3401 3404, 3404 3407, 3407 3410, 3410 3413, 3413 3416, 2715 2718,
    3416 3419, 3419 3422, 3422 3425, 3425 3428, 3428 3431, 3437 3440, 3440 3443, 3449 3452,
    3452 3455, 3461 3464, 3464 3467, 3473 3476, 3476 3479, 3479 3482, 3485 3488, 3491 3494,
    3494 3497, 3497 3500, 3500 3503, 3503 3506, 3506 3509, 2991 2994, 2996 2999, 3518 3521,
    3521 3524, 3524 3527, 3527 3530, 3530 3533, 4208 4211, 4211 4214, 4214 4217
};

/// The commands that `\\left`, `\\right` and `\\middle` take as a delimiter,
/// sorted by name.
pub(crate) static DELIMITERS: [Span; 27] = rows! {
    1433 1442, 2052 2059, 955 966, 2817 2821, 850 859, 527 536, 2816 2821, 643 649, 2511 2517,
    1533 1539, 2821 2826, 2517 2523, 1532 1541, 2841 2846, 2876 2881, 2619 2625, 2625 2631,
    1605 1611, 2881 2886, 2631 2637, 1604 1613, 2886 2891, 1965 1973, 1365 1372, 1142 1153,
    2005 2013, 2842 2846
};

/// The commands that a size command takes as a delimiter,
/// sorted by name.
pub(crate) static SIZED: [Span; 20] = rows! {
    2817 2821, 2816 2821, 643 649, 2511 2517, 1533 1539, 2821 2826, 2517 2523, 1532 1541, 2841 2846,
    2876 2881, 2619 2625, 2625 2631, 1605 1611, 2881 2886, 2631 2637, 1604 1613, 2886 2891,
    1965 1973, 2005 2013, 2842 2846
};
