use super::{EntryAccess, PathKind, WindowsAccount, WindowsEntry, WindowsGrant};

#[cfg(windows)]
pub(crate) use os::{accounts, entry_access};

#[cfg(windows)]
#[expect(
    clippy::disallowed_methods,
    reason = "`NativeHost` starts PowerShell and reads system environment variables here"
)]
mod os {
    use std::io::{self, BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use std::sync::Mutex;

    use weavon_ast::Text;

    use super::super::{Accounts, EntryAccess, WindowsAccounts};

    /// C# code that reads the owner and the access control list of a link
    /// itself, as SDDL text. It opens the link with
    /// `FILE_FLAG_OPEN_REPARSE_POINT`, so Windows does not follow the link,
    /// and reads the security through the handle.
    macro_rules! link {
        () => {
            "using System;using System.ComponentModel;using System.Runtime.InteropServices;\
        using Microsoft.Win32.SafeHandles;\
        public static class WeavonLink{\
        [DllImport(~kernel32.dll~,CharSet=CharSet.Unicode,SetLastError=true)]\
        static extern SafeFileHandle CreateFileW(string n,uint a,uint s,IntPtr p,uint d,uint f,IntPtr t);\
        [DllImport(~advapi32.dll~)]\
        static extern uint GetSecurityInfo(SafeFileHandle h,int o,uint i,IntPtr w,IntPtr g,IntPtr d,IntPtr s,out IntPtr sd);\
        [DllImport(~advapi32.dll~,CharSet=CharSet.Unicode,SetLastError=true)]\
        static extern bool ConvertSecurityDescriptorToStringSecurityDescriptorW(IntPtr sd,uint r,uint i,out IntPtr s,IntPtr l);\
        [DllImport(~kernel32.dll~)]\
        static extern IntPtr LocalFree(IntPtr p);\
        public static string Sddl(string n){\
        using(SafeFileHandle h=CreateFileW(n,0x20000,7,IntPtr.Zero,3,0x2200000,IntPtr.Zero)){\
        if(h.IsInvalid){throw new Win32Exception();}\
        IntPtr sd;uint e=GetSecurityInfo(h,1,5,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,out sd);\
        if(e!=0){throw new Win32Exception((int)e);}\
        try{IntPtr s;\
        if(!ConvertSecurityDescriptorToStringSecurityDescriptorW(sd,1,5,out s,IntPtr.Zero)){throw new Win32Exception();}\
        try{return Marshal.PtrToStringUni(s);}finally{LocalFree(s);}\
        }finally{LocalFree(sd);}}}}"
        };
    }

    /// Each query line holds the paths in UTF-8 and base64, with a comma
    /// between two paths, so no path character can end a string of the
    /// script. The script has no double quote, so the command line keeps it
    /// as one argument. The C# code of `link!` writes `~` for each double
    /// quote.
    ///
    /// `GetAccessControl` reads the target of a link, so the script reads the
    /// owner and the access control list of a symbolic link or a junction
    /// itself through `link!`.
    ///
    /// For a cmdlet of a module that is not loaded, Windows PowerShell
    /// searches each module of `PSModulePath`. With
    /// `$PSModuleAutoloadingPreference` at `None`, it does no such search,
    /// and a cmdlet that is not loaded fails at once.
    /// `[IO.File]::GetAttributes` gives the attributes of the entry itself.
    /// Only a reparse point can be a link, and its `LinkType` tells a link
    /// from another reparse point, such as a OneDrive file.
    const SCRIPT: &str = concat!(
        "$ErrorActionPreference='Stop';\
        $PSModuleAutoloadingPreference='None';\
        $w=[IO.StreamWriter]::new([Console]::OpenStandardOutput(),[Text.UTF8Encoding]::new($false));\
        $w.AutoFlush=$true;\
        $t=[System.Security.Principal.SecurityIdentifier];\
        $n=[System.Security.Principal.NTAccount];\
        $c='",
        link!(),
        "';\
        function N($s){try{$s.Translate($n).Value}catch{''}};\
        function W($s){$w.WriteLine($s)};\
        function L($p){if(-not ('WeavonLink' -as [type])){\
        Import-Module ($PSHOME+'\\Modules\\Microsoft.PowerShell.Utility');Add-Type -TypeDefinition ($c -replace '~',[char]34)};\
        $s=[System.Security.AccessControl.FileSecurity]::new();$s.SetSecurityDescriptorSddlForm([WeavonLink]::Sddl($p));$s};\
        try{W ('U '+[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value)}\
        catch{W ('X '+($_.Exception.Message -replace '\\s+',' '));exit 1};\
        while($null -ne ($l=[Console]::In.ReadLine())){\
        try{foreach($b in $l.Split(',')){\
        $p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($b));\
        $f=[IO.File]::GetAttributes($p);\
        $k='F';if($f.HasFlag([IO.FileAttributes]::Directory)){$k='D'};\
        if($f.HasFlag([IO.FileAttributes]::ReparsePoint)){\
        $i=if($k -eq 'D'){[IO.DirectoryInfo]::new($p)}else{[IO.FileInfo]::new($p)};\
        if($i.LinkType -eq 'SymbolicLink' -or $i.LinkType -eq 'Junction'){$k='L'}};\
        if($k -eq 'L'){$a=L $p}elseif($k -eq 'D'){$a=[IO.Directory]::GetAccessControl($p)}else{$a=[IO.File]::GetAccessControl($p)};\
        $o=$a.GetOwner($t);\
        W ('E '+$k+' '+$o.Value+' '+(N $o));\
        W ('S '+$a.GetSecurityDescriptorSddlForm('Access'));\
        foreach($r in $a.GetAccessRules($true,$true,$t)){\
        W ('A '+$r.AccessControlType.value__+' '+$r.FileSystemRights.value__+' '+$r.PropagationFlags.value__+' '+$r.IdentityReference.Value+' '+(N $r.IdentityReference))}};\
        W '.'}catch{W ('X '+($_.Exception.Message -replace '\\s+',' '))}}"
    );

    /// One PowerShell process for each run of Weavon. It ends when Weavon
    /// closes its input, also when Weavon stops.
    struct Session {
        _child: Child,
        input: ChildStdin,
        output: BufReader<ChildStdout>,
        user: String,
    }

    static SESSION: Mutex<Option<Session>> = Mutex::new(None);

    impl Session {
        fn start() -> io::Result<Session> {
            let (program, env) = super::windows_session_env(
                |name| std::env::var(name).ok().filter(|value| !value.is_empty()),
                |path| std::path::Path::new(path).is_dir(),
            );
            let mut command = Command::new(program);
            command
                .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            for (name, value) in env {
                command.env(name, value);
            }
            let mut child = command.spawn()?;
            let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
                return Err(io::Error::other("PowerShell has no pipe"));
            };
            let mut output = BufReader::new(output);
            let first = read_line(&mut output)?;
            if let Some(error) = first.strip_prefix("X ") {
                return Err(io::Error::other(error.to_owned()));
            }
            let user = first
                .strip_prefix("U ")
                .filter(|sid| sid.starts_with("S-1-"))
                .ok_or_else(|| io::Error::other("PowerShell gave no SID of the user"))?
                .to_owned();
            Ok(Session {
                _child: child,
                input,
                output,
                user,
            })
        }

        fn query(&mut self, paths: &[&str]) -> io::Result<String> {
            let line = paths
                .iter()
                .map(|path| base64(path.as_bytes()))
                .collect::<Vec<_>>()
                .join(",");
            writeln!(self.input, "{line}")?;
            self.input.flush()?;
            let mut out = String::new();
            loop {
                let line = read_line(&mut self.output)?;
                if line == "." {
                    return Ok(out);
                }
                if let Some(error) = line.strip_prefix("X ") {
                    return Err(io::Error::other(error.to_owned()));
                }
                out.push_str(&line);
                out.push('\n');
            }
        }
    }

    fn read_line(output: &mut BufReader<ChildStdout>) -> io::Result<String> {
        let mut line = String::new();
        if output.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "PowerShell stopped",
            ));
        }
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }

    fn with_session<T>(work: impl FnOnce(&mut Session) -> io::Result<T>) -> io::Result<T> {
        let mut slot = SESSION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(Session::start()?);
        }
        let Some(session) = slot.as_mut() else {
            return Err(io::Error::other("PowerShell did not start"));
        };
        let result = work(session);
        if result
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::UnexpectedEof)
        {
            *slot = None;
        }
        result
    }

    pub(crate) fn entry_access(paths: &[&str]) -> io::Result<Vec<EntryAccess>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let output = with_session(|session| session.query(paths))?;
        let entries = super::parse_windows(&output);
        if entries.len() != paths.len() {
            return Err(io::Error::other(
                "PowerShell did not give the permissions of each path",
            ));
        }
        Ok(entries)
    }

    pub(crate) fn accounts() -> io::Result<Accounts> {
        let user = with_session(|session| Ok(session.user.clone()))?;
        Ok(Accounts::Windows(WindowsAccounts {
            user: Text::from(user),
        }))
    }

    fn base64(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let value = chunk.iter().enumerate().fold(0u32, |value, (index, byte)| {
                value | (u32::from(*byte) << (16 - 8 * index))
            });
            for index in 0..4 {
                if index <= chunk.len() {
                    out.push(char::from(
                        ALPHABET[((value >> (18 - 6 * index)) & 63) as usize],
                    ));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[cfg(test)]
    mod tests {
        use super::base64;

        #[test]
        fn base64_gives_the_standard_text() {
            assert_eq!(base64(b""), "");
            assert_eq!(base64(b"f"), "Zg==");
            assert_eq!(base64(b"fo"), "Zm8=");
            assert_eq!(base64(b"foo"), "Zm9v");
            assert_eq!(base64("C:\\\u{e9}".as_bytes()), "Qzpcw6k=");
        }
    }
}

/// Windows gives each account full access to an entry with no access
/// control list or with a NULL list.
#[cfg_attr(not(windows), allow(dead_code, reason = "tested on each system"))]
fn parse_windows(output: &str) -> Vec<EntryAccess> {
    const GENERIC_ALL: u32 = 0x1000_0000;
    const ALLOW: &str = "0";
    const INHERIT_ONLY: u32 = 2;
    let account = |sid: &str, name: Option<&str>| WindowsAccount {
        sid: sid.into(),
        name: name.unwrap_or_default().trim().into(),
    };
    let mut entries: Vec<WindowsEntry> = Vec::new();
    for line in output.lines() {
        let mut fields = line.trim_end().splitn(6, ' ');
        match fields.next() {
            Some("S") => {
                let sddl = fields.next().unwrap_or_default();
                if has_access_list(sddl)
                    && let Some(entry) = entries.last_mut()
                {
                    entry.grants.clear();
                }
            }
            Some("E") => {
                let (Some(kind), Some(sid)) = (fields.next(), fields.next()) else {
                    continue;
                };
                let rest: Vec<&str> = fields.collect();
                entries.push(WindowsEntry {
                    kind: match kind {
                        "D" => PathKind::Directory,
                        "L" => PathKind::SymbolicLink,
                        _ => PathKind::File,
                    },
                    owner: account(sid, Some(&rest.join(" "))),
                    grants: vec![WindowsGrant {
                        account: account("S-1-1-0", Some("Everyone")),
                        rights: GENERIC_ALL,
                    }],
                });
            }
            Some("A") => {
                let (Some(kind), Some(rights), Some(propagation), Some(sid)) =
                    (fields.next(), fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let inherit_only =
                    !matches!(propagation.parse::<u32>(), Ok(bits) if bits & INHERIT_ONLY == 0);
                let Ok(rights) = rights.parse::<i64>() else {
                    continue;
                };
                if kind == ALLOW
                    && !inherit_only
                    && let Some(entry) = entries.last_mut()
                {
                    entry.grants.push(WindowsGrant {
                        account: account(sid, fields.next()),
                        rights: u32::try_from(rights & 0xFFFF_FFFF).unwrap_or(u32::MAX),
                    });
                }
            }
            _ => {}
        }
    }
    entries.into_iter().map(EntryAccess::Windows).collect()
}

#[cfg_attr(not(windows), allow(dead_code, reason = "tested on each system"))]
fn has_access_list(sddl: &str) -> bool {
    sddl.starts_with("D:") && !sddl.contains("NO_ACCESS_CONTROL")
}

#[cfg_attr(not(windows), allow(dead_code, reason = "tested on each system"))]
fn windows_session_env(
    get: impl Fn(&str) -> Option<String>,
    dir_exists: impl Fn(&str) -> bool,
) -> (String, Vec<(&'static str, String)>) {
    let root = get("SystemRoot")
        .or_else(|| get("WINDIR"))
        .unwrap_or_else(|| "C:\\Windows".to_owned());
    let drive = match root.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => &root[..2],
        _ => "C:",
    };
    let mut extra = Vec::new();
    let mut fallback = |name: &'static str, value: String| {
        if get(name).is_none() {
            extra.push((name, value));
        }
    };
    fallback("SystemRoot", root.clone());
    fallback("WINDIR", root.clone());
    fallback("SystemDrive", drive.to_owned());
    fallback("COMSPEC", format!("{root}\\System32\\cmd.exe"));
    fallback(
        "PSModulePath",
        format!("{root}\\System32\\WindowsPowerShell\\v1.0\\Modules"),
    );
    if get("TEMP").is_none() || get("TMP").is_none() {
        let local = get("LOCALAPPDATA");
        let temp = [
            get("TEMP"),
            get("TMP"),
            local.as_ref().map(|dir| format!("{dir}\\Temp")),
            local,
            get("USERPROFILE").map(|dir| format!("{dir}\\AppData\\Local\\Temp")),
            Some(format!("{root}\\Temp")),
        ]
        .into_iter()
        .flatten()
        .find(|path| dir_exists(path))
        .unwrap_or_else(|| format!("{root}\\Temp"));
        fallback("TEMP", temp.clone());
        fallback("TMP", temp);
    }
    (
        format!("{root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
        extra,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_parse_lets_everyone_change_an_entry_with_no_access_list() {
        let everyone = WindowsGrant {
            account: WindowsAccount {
                sid: "S-1-1-0".into(),
                name: "Everyone".into(),
            },
            rights: 0x1000_0000,
        };
        for access in ["S D:NO_ACCESS_CONTROL\n", "S \n", "S\n", "S O:BA\n", ""] {
            let entries = parse_windows(&format!("E F S-1-5-21-1 me\n{access}"));
            let [EntryAccess::Windows(entry)] = entries.as_slice() else {
                unreachable!("one entry for {access:?}");
            };
            assert_eq!(entry.grants, std::slice::from_ref(&everyone), "{access:?}");
        }
    }

    #[test]
    fn the_windows_parse_keeps_each_allow_rule_of_the_entry_itself() {
        let entries = parse_windows(
            "E D S-1-5-32-544 BUILTIN\\Administrators\n\
             S D:PAI(A;OICI;FA;;;SY)\n\
             A 0 2032127 0 S-1-5-18 NT AUTHORITY\\SYSTEM\n\
             A 1 278 0 S-1-1-0 Everyone\n\
             A 0 268435456 2 S-1-3-0 CREATOR OWNER\n\
             A 0 -1610612736 0 S-1-5-11\n\
             E F S-1-5-21-1 \n\
             S D:P\n",
        );
        let account = |sid: &str, name: &str| WindowsAccount {
            sid: sid.into(),
            name: name.into(),
        };
        assert_eq!(
            entries,
            vec![
                EntryAccess::Windows(WindowsEntry {
                    kind: PathKind::Directory,
                    owner: account("S-1-5-32-544", "BUILTIN\\Administrators"),
                    grants: vec![
                        WindowsGrant {
                            account: account("S-1-5-18", "NT AUTHORITY\\SYSTEM"),
                            rights: 2_032_127,
                        },
                        WindowsGrant {
                            account: account("S-1-5-11", ""),
                            rights: 0xA000_0000,
                        },
                    ],
                }),
                EntryAccess::Windows(WindowsEntry {
                    kind: PathKind::File,
                    owner: account("S-1-5-21-1", ""),
                    grants: Vec::new(),
                }),
            ]
        );
    }

    #[test]
    fn windows_session_env_fills_missing_system_variables_and_keeps_present_ones() {
        let (program, env) = windows_session_env(
            |name| match name {
                "LOCALAPPDATA" => Some(r"C:\Users\me\state".to_owned()),
                _ => None,
            },
            |path| path == r"C:\Users\me\state",
        );
        assert_eq!(
            program,
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
        );
        assert_eq!(
            env,
            vec![
                ("SystemRoot", r"C:\Windows".to_owned()),
                ("WINDIR", r"C:\Windows".to_owned()),
                ("SystemDrive", "C:".to_owned()),
                ("COMSPEC", r"C:\Windows\System32\cmd.exe".to_owned()),
                (
                    "PSModulePath",
                    r"C:\Windows\System32\WindowsPowerShell\v1.0\Modules".to_owned(),
                ),
                ("TEMP", r"C:\Users\me\state".to_owned()),
                ("TMP", r"C:\Users\me\state".to_owned()),
            ]
        );

        let (program, env) = windows_session_env(
            |name| match name {
                "SystemRoot" => Some(r"D:\Windows".to_owned()),
                "LOCALAPPDATA" => Some(r"D:\missing\state".to_owned()),
                _ => None,
            },
            |path| path == r"D:\Windows\Temp",
        );
        assert_eq!(
            program,
            r"D:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
        );
        assert_eq!(
            env,
            vec![
                ("WINDIR", r"D:\Windows".to_owned()),
                ("SystemDrive", "D:".to_owned()),
                ("COMSPEC", r"D:\Windows\System32\cmd.exe".to_owned()),
                (
                    "PSModulePath",
                    r"D:\Windows\System32\WindowsPowerShell\v1.0\Modules".to_owned(),
                ),
                ("TEMP", r"D:\Windows\Temp".to_owned()),
                ("TMP", r"D:\Windows\Temp".to_owned()),
            ]
        );

        let (_, env) = windows_session_env(
            |name| match name {
                "SystemRoot" | "WINDIR" => Some(r"C:\Windows".to_owned()),
                "SystemDrive" => Some("C:".to_owned()),
                "COMSPEC" => Some(r"C:\Windows\System32\cmd.exe".to_owned()),
                "PSModulePath" => Some(r"C:\Modules".to_owned()),
                "TEMP" | "TMP" => Some(r"C:\Temp".to_owned()),
                _ => None,
            },
            |_| true,
        );
        assert!(env.is_empty(), "{env:?}");
    }
}
