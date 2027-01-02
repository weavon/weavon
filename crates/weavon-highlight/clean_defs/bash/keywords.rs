pub(super) const BUILTINS: &str = "
    . : alias bg bind builtin caller cd command compgen complete coproc declare dirs disown echo
    enable eval exec exit export fc fg getopts hash help history jobs kill let local logout popd
    printf pushd pwd read readonly set shift shopt source suspend test time times trap type typeset
    ulimit umask unalias unset wait
";

pub(super) const CONTROL_FLOW: &str = "
    break case continue do done elif else fi for if return select then until while
";

pub(super) const UNIX_COMMANDS: &str = "
    apm apropos ar arch as autoheader awk base64 basename bash bc bison bunzip2 bzcat bzcmp bzdiff
    bzegrep bzfgrep bzgrep bzip2 bzip2recover bzless bzmore cal cat cc chfn chgrp chmod chown chroot
    chsh cksum clang clear cmake cmp co col comm cp cpio cpp crontab csplit cut date dc dd df diff
    diff3 dir dirname dmesg du ed egrep env expand expr false fgrep file find flex fmt fold free ftp
    funzip fuser gawk gc gcc gdb getopt gettext gettextize gimp git grep groff groups gs gunzip
    gzexe gzip head hexdump hostname iconv id install join killall last ld ldd less lex link ln
    locate login logname lp lpr ls lynx lzcat lzcmp lzdiff lzegrep lzfgrep lzgrep lzless lzma
    lzmainfo lzmore m4 make man md5sum mesg mkdir mkfifo mknod mktemp more mount msgfmt mv nano
    netstat nice nl nm nohup nop od passwd paste patch pathchk perl ping pinky pr printenv prune ps
    ptx rcs readlink realpath red rev rm rmdir rsync sash scp sed seq sh sha1sum sha224sum sha256sum
    sha384sum sha512sum shred size skill sleep slogin sort sox split ssh ssh-add ssh-agent
    ssh-keygen ssh-keyscan stat stdbuf strings strip stty su sudo sum svn sync tac tail tar tee
    touch tput tr true truncate tsort tty umount uname unexpand uniq unlink unlzma unxz unzip uptime
    users uuidgen vi w wall wc wget whatis whereis which who whoami write xargs xz xzcat yacc yes
    zcat zcmp zdiff zegrep zfgrep zforce zgrep zip zless zmore znew zsh
";
