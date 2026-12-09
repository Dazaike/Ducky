# Changelog

## [v1.5.2] - 2026-12-09

Rewrite of the whole app in Rust. Behaviour, settings and calibration files are unchanged; there is no .NET runtime to bundle any more.

### Changed
- Rewrote Ducky and Ducky Calibrate in Rust on the `windows` crate and native-windows-gui; the executables are now about 0.5 MB each.
- Executables are renamed `ducky.exe` and `ducky-calibrate.exe` (were `Ducky.exe` and `Ducky.Calibrate.exe`).
- Build from source with `cargo build --release` instead of `dotnet build` / `scripts/publish-aot.ps1`.
- Target-app monitoring does one pass over all active output devices per poll instead of caching per-target devices.
- Calibrate's export dialog no longer pre-fills a file name; the default folder is still `%AppData%\Ducky\calibration`.

### Removed
- The .NET solution, C# sources and the Native AOT publish script (`6e97c09` is the last C# commit).
