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

pub(crate) fn syntax() -> Syntax {
    family(Lang::new(super::CPP), true)
}

pub(crate) fn iso_cpp() -> Syntax {
    family(Lang::new(super::ISO_CPP), false)
}

pub(crate) fn gcc_extensions() -> Syntax {
    contexts! { Lang::new(super::GCC)
        .list("gcc extensions", GCC_EXTENSIONS)
        .list("gcc functions", GCC_FUNCTIONS)
        .list("gcc types", "__float128 __float80 __fp16 __int128")
        .list("gcc macros", GCC_MACROS);
        "Normal", Normal { include "Words"; Re(r"\w+") => Normal; }
        "Words", Normal {
            Re(r"__attribute__\b") => Extension, Push("Attribute");
            Re(r"__builtin_\w*") => Function;
            words "gcc extensions" Extension, "gcc functions" Function, "gcc types" DataType;
            words "gcc macros" Other;
        }
        "Attribute", Extension {
            Str("))") => Extension, Pop(1);
            Str("((") => Extension;
            Char('(') => Extension, Push("Parentheses");
            end Pop(1);
        }
        "Parentheses", Extension { Char(')') => Extension, Pop(1); Re(r#""[^"]*"?"#) => String; }
    }
    .build()
}

/// C++ with its file name patterns; `qt` adds the Qt words.
fn family(lang: Lang, qt: bool) -> Syntax {
    let lang = lang
        .additional_delims("\"#")
        .list(
            "attributes",
            "const extern mutable register static thread_local volatile",
        )
        .list("control flow", CONTROL_FLOW)
        .list(
            "cpp control flow",
            "catch co_await co_return co_yield throw try",
        )
        .list("keywords", KEYWORDS)
        .list("macros", MACROS)
        .list("types", TYPES)
        .list("qt", if qt { QT_WORDS } else { "" })
        .list("qt functions", if qt { QT_FUNCTIONS } else { "" });
    let lang = contexts! { lang;
        "Normal", Normal { use directives; include "Code"; }
        "Code", Normal {
            Re(r#"(?:u8|[uUL])?R"([^(\s]{0,16})\("#) => String, Push("Raw String");
            Re(r#"(?:u8|[uUL])?"(?=(?:[^"\\]|\\.)*"(?:sv?\b|_))"#) => String, Push("Suffixed String");
            Re("0'[0-7](?:'?[0-7])*") => BaseN, Push("Int Suffix");
            use code;
            Str("[[") => Operator, Push("Attribute");
            Re(r"std::") => BuiltIn;
            include "Words##GCCExtensions";
            words "qt" Extension, "qt functions" Function, "control flow" ControlFlow, "cpp control flow" ControlFlow;
            words "keywords" Keyword, "types" DataType, "attributes" Attribute, "macros" Other;
            Re(r"[A-Za-z]\w*_t(?:ype)?\b") => DataType;
            Re(r"(?:[gms]_\w*|[a-z](?:\w*[^\W_])?_)(?!\w)") => Variable;
            Re(r"[A-Za-z_]\w*") => Normal;
            AnyOf(OPERATORS) => Operator;
            AnyOf("$@`") => Error;
            Re("#.*") => Error;
        }
        "Raw String", VerbatimString {
            Str(")%1\"") => String, Pop(1), dynamic;
            Re(FORMAT) => SpecialChar;
            Re(FIELD) => SpecialChar;
        }
        "Attribute", Attribute {
            use attribute;
            Str("//") => Comment, Push("Line Comment");
            Str("/*") => Comment, Push("Block Comment");
            Char('"') => String, Push("Suffixed String");
            Re(r"[A-Z][A-Z0-9_]{2,}\b") => Normal;
            Re(r"using\b") => Keyword;
            Re(r"\w+") => Attribute;
            AnyOf("!#%&()*+,-./:<=>?[]^{|}~") => Operator;
        }
        "Suffixed String", String {
            Char('"') => String, PopPush(1, "String Suffix");
            Re(FIELD) => SpecialChar;
            use string;
        }
        "String Suffix", BuiltIn {
            Re(r"sv?\b") => BuiltIn, Pop(1);
            Re(r"_\w*") => Operator, Pop(1);
            otherwise Pop(1);
        }
        "Include", Preprocessor {
            Re(HEADER) => Import, PopPush(1, "Directive End");
            use directive_comments;
        }
        "Disabled", Comment {
            Re(r"#\s*else\b") => Preprocessor, Pop(1), first_non_space;
            Re(r"#\s*elif\b") => Preprocessor, Pop(1), first_non_space.lookahead;
            use disabled;
        }
        "Disabled Block", Comment { use disabled_block; }
        "Directive End", Preprocessor {
            Spaces => Preprocessor;
            use directive_comments;
            otherwise PopPush(1, "Unknown Directive");
        }
        "Embed", Preprocessor { Re(HEADER) => Import; use directive_comments; }
        "Define", Preprocessor {
            LineContinue('\\') => Operator;
            Spaces => Preprocessor;
            Re("##?") => Operator;
            include "Code";
            Char('\\') => Error;
            end Pop(1);
        }
        "Int Suffix", Error {
            Re(r"(?:[uU](?:ll|LL|[lLzZ])?|(?:ll|LL|[lLzZ])[uU]?)\b") => BuiltIn;
            include "Literal Suffix";
            use suffix_end;
        }
        "Float Suffix", Error {
            include "Literal Suffix";
            AnyOf("fFlL") => BuiltIn;
            use suffix_end;
        }
        "Literal Suffix", Error {
            Re(r"(?:h|min|s|ms|us|ns|d|y|i|il|if)\b") => BuiltIn;
            Re(r"_\w*") => Operator, Pop(1);
        }
    };
    contexts! { shared_contexts(lang);
        "Line Comment", Comment {
            Spaces => Comment;
            LineContinue('\\') => Error;
            include "##Comments";
            end Pop(1);
        }
        "String", String { Re(FIELD) => SpecialChar; use string; }
    }
    .build()
}

const FIELD: &str =
    r#"\{(?:\{|[0-9]*(?:\}|:(?:[^{}%"\\]|\{(?:\}|[0-9](?:\}|[0-9](?:\}|[0-9]\}))))*\}))|\}\}"#;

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

const KEYWORDS: &str = "
    alignas alignof and and_eq asm auto bitand bitor class compl concept const_cast consteval
    constexpr constinit decltype delete dynamic_cast enum explicit export false final friend import
    inline module namespace new noexcept not not_eq nullptr operator or or_eq override private
    protected public reinterpret_cast requires sizeof static_assert static_cast struct template this
    true typedef typeid typename union using virtual xor xor_eq
";

const MACROS: &str = "
    _Pragma __DATE__ __FILE__ __LINE__ __STDC__ __TIME__ __func__ __has_include __unix__ assert
    linux
";

const TYPES: &str = "
    FILE _Decimal128 _Decimal32 _Decimal64 bool char char16_t char32_t char8_t clock_t div_t double
    float fpos_t int int16_t int32_t int64_t int8_t int_fast8_t int_least8_t intmax_t intptr_t
    ldiv_t long max_align_t nullptr_t ptrdiff_t short sig_atomic_t signed size_t ssize_t time_t
    uint16_t uint32_t uint64_t uint8_t uintmax_t uintptr_t unsigned va_list void wchar_t
";
const GCC_EXTENSIONS: &str = "
    __alignof__ __asm__ __attribute__ __complex__ __const__ __declspec __extension__ __imag__
    __inline__ __label__ __real__ __restrict __restrict__ __thread __typeof__ typeof
";

const GCC_FUNCTIONS: &str = "
    __atomic_compare_exchange_n __atomic_exchange_n __atomic_fetch_add __atomic_load_n
    __atomic_store_n __atomic_thread_fence __has_trivial_destructor __is_pod
    __sync_bool_compare_and_swap __sync_fetch_and_add __sync_synchronize
";

const GCC_MACROS: &str = "
    __BASE_FILE__ __BYTE_ORDER__ __CHAR_BIT__ __COUNTER__ __FUNCTION__ __GNUC_MINOR__
    __GNUC_PATCHLEVEL__ __GNUC__ __INCLUDE_LEVEL__ __INT_MAX__ __OPTIMIZE__ __ORDER_LITTLE_ENDIAN__
    __PRETTY_FUNCTION__ __SIZEOF_INT__ __STDC_VERSION__ __STDC__ __VERSION__ __cplusplus __linux__
    __x86_64__
";

const QT_WORDS: &str = "
    QAbstractButton QAbstractItemModel QAbstractListModel QAbstractTableModel QAction QApplication
    QBrush QBuffer QByteArray QByteArrayLiteral QChar QCheckBox QColor QComboBox QCommandLineParser
    QCoreApplication QCursor QDate QDateTime QDebug QDialog QDialogButtonBox QDir QDockWidget
    QDoubleSpinBox QElapsedTimer QEvent QEventLoop QFile QFileDialog QFileInfo QFont QFontMetrics
    QFormLayout QFrame QFuture QGraphicsScene QGraphicsView QGridLayout QGroupBox QGuiApplication
    QHBoxLayout QHash QHeaderView QIODevice QIcon QImage QInputDialog QItemSelectionModel QJsonArray
    QJsonDocument QJsonObject QJsonValue QKeyEvent QKeySequence QLabel QLatin1Char QLatin1String
    QLayout QLineEdit QLinkedList QList QListView QListWidget QLocale QMainWindow QMap QMenu
    QMenuBar QMessageBox QMetaObject QMimeData QModelIndex QMouseEvent QMultiMap QMutex QMutexLocker
    QNetworkAccessManager QNetworkReply QNetworkRequest QObject QPaintEvent QPainter QPen QPixmap
    QPlainTextEdit QPoint QPointF QPointer QProcess QProgressBar QPushButton QQmlApplicationEngine
    QQmlEngine QQueue QQuickItem QRadioButton QReadWriteLock QRect QRectF QRegExp QRegularExpression
    QResizeEvent QScopedPointer QScrollArea QSemaphore QSet QSettings QSharedPointer QShortcut QSize
    QSizeF QSlider QSortFilterProxyModel QSpinBox QSplitter QSqlDatabase QSqlQuery QStack
    QStandardItem QStandardItemModel QStatusBar QString QStringList QStringListModel QStringLiteral
    QStringView QStyle QSystemTrayIcon QTabWidget QTableView QTableWidget QTcpServer QTcpSocket
    QTemporaryFile QTest QTextEdit QTextStream QThread QThreadPool QTime QTimer QToolBar QToolButton
    QTranslator QTreeView QTreeWidget QUdpSocket QUrl QUuid QVBoxLayout QValidator QVariant QVector
    QWaitCondition QWeakPointer QWidget QXmlStreamReader QXmlStreamWriter Q_ASSERT Q_ASSERT_X
    Q_CLASSINFO Q_D Q_DECLARE_METATYPE Q_DECLARE_PRIVATE Q_DECL_EXPORT Q_DECL_IMPORT Q_DECL_OVERRIDE
    Q_DISABLE_COPY Q_EMIT Q_ENUM Q_ENUMS Q_FLAG Q_FLAGS Q_FOREACH Q_FOREVER Q_GADGET Q_INTERFACES
    Q_INVOKABLE Q_LIKELY Q_NAMESPACE Q_NOREPLY Q_OBJECT Q_OS_LINUX Q_OS_WIN Q_PLUGIN_METADATA
    Q_PROPERTY Q_Q Q_REVISION Q_SIGNALS Q_SLOTS Q_UNLIKELY Q_UNUSED Qt SIGNAL SLOT emit foreach
    forever qint16 qint32 qint64 qint8 qlonglong qreal quint16 quint32 quint64 quint8 qulonglong
    signals slots uchar uint ulong ushort
";

const QT_FUNCTIONS: &str = "
    connect disconnect qAbs qBound qCritical qDebug qDeleteAll qFatal qFuzzyCompare qHash qInfo
    qInstallMessageHandler qMakePair qMax qMin qPrintable qRegisterMetaType qRound qSort qSwap
    qUtf8Printable qWarning qgetenv qmlRegisterType qobject_cast qrand qsrand qvariant_cast tr
";
