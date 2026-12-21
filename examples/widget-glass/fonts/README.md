# Embedded A2 fonts

`widget-glass` embeds these two font faces with `include_bytes!` and
registers them through `bitras_fonts::load_font_data` before rendering. The
A2 reference/candidate pipeline therefore renders text identically on every
host, independent of locally installed desktop fonts (CI runners included).

| File | Family | Source | SHA-256 |
|---|---|---|---|
| `DejaVuSans.ttf` | DejaVu Sans (Book) | DejaVu Fonts 2.37, `fonts-dejavu-core` | `ae7b7855e115a5966d8b1b3f80f254ccc117ec86f9965e202ee2940453837280` |
| `NotoNaskhArabic-Regular.ttf` | Noto Naskh Arabic (Regular) | Noto Fonts, `fonts-noto-core` | `8c67eaa2f0086872628fc3f7f760386f83c8be5c5e9a1ba3a38891237b2ac7cb` |

Verify with `sha256sum examples/widget-glass/fonts/*.ttf` when refreshing the
fonts.

Licenses ship alongside the binary files:

- `LICENSE-DejaVu.txt` -- Bitstream Vera / DejaVu license (permissive,
  requires preserving the copyright and trademark notice).
- `LICENSE-Noto.txt` -- SIL Open Font License 1.1 (permissive, allows
  bundling/redistribution; the unmodified Noto face keeps its family name).

Both families are requested by exact name, never through the generic
`sans-serif` fallback that resolves against the host font database. If a
host also has the same family installed, the embedded byte-identical face
produces the same rasterization; the reference md5s are frozen against these
two files.
