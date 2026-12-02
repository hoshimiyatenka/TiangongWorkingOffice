# Office fixtures — provenance and gaps

Workflow A5 keeps a small set of packages that the acceptance tests open, edit,
save and reopen. The registry is `manifest.tsv`; the checks live in
`crates/tiangong-session/tests/office_fixtures.rs`.

Every file here was produced on the project machine from content this project
owns, so it can be redistributed with the repository under the same license.

## Registered packages

| File | Origin | What it covers |
| --- | --- | --- |
| `docx/tiangong-rich-source.docx` | Built by `crates/tiangong-docx/tests/office_samples.rs` (`TIANGONG_OFFICE_SAMPLE_DIR`) | Heading, editable body run split across text nodes, a 2×2 table with centred bold cells, an inline PNG drawing, a page field, a tracked insertion, a trailing paragraph |
| `docx/wps-resaved.docx` | WPS Writer (`KWPS.Application`) opened the synthetic package read-only and saved a new copy | The same content as rewritten by a real WPS build: WPS replaced the styles and theme parts, added `word/endnotes.xml`, `word/footnotes.xml` and `word/people.xml`, and rewrote the table with `w14:paraId` attributes and `w:tblPrEx` borders |

The WPS copy is the only package in the set that a third-party application
produced. It is evidence that the importer and the fidelity writer handle a
package WPS wrote, not only packages this project wrote.

## Gaps — no sample exists yet

These are recorded so the release statement can quote a real coverage number
instead of implying coverage that was never tested.

| Missing | Why it is missing | Consequence |
| --- | --- | --- |
| XLSX sample written by WPS | This machine has no WPS installation; only leftover registry keys remain, and COM instantiation is blocked by the local security policy | No WPS-authored workbook; the formula adapter's WPS evidence in `docs/workflows/W-a3-formula-adapter.md` was recorded on a machine that had WPS and is not reproducible here |
| PPTX sample written by WPS | Same | No WPS-authored deck; the canvas work has no real-package fixture at all |
| Any Microsoft Word / Excel / PowerPoint sample | No Microsoft Office installation | The reverse direction ("our file saved by Word") is untested; only the WPS re-save direction exists for DOCX |
| A second and third DOCX sample per the P1 target of three | The two packages above share one content body; authoring another body needs the WPS build that is no longer available | P1 target of three real samples per format is unmet for all three formats |

The P3 target of ten samples per format is further away than P1: it also
requires chart, SmartArt, comment and style coverage that none of the current
packages exercise.
