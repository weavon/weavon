//! The keyword lists of the `SCSS` syntax that `SASS` includes. Each list
//! holds the words that the oracle highlights with the attribute of the
//! list in `SASS`, from a black-box run over a candidate list (CSS words
//! and a dictionary). The lists are in alphabetical order.

mod values;

pub(crate) use values::{COLORS, VALUE_KEYWORDS, VALUES};

/// At-rules that leave the rule context of a `SASS` at-rule. Only the words
/// whose membership changes tokens in `SASS` are listed.
pub(crate) const AT_RULES: &str = "@else @extend @function @if @keyframes @mixin @page";

/// Words after `!` (`Annotation`).
pub(crate) const ANNOTATIONS: &str = "default global important optional";

/// Media types and features (`Value`) that the value lists do not give
/// already. `SASS` uses the lists `media types` and `media features` in one
/// place.
pub(crate) const MEDIA_FEATURES: &str = "
    aspect-ratio color-gamut height hover max-height max-width min-height min-width monochrome
    orientation overflow-block overflow-inline prefers-color-scheme print resolution speech update
    width
";

/// Media query operators (`Keyword`).
pub(crate) const MEDIA_OPERATORS: &str = "and not only or";

/// Value operators (`Operator`).
pub(crate) const OPERATORS: &str = "and not or";

/// Property names (`Property`, `dsKeyword`). `SASS` uses the lists
/// `properties` and `sub-properties` in one rule, so this is their union.
pub(crate) const COMMON_PROPERTIES: &str = "
    accent-color additive-symbols align-content align-items align-self alignment-baseline all
    animation animation-composition animation-delay animation-direction animation-duration
    animation-fill-mode animation-iteration-count animation-name animation-play-state
    animation-timing-function appearance ascent-override aspect-ratio backdrop-filter
    backface-visibility background background-attachment background-blend-mode background-clip
    background-color background-image background-origin background-position background-position-x
    background-position-y background-repeat background-size base-palette baseline-shift block-size
    border border-block border-block-color border-block-end border-block-end-color
    border-block-end-style border-block-end-width border-block-start border-block-start-color
    border-block-start-style border-block-start-width border-block-style border-block-width
    border-bottom border-bottom-color border-bottom-left-radius border-bottom-right-radius
    border-bottom-style border-bottom-width border-collapse border-color border-end-end-radius
    border-end-start-radius border-image border-image-outset border-image-repeat border-image-slice
    border-image-source border-image-width border-inline border-inline-color border-inline-end
    border-inline-end-color border-inline-end-style border-inline-end-width border-inline-start
    border-inline-start-color border-inline-start-style border-inline-start-width
    border-inline-style border-inline-width border-left border-left-color border-left-style
    border-left-width border-radius border-right border-right-color border-right-style
    border-right-width border-spacing border-start-end-radius border-start-start-radius border-style
    border-top border-top-color border-top-left-radius border-top-right-radius border-top-style
    border-top-width border-width bottom box-decoration-break box-shadow box-sizing break-after
    break-before break-inside caption-side caret-color clear clip-path color color-interpolation
    color-interpolation-filters color-scheme column-count column-fill column-gap column-rule
    column-rule-color column-rule-style column-rule-width column-span column-width columns contain
    contain-intrinsic-block-size contain-intrinsic-height contain-intrinsic-inline-size
    contain-intrinsic-size contain-intrinsic-width container container-name container-type content
    counter-increment counter-reset counter-set cursor descent-override direction display
    dominant-baseline empty-cells fallback fill fill-opacity fill-rule filter flex flex-basis
    flex-direction flex-flow flex-grow flex-shrink flex-wrap float flood-color flood-opacity font
    font-display font-family font-feature-settings font-kerning font-language-override
    font-optical-sizing font-palette font-size font-size-adjust font-stretch font-style
    font-synthesis font-synthesis-small-caps font-synthesis-style font-synthesis-weight font-variant
    font-variant-alternates font-variant-caps font-variant-east-asian font-variant-emoji
    font-variant-ligatures font-variant-numeric font-variant-position font-variation-settings
    font-weight forced-color-adjust gap grid grid-area grid-auto-columns grid-auto-flow
    grid-auto-rows grid-column grid-column-end grid-column-start grid-row grid-row-end
    grid-row-start grid-template grid-template-areas grid-template-columns grid-template-rows
    hanging-punctuation height hyphenate-character hyphenate-limit-chars hyphens image-orientation
    image-rendering inherits initial-value inline-size inset inset-block inset-block-end
    inset-block-start inset-inline inset-inline-end inset-inline-start isolation justify-content
    justify-items justify-self left letter-spacing line-break line-gap-override line-height
    list-style list-style-image list-style-position list-style-type margin margin-block
    margin-block-end margin-block-start margin-bottom margin-inline margin-inline-end
    margin-inline-start margin-left margin-right margin-top marker-end marker-mid marker-start mask
    mask-border mask-border-mode mask-border-outset mask-border-repeat mask-border-slice
    mask-border-source mask-border-width mask-clip mask-composite mask-image mask-mode mask-origin
    mask-position mask-repeat mask-size mask-type math-depth math-style max-block-size max-height
    max-inline-size max-width min-block-size min-height min-inline-size min-width mix-blend-mode
    negative object-fit object-position offset offset-anchor offset-distance offset-path
    offset-rotate opacity order orphans outline outline-color outline-offset outline-style
    outline-width overflow overflow-anchor overflow-block overflow-clip-margin overflow-inline
    overflow-wrap overflow-x overflow-y override-colors overscroll-behavior
    overscroll-behavior-block overscroll-behavior-inline overscroll-behavior-x overscroll-behavior-y
    pad padding padding-block padding-block-end padding-block-start padding-bottom padding-inline
    padding-inline-end padding-inline-start padding-left padding-right padding-top page
    page-break-after page-break-before page-break-inside paint-order perspective perspective-origin
    place-content place-items place-self pointer-events position prefix print-color-adjust quotes
    range resize right rotate row-gap ruby-position scale scroll-behavior scroll-margin
    scroll-margin-block scroll-margin-block-end scroll-margin-block-start scroll-margin-bottom
    scroll-margin-inline scroll-margin-inline-end scroll-margin-inline-start scroll-margin-left
    scroll-margin-right scroll-margin-top scroll-padding scroll-padding-block
    scroll-padding-block-end scroll-padding-block-start scroll-padding-bottom scroll-padding-inline
    scroll-padding-inline-end scroll-padding-inline-start scroll-padding-left scroll-padding-right
    scroll-padding-top scroll-snap-align scroll-snap-stop scroll-snap-type scrollbar-color
    scrollbar-gutter scrollbar-width shape-image-threshold shape-margin shape-outside
    shape-rendering size speak-as src stop-color stop-opacity stroke stroke-dasharray
    stroke-dashoffset stroke-linecap stroke-linejoin stroke-miterlimit stroke-opacity suffix symbols
    syntax system tab-size table-layout text-align text-align-last text-anchor text-combine-upright
    text-decoration text-decoration-color text-decoration-line text-decoration-skip-ink
    text-decoration-style text-decoration-thickness text-emphasis text-emphasis-color
    text-emphasis-position text-emphasis-style text-indent text-justify text-orientation
    text-overflow text-rendering text-shadow text-transform text-underline-offset
    text-underline-position top touch-action transform transform-box transform-origin
    transform-style transition transition-delay transition-duration transition-property
    transition-timing-function translate unicode-bidi unicode-range user-select vector-effect
    vertical-align visibility white-space widows width will-change word-break word-spacing
    writing-mode z-index
";

pub(crate) const PROPERTIES: &str = "
    -webkit -webkit-line-clamp -webkit-text-fill-color -webkit-text-stroke -webkit-text-stroke-color
    -webkit-text-stroke-width accent action additive adjust after align alternates anchor area areas
    as ascent asian aspect attachment auto backdrop backface base basis before behavior bidi blend
    block block-start bottom-left bottom-right box box-decoration break caps caption caret cells
    change character chars clamp clip collapse color-adjust colors column combine composite
    composition count counter decoration delay depth descent distance duration east emoji emphasis
    empty end end-start events family feature feature-settings fill-color fill-mode fit flow forced
    function grow gutter hanging hyphenate image image-width increment indent index initial ink
    inline inline-style inside intrinsic items iteration justify kerning language last layout letter
    ligatures limit line line-clamp list math max min mix mode name numeric object optical
    orientation origin outset outside override overscroll paint palette path place play play-state
    pointer position-x position-y print property punctuation radius ratio rendering repeat reset row
    rows ruby rule scheme scroll scrollbar select self set settings shadow shape shrink side sizing
    skip slice small small-caps snap source space spacing span speak start state stop stretch
    stroke-color stroke-width style synthesis tab table template text text-decoration-skip thickness
    threshold timing top-left top-right touch type underline unicode upright user value variant
    variation vertical weight white will word wrap writing x y z
";
