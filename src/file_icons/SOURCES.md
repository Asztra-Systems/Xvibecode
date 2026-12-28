# Xvibecode file icons

The [Rust module](mod.rs) embeds 247 file icon entries. The 333 filename rules, 746 suffix rules and six name beginnings select one entry. Dark and light modes share identical SVGs where possible, giving 400 distinct SVG strings. Icons describe file types. An icon does not imply that Xvibecode can edit, preview or execute that format.

## Sources and changes

- **Seti UI via Microsoft VS Code** supplies 150 entries. The [Seti theme](https://github.com/microsoft/vscode/tree/d08eaec48943b0e5b29966b65fe53a7b09af2785/extensions/theme-seti) provides `icons/vs-seti-icon-theme.json` and `icons/seti.woff`. Its [upstream reference](https://github.com/jesseweed/seti-ui/commit/2d6c5e68b4ded73c92dac291845ee44e1182d511) credits Jesse Weed. Glyph outlines were converted to SVG paths, centered and fitted to square view boxes. The light fallback, and the five light glyphs that Seti draws in the same pale gray, use a darker gray to improve legibility. The comments beside the `GLYPHS` pairs retain the Seti identifiers. The [VS Code language manifests](https://github.com/microsoft/vscode/tree/d08eaec48943b0e5b29966b65fe53a7b09af2785/extensions) supply additional file and extension associations.
- **Material Icon Theme** supplies 97 entries. The `m:` comments name the SVG stems in the [pinned artwork directory](https://github.com/material-extensions/vscode-material-icon-theme/tree/6e27dfdd1f9ac468c2217ab92aced57d473d307e/icons). The catalog includes the corresponding light variants where selected. It uses the upstream vector shapes and colors. Examples include Rust, Python, Lean, Typst, PowerShell and Docker.
- **Xvibecode** adds explicit names and compound suffix rules, combines the two sets, and removes duplicate strings. The associations are a curated selection. They do not mirror every upstream setting or identify the program registered to open a file on a given computer.

Keep [LICENSE-VSCode.txt](LICENSE-VSCode.txt), [NOTICE-Seti.txt](NOTICE-Seti.txt) and [LICENSE-Material.txt](LICENSE-Material.txt) with the artwork in source and include the notices in distributions. The application keeps its Apache-2.0 license. Product names and marks belong to their respective owners.

## Calling the lookup

Pass only the basename. Resolve it when a row or tab is created or renamed. The result is a small copyable index. Call `svg(light)` to select a static SVG when rendering or changing mode. Preserve the embedded fills. The lookup folds ASCII case, tests exact names first, then suffixes from longest to shortest, then the beginnings in `FAMILIES` such as `Dockerfile.` and `LICENSE-`, then the neutral file glyph. No disk reads, font registration, extension host or network access are required.

| Basename | Winning rule |
| --- | --- |
| `Cargo.toml` | Rust project manifest |
| `config.toml` | TOML |
| `package.json` | Node.js |
| `data.json` | JSON |
| `view.test.ts` | TypeScript test |
| `view.ts` | TypeScript |
| `.gitignore` | Git |
| `Dockerfile`, `Dockerfile.dev` | Docker |
| `LICENSE-MIT` | License |
| `proof.lean`, `draft.typ`, `paper.tex` | Lean, Typst, TeX |
| `unknown.xyz0` | Neutral file |

To add an association to an existing icon, locate its zero-based index in `GLYPHS`, add the lowercase key in sorted order to `NAMES` or `EXTENSIONS`, and run the module tests. Suffix keys omit the leading dot. Check conflicting names first. For ambiguous suffixes the lookup deliberately makes a single deterministic choice. It never opens workspace files or loads SVGs from the project being browsed.
