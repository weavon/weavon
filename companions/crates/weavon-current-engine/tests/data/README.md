# Test data

These files are sections of the Code of Federal Regulations and rules from the
Federal Register. Both are works of the United States Government and are in the
public domain (17 U.S.C. 105).

`TITLE-cfr-SECTION.txt` is the section as the eCFR had it on the day in the
table. The text comes from the XML of the eCFR API, with one paragraph
on each line.

| Section | Day of the text |
| --- | --- |
| 7 CFR 718.204, 1412.26, 1412.41, 1412.51, 1412.61, 1430.405 | 2026-01-11 |
| 13 CFR 107.160, 107.300, 107.305, 107.507, 107.830, 107.1820 | 2026-02-01 |
| 15 CFR 971.802 | 2026-01-20 |
| 19 CFR 24.24, 24.36, 141.61, 159.6, 174.13 | 2026-02-05 |
| 38 CFR 3.31, 3.210 | 2026-02-08 |
| 38 CFR 3.402 | 2026-02-22 |
| 40 CFR 61.04, 63.99 | 2026-02-01 |

`amended/*.rule.txt` is the instruction and the new text of a final rule, and
`amended/*.after.txt` is the section as the eCFR had it on the day in the table.

| Section | Federal Register document | In force |
| --- | --- | --- |
| 7 CFR 718.204, 1412.26, 1412.61, 1430.405 | 2026-00313 | 2026-01-12 |
| 13 CFR 107.300, 107.830 | 2025-24232 | 2026-02-02 |
| 15 CFR 971.802 | 2026-01044 | 2026-01-21 |
| 19 CFR 141.61, 159.6 | 2025-24171 | 2026-02-06 |
| 38 CFR 3.402 | 2026-01188 | 2026-02-23 |

The contracts in `tests/common/commercial.rs` are not real. The authors of this
crate wrote them for the tests.
