//! Clean-room C++, from the C++23 standard, the GCC manual, the Qt
//! documentation and black-box runs of the oracle. The rules of C (`c.rs`)
//! apply, with the C++ words, raw strings and attributes. One builder makes
//! `C++` (with the Qt words) and `ISO C++` (without them); both include
//! `GCCExtensions`, the words of the GNU compilers.

use super::c::{
    CONTROL_FLOW, DEFINE, FORMAT, HEADER, OPERATORS, attribute, code, directive_comments, disabled,
    disabled_block, shared_contexts, string, suffix_end,
};
use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

#[cold]
pub(crate) fn syntax() -> Syntax {
    family(Lang::new(super::CPP), true)
}

#[cold]
pub(crate) fn iso_cpp() -> Syntax {
    family(Lang::new(super::ISO_CPP), false)
}

#[cold]
pub(crate) fn gcc_extensions() -> Syntax {
    Lang::new(super::GCC)
        .list("gcc extensions", GCC_EXTENSIONS)
        .list("gcc functions", GCC_FUNCTIONS)
        .list("gcc types", GCC_TYPES)
        .list("gcc macros", GCC_MACROS)
        .context("Normal", Normal, |c| {
            c.include("Words").rule(M::Re(r"\w+"), Normal, Stay)
        })
        .context("Words", Normal, |c| {
            c.rule(M::Re(r"__attribute__\b"), Extension, Push("Attribute"))
                .rule(M::Re(r"__builtin_\w*"), Function, Stay)
                .rule(M::Kw("gcc extensions"), Extension, Stay)
                .rule(M::Kw("gcc functions"), Function, Stay)
                .rule(M::Kw("gcc types"), DataType, Stay)
                .rule(M::Kw("gcc macros"), Other, Stay)
        })
        .context("Attribute", Extension, |c| {
            c.rule(M::Str("))"), Extension, Pop(1))
                .rule(M::Str("(("), Extension, Stay)
                .rule(M::Char('('), Extension, Push("Parentheses"))
                .line_end(Pop(1))
        })
        .context("Parentheses", Extension, |c| {
            c.rule(M::Char(')'), Extension, Pop(1))
                .rule(M::Re(r#""[^"]*"?"#), String, Stay)
        })
        .build()
}

/// C++ with its file name patterns; `qt` adds the Qt words.
#[cold]
fn family(lang: Lang, qt: bool) -> Syntax {
    let lang = lang.additional_delims("\"#");
    let lang = if qt {
        lang.list("attributes", ATTRIBUTES)
            .list("control flow", CONTROL_FLOW)
            .list("cpp control flow", CPP_CONTROL_FLOW)
            .list("keywords", KEYWORDS)
            .list("macros", MACROS)
            .list("types", TYPES)
            .list("qt", QT_WORDS)
            .list("qt functions", QT_FUNCTIONS)
    } else {
        lang.list_include("attributes", "C++", "attributes")
            .list_include("control flow", "C++", "control flow")
            .list_include("cpp control flow", "C++", "cpp control flow")
            .list_include("keywords", "C++", "keywords")
            .list_include("macros", "C++", "macros")
            .list_include("types", "C++", "types")
            .list("qt", &[])
            .list("qt functions", &[])
    };
    let lang = lang
        .context("Normal", Normal, |c| directives(c).include("Code"))
        .context("Code", Normal, |c| {
            code(
                c.rule(
                    M::Re(r#"(?:u8|[uUL])?R"([^(\s]{0,16})\("#),
                    String,
                    Push("Raw String"),
                )
                .rule(
                    M::Re(r#"(?:u8|[uUL])?"(?=(?:[^"\\]|\\.)*"(?:sv?\b|_))"#),
                    String,
                    Push("Suffixed String"),
                )
                .rule(M::Re("0'[0-7](?:'?[0-7])*"), BaseN, Push("Int Suffix")),
            )
            .rule(M::Str("[["), Operator, Push("Attribute"))
            .rule(M::Re(r"std::"), BuiltIn, Stay)
            .include("Words##GCCExtensions")
            .rule(M::Kw("qt"), Extension, Stay)
            .rule(M::Kw("qt functions"), Function, Stay)
            .rule(M::Kw("control flow"), ControlFlow, Stay)
            .rule(M::Kw("cpp control flow"), ControlFlow, Stay)
            .rule(M::Kw("keywords"), Keyword, Stay)
            .rule(M::Kw("types"), DataType, Stay)
            .rule(M::Kw("attributes"), Attribute, Stay)
            .rule(M::Kw("macros"), Other, Stay)
            .rule(M::Re(r"[A-Za-z]\w*_t(?:ype)?\b"), DataType, Stay)
            .rule(
                M::Re(r"(?:[gms]_\w*|[a-z](?:\w*[^\W_])?_)(?!\w)"),
                Variable,
                Stay,
            )
            .rule(M::Re(r"[A-Za-z_]\w*"), Normal, Stay)
            .rule(M::AnyOf(OPERATORS), Operator, Stay)
            .rule(M::AnyOf("$@`"), Error, Stay)
            .rule(M::Re("#.*"), Error, Stay)
        })
        .context("Raw String", VerbatimString, |c| {
            c.rule_with(M::Str(")%1\""), String, Pop(1), opts().dynamic())
                .rule(M::Re(FORMAT), SpecialChar, Stay)
                .rule(M::Re(FIELD), SpecialChar, Stay)
        })
        .context("Attribute", Attribute, |c| {
            attribute(c)
                .rule(M::Str("//"), Comment, Push("Line Comment"))
                .rule(M::Str("/*"), Comment, Push("Block Comment"))
                .rule(M::Char('"'), String, Push("Suffixed String"))
                .rule(M::Re(r"[A-Z][A-Z0-9_]{2,}\b"), Normal, Stay)
                .rule(M::Re(r"using\b"), Keyword, Stay)
                .rule(M::Re(r"\w+"), Attribute, Stay)
                .rule(M::AnyOf("!#%&()*+,-./:<=>?[]^{|}~"), Operator, Stay)
        })
        .context("Suffixed String", String, |c| {
            string(
                c.rule(M::Char('"'), String, PopPush(1, "String Suffix"))
                    .rule(M::Re(FIELD), SpecialChar, Stay),
            )
        })
        .context("String Suffix", BuiltIn, |c| {
            c.rule(M::Re(r"sv?\b"), BuiltIn, Pop(1))
                .rule(M::Re(r"_\w*"), Operator, Pop(1))
                .fallthrough(Pop(1))
        })
        .context("Include", Preprocessor, |c| {
            directive_comments(c.rule(M::Re(HEADER), Import, PopPush(1, "Directive End")))
        })
        .context("Disabled", Comment, |c| {
            disabled(
                c.rule_with(
                    M::Re(r"#\s*else\b"),
                    Preprocessor,
                    Pop(1),
                    opts().first_non_space(),
                )
                .rule_with(
                    M::Re(r"#\s*elif\b"),
                    Preprocessor,
                    Pop(1),
                    opts().first_non_space().lookahead(),
                ),
            )
        })
        .context("Disabled Block", Comment, disabled_block)
        .context("Directive End", Preprocessor, |c| {
            directive_comments(c.rule(M::Spaces, Preprocessor, Stay))
                .fallthrough(PopPush(1, "Unknown Directive"))
        })
        .context("Embed", Preprocessor, |c| {
            directive_comments(c.rule(M::Re(HEADER), Import, Stay))
        })
        .context("Define", Preprocessor, |c| {
            c.rule(M::LineContinue('\\'), Operator, Stay)
                .rule(M::Spaces, Preprocessor, Stay)
                .rule(M::Re("##?"), Operator, Stay)
                .include("Code")
                .rule(M::Char('\\'), Error, Stay)
                .line_end(Pop(1))
        })
        .context("Int Suffix", Error, |c| {
            suffix_end(
                c.rule(
                    M::Re(r"(?:[uU](?:ll|LL|[lLzZ])?|(?:ll|LL|[lLzZ])[uU]?)\b"),
                    BuiltIn,
                    Stay,
                )
                .include("Literal Suffix"),
            )
        })
        .context("Float Suffix", Error, |c| {
            suffix_end(
                c.include("Literal Suffix")
                    .rule(M::AnyOf("fFlL"), BuiltIn, Stay),
            )
        })
        .context("Literal Suffix", Error, |c| {
            c.rule(M::Re(r"(?:h|min|s|ms|us|ns|d|y|i|il|if)\b"), BuiltIn, Stay)
                .rule(M::Re(r"_\w*"), Operator, Pop(1))
        });
    shared_contexts(lang)
        .context("Line Comment", Comment, |c| {
            c.rule(M::Spaces, Comment, Stay)
                .rule(M::LineContinue('\\'), Error, Stay)
                .include("##Comments")
                .line_end(Pop(1))
        })
        .context("String", String, |c| {
            string(c.rule(M::Re(FIELD), SpecialChar, Stay))
        })
        .build()
}

const FIELD: &str =
    r#"\{(?:\{|[0-9]*(?:\}|:(?:[^{}%"\\]|\{(?:\}|[0-9](?:\}|[0-9](?:\}|[0-9]\}))))*\}))|\}\}"#;

#[cold]
fn directives(c: Ctx) -> Ctx {
    let line = |c: Ctx, re, context| {
        c.rule_with(
            M::Re(re),
            Preprocessor,
            Push(context),
            opts().first_non_space(),
        )
    };
    let c = line(c, r"#\s*if\s+0\s*(?=$|//)", "Disabled");
    let c = line(c, r"#\s*include(?:_next)?\b\s*", "Include");
    let c = line(c, r"#\s*embed\b\s*", "Embed");
    let c = line(c, DEFINE, "Define");
    let c = line(c, r"#\s*undef\b(?:\s+[A-Za-z_]\w*)?", "Define");
    let c = line(c, r"#\s*(?:else|endif)\b", "Directive End");
    let c = line(
        c,
        concat!(
            r"#\s*(?:(?:if|ifdef|ifndef|elif|elifdef|elifndef)\b(?!\s*$)",
            r"|(?:line|error|warning|pragma)\b|[0-9])"
        ),
        "Preprocessor",
    )
    .rule_with(M::Re(r"#(?=\s*$)"), Error, Stay, opts().first_non_space());
    line(c, r"#\s*", "Unknown Directive")
}

const ATTRIBUTES: &[&str] = &[
    "const",
    "extern",
    "mutable",
    "register",
    "static",
    "thread_local",
    "volatile",
];

const CPP_CONTROL_FLOW: &[&str] = &["catch", "co_await", "co_return", "co_yield", "throw", "try"];

const KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "auto",
    "bitand",
    "bitor",
    "class",
    "compl",
    "concept",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "decltype",
    "delete",
    "dynamic_cast",
    "enum",
    "explicit",
    "export",
    "false",
    "final",
    "friend",
    "import",
    "inline",
    "module",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "override",
    "private",
    "protected",
    "public",
    "reinterpret_cast",
    "requires",
    "sizeof",
    "static_assert",
    "static_cast",
    "struct",
    "template",
    "this",
    "true",
    "typedef",
    "typeid",
    "typename",
    "union",
    "using",
    "virtual",
    "xor",
    "xor_eq",
];

const MACROS: &[&str] = &[
    "_Pragma",
    "__DATE__",
    "__FILE__",
    "__LINE__",
    "__STDC__",
    "__TIME__",
    "__func__",
    "__has_include",
    "__unix__",
    "assert",
    "linux",
];

const TYPES: &[&str] = &[
    "FILE",
    "_Decimal128",
    "_Decimal32",
    "_Decimal64",
    "bool",
    "char",
    "char16_t",
    "char32_t",
    "char8_t",
    "clock_t",
    "div_t",
    "double",
    "float",
    "fpos_t",
    "int",
    "int16_t",
    "int32_t",
    "int64_t",
    "int8_t",
    "int_fast8_t",
    "int_least8_t",
    "intmax_t",
    "intptr_t",
    "ldiv_t",
    "long",
    "max_align_t",
    "nullptr_t",
    "ptrdiff_t",
    "short",
    "sig_atomic_t",
    "signed",
    "size_t",
    "ssize_t",
    "time_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uint8_t",
    "uintmax_t",
    "uintptr_t",
    "unsigned",
    "va_list",
    "void",
    "wchar_t",
];
const GCC_EXTENSIONS: &[&str] = &[
    "__alignof__",
    "__asm__",
    "__attribute__",
    "__complex__",
    "__const__",
    "__declspec",
    "__extension__",
    "__imag__",
    "__inline__",
    "__label__",
    "__real__",
    "__restrict",
    "__restrict__",
    "__thread",
    "__typeof__",
    "typeof",
];

const GCC_FUNCTIONS: &[&str] = &[
    "__atomic_compare_exchange_n",
    "__atomic_exchange_n",
    "__atomic_fetch_add",
    "__atomic_load_n",
    "__atomic_store_n",
    "__atomic_thread_fence",
    "__has_trivial_destructor",
    "__is_pod",
    "__sync_bool_compare_and_swap",
    "__sync_fetch_and_add",
    "__sync_synchronize",
];

const GCC_TYPES: &[&str] = &["__float128", "__float80", "__fp16", "__int128"];

const GCC_MACROS: &[&str] = &[
    "__BASE_FILE__",
    "__BYTE_ORDER__",
    "__CHAR_BIT__",
    "__COUNTER__",
    "__FUNCTION__",
    "__GNUC_MINOR__",
    "__GNUC_PATCHLEVEL__",
    "__GNUC__",
    "__INCLUDE_LEVEL__",
    "__INT_MAX__",
    "__OPTIMIZE__",
    "__ORDER_LITTLE_ENDIAN__",
    "__PRETTY_FUNCTION__",
    "__SIZEOF_INT__",
    "__STDC_VERSION__",
    "__STDC__",
    "__VERSION__",
    "__cplusplus",
    "__linux__",
    "__x86_64__",
];

const QT_WORDS: &[&str] = &[
    "QAbstractButton",
    "QAbstractItemModel",
    "QAbstractListModel",
    "QAbstractTableModel",
    "QAction",
    "QApplication",
    "QBrush",
    "QBuffer",
    "QByteArray",
    "QByteArrayLiteral",
    "QChar",
    "QCheckBox",
    "QColor",
    "QComboBox",
    "QCommandLineParser",
    "QCoreApplication",
    "QCursor",
    "QDate",
    "QDateTime",
    "QDebug",
    "QDialog",
    "QDialogButtonBox",
    "QDir",
    "QDockWidget",
    "QDoubleSpinBox",
    "QElapsedTimer",
    "QEvent",
    "QEventLoop",
    "QFile",
    "QFileDialog",
    "QFileInfo",
    "QFont",
    "QFontMetrics",
    "QFormLayout",
    "QFrame",
    "QFuture",
    "QGraphicsScene",
    "QGraphicsView",
    "QGridLayout",
    "QGroupBox",
    "QGuiApplication",
    "QHBoxLayout",
    "QHash",
    "QHeaderView",
    "QIODevice",
    "QIcon",
    "QImage",
    "QInputDialog",
    "QItemSelectionModel",
    "QJsonArray",
    "QJsonDocument",
    "QJsonObject",
    "QJsonValue",
    "QKeyEvent",
    "QKeySequence",
    "QLabel",
    "QLatin1Char",
    "QLatin1String",
    "QLayout",
    "QLineEdit",
    "QLinkedList",
    "QList",
    "QListView",
    "QListWidget",
    "QLocale",
    "QMainWindow",
    "QMap",
    "QMenu",
    "QMenuBar",
    "QMessageBox",
    "QMetaObject",
    "QMimeData",
    "QModelIndex",
    "QMouseEvent",
    "QMultiMap",
    "QMutex",
    "QMutexLocker",
    "QNetworkAccessManager",
    "QNetworkReply",
    "QNetworkRequest",
    "QObject",
    "QPaintEvent",
    "QPainter",
    "QPen",
    "QPixmap",
    "QPlainTextEdit",
    "QPoint",
    "QPointF",
    "QPointer",
    "QProcess",
    "QProgressBar",
    "QPushButton",
    "QQmlApplicationEngine",
    "QQmlEngine",
    "QQueue",
    "QQuickItem",
    "QRadioButton",
    "QReadWriteLock",
    "QRect",
    "QRectF",
    "QRegExp",
    "QRegularExpression",
    "QResizeEvent",
    "QScopedPointer",
    "QScrollArea",
    "QSemaphore",
    "QSet",
    "QSettings",
    "QSharedPointer",
    "QShortcut",
    "QSize",
    "QSizeF",
    "QSlider",
    "QSortFilterProxyModel",
    "QSpinBox",
    "QSplitter",
    "QSqlDatabase",
    "QSqlQuery",
    "QStack",
    "QStandardItem",
    "QStandardItemModel",
    "QStatusBar",
    "QString",
    "QStringList",
    "QStringListModel",
    "QStringLiteral",
    "QStringView",
    "QStyle",
    "QSystemTrayIcon",
    "QTabWidget",
    "QTableView",
    "QTableWidget",
    "QTcpServer",
    "QTcpSocket",
    "QTemporaryFile",
    "QTest",
    "QTextEdit",
    "QTextStream",
    "QThread",
    "QThreadPool",
    "QTime",
    "QTimer",
    "QToolBar",
    "QToolButton",
    "QTranslator",
    "QTreeView",
    "QTreeWidget",
    "QUdpSocket",
    "QUrl",
    "QUuid",
    "QVBoxLayout",
    "QValidator",
    "QVariant",
    "QVector",
    "QWaitCondition",
    "QWeakPointer",
    "QWidget",
    "QXmlStreamReader",
    "QXmlStreamWriter",
    "Q_ASSERT",
    "Q_ASSERT_X",
    "Q_CLASSINFO",
    "Q_D",
    "Q_DECLARE_METATYPE",
    "Q_DECLARE_PRIVATE",
    "Q_DECL_EXPORT",
    "Q_DECL_IMPORT",
    "Q_DECL_OVERRIDE",
    "Q_DISABLE_COPY",
    "Q_EMIT",
    "Q_ENUM",
    "Q_ENUMS",
    "Q_FLAG",
    "Q_FLAGS",
    "Q_FOREACH",
    "Q_FOREVER",
    "Q_GADGET",
    "Q_INTERFACES",
    "Q_INVOKABLE",
    "Q_LIKELY",
    "Q_NAMESPACE",
    "Q_NOREPLY",
    "Q_OBJECT",
    "Q_OS_LINUX",
    "Q_OS_WIN",
    "Q_PLUGIN_METADATA",
    "Q_PROPERTY",
    "Q_Q",
    "Q_REVISION",
    "Q_SIGNALS",
    "Q_SLOTS",
    "Q_UNLIKELY",
    "Q_UNUSED",
    "Qt",
    "SIGNAL",
    "SLOT",
    "emit",
    "foreach",
    "forever",
    "qint16",
    "qint32",
    "qint64",
    "qint8",
    "qlonglong",
    "qreal",
    "quint16",
    "quint32",
    "quint64",
    "quint8",
    "qulonglong",
    "signals",
    "slots",
    "uchar",
    "uint",
    "ulong",
    "ushort",
];

const QT_FUNCTIONS: &[&str] = &[
    "connect",
    "disconnect",
    "qAbs",
    "qBound",
    "qCritical",
    "qDebug",
    "qDeleteAll",
    "qFatal",
    "qFuzzyCompare",
    "qHash",
    "qInfo",
    "qInstallMessageHandler",
    "qMakePair",
    "qMax",
    "qMin",
    "qPrintable",
    "qRegisterMetaType",
    "qRound",
    "qSort",
    "qSwap",
    "qUtf8Printable",
    "qWarning",
    "qgetenv",
    "qmlRegisterType",
    "qobject_cast",
    "qrand",
    "qsrand",
    "qvariant_cast",
    "tr",
];
