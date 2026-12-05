## Read-only intake and output-name preview (Windows)

`plan_intake.py` uses the Python standard library and the SliceCraft MCP stdio server. Use an executable built from the compatible experiment branch, not the legacy SliceBridge CLI. Choose distinct existing read and write roots. The output directory must be inside the write root; give the target naming slug explicitly. Selections may be files or folders. Example from PowerShell, with existing example paths replaced by your actual sandbox paths:

```powershell
python .\plan_intake.py --exe 'D:\SliceCraft\slicebridge-next-cli.exe' --read-root 'D:\QA\input' --write-root 'D:\QA\output' --output-dir 'D:\QA\output' --target-slug preview 'D:\QA\input\sample.3mf'
```

The single JSON report on stdout includes the intake results and proposed output names. Exit 0 means all selections accepted or duplicate and output planning completed without rejected outputs; exit 2 denotes partial or tool failure; exit 1 denotes a caught transport/protocol error (argument parsing also uses exit 2). Inspect the report; names are suggestions, not reservations. No conversion, content validation, slicing, G-code, printer action or output creation is performed by this client. The client expects the pinned SliceCraft MCP protocol 2025-03-26, not generic interoperability.

### Evidence

Software #46 receipt `pudi4dmx0toxn67000j7itf7`: actual Windows LAB on 2026-12-02, one accepted generic fixture and one missing selection, proposed `sample-preview-2.3mf` avoiding an existing destination, exit 2, source and existing destination unchanged, no new output. Source SHA-256 `5a27e14eff5d6e83cab2783a1a14f6754354d23aaf1cec2db463bf547a3217ec`. This handoff retains the tested bytes; it is not deployment or client installation acceptance.
