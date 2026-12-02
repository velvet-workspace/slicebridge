# SliceCraft agent client examples (Windows LAB)

These optional examples invoke the existing SliceCraft MCP stdio transport and
command registry. They do not install a client configuration, implement another
registry, launch a vendor slicer, modify a project, slice, or print.

Prerequisites: the Windows x64 `slicebridge-next-cli.exe` built from the
experiment with MCP protocol 2025-03-26; two distinct existing directories for
read and write roots; Python 3 for the batch client or PowerShell for the
configuration generator. Use an isolated write root and inputs you are
authorized to read.

## Generate a client configuration

From PowerShell in this directory (substitute your actual paths):

```powershell
.\New-SliceCraftMcpConfig.ps1 -Executable 'C:\lab\slicebridge-next-cli.exe' -ReadRoot 'C:\lab\inputs' -WriteRoot 'C:\lab\outputs'
```

The result is JSON on stdout. Review it before manually using it in a compatible
MCP client. No particular third-party client's import has been validated.
The generator does not edit any client configuration.

## Inspect several projects in one MCP session

```powershell
python .\batch_inspect.py --exe 'C:\lab\slicebridge-next-cli.exe' --read-root 'C:\lab\inputs' --write-root 'C:\lab\outputs' 'C:\lab\inputs\a.3mf' 'C:\lab\inputs\b.3mf'
```

Stdout is one JSON report with per-input facts or errors in input order and
aggregate totals. Exit 0 means all succeeded; 2 means one or more inspection
errors; transport/protocol exceptions handled by the script produce exit 1 and
a diagnostic on stderr. The client uses a 60-second subprocess timeout.
Use bounded batches. This is project inspection, not print readiness or
compatibility certification.

## Evidence and limits

The two scripts are byte-identical to the Windows LAB artifacts accepted on
2026-12-02 using the optimized CLI associated with
`dce110635c931c456a9b0ad7ff1449d47a66dcaa` (PR #204).
Generator: actual config-derived MCP initialize/tools/list, 17 tools.
Batch: valid/malformed/valid generic fixtures, two successes and one failure,
original bytes unchanged, write root empty. Both valid fixtures were copies of
the same generic test file. No production model, installed client, printer,
release or deployment acceptance is implied.

SHA256 of accepted source files:

- New-SliceCraftMcpConfig.ps1: 5A0FBA71EEBD32B1F94F58D739AA85E1A418E42E0A87A07A6AA586C613095667
- batch_inspect.py: EAAD61C5126422C7D4171D51ACCF11760A26D435618ED7F7B797B18D2387C963
