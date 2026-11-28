# Question Solver

A lightweight, standalone Windows desktop utility written in Rust that captures your active monitor in RAM on `?`, trims solid borders, downscales if wider than 1200px using `Lanczos3`, copies the answer to your clipboard, and displays a discreet, backgroundless black-text readout in the bottom-left corner.

## Controls
- **`?`** — Capture active monitor in RAM, solve, and copy answer to clipboard.
- **`R`** — Toggle the last answer on/off in the bottom-left corner (press once to show, press again to hide).

## Tray Menu
Right-click the system tray icon to control everything without opening any windows:
- **Solve Screen (?)**
- **Toggle Answer (R)**
- **Display Mode** ▸ *Auto-show (bottom-left)* / *Hidden until R is pressed*
- **Opacity** ▸ *20% / 35% / 50% / 70% / 85%*
- **Quit**

Settings persist locally in `%APPDATA%\QuestionSolver\settings.json`.

## Build
```powershell
cargo test
cargo build --release
```
Standalone executable: `target\release\question_solver.exe`
