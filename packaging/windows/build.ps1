# Makes the setup program for Windows x64. Ordinary builds with Cargo use none of this.
[CmdletBinding()]
param([string]$Makensis = 'makensis.exe')

$ErrorActionPreference = 'Stop'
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
    # Rust notes the place of every source for its messages. The folders of whoever runs this stay out of them.
    $flags = "'--remap-path-prefix=$HOME=~', '--remap-path-prefix=$root=xvibecode'"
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
    $list = foreach ($crate in $crates) {
        $name = "$($crate.name) $($crate.version)"
        $files = Get-ChildItem -LiteralPath (Split-Path $crate.manifest_path) -File |
            Where-Object Name -Match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)'
        foreach ($file in $files) {
            $text = ([IO.File]::ReadAllText($file.FullName) -replace '\r?\n', "`r`n").Trim()
            if (-not $texts.Contains($text)) { $texts[$text] = @() }
            if ($texts[$text] -notcontains $name) { $texts[$text] += $name }
        }
        "$name, $($crate.license), $($crate.repository)"
        if (-not $files) { "    It comes without a text of its license. Its authors: $($crate.authors -join ', ')" }
    }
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
