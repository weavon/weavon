# Installs the weavon program from a GitHub Release of Weavon on Windows.
#
#   irm https://weavon.org/install.ps1 | iex
#   irm https://weavon.org/install.ps1 | iex; weavon setup pandoc
#
# The script works in Windows PowerShell 5.1 and in PowerShell 7. It uses
# `return` and `throw`, never `exit`, so `iex` does not close your shell.
param(
    [string] $Version = $env:WEAVON_VERSION,
    [string] $InstallDir = $env:WEAVON_INSTALL_DIR,
    [switch] $AsPandoc,
    [switch] $Force,
    [switch] $Uninstall,
    [switch] $NoModifyPath,
    [string] $ReleaseBaseUrl = $env:WEAVON_RELEASE_BASE_URL
)

function Install-Weavon {
    param(
        [string] $Version,
        [string] $InstallDir,
        [bool] $AsPandoc,
        [bool] $Force,
        [bool] $Uninstall,
        [bool] $NoModifyPath,
        [string] $ReleaseBaseUrl
    )
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'

    $RepoUrl = 'https://github.com/weavon/weavon'
    $ApiUrl = 'https://api.github.com/repos/weavon/weavon/releases/latest'
    $Target = 'x86_64-pc-windows-msvc'
    if (-not $InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\Weavon\bin' }
    $InstallDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallDir)
    if (-not $ReleaseBaseUrl) { $ReleaseBaseUrl = "$RepoUrl/releases/download" }
    if ($env:WEAVON_AS_PANDOC -in @('1', 'true', 'yes')) { $AsPandoc = $true }
    if ($env:WEAVON_NO_MODIFY_PATH -in @('1', 'true', 'yes')) { $NoModifyPath = $true }
    $Exe = Join-Path $InstallDir 'weavon.exe'
    $PandocExe = Join-Path $InstallDir 'pandoc.exe'
    $SavedPandoc = Join-Path $InstallDir 'pandoc.exe.weavon-saved'
    $PathMarker = Join-Path $InstallDir '.weavon-path-owned'

    function Say([string] $Text) { Write-Host 'weavon: ' -ForegroundColor Green -NoNewline; Write-Host $Text }
    function Note([string] $Text) { Write-Host 'weavon: ' -ForegroundColor Yellow -NoNewline; Write-Host $Text }

    function Get-Sha256([string] $Path) {
        (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
    }

    function Resolve-Redirect([Uri] $From, [string] $Location) {
        $to = New-Object Uri -ArgumentList $From, $Location
        if ($From.Scheme -eq 'https' -and $to.Scheme -ne 'https') {
            throw "$From redirects to a URL that is not HTTPS."
        }
        $to
    }

    # Windows PowerShell 5.1 follows a redirect from HTTPS to HTTP, so the
    # script follows each redirect itself.
    function Open-Url([Uri] $Uri) {
        foreach ($hop in 0..10) {
            $request = [Net.WebRequest]::CreateHttp($Uri)
            $request.AllowAutoRedirect = $false
            $request.UserAgent = 'weavon-install'
            $response = $request.GetResponse()
            if ([int] $response.StatusCode -lt 300) { return $response }
            $location = $response.Headers['Location']
            $response.Close()
            $Uri = Resolve-Redirect $Uri $location
        }
        throw "$Uri redirects too many times."
    }

    function Save-Url([Uri] $Uri, [string] $Path) {
        $response = Open-Url $Uri
        try {
            $file = [IO.File]::Create($Path)
            try { $response.GetResponseStream().CopyTo($file) } finally { $file.Close() }
        } finally {
            $response.Close()
        }
    }

    # pandoc.exe belongs to Weavon when it has the same bytes as weavon.exe.
    function Test-WeavonPandoc {
        (Test-Path -LiteralPath $PandocExe -PathType Leaf) -and
        (Test-Path -LiteralPath $Exe -PathType Leaf) -and
        ((Get-Sha256 $PandocExe) -eq (Get-Sha256 $Exe))
    }

    function Get-UserPath {
        $key = Get-Item -LiteralPath 'HKCU:\Environment'
        [string] $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    }

    function Set-UserPath([string] $Value) {
        Set-ItemProperty -LiteralPath 'HKCU:\Environment' -Name 'Path' -Value $Value -Type ExpandString
        # A change through this API tells open programs that the environment changed.
        [Environment]::SetEnvironmentVariable('WEAVON_INSTALL_REFRESH', '1', 'User')
        [Environment]::SetEnvironmentVariable('WEAVON_INSTALL_REFRESH', $null, 'User')
    }

    function Test-SameFolder([string] $A, [string] $B) {
        $A.Trim().TrimEnd('\') -ieq $B.Trim().TrimEnd('\')
    }

    # Windows cannot remove a running program or a hard link to one, but it
    # can rename it. The next run of the installer removes the renamed file.
    function Remove-Program([string] $Path) {
        try {
            Remove-Item -LiteralPath $Path -Force
        } catch {
            Move-Item -LiteralPath $Path -Destination "$Exe.old-$([Guid]::NewGuid().ToString('N'))" -Force
        }
    }

    function Remove-OldPrograms {
        Get-ChildItem -LiteralPath $InstallDir -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -match '^(weavon\.exe\.old-(pandoc-)?|pandoc\.exe\.weavon-old-)([0-9]+|[0-9a-f]{32})$' } |
            Remove-Item -Force -ErrorAction SilentlyContinue
    }

    function Set-PandocLink([bool] $Owned) {
        $previous = $null
        if ($Owned) {
            $previous = "$Exe.old-pandoc-$PID"
            Move-Item -LiteralPath $PandocExe -Destination $previous
        } elseif (Test-Path -LiteralPath $PandocExe) {
            $previous = $SavedPandoc
            Move-Item -LiteralPath $PandocExe -Destination $SavedPandoc
            Say "saved the old $PandocExe as $SavedPandoc (-Force)"
        }
        try {
            try {
                New-Item -ItemType HardLink -Path $PandocExe -Target $Exe | Out-Null
            } catch {
                Copy-Item -LiteralPath $Exe -Destination $PandocExe -Force
            }
        } catch {
            $failure = $_.Exception.Message
            Remove-Item -LiteralPath $PandocExe -Force -ErrorAction SilentlyContinue
            if ($previous) {
                Move-Item -LiteralPath $previous -Destination $PandocExe
                Note "put the old $PandocExe back"
            }
            throw "weavon: could not make $PandocExe. $failure"
        }
        Say "made $PandocExe (drop-in mode)"
    }

    if (Test-Path -LiteralPath $Exe -PathType Container) {
        throw "weavon: $Exe is a folder. Choose another folder with -InstallDir DIR."
    }

    if ($Uninstall) {
        $removed = $false
        if (Test-WeavonPandoc) {
            Remove-Program $PandocExe
            Say "removed $PandocExe"
            $removed = $true
        } elseif (Test-Path -LiteralPath $PandocExe) {
            Note "kept $PandocExe, because it is not a copy of weavon.exe"
        }
        if (Test-Path -LiteralPath $SavedPandoc) {
            if (Test-Path -LiteralPath $PandocExe) {
                Note "kept $SavedPandoc, because $PandocExe exists"
            } else {
                Move-Item -LiteralPath $SavedPandoc -Destination $PandocExe
                Say "restored $PandocExe from $SavedPandoc"
                $removed = $true
            }
        }
        if (Test-Path -LiteralPath $Exe) {
            Remove-Program $Exe
            Say "removed $Exe"
            $removed = $true
        }
        Remove-OldPrograms
        if (Test-Path -LiteralPath $PathMarker) {
            $currentParts = @((Get-UserPath) -split ';' | Where-Object { $_ })
            $parts = @($currentParts | Where-Object { -not (Test-SameFolder $_ $InstallDir) })
            if ($parts.Count -ne $currentParts.Count) {
                Set-UserPath ($parts -join ';')
                Say "removed $InstallDir from your user PATH"
                $removed = $true
            }
            Remove-Item -LiteralPath $PathMarker -Force -ErrorAction SilentlyContinue
        }
        if ((Test-Path -LiteralPath $InstallDir) -and -not (Get-ChildItem -LiteralPath $InstallDir -Force)) {
            Remove-Item -LiteralPath $InstallDir -Force
        }
        if (-not $removed) { Say "nothing to remove in $InstallDir" }
        return
    }

    $arch = $env:PROCESSOR_ARCHITEW6432
    if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
    if ($arch -eq 'ARM64') {
        Note 'this is an ARM64 computer. Windows runs the x86_64 build with emulation.'
    } elseif ($arch -ne 'AMD64') {
        throw "weavon: no release build for the processor '$arch'. Run 'cargo install weavon-cli' instead."
    }

    if ($AsPandoc -and (Test-Path -LiteralPath $PandocExe) -and -not (Test-WeavonPandoc)) {
        if (Test-Path -LiteralPath $PandocExe -PathType Container) {
            throw "weavon: $PandocExe is a folder. Remove it, or install without -AsPandoc."
        }
        if (-not $Force) {
            throw "weavon: $PandocExe exists and is not a copy of weavon.exe. Weavon changed nothing. Run the installer again with -Force to rename it to $SavedPandoc, or use -InstallDir DIR."
        }
        if (Test-Path -LiteralPath $SavedPandoc) {
            throw "weavon: $PandocExe is not a copy of weavon.exe, and $SavedPandoc already exists. Weavon changed nothing. Move $SavedPandoc to a different folder, then run the installer again."
        }
    }

    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    if (-not $Version) {
        try {
            $response = Open-Url $ApiUrl
            try {
                $reader = New-Object IO.StreamReader -ArgumentList $response.GetResponseStream()
                $Version = ($reader.ReadToEnd() | ConvertFrom-Json).tag_name
            } finally {
                $response.Close()
            }
        } catch {
            throw "weavon: could not find the latest release. Use -Version TAG, for example -Version v0.3.3."
        }
    }
    if (($Version -match "[\r\n]") -or ($Version -notmatch '^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$')) {
        throw "weavon: invalid version '$Version'. Use a release tag such as v0.3.3."
    }
    $Tag = if ($Version.StartsWith('v')) { $Version } else { "v$Version" }

    $archive = "weavon-$Tag-$Target.zip"
    $url = "$ReleaseBaseUrl/$Tag/$archive"
    $work = Join-Path ([IO.Path]::GetTempPath()) ("weavon-install-" + [Guid]::NewGuid().ToString('N'))
    $staged = $null
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        Say "installing weavon $Tag for $Target"
        $zip = Join-Path $work $archive
        $sumFile = "$zip.sha256"
        try {
            Save-Url -Uri $url -Path $zip
            Save-Url -Uri "$url.sha256" -Path $sumFile
        } catch {
            throw "weavon: could not download $url. $($_.Exception.Message) Check the version with -Version, or see $RepoUrl/releases."
        }

        $expected = ((Get-Content -LiteralPath $sumFile -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
        $actual = Get-Sha256 $zip
        if ($expected.Length -ne 64 -or $expected -ne $actual) {
            throw "weavon: the SHA-256 checksum of $archive does not match (expected $expected, actual $actual). Weavon installed nothing."
        }
        Say 'checked the SHA-256 checksum'

        $unpacked = Join-Path $work 'unpacked'
        Expand-Archive -LiteralPath $zip -DestinationPath $unpacked -Force
        $binary = Join-Path $unpacked "weavon-$Tag-$Target\weavon.exe"
        if (-not (Test-Path -LiteralPath $binary)) {
            $found = Get-ChildItem -LiteralPath $unpacked -Recurse -Filter 'weavon.exe' | Select-Object -First 1
            if (-not $found) { throw "weavon: $archive has no weavon.exe." }
            $binary = $found.FullName
        }
        & $binary --version | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'weavon: the downloaded program does not run on this computer. Weavon installed nothing.' }

        $ownedPandoc = Test-WeavonPandoc
        New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
        Remove-OldPrograms
        $staged = Join-Path $InstallDir ".weavon.install.$PID.exe"
        Copy-Item -LiteralPath $binary -Destination $staged -Force
        $previous = $null
        if (Test-Path -LiteralPath $Exe) {
            $previous = "$Exe.old-$PID"
            Move-Item -LiteralPath $Exe -Destination $previous
        }
        try {
            Move-Item -LiteralPath $staged -Destination $Exe
            $installed = (& $Exe --version | Select-Object -First 1)
            if ($LASTEXITCODE -ne 0) { throw "weavon: $Exe failed to run." }
            if ($AsPandoc -or $ownedPandoc) { Set-PandocLink $ownedPandoc }
        } catch {
            if (Test-Path -LiteralPath $Exe -PathType Leaf) { Remove-Program $Exe }
            if ($previous) { Move-Item -LiteralPath $previous -Destination $Exe }
            throw
        }
        Say "installed $installed to $Exe"

        if ($InstallDir.Contains(';')) {
            Note "A semicolon separates folders on PATH. Run $Exe directly or choose another folder with -InstallDir DIR."
            return
        }
        if (-not $NoModifyPath) {
            $userPath = Get-UserPath
            $onPath = @($userPath -split ';' | Where-Object { $_ -and (Test-SameFolder $_ $InstallDir) }).Count -gt 0
            if (-not $onPath) {
                $parts = @($userPath -split ';' | Where-Object { $_ }) + $InstallDir
                Set-UserPath ($parts -join ';')
                Set-Content -LiteralPath $PathMarker -Value '1' -NoNewline
                Say "added $InstallDir to your user PATH. Open a new terminal to use it."
            }
            if (-not (@($env:Path -split ';' | Where-Object { $_ -and (Test-SameFolder $_ $InstallDir) }).Count -gt 0)) {
                $env:Path = "$InstallDir;$env:Path"
            }
        }
        Say "try it:    '# Hello' | weavon -t html"
        Say 'next step: weavon doctor'
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
        if ($staged -and (Test-Path -LiteralPath $staged)) { Remove-Item -LiteralPath $staged -Force -ErrorAction SilentlyContinue }
    }
}

Install-Weavon -Version $Version -InstallDir $InstallDir -AsPandoc $AsPandoc.IsPresent -Force $Force.IsPresent `
    -Uninstall $Uninstall.IsPresent -NoModifyPath $NoModifyPath.IsPresent -ReleaseBaseUrl $ReleaseBaseUrl
