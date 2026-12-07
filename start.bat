@echo off
rem Double-click to start the live page. Keep this window open while you use it.
title tg-e621-favs
cd /d "%~dp0"

if not exist ".venv\Scripts\python.exe" (
    echo The .venv folder is missing. Follow the Setup steps in README.md first.
    goto end
)
if not exist "config.json" (
    echo config.json is missing. Copy config.example.json to config.json and fill it in.
    goto end
)
if not exist "web\dist\index.html" (
    echo Building the page, this happens once...
    call npm run build --prefix web
    if errorlevel 1 (
        echo The page could not be built. Run "cd web && npm install" and try again.
        goto end
    )
)

".venv\Scripts\python.exe" backend\favs.py --ui

:end
echo.
pause
