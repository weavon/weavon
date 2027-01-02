//! Clean-room CMake syntax.

use super::{Lang, M, Switch::*, common, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const COMMANDS: &str = "
    add_compile_definitions add_compile_options add_custom_command add_custom_target add_definitions
    add_dependencies add_executable add_library add_subdirectory add_test aux_source_directory block
    build_command cmake_host_system_information cmake_language cmake_minimum_required
    cmake_parse_arguments cmake_path cmake_policy configure_file create_test_sourcelist
    define_property enable_language enable_testing endblock endfunction endmacro execute_process
    export file find_file find_library find_package find_path find_program function
    get_cmake_property get_directory_property get_filename_component get_property
    get_source_file_property get_target_property get_test_property include include_directories
    include_external_msproject include_guard install link_directories link_libraries list load_cache
    macro mark_as_advanced math message option project remove_definitions set
    set_directory_properties set_property set_source_files_properties set_target_properties
    set_tests_properties site_name source_group string target_compile_definitions
    target_compile_features target_compile_options target_include_directories
    target_link_directories target_link_libraries target_link_options target_sources try_compile
    try_run unset
";
const CONTROL: &str = "
    break continue else elseif endforeach endif endwhile foreach if return while
";
const CONDITIONS: &str = "
    AND COMMAND DEFINED EQUAL EXISTS GREATER GREATER_EQUAL IN_LIST IS_ABSOLUTE IS_DIRECTORY
    IS_SYMLINK LESS LESS_EQUAL MATCHES NEWER_THAN NOT OR PATH_EQUAL POLICY STREQUAL STRGREATER
    STRGREATER_EQUAL STRLESS STRLESS_EQUAL TARGET TEST VERSION_EQUAL VERSION_GREATER
    VERSION_GREATER_EQUAL VERSION_LESS VERSION_LESS_EQUAL
";
const LEVELS: &str = "
    AUTHOR_WARNING CHECK_FAIL CHECK_PASS CHECK_START DEBUG DEPRECATION FATAL_ERROR NOTICE SEND_ERROR
    STATUS TRACE VERBOSE WARNING
";
const VARIABLES: &str = "
    APPLE BUILD_SHARED_LIBS CMAKE_BINARY_DIR CMAKE_BUILD_TYPE CMAKE_COMMAND CMAKE_CURRENT_BINARY_DIR
    CMAKE_CURRENT_FUNCTION CMAKE_CURRENT_LIST_DIR CMAKE_CURRENT_LIST_FILE CMAKE_CURRENT_SOURCE_DIR
    CMAKE_CXX_COMPILER CMAKE_CXX_FLAGS CMAKE_CXX_STANDARD CMAKE_C_COMPILER CMAKE_C_FLAGS
    CMAKE_C_STANDARD CMAKE_GENERATOR CMAKE_INSTALL_PREFIX CMAKE_MODULE_PATH CMAKE_SOURCE_DIR
    CMAKE_SYSTEM_NAME LINUX MSVC PROJECT_BINARY_DIR PROJECT_NAME PROJECT_SOURCE_DIR PROJECT_VERSION
    UNIX WIN32
";
const OPTIONS: &str = "
    ALIAS APPEND ASM C CACHE COMPONENT COMPONENTS CUDA CXX DESTINATION EXCLUDE_FROM_ALL
    FILES_MATCHING IMPORTED IN INTERFACE LANGUAGE LANGUAGES LISTS MODULE NONE OPTIONAL PARENT_SCOPE
    PATTERN PERMISSIONS PRIVATE PUBLIC REGEX REPLACE REQUIRED SHARED STATIC SYSTEM UNSET VERSION
";
const PACKAGES: &str = "
    BZip2 Boost CURL Clang Freetype GLUT Git JPEG LLVM LibXml2 Lua MPI OpenGL OpenSSL PNG PkgConfig
    Python Python2 Python3 SQLite3 Threads Vulkan X11 ZLIB
";
const INSTALL: &str = "
    ARCHIVE BUNDLE COMPONENT CONFIGURATIONS DESTINATION EXPORT FILE_SET FRAMEWORK INCLUDES LIBRARY
    NAMELINK_COMPONENT NAMELINK_ONLY NAMELINK_SKIP OBJECTS OPTIONAL PERMISSIONS PRIVATE_HEADER
    PUBLIC_HEADER RESOURCE RUNTIME
";

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::CMAKE)
        .list("commands", COMMANDS)
        .list("control", CONTROL)
        .list("conditions", CONDITIONS)
        .list("levels", LEVELS)
        .list("values", "FALSE N NO OFF ON TRUE Y YES")
        .list("variables", VARIABLES)
        .list("options", OPTIONS)
        .list("packages", PACKAGES)
        .list("install", INSTALL);
        "Normal", Normal {
            use |c| {
                let command = opts().insensitive();
                c.include("Comments")
                    .rule_with(M::Word("message"), Keyword, Push("Message"), command)
                    .rule_with(M::Word("find_package"), Keyword, Push("Find Package"), command)
                    .rule_with(M::Word("install"), Keyword, Push("Install"), command)
                    .rule_with(
                        M::Re(r"\b(?:add_(?:executable|library|custom_target)|target_[a-z_]+)(?=[ \t]*\()"),
                        Keyword, Push("Target Command"), command,
                    )
                    .rule(M::KwI("control"), ControlFlow, Push("Control"))
                    .rule(M::KwI("commands"), Keyword, Push("Command"))
                    .rule(M::Ident, Function, Push("Unknown"))
            };
        }
        "Command", Normal { include "Options"; include "Arguments"; }
        "Unknown", Normal { include "Arguments"; }
        "Message", Normal { words "levels" Other; include "Arguments"; }
        "Control", Normal { words "conditions" Other; include "Options"; include "Arguments"; }
        "Find Package", Normal { words "packages" Import; include "Options"; include "Arguments"; }
        "Target Command", Normal {
            Char('(') => Normal, PopPush(1, "First Target");
            include "Comments";
            Spaces => Normal;
            otherwise Pop(1);
        }
        "First Target", Normal {
            Spaces => Normal;
            Re(r"[A-Za-z0-9_.+-]+(?:::[A-Za-z0-9_.+-]+)?") => BaseN, PopPush(1, "Command");
            otherwise PopPush(1, "Command");
        }
        "Install", Normal {
            Word("TARGETS") => Other, Push("Install Targets");
            words "install" Other;
            include "Options";
            include "Arguments";
        }
        "Install Targets", Normal {
            Kw("install") => Other, Pop(1);
            Re(r"[\w.+-]+(?:::[\w.+-]+)?") => BaseN;
            Spaces => Normal;
            otherwise Pop(1);
        }
        "Options", Normal { words "options" Other; }
        "Arguments", Normal {
            include "Comments";
            Char(')') => Normal, Pop(1);
            Char('(') => Normal;
            Char('"') => String, Push("String");
            Re(r"\[(=*)\[") => String, Push("Bracket Arg");
            words_i "values" Other;
            words "variables" DecVal;
            include "Expansions";
            Re(r"(?<![\w.])[0-9]+\.[0-9][0-9.]*") => DataType;
            Re(r"(?<![\w.+-])[\w.+-]+::[\w.+-]+") => BaseN;
            Ident => Normal;
        }
        "Expansions", Normal {
            Re(r"\$(?:ENV|CACHE)\{[^{}]*\}") => Float;
            Re(r"\$\{[^{}]*\}") => DecVal;
            Str("$<") => Other, Push("Generator Expression");
        }
        "Generator Expression", Normal {
            Char('>') => Other, Pop(1);
            include "Expansions";
            Re(r"[A-Z_][A-Z0-9_]*") => Keyword;
        }
        "String", String {
            Char('"') => String, Pop(1);
            Re(r"\\.") => SpecialChar;
            include "Expansions";
        }
        "Bracket Arg", String { dynamic; Str("]%1]") => String, Pop(1), dynamic; }
        "Comments", Normal {
            Re(r"#\[(=*)\[") => Comment, Push("Bracket Comment");
            use common::hash_comment;
        }
        "Bracket Comment", Comment {
            dynamic;
            Str("]%1]") => Comment, Pop(1), dynamic;
            include "##Comments";
        }
    };
    common::hash_comment_context(lang).build()
}
