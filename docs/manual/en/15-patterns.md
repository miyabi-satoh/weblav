# Write patterns

Patterns choose what to show or hide by the form of their names. You write them in “Include patterns”, “Exclude patterns”, and “Hidden items”, one per line. Uppercase and lowercase English letters are treated as the same.

## Symbols

| Symbol | Meaning | Example | Matches |
|---|---|---|---|
| `*` | Any number of characters (including none) | `*.pdf` | Names that end with `.pdf` |
| `?` | Any one character | `week?.pdf` | `week1.pdf` and `week2.pdf` (not `week12.pdf`) |
| `[ ]` | Any one of the characters inside | `class[ABC]*` | `classA.pdf` and `classB photos` |
| `{ }` | Any one of the items separated by `,` | `*.{jpg,png}` | Names that end with `.jpg` or `.png` |
| `/` at the end | Folders only | `backup/` | Folders named “backup” and everything in them |
| `/` in the middle | A folder separator | `docs/*.pdf` | Files ending with `.pdf` directly inside “docs” at the top |

- A pattern without `/` in the middle or at the start matches names at any level. A pattern with `/` in the middle or at the start begins at the top folder. `/backup/` matches only the “backup” at the top.
- Use `**` for any level. `docs/**/*.pdf` matches PDFs at every level inside “docs”.
- `*` and `?` don't cross folder separators.

## When a name contains a symbol

`[ ]` means “any one character”, so a name that contains `[` doesn't match if you write it as it is. Write `[[]` instead of `[`. In the same way, write `[{]` for `{` and `[}]` for `}`.

- The folder “[old]docs”: `[[]old]docs/`
- Names that start with “[draft]”: `[[]draft]*`

`[draft]*` as it is matches names that start with any of “d”, “r”, “a”, “f”, and “t”. `*` and `?` also match as themselves when you put them in `[ ]`, as in `[*]`.

## Differences by place

| Where you write it | What it does | The top |
|---|---|---|
| “Include patterns” of a content item | Shows only matching files on that content's pages | The content's folder |
| “Exclude patterns” of a content item | Keeps matching items off that content's pages | The content's folder |
| “Hidden items” of a share | Keeps matching items off every page | The share's folder |
| “Name patterns” under “Hidden items” in Site settings | Keeps matching items off every page, in every share | None (only names are checked) |

- In “Name patterns” in Site settings, `/` can only be at the end (the same goes for `\` on Windows). You can't write patterns such as `docs/*.pdf`.
- `docs/` in “Include patterns” includes every file in “docs”.

For where to set them and where hidden items stop appearing, see [Register content](06-register-content.md), [Add shares](04-shares.md), and [Maintain WebLAV](10-maintenance.md).
