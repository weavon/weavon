/// Named colours (`Color`, `dsConstant`).
pub(crate) const COLORS: &str = "
    accentcolor aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue
    blueviolet brown burlywood cadetblue canvas canvastext chartreuse chocolate coral cornflowerblue
    cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki
    darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue
    darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey
    dodgerblue field firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod
    gray green greenyellow grey highlight honeydew hotpink indianred indigo ivory khaki lavender
    lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow
    lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray
    lightslategrey lightsteelblue lightyellow lime limegreen linen magenta mark maroon
    mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue
    mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin
    navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod palegreen
    paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple
    red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue
    slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise
    violet wheat white whitesmoke yellow yellowgreen
";

/// Global value keywords (`Value Keyword`, `dsBuiltIn`). `SASS` uses the
/// lists `value keywords` and `special values` in one place, so this is
/// their union.
pub(crate) const VALUE_KEYWORDS: &str = "auto false inherit initial null revert true unset";

/// Value names (`Value`, `dsDecVal`).
pub(crate) const VALUES: &str = "
    absolute accumulate add additive alias all all-petite-caps all-scroll all-small-caps allow-end
    alpha alphabetic alternate alternate-reverse always anywhere armenian auto-fill avoid
    avoid-column avoid-page backwards balance baseline bengali bevel bidi-override bigger block
    block-start bold bolder border border-box both bottom break-word butt cambodian capitalize cell
    center central circle cjk-ideographic clip clone close-quote col-resize collapse color
    color-burn color-dodge column column-reverse compact condensed contain content content-box
    contents context-menu contextual copy cover crisp-edges crosshair currentcolor cursive cyclic
    dark darken dashed decimal decimal-leading-zero default dense difference disc dot dotted double
    double-circle e-resize each-line ease ease-in ease-in-out ease-out economy ellipsis embed emoji
    end evenodd ew-resize exact exclude exclusion expanded extends extra-condensed extra-expanded
    fade fallback fantasy fill fill-box filled first fixed flat flex flex-end flex-start flow
    force-end forwards freeze from-image full-size-kana full-width geometricprecision georgian grab
    grid groove gujarati gurmukhi hanging hard-light hebrew help hidden hide high-quality hiragana
    hiragana-iroha horizontal horizontal-tb hue ideographic infinite inline inline-block inline-flex
    inline-grid inline-size inline-table inset inside inter-word intersect invert isolate italic
    justify katakana katakana-iroha keyword khmer landscape lao large larger last layout left legacy
    light lighten lighter line-through linear local loose lower-alpha lower-greek lower-latin
    lower-roman lowercase ltr luminance luminosity malayalam mandatory manipulation manual
    margin-box match-parent math mathematical medium middle min-content miter mixed mongolian
    monospace move multiply n-resize ne-resize nesw-resize no-close-quote no-drop no-open-quote
    no-repeat none nonzero normal not-allowed nowrap ns-resize numbers numeric nw-resize nwse-resize
    oblique only open open-quote optimizelegibility optimizespeed optional ordinal oriya outset
    outside over overlay overline padding padding-box paint painted pan-down pan-left pan-right
    pan-up pan-x pan-y paused persian petite-caps pixelated plaintext pointer portrait position pre
    pre-line pre-wrap preserve-3d progress proximity recto relative remove repeat repeat-x repeat-y
    replace reverse ridge right round row row-resize row-reverse rtl ruby ruby-base
    ruby-base-container ruby-text ruby-text-container running s-resize safe sans-serif saturation
    scale-down screen scroll se-resize semi-condensed semi-expanded separate serif sesame show
    sideways sideways-right size slice small small-caps smaller smooth soft-light solid space
    space-around space-between spell-out square srgb stable start static step-end step-start sticky
    stretch strict stroke stroke-box style sub subtract super sw-resize swap symbolic table
    table-caption table-cell table-column table-column-group table-footer-group table-header-group
    table-row table-row-group tamil telugu text text-bottom text-top thai thick thin tibetan
    titling-caps top transparent triangle ultra-condensed ultra-expanded under underline unicase
    unicode unsafe upper-alpha upper-latin upper-roman uppercase upright use-glyph-orientation verso
    vertical vertical-rl vertical-text view-box visible w-resize wait weight words wrap wrap-reverse
    x-large x-small xx-large xx-small zoom-in zoom-out
";
