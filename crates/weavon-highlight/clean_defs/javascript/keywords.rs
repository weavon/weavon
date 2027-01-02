//! Keyword lists of the clean-room JavaScript syntax.

pub(super) const CLASS_BUILTIN: &str = "
    Array ArrayBuffer Atomics BigInt BigInt64Array BigUint64Array Boolean DataView Date Error
    EvalError FinalizationRegistry Float32Array Float64Array Function GeneratorFunction Int16Array
    Int32Array Int8Array InternalError JSON Map Math Number Object Promise Proxy RangeError
    ReferenceError RegExp SIMD Set SharedArrayBuffer String Symbol SyntaxError TypeError URIError
    Uint16Array Uint32Array Uint8Array Uint8ClampedArray WeakMap WeakRef WeakSet
";

pub(super) const CLASS_DOM: &str = "
    AnalyserNode ArrayBufferView Attr AudioBuffer AudioBufferSourceNode AudioContext
    AudioDestinationNode AudioListener AudioNode AudioParam BeforeUnloadEvent BiquadFilterNode Blob
    BufferSource CSS CSSConditionRule CSSCounterStyleRule CSSGroupingRule CSSMediaRule CSSPageRule
    CSSRule CSSRuleList CSSStyleDeclaration CSSStyleRule CSSStyleSheet CSSSupportsRule
    CanvasGradient CanvasImageSource CanvasPattern CanvasRenderingContext2D ChannelMergerNode
    ChannelSplitterNode CharacterData CloseEvent Comment CompositionEvent Console ConvolverNode
    Credential CredentialsContainer Crypto CryptoKey CustomEvent DOMException DOMHighResTimeStamp
    DOMImplementation DOMStringList DOMStringMap DOMTokenList DataTransfer DataTransferItem
    DataTransferItemList DedicatedWorkerGlobalScope DelayNode Document DocumentFragment DocumentType
    DragEvent DynamicsCompressorNode Element ErrorEvent Event EventListener EventSource EventTarget
    FetchEvent File FileList FileReader FileReaderSync FileSystem FontFace FormData GainNode Gamepad
    GamepadButton GamepadEvent Generator Geolocation GlobalEventHandlers HTMLAnchorElement
    HTMLAreaElement HTMLAudioElement HTMLBRElement HTMLBaseElement HTMLBodyElement HTMLButtonElement
    HTMLCanvasElement HTMLCollection HTMLDListElement HTMLDataElement HTMLDataListElement
    HTMLDialogElement HTMLDivElement HTMLDocument HTMLElement HTMLEmbedElement HTMLFieldSetElement
    HTMLFontElement HTMLFormControlsCollection HTMLFormElement HTMLHRElement HTMLHeadElement
    HTMLHeadingElement HTMLHtmlElement HTMLIFrameElement HTMLImageElement HTMLInputElement
    HTMLLIElement HTMLLabelElement HTMLLegendElement HTMLLinkElement HTMLMapElement HTMLMediaElement
    HTMLMetaElement HTMLMeterElement HTMLModElement HTMLOListElement HTMLObjectElement
    HTMLOptGroupElement HTMLOptionElement HTMLOptionsCollection HTMLOutputElement
    HTMLParagraphElement HTMLParamElement HTMLPreElement HTMLProgressElement HTMLQuoteElement
    HTMLScriptElement HTMLSelectElement HTMLSourceElement HTMLSpanElement HTMLStyleElement
    HTMLTableCaptionElement HTMLTableCellElement HTMLTableColElement HTMLTableDataCellElement
    HTMLTableElement HTMLTableHeaderCellElement HTMLTableRowElement HTMLTableSectionElement
    HTMLTextAreaElement HTMLTimeElement HTMLTitleElement HTMLTrackElement HTMLUListElement
    HTMLUnknownElement HTMLVideoElement HashChangeEvent History IDBCursor IDBCursorWithValue
    IDBDatabase IDBFactory IDBIndex IDBKeyRange IDBObjectStore IDBOpenDBRequest IDBRequest
    IDBTransaction IDBVersionChangeEvent IIRFilterNode ImageBitmap ImageData InputEvent Intl
    KeyboardEvent LinkStyle Location MIDIAccess MIDIConnectionEvent MIDIInput MIDIInputMap
    MIDIOutputMap MediaElementAudioSourceNode MediaError MediaKeyMessageEvent MediaKeySession
    MediaKeyStatusMap MediaKeySystemAccess MediaKeySystemConfiguration MediaKeys MediaRecorder
    MediaStream MediaStreamAudioDestinationNode MediaStreamAudioSourceNode MessageChannel
    MessageEvent MessagePort MouseEvent MutationObserver MutationRecord NamedNodeMap Navigator
    NavigatorConcurrentHardware NavigatorID NavigatorLanguage NavigatorOnLine Node NodeFilter
    NodeIterator NodeList NonDocumentTypeChildNode Notification OfflineAudioCompletionEvent
    OfflineAudioContext OscillatorNode PageTransitionEvent PannerNode ParentNode Path2D
    PaymentAddress PaymentRequest PaymentResponse Performance PerformanceEntry PerformanceMark
    PerformanceMeasure PerformanceNavigation PerformanceNavigationTiming PerformanceObserver
    PerformanceObserverEntryList PerformanceResourceTiming PerformanceTiming PeriodicWave Plugin
    PointerEvent PopStateEvent PositionOptions ProcessingInstruction ProgressEvent
    PromiseRejectionEvent PushEvent RTCCertificate RTCConfiguration RTCPeerConnection
    RTCSessionDescriptionCallback RTCStatsReport RadioNodeList Range Reflect RenderingContext
    SVGAElement SVGAngle SVGAnimateElement SVGAnimateMotionElement SVGAnimateTransformElement
    SVGAnimatedAngle SVGAnimatedBoolean SVGAnimatedEnumeration SVGAnimatedInteger SVGAnimatedLength
    SVGAnimatedLengthList SVGAnimatedNumber SVGAnimatedNumberList SVGAnimatedPoints
    SVGAnimatedPreserveAspectRatio SVGAnimatedRect SVGAnimatedString SVGAnimatedTransformList
    SVGAnimationElement SVGCircleElement SVGClipPathElement SVGDefsElement SVGDescElement SVGElement
    SVGEllipseElement SVGFilterElement SVGForeignObjectElement SVGGElement SVGGradientElement
    SVGImageElement SVGLength SVGLengthList SVGLineElement SVGLinearGradientElement SVGMPathElement
    SVGMaskElement SVGMatrix SVGNumber SVGNumberList SVGPathElement SVGPatternElement SVGPoint
    SVGPolygonElement SVGPolylineElement SVGPreserveAspectRatio SVGRadialGradientElement SVGRect
    SVGRectElement SVGSVGElement SVGScriptElement SVGSetElement SVGStopElement SVGStringList
    SVGStyleElement SVGSwitchElement SVGSymbolElement SVGTSpanElement SVGTests SVGTextElement
    SVGTextPositioningElement SVGTitleElement SVGTransform SVGTransformList SVGUseElement
    SVGViewElement ServiceWorker ServiceWorkerContainer ServiceWorkerGlobalScope
    ServiceWorkerRegistration ServiceWorkerState ShadowRoot SharedWorker SharedWorkerGlobalScope
    SourceBufferList StereoPannerNode Storage StorageEvent StyleSheet StyleSheetList SubtleCrypto
    Text TextMetrics TimeRanges Touch TouchEvent TouchList Transferable TreeWalker UIEvent
    ValidityState WaveShaperNode WebGLActiveInfo WebGLBuffer WebGLContextEvent WebGLFramebuffer
    WebGLProgram WebGLRenderbuffer WebGLRenderingContext WebGLShader WebGLShaderPrecisionFormat
    WebGLTexture WebGLTransformFeedback WebGLUniformLocation WebGLVertexArrayObject
    WebGLVertexArrayObjectOES WebSocket WheelEvent Window WindowEventHandlers Worker
    WorkerGlobalScope WorkerLocation WorkerNavigator XMLHttpRequest XMLHttpRequestEventTarget
    XMLSerializer XPathExpression XPathResult XSLTProcessor
";

pub(super) const CLASS_NODE: &str = "
    Buffer EventEmitter REPLServer ReadStream Server Socket Stream WriteStream
";

pub(super) const CONSOLE_FUNCTIONS: &str = "
    assert clear count debug dir error group groupCollapsed groupEnd info log table time timeEnd
    timeStamp trace warn
";

pub(super) const CONTROLFLOW: &str = "
    await break case catch continue debugger do else finally for if return switch throw try while
    with
";

pub(super) const DOM_CONSTANT: &str = "
    ATTRIBUTE_NODE CDATA_SECTION_NODE COMMENT_NODE DOCUMENT_FRAGMENT_NODE DOCUMENT_NODE
    DOCUMENT_TYPE_NODE DOMSTRING_SIZE_ERR ELEMENT_NODE ENTITY_NODE ENTITY_REFERENCE_NODE
    HIERARCHY_REQUEST_ERR INDEX_SIZE_ERR INUSE_ATTRIBUTE_ERR INVALID_CHARACTER_ERR NOTATION_NODE
    NOT_FOUND_ERR NOT_SUPPORTED_ERR NO_DATA_ALLOWED_ERR NO_MODIFICATION_ALLOWED_ERR
    PROCESSING_INSTRUCTION_NODE TEXT_NODE WRONG_DOCUMENT_ERR
";

pub(super) const DOM_FUNCTIONS: &str = "
    add addEventListener addTextTrack after animate append appendData before blur canPlayType
    captureStream caretPositionFromPoint caretRangeFromPoint checkValidity click cloneContents
    cloneNode cloneRange close collapse compareBoundaryPoints compareDocumentPosition comparePoint
    contains createAttribute createAttributeNS createCDATASection createCaption createComment
    createContextualFragment createDocument createDocumentFragment createDocumentType createElement
    createElementNS createEvent createExpression createHTMLDocument createNSResolver
    createNodeIterator createProcessingInstruction createRange createTBody createTFoot createTHead
    createTextNode createTreeWalker delete deleteCaption deleteCell deleteContents deleteData
    deleteRow deleteTFoot deleteTHead detach disconnect dispatchEvent elementFromPoint
    elementsFromPoint entries evaluate execCommand exitFullscreen exitPointerLock extractContents
    fastSeek focus forEach get getAll getAnimations getAttribute getAttributeNS getAttributeNames
    getAttributeNode getAttributeNodeNS getBoundingClientRect getClientRects getContext
    getElementById getElementsByClassName getElementsByName getElementsByTagName
    getElementsByTagNameNS getItem getNamedItem getSelection getVideoPlaybackQuality has
    hasAttribute hasAttributeNS hasAttributes hasChildNodes hasFeature initEvent
    insertAdjacentElement insertAdjacentHTML insertAdjacentText insertCell insertData insertNode
    insertRow intersectsNode isDefaultNamespace isEqualNode isPointInRange isSameNode item key keys
    load lookupNamespaceURI lookupPrefix matches move namedItem nextNode normalize observe open
    pause play postMessage prepend preventDefault previousNode previousSibling queryCommandEnabled
    queryCommandIndeterm queryCommandState queryCommandSupported queryCommandValue
    registerProtocolHandler releaseEvents remove removeAttribute removeAttributeNS
    removeAttributeNode removeEventListener removeItem replace replaceData replaceWith
    reportValidity requestFullscreen requestPointerLock reset scroll scrollBy scrollIntoView
    scrollTo select selectNode selectNodeContents set setAttribute setAttributeNS setAttributeNode
    setAttributeNodeNS setCustomValidity setEnd setEndAfter setEndBefore setItem setNamedItem
    setRangeText setSelectionRange setSinkId setStart setStartAfter setStartBefore slice splitText
    stepDown stepUp stopImmediatePropagation stopPropagation submit substringData supports
    surroundContents takeRecords terminate toBlob toDataURL toggle values write writeln
";

pub(super) const DOM_VARIABLE: &str =
    "console document event navigator performance root screen window";

pub(super) const FUNCTION_COMMON: &str = "
    clearInterval clearTimeout decodeURI decodeURIComponent encodeURI encodeURIComponent escape eval
    isFinite isNaN parseFloat parseInt require setInterval setTimeout unescape uneval
";

pub(super) const JSON_FUNCTIONS: &str = "parse stringify";

pub(super) const MATH_CONSTANT: &str = "E LN10 LN2 LOG10E LOG2E PI SQRT1_2 SQRT2";

pub(super) const MATH_FUNCTIONS: &str = "
    abs acos acosh asin asinh atan atan2 atanh cbrt ceil clz32 cos cosh exp expm1 floor fround hypot
    imul log log10 log1p log2 max min pow random round sign sin sinh sqrt tan tanh trunc
";

pub(super) const MODULE: &str = "as default export from import package";

pub(super) const NODE_VARIABLE: &str = "__dirname __filename global process";

pub(super) const NUMBER_CONSTANT: &str = "
    EPSILON MAX_SAFE_INTEGER MAX_VALUE MIN_SAFE_INTEGER MIN_VALUE NEGATIVE_INFINITY
    POSITIVE_INFINITY
";

pub(super) const OBJECT_KEYWORDS: &str = "
    const delete function get in instanceof new of set this typeof var void
";

pub(super) const PRIMITIVES: &str = "Infinity NaN false null true undefined";

pub(super) const PROCESS_FUNCTIONS: &str = "
    abort chdir cwd disconnect exit getegid geteuid getgid getuid hrtime kill memoryUsage nextTick
    send setgid setuid umask uptime
";

pub(super) const PROMISE_FUNCTIONS: &str = "all catch finally race reject resolve then";

/// The words that the specification reserves for future use or in strict
/// mode code.
pub(super) const RESERVED: &str = "enum implements interface private protected public static";

pub(super) const KEYWORDS: &str = "
    arguments async class const delete extends function get in instanceof let new of set super this
    typeof var void yield
";
