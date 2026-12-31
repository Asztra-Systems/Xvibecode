# Makes the setup program for Windows x64. Ordinary builds with Cargo use none of this.
[CmdletBinding()]
param([string]$Makensis = 'makensis.exe')

$ErrorActionPreference = 'Stop'

# Texts that lie deeper in a crate than its own license, about what else is in it.
$deeper = @(
    @('floem', 'src/keyboard_layout/vscode/LICENSE.txt'),
    @('regex-syntax', 'src/unicode_tables/LICENSE-UNICODE'),
    @('tracing-core', 'src/spin/LICENSE'),
    @('xvc-core', 'assets/fonts/LICENSE-eXposition-Sans.txt'),
    @('xvc-core', 'assets/icons/LICENSE-Lucide.txt')
)

# Crates that come without a text of their license, and where it is instead. Where there is a choice of licenses, it is
# the Apache License, which is also that of Xvibecode. A crate that is not here stops the build.
$apache = 'LICENSE, beside the program'
$without = @{
    'accesskit' = "$apache, and in LICENSE-accesskit-Chromium.txt"
    'clipboard-win' = $null # BSL-1.0 asks for no notice with a program.
    'gpu-alloc' = $apache; 'gpu-alloc-types' = $apache; 'gpu-descriptor' = $apache; 'gpu-descriptor-types' = $apache
    'hexf-parse' = $null # CC0-1.0 asks for nothing.
    'profiling' = $apache
    'spirv' = $apache
    'taffy' = 'LICENSE-taffy.txt'
}

$compiler = (Get-Command -Name $Makensis -CommandType Application | Select-Object -First 1).Source
if ($env:RUSTFLAGS -or $env:CARGO_ENCODED_RUSTFLAGS) {
    throw 'Clear RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS first. Cargo would leave out the flags that this program needs.'
}

function Invoke-Cargo {
    # Cargo reports its progress as errors, which Windows PowerShell would stop at when they are written to a file.
    $ErrorActionPreference = 'Continue'
    cargo @args
    if ($LASTEXITCODE) { throw "cargo $($args[0]) failed ($LASTEXITCODE)." }
}

$encoding = [Console]::OutputEncoding
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
try {
    $root = (Get-Location).ProviderPath
    $target = 'x86_64-pc-windows-msvc'
    $meta = Invoke-Cargo metadata --format-version 1 --locked --filter-platform $target
    # Features can differ only in case, which PowerShell does not take. Nothing here needs them.
    $meta = $meta -join '' -replace '"features":\{[^}]*\}', '"features":{}' | ConvertFrom-Json
    $version = ($meta.packages | Where-Object name -EQ 'xvibecode').version
    # Cargo has the shared crate, with the license of its font, in a folder of its own.
    $core = Split-Path ($meta.packages | Where-Object name -EQ 'xvc-core').manifest_path
    # A program with the fence for tests would start for nobody.
    $base = Invoke-Cargo tree --locked --target $target --edges normal --prefix none --format '{p} {f}' |
        Where-Object { $_ -like 'xvc-base v*' }
    if (-not $base -or $base -match '\bdisposable\b') { throw 'xvc-base would be built for tests, with its feature "disposable".' }
    # Rust notes the place of every source for its messages. The folders of whoever runs this stay out of them. The last
    # that fits is taken, so the more exact ones come later.
    $flags = "'--remap-path-prefix=$HOME=~'"
    if ($env:RUSTUP_HOME) { $flags += ", '--remap-path-prefix=$([IO.Path]::GetFullPath($env:RUSTUP_HOME))=~\.rustup'" }
    if ($env:CARGO_HOME) { $flags += ", '--remap-path-prefix=$([IO.Path]::GetFullPath($env:CARGO_HOME))=~\.cargo'" }
    $flags += ", '--remap-path-prefix=$root=xvibecode'"
    Invoke-Cargo build --release --locked --target $target --target-dir target --config "target.$target.rustflags=[$flags]"

    $made = Join-Path $root 'target\installer'
    $parts = Join-Path $made 'parts'
    New-Item -ItemType Directory -Force -Path $parts | Out-Null

    # Everything that is linked into the program, with the licenses that came with it.
    $names = Invoke-Cargo tree --locked --target $target --edges 'normal,no-proc-macro' --prefix none --no-dedupe --format '{p}' |
        ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
    $crates = $meta.packages | Where-Object { $_.source -and $names -contains "$($_.name) v$($_.version)" } |
        Sort-Object name, version
    $texts = [ordered]@{}
    $unknown = @()
    $list = foreach ($crate in $crates) {
        $name = "$($crate.name) $($crate.version)"
        $folder = Split-Path $crate.manifest_path
        $files = @(Get-ChildItem -LiteralPath $folder -File | Where-Object Name -Match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)')
        $isBare = -not $files
        $files += $deeper | Where-Object { $_[0] -eq $crate.name } | ForEach-Object {
            $file = Join-Path $folder $_[1]
            if (-not (Test-Path -LiteralPath $file)) { throw "$name has no $($_[1]) any more. See where its license went, then change the list in build.ps1." }
            Get-Item -LiteralPath $file
        }
        foreach ($file in $files) {
            $text = ([IO.File]::ReadAllText($file.FullName) -replace '\r?\n', "`r`n").Trim()
            if (-not $texts.Contains($text)) { $texts[$text] = @() }
            if ($texts[$text] -notcontains $name) { $texts[$text] += $name }
        }
        "$name, $($crate.license), $($crate.repository)"
        if ($isBare) {
            if (-not $without.ContainsKey($crate.name)) { $unknown += "$name ($($crate.license))" }
            elseif ($without[$crate.name]) { "    It comes without a text of its license. That is in $($without[$crate.name])." }
            else { '    It comes without a text of its license, which asks for none beside a program.' }
        }
    }
    # The two texts that lie here are each of one version, which the first line names.
    foreach ($file in Get-ChildItem -LiteralPath $PSScriptRoot -File -Filter 'LICENSE-*.txt') {
        if ((Get-Content -LiteralPath $file.FullName -TotalCount 1) -notmatch '^From (\S+) (\S+), ' -or $names -notcontains "$($Matches[1]) v$($Matches[2])") {
            throw "$($file.Name) is not about a crate and version in the program. Compare it with what is there now, then change its first line."
        }
    }
    if ($unknown) { throw "These crates come without a text of their license. Find it, then add them to the list in build.ps1: $($unknown -join '; ')" }
    $line = '-' * 80
    $notices = @(
        'Xvibecode is built with these Rust crates and the standard library of Rust (MIT OR Apache-2.0,'
        'https://github.com/rust-lang/rust). The source of each is in its repository and at'
        'https://crates.io/crates/NAME/VERSION. The texts of their licenses follow.'
        ''
        $list
        foreach ($text in $texts.Keys) { ''; $line; $texts[$text] -join ', '; $line; ''; $text }
    )
    $crateNotices = Join-Path $parts 'Rust-crates.txt'
    [IO.File]::WriteAllText($crateNotices, ($notices -join "`r`n") + "`r`n")

    $library = Join-Path (rustc --print sysroot) 'share\doc\rust\COPYRIGHT-library.html'

    # The mark on the color of the window, for the first and the last page.
    Add-Type -AssemblyName System.Drawing
    $side = Join-Path $parts 'side.bmp'
    $picture = New-Object System.Drawing.Bitmap 164, 314, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $mark = [System.Drawing.Image]::FromFile((Join-Path $root 'assets\brand\xvibecode-256.png'))
    $drawing = [System.Drawing.Graphics]::FromImage($picture)
    $drawing.InterpolationMode = 'HighQualityBicubic'
    $drawing.Clear([System.Drawing.ColorTranslator]::FromHtml('#101014'))
    $drawing.DrawImage($mark, 34, 48, 96, 96)
    $picture.Save($side, [System.Drawing.Imaging.ImageFormat]::Bmp)
    $drawing, $mark, $picture | ForEach-Object Dispose

    $program = Join-Path $root "target\$target\release\xvibecode.exe"

    # All that setup.nsi packs, before it is compressed and nobody can look into it.
    $packed = @($program, $crateNotices, $library, (Join-Path $core 'assets\fonts\LICENSE-eXposition-Sans.txt')) + (@(
        'LICENSE', 'NOTICE', 'THIRD-PARTY-NOTICES.md', 'assets\icons\LICENSE-Lucide.txt', 'src\file_icons\LICENSE-Material.txt'
        'src\file_icons\LICENSE-VSCode.txt', 'src\file_icons\NOTICE-Seti.txt', 'packaging\windows\LICENSE-taffy.txt'
        'packaging\windows\LICENSE-accesskit-Chromium.txt'
    ) | ForEach-Object { Join-Path $root $_ })
    $findings = & (Join-Path $PSScriptRoot 'scan.ps1') -Path $packed -Folder $root
    $findings | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
    if ($findings | Where-Object Result -EQ 'FAILS') { throw 'Something in the program or beside it names this computer. See above.' }

    $setup = Join-Path $made "Xvibecode-$version-windows-x64-setup.exe"
    & $compiler /V2 /WX "/DVERSION=$version" "/DNUMBERS=$(($version -split '[-+]')[0]).0" "/DPROGRAM=$program" `
        "/DCRATES=$crateNotices" "/DLIBRARY=$library" "/DCORE=$core" "/DSIDE=$side" "/DOUT=$setup" (Join-Path $PSScriptRoot 'setup.nsi')
    if ($LASTEXITCODE) { throw "makensis failed ($LASTEXITCODE)." }
    Get-Item -LiteralPath $program, $setup | ForEach-Object {
        [pscustomobject]@{ Path = $_.FullName; Bytes = $_.Length; SHA256 = (Get-FileHash -LiteralPath $_.FullName).Hash }
    } | Format-List
}
finally {
    Pop-Location
    [Console]::OutputEncoding = $encoding
}
