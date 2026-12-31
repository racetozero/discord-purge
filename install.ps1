# Releases up to 0.0.5 named these variables DISCORD_PURGE_*, and their
# `update` command still sets them, so the old names keep working.
[CmdletBinding()]
param(
    [string]$Version = $(if ($env:DISCORD_TOOLKIT_VERSION) { $env:DISCORD_TOOLKIT_VERSION } else { $env:DISCORD_PURGE_VERSION }),
    [string]$Target = $(if ($env:DISCORD_TOOLKIT_TARGET) { $env:DISCORD_TOOLKIT_TARGET } else { $env:DISCORD_PURGE_TARGET }),
    [string]$InstallDirectory = $(if ($env:DISCORD_TOOLKIT_INSTALL_DIR) { $env:DISCORD_TOOLKIT_INSTALL_DIR } else { $env:DISCORD_PURGE_INSTALL_DIR }),
    [string]$Repository = $(if ($env:DISCORD_TOOLKIT_REPOSITORY) { $env:DISCORD_TOOLKIT_REPOSITORY } else { $env:DISCORD_PURGE_REPOSITORY }),
    [string]$ReleasesUrl = $(if ($env:DISCORD_TOOLKIT_RELEASES_URL) { $env:DISCORD_TOOLKIT_RELEASES_URL } else { $env:DISCORD_PURGE_RELEASES_URL })
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version 3.0

function Fail([string]$Message) {
    throw "discord-toolkit installer: $Message"
}

function Normalize-Tag([string]$Requested) {
    $Normalized = if ($Requested.StartsWith("v")) { $Requested } else { "v$Requested" }
    $PlainVersion = $Normalized.Substring(1)
    if (-not $PlainVersion -or $PlainVersion -notmatch '^[0-9A-Za-z.+-]+$') {
        Fail "the version is '$Requested'. Use latest or a release version such as 0.1.0 or v0.1.0"
    }
    return @($Normalized, $PlainVersion)
}

function Test-GitHubCli {
    if ($ReleasesUrl -or -not (Get-Command gh -ErrorAction SilentlyContinue)) {
        return $false
    }
    & gh auth status --hostname github.com *> $null
    return $LASTEXITCODE -eq 0
}

function Receive-File([string]$Source, [string]$Destination) {
    $Uri = [Uri]$Source
    if ($Uri.Scheme -eq "file") {
        Copy-Item -LiteralPath $Uri.LocalPath -Destination $Destination
        return
    }
    if ($Uri.Scheme -ne "https") {
        Fail "the release URL $Source is not https or file. Set DISCORD_TOOLKIT_RELEASES_URL to an https:// or file:// URL"
    }
    Invoke-WebRequest -UseBasicParsing -Uri $Uri -OutFile $Destination
}

try {
    # The repository was renamed from discord-purge; GitHub redirects the old name.
    if (-not $Repository -or $Repository -eq "racetozero/discord-purge") {
        $Repository = "racetozero/discord-toolkit"
    }
    $UseGitHubCli = Test-GitHubCli
    if (-not $ReleasesUrl) {
        $ReleasesUrl = "https://github.com/$Repository/releases"
    }

    if (-not $Version -or $Version -eq "latest") {
        if ($UseGitHubCli) {
            $Version = (& gh release view --repo $Repository --json tagName --jq .tagName).Trim()
            if ($LASTEXITCODE -ne 0 -or -not $Version) {
                Fail "could not find the latest release with gh"
            }
        } elseif ($env:DISCORD_TOOLKIT_RELEASES_URL -or $env:DISCORD_PURGE_RELEASES_URL) {
            Fail "set DISCORD_TOOLKIT_VERSION when DISCORD_TOOLKIT_RELEASES_URL is set"
        } else {
            try {
                $Release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repository/releases/latest"
                $Version = $Release.tag_name
            } catch {
                Fail "could not find the latest release. For a private repository, run 'gh auth login' and retry"
            }
        }
    }
    $Tag, $PlainVersion = Normalize-Tag $Version

    if (-not $Target) {
        $Architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        $Target = switch ($Architecture) {
            "X64" { "x86_64-pc-windows-msvc" }
            "Arm64" { "aarch64-pc-windows-msvc" }
            default { Fail "this Windows processor ($Architecture) is unsupported. Use an X64 or Arm64 Windows system" }
        }
    }
    if ($Target -notin @("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc")) {
        Fail "DISCORD_TOOLKIT_TARGET is $Target. Set it to x86_64-pc-windows-msvc or aarch64-pc-windows-msvc, or unset it to detect the processor"
    }

    if (-not $InstallDirectory) {
        if (-not $HOME) {
            Fail "HOME is not set. Set DISCORD_TOOLKIT_INSTALL_DIR"
        }
        $InstallDirectory = Join-Path $HOME ".local\bin"
    }

    $ArchiveName = "discord-toolkit-$Target.zip"
    $ChecksumName = "$ArchiveName.sha256"
    $TemporaryDirectory = Join-Path ([IO.Path]::GetTempPath()) ("discord-toolkit-install-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $TemporaryDirectory | Out-Null

    try {
        Write-Host "Installing discord-toolkit $PlainVersion for $Target"
        if ($UseGitHubCli) {
            & gh release download $Tag --repo $Repository --pattern $ArchiveName --pattern $ChecksumName --dir $TemporaryDirectory --clobber
            if ($LASTEXITCODE -ne 0) {
                Fail "could not download $Tag with gh"
            }
        } else {
            $AssetBase = "$($ReleasesUrl.TrimEnd('/'))/download/$Tag"
            Receive-File "$AssetBase/$ArchiveName" (Join-Path $TemporaryDirectory $ArchiveName)
            Receive-File "$AssetBase/$ChecksumName" (Join-Path $TemporaryDirectory $ChecksumName)
        }

        $ArchivePath = Join-Path $TemporaryDirectory $ArchiveName
        $ChecksumPath = Join-Path $TemporaryDirectory $ChecksumName
        $Expected = ((Get-Content -LiteralPath $ChecksumPath | Where-Object { $_.Trim() } | Select-Object -First 1) -split '\s+')[0]
        if ($Expected -notmatch '^[0-9A-Fa-f]{64}$') {
            Fail "the checksum file is invalid"
        }
        $Actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $ArchivePath).Hash
        if ($Actual -ne $Expected) {
            Fail "checksum verification failed for $ArchiveName. The download is damaged or changed; nothing was installed. Run the installer again"
        }

        $ExtractDirectory = Join-Path $TemporaryDirectory "extract"
        Expand-Archive -LiteralPath $ArchivePath -DestinationPath $ExtractDirectory
        $PackageDirectory = Join-Path $ExtractDirectory "discord-toolkit-$Target"
        if (-not (Test-Path -LiteralPath $PackageDirectory -PathType Container)) {
            $PackageDirectory = $ExtractDirectory
        }
        if (-not (Test-Path -LiteralPath (Join-Path $PackageDirectory "discord-purge.exe") -PathType Leaf)) {
            Fail "the release archive does not contain discord-purge.exe"
        }

        New-Item -ItemType Directory -Force -Path $InstallDirectory | Out-Null
        # Releases from 0.0.5 also hold the discord command.
        foreach ($Name in @("discord-purge", "discord")) {
            $Binary = Join-Path $PackageDirectory "$Name.exe"
            if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
                continue
            }
            $Destination = Join-Path $InstallDirectory "$Name.exe"
            $Staged = Join-Path $InstallDirectory (".$Name.install." + [Guid]::NewGuid() + ".exe")
            Copy-Item -LiteralPath $Binary -Destination $Staged
            Move-Item -Force -LiteralPath $Staged -Destination $Destination
            Write-Host "Installed $Name $PlainVersion to $Destination"
        }

        $PathEntries = $env:PATH -split ';'
        if ($InstallDirectory -notin $PathEntries) {
            Write-Host "Add $InstallDirectory to PATH to run discord and discord-purge from any directory."
        }
    } finally {
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $TemporaryDirectory
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
