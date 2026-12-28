use weavon_ast::slicing::SliceExt as _;

/// Each entry is a character and its two-letter name.
const SHORT: &str = concat!(
    "¡r!¢ct£Po¤Cs¥Ye¦bb§sc¨ad©coªOf«Fo®rg¯a-°de²S2³S3´aaµmc¶ps·pc¸ac¹S1ºOm»Fc¼14½12¾34¿r?",
    "À`AÁ'AÂ^AÃ~AÄ:AÅoAÆAEÇ,CÈ`EÉ'EÊ^EË:EÌ`IÍ'IÎ^IÏ:IÐ-DÑ~NÒ`OÓ'OÔ^OÕ~OÖ:OØ/OÙ`UÚ'UÛ^UÜ:U",
    "Ý'YÞTPßssà`aá'aâ^aã~aä:aåoaæaeç,cè`eé'eê^eë:eì`ií'iî^iï:iðSdñ~nò`oó'oô^oõ~oö:oø/où`u",
    "ú'uû^uü:uý'yþTpÿ:yĆ'Cć'cı.iĲIJĳijŁ/Lł/lŒOEœoeŠvSšvsŸ:YŽvZžvzƒFnȷ.jˇah˘ab˙a.˚ao˛ho",
    "˝a\"Α*AΒ*BΓ*GΔ*DΕ*EΖ*ZΗ*YΘ*HΙ*IΚ*KΛ*LΜ*MΝ*NΞ*CΟ*OΠ*PΡ*RΣ*SΤ*TΥ*UΦ*FΧ*XΨ*QΩ*Wα*aβ*b",
    "γ*gδ*dε*eζ*zη*yθ*hι*iκ*kλ*lμ*mν*nξ*cο*oπ*pρ*rςtsσ*sτ*tυ*uφ+fχ*xψ*qω*wϑ+hϕ*fϖ+pϵ+e‐hy",
    "‚bq„Bq†dg‡dd‰%0′fm″sd‹fo›fc‾rn⁄f/€EuℑIm℘wpℜRe™tmℵAh⅛18⅜38⅝58⅞78←<-↑ua→->↓da↔<>↕va↵CR",
    "⇐lA⇑uA⇒rA⇓dA⇔hA⇕vA∀fa∂pd∃te∅es∇gr∈mo∉nm∋st−mi∓-+∗**∝pt∞if∠/_∧AN∨OR∩ca∪cu∴tf∼ap≃|=≅=~",
    "≈~=≠!=≡==≢ne≤<=≥>=≪<<≫>>⊂sb⊃sp⊄nb⊅nc⊆ib⊇ip⊕c+⊗c*⊥pp⋅md⌈lc⌉rc⌊lf⌋rf⎯an│br┝rk┥lk╭lt╮rt",
    "╯rb╰lb□sq◊lz○ci☜lh☞rh♠SP♣CL♥HE♦DI✓OK⟨la⟩raﬀffﬁfiﬂflﬃFiﬄFl",
);

/// Writes the groff escape of a character outside ASCII.
pub(super) fn escape_glyph(ch: char, out: &mut String) {
    let mut entries = SHORT.char_indices().step_by(3);
    if let Some((pos, _)) = entries.find(|(_, glyph)| *glyph == ch) {
        out.push_str("\\(");
        out.push_str(SHORT.at(pos + ch.len_utf8()..).at(..2));
        return;
    }
    out.push_str("\\C'");
    match long_name(ch) {
        Some(name) => out.push_str(name),
        None => out.push_str(&format!("u{:04X}", u32::from(ch))),
    }
    out.push('\'');
}

fn long_name(ch: char) -> Option<&'static str> {
    Some(match ch {
        '¬' => "tno",
        '±' => "t+-",
        '×' => "tmu",
        '÷' => "tdi",
        'ℏ' => "hbar",
        '∏' => "product",
        '∐' => "coproduct",
        '∑' => "sum",
        '√' => "sqrt",
        '∫' => "integral",
        '⎛' => "parenlefttp",
        '⎜' => "parenleftex",
        '⎝' => "parenleftbt",
        '⎞' => "parenrighttp",
        '⎟' => "parenrightex",
        '⎠' => "parenrightbt",
        '⎡' => "bracketlefttp",
        '⎢' => "bracketleftex",
        '⎣' => "bracketleftbt",
        '⎤' => "bracketrighttp",
        '⎥' => "bracketrightex",
        '⎦' => "bracketrightbt",
        '⎧' => "bracelefttp",
        '⎨' => "braceleftmid",
        '⎩' => "braceleftbt",
        '⎪' => "bracerightex",
        '⎫' => "bracerighttp",
        '⎬' => "bracerightmid",
        '⎭' => "bracerightbt",
        _ => return None,
    })
}
